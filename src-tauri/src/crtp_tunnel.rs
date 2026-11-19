// SPDX-License-Identifier: GPL-3.0-or-later
//! MAVLink over a CRTP tunnel (CRTP: the packet protocol of Bitcraze's
//! radio firmware): the `crtp` framing of the Bluetooth LE link profiles
//! ([`crate::ble_profile`]). Every number (port, channel, piece size, pacing,
//! BLE value size) comes from the profile (`docs/plan-ble-crazyflie.md`,
//! sections 2 and 3, for the design).
//!
//! Three layers, each pure and tested on its own:
//!
//! - [`CrtpTunnel`]: the MAVLink byte stream cut into pieces of at most
//!   [`CrtpFraming::piece`] bytes on the profile's tunnel port and channel, and the poll
//!   pacing. The vehicle answers each received radio packet with exactly
//!   one packet (a piece of its own stream, or the null packet), so the
//!   ground side must keep sending: whenever no packet went up for
//!   [`Timing::poll_period_us`] a CRTP null packet goes up instead.
//!   Uplink packets are spaced [`Timing::uplink_spacing_us`] apart on
//!   average, at most [`Timing::uplink_burst`] back to back. Received
//!   pieces of the tunnel port are handed on in order; the caller parses
//!   them as from a serial line, so a lost piece costs only the frames it
//!   touched (the MAVLink CRC rejects them). It also measures the link:
//!   answers per packet sent over the last second, and silence.
//! - [`GattCarrier`]: what carries one BLE value (a fragment of a CRTP
//!   packet) each way. The Bluetooth carrier (`ble_link`) and the tests'
//!   fake vehicle implement it.
//! - [`CarrierLink`]: the two put together with the BLE fragmentation of
//!   the profile. Time is an argument: the caller (the MAVLink
//!   source, on the 30 Hz telemetry pump) supplies it.

use crate::ble_profile::{BleProfile, CrtpFraming, Framing, LengthRule, Timing};
use serde::Serialize;
use std::collections::VecDeque;

/// Bytes kept waiting for the uplink at most; a frame that does not fit is
/// refused whole (it is not cut, and stale commands do not pile up).
pub const UPLINK_QUEUE_MAX: usize = 1024;

/// Counters and measurements of a tunnel, for the UI and the event log.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
pub struct LinkStats {
    /// The carrier says it is connected.
    pub connected: bool,
    /// Answers received per packet sent over the last
    /// [`Timing::quality_window_us`], percent (`None` before a packet
    /// went up in the window).
    pub quality_pct: Option<u8>,
    /// Packets sent up in the last window (pieces and null packets).
    pub up_per_s: u32,
    /// Packets received in the last window.
    pub down_per_s: u32,
    /// How long nothing came down, us (`None` before the first packet).
    pub silent_us: Option<u64>,
    /// Tunnel pieces sent up since connect.
    pub pieces_up: u64,
    /// Null packets sent up since connect.
    pub nulls_up: u64,
    /// Tunnel pieces received since connect.
    pub pieces_down: u64,
    /// BLE fragments that could not be used.
    pub lost_fragments: u32,
    /// MAVLink frames refused because the uplink queue was full, or
    /// dropped from it to make room for an urgent one.
    pub refused_frames: u32,
    /// MAVLink bytes waiting to go up.
    pub queued_bytes: usize,
}

/// The tunnel and its pacing (no I/O).
#[derive(Debug, Clone)]
pub struct CrtpTunnel {
    framing: CrtpFraming,
    timing: Timing,
    /// Frames sent before the others (sticks, commands), oldest first.
    urgent: VecDeque<Vec<u8>>,
    /// The other frames (heartbeat, parameter requests), oldest first.
    normal: VecDeque<Vec<u8>>,
    /// The frame being cut into pieces and how much of it went up: a
    /// frame is never interrupted by another (the stream has no framing
    /// of its own), so an urgent frame waits only for the frame in
    /// progress.
    cur: Option<(Vec<u8>, usize)>,
    /// MAVLink bytes waiting in all three.
    queued: usize,
    /// Last service time (`None` before the first).
    last_us: Option<u64>,
    /// Uplink budget, us: grows with time up to
    /// `UPLINK_BURST * UPLINK_SPACING_US`, each packet costs one spacing.
    up_budget_us: u64,
    /// Poll debt, us: grows with time; a null packet is due while it
    /// holds at least one poll period, every packet pays one off.
    poll_debt_us: u64,
    /// Send times of packets in the quality window.
    sent: VecDeque<u64>,
    /// Receive times of packets in the quality window.
    received: VecDeque<u64>,
    last_down_us: Option<u64>,
    pieces_up: u64,
    nulls_up: u64,
    pieces_down: u64,
    refused: u32,
}

impl CrtpTunnel {
    /// A tunnel with the profile's framing and timing.
    pub fn new(framing: CrtpFraming, timing: Timing) -> Self {
        Self {
            framing,
            timing,
            urgent: VecDeque::new(),
            normal: VecDeque::new(),
            cur: None,
            queued: 0,
            last_us: None,
            up_budget_us: 0,
            poll_debt_us: 0,
            sent: VecDeque::new(),
            received: VecDeque::new(),
            last_down_us: None,
            pieces_up: 0,
            nulls_up: 0,
            pieces_down: 0,
            refused: 0,
        }
    }

    /// Queues one encoded MAVLink frame, whole or not at all: `false` when
    /// it does not fit in [`UPLINK_QUEUE_MAX`]. An `urgent` frame (virtual
    /// sticks, commands, the ground-station heartbeat) goes up before the
    /// waiting ordinary ones, so a parameter burst never delays the sticks,
    /// a kill or the heartbeat the vehicle supervises the link with; when
    /// the queue is full it makes room by dropping the oldest waiting
    /// ordinary frames (parameter and log requests are asked again), each
    /// counted as refused.
    pub fn queue(&mut self, frame: &[u8], urgent: bool) -> bool {
        while urgent && self.queued + frame.len() > UPLINK_QUEUE_MAX {
            let Some(old) = self.normal.pop_front() else {
                break;
            };
            self.queued -= old.len();
            self.refused = self.refused.saturating_add(1);
        }
        if self.queued + frame.len() > UPLINK_QUEUE_MAX {
            self.refused = self.refused.saturating_add(1);
            return false;
        }
        if frame.is_empty() {
            return true;
        }
        self.queued += frame.len();
        if urgent {
            self.urgent.push_back(frame.to_vec());
        } else {
            self.normal.push_back(frame.to_vec());
        }
        true
    }

    /// The next piece of the stream (at most [`CrtpFraming::piece`] bytes).
    fn piece(&mut self) -> Vec<u8> {
        let mut piece = Vec::with_capacity(self.framing.piece);
        while piece.len() < self.framing.piece {
            if self.cur.is_none() {
                self.cur = self
                    .urgent
                    .pop_front()
                    .or_else(|| self.normal.pop_front())
                    .map(|f| (f, 0));
            }
            let Some((frame, sent)) = self.cur.as_mut() else {
                break;
            };
            let n = (frame.len() - *sent).min(self.framing.piece - piece.len());
            piece.extend_from_slice(&frame[*sent..*sent + n]);
            *sent += n;
            self.queued -= n;
            if *sent == frame.len() {
                self.cur = None;
            }
        }
        piece
    }

    /// Drops everything waiting and the pacing state (connect, disconnect):
    /// commands queued for a link that went away are never sent later.
    pub fn reset(&mut self) {
        let refused = self.refused;
        *self = Self::new(self.framing, self.timing);
        self.refused = refused;
    }

    /// MAVLink bytes waiting.
    pub fn queued(&self) -> usize {
        self.queued
    }

    /// The CRTP packets (header and data) to send at `now_us`: queued
    /// pieces first, then null packets while a poll is due, all within
    /// the uplink budget.
    pub fn take_uplink(&mut self, now_us: u64) -> Vec<Vec<u8>> {
        let elapsed = match self.last_us {
            Some(t) => now_us.saturating_sub(t),
            // The first call may send a full burst.
            None => self.timing.uplink_burst * self.timing.uplink_spacing_us,
        };
        self.last_us = Some(now_us);
        let burst_us = self.timing.uplink_burst * self.timing.uplink_spacing_us;
        self.up_budget_us = (self.up_budget_us + elapsed).min(burst_us);
        let poll_cap = self.timing.uplink_burst * self.timing.poll_period_us;
        self.poll_debt_us = (self.poll_debt_us + elapsed).min(poll_cap);
        let mut out = Vec::new();
        while self.up_budget_us >= self.timing.uplink_spacing_us {
            let packet = if self.queued == 0 {
                if self.poll_debt_us < self.timing.poll_period_us {
                    break;
                }
                self.nulls_up += 1;
                self.framing.null_packet()
            } else {
                let piece = self.piece();
                self.pieces_up += 1;
                self.framing.tunnel_packet(&piece)
            };
            self.up_budget_us -= self.timing.uplink_spacing_us;
            self.poll_debt_us = self.poll_debt_us.saturating_sub(self.timing.poll_period_us);
            self.sent.push_back(now_us);
            out.push(packet);
        }
        self.trim(now_us);
        out
    }

    /// Takes one received CRTP packet; returns its MAVLink bytes when it is
    /// a tunnel piece.
    pub fn on_downlink<'a>(&mut self, now_us: u64, crtp: &'a [u8]) -> Option<&'a [u8]> {
        self.last_down_us = Some(now_us);
        self.received.push_back(now_us);
        self.trim(now_us);
        let bytes = self.framing.tunnel_payload(crtp)?;
        self.pieces_down += 1;
        Some(bytes)
    }

    fn trim(&mut self, now_us: u64) {
        let window = self.timing.quality_window_us;
        let old = |t: &u64| now_us.saturating_sub(*t) > window;
        while self.sent.front().is_some_and(old) {
            self.sent.pop_front();
        }
        while self.received.front().is_some_and(old) {
            self.received.pop_front();
        }
    }

    /// How long nothing came down at `now_us` (`None` before anything did).
    pub fn silent_us(&self, now_us: u64) -> Option<u64> {
        self.last_down_us.map(|t| now_us.saturating_sub(t))
    }

    /// Measurements at `now_us` (the carrier fields are filled by the
    /// caller).
    pub fn stats(&self, now_us: u64) -> LinkStats {
        let recent = |q: &VecDeque<u64>| {
            let n = q
                .iter()
                .filter(|t| now_us.saturating_sub(**t) <= self.timing.quality_window_us)
                .count();
            u32::try_from(n).unwrap_or(u32::MAX)
        };
        let (up, down) = (recent(&self.sent), recent(&self.received));
        LinkStats {
            connected: false,
            quality_pct: (up > 0).then(|| u8::try_from((down * 100 / up).min(100)).unwrap_or(100)),
            up_per_s: up,
            down_per_s: down,
            silent_us: self.silent_us(now_us),
            pieces_up: self.pieces_up,
            nulls_up: self.nulls_up,
            pieces_down: self.pieces_down,
            lost_fragments: 0,
            refused_frames: self.refused,
            queued_bytes: self.queued,
        }
    }
}

/// Carries BLE values of a profile's two characteristics: writes to the up
/// one, notifications from the down one. Implemented by the Bluetooth
/// carrier and by the tests' fake vehicle.
pub trait GattCarrier: Send {
    /// Writes one value (a fragment, at most 20 bytes) to the vehicle.
    ///
    /// # Errors
    /// Not connected, or the write failed.
    fn write(&mut self, value: &[u8]) -> Result<(), String>;
    /// The notifications received since the last call, in order.
    fn notifications(&mut self) -> Vec<Vec<u8>>;
    /// Whether the carrier holds a connection now.
    fn connected(&self) -> bool;
    /// Values accepted by [`GattCarrier::write`] and not on the air yet.
    /// The tunnel makes no new packets while some wait, so its pace is
    /// what the link really carries (0: the carrier does not queue).
    fn backlog(&self) -> usize {
        0
    }
    /// What happened to the connection since the last call (connected,
    /// lost, device not found...), for the event log.
    fn take_notes(&mut self) -> Vec<String> {
        Vec::new()
    }
}

/// A [`CrtpTunnel`] over a [`GattCarrier`], with the profile's BLE
/// fragmentation in between.
pub struct CarrierLink {
    carrier: Box<dyn GattCarrier>,
    tunnel: CrtpTunnel,
    reasm: Reassembler,
    framing: CrtpFraming,
    /// 2-bit packet id of the next CRTP packet sent.
    pid: u8,
    silent_limit_us: u64,
    was_connected: bool,
}

impl CarrierLink {
    /// Wraps a carrier; the profile gives the framing and the timing.
    pub fn new(carrier: Box<dyn GattCarrier>, profile: &BleProfile) -> Self {
        let Framing::Crtp(framing) = profile.framing;
        Self {
            carrier,
            tunnel: CrtpTunnel::new(framing, profile.timing),
            reasm: Reassembler::new(framing),
            framing,
            silent_limit_us: profile.timing.silent_us,
            pid: 0,
            was_connected: false,
        }
    }

    /// How long without a downlink packet the link counts as silent, us.
    pub fn silent_limit_us(&self) -> u64 {
        self.silent_limit_us
    }

    /// Whether the carrier holds a connection.
    pub fn connected(&self) -> bool {
        self.carrier.connected()
    }

    /// Queues one encoded MAVLink frame for the uplink (`urgent`: before
    /// the ordinary ones, see [`CrtpTunnel::queue`]).
    ///
    /// # Errors
    /// Not connected, or the uplink queue is full.
    pub fn send(&mut self, frame: &[u8], urgent: bool) -> Result<(), String> {
        if !self.carrier.connected() {
            return Err("Bluetooth link not connected".into());
        }
        if self.tunnel.queue(frame, urgent) {
            Ok(())
        } else {
            Err("tunnel uplink queue full".into())
        }
    }

    /// Takes what arrived: returns the tunnelled MAVLink bytes in order
    /// and the carrier's notes. A change of the connection state clears
    /// the tunnel (nothing queued before is sent after).
    pub fn receive(&mut self, now_us: u64) -> (Vec<u8>, Vec<String>) {
        let notes = self.carrier.take_notes();
        let up = self.carrier.connected();
        if up != self.was_connected {
            self.was_connected = up;
            self.tunnel.reset();
            self.reasm.clear();
        }
        let mut bytes = Vec::new();
        for v in self.carrier.notifications() {
            if let Some(packet) = self.reasm.push(&v)
                && let Some(b) = self.tunnel.on_downlink(now_us, &packet)
            {
                bytes.extend_from_slice(b);
            }
        }
        (bytes, notes)
    }

    /// Sends what is due at `now_us` (pieces, null packets).
    pub fn flush(&mut self, now_us: u64) {
        if !self.carrier.connected() || self.carrier.backlog() > 1 {
            return;
        }
        for packet in self.tunnel.take_uplink(now_us) {
            let pid = self.pid;
            self.pid = (self.pid + 1) & 0x03;
            for value in self.framing.fragments(&packet, pid) {
                if self.carrier.write(&value).is_err() {
                    return;
                }
            }
        }
    }

    /// Measurements at `now_us`.
    pub fn stats(&self, now_us: u64) -> LinkStats {
        let mut s = self.tunnel.stats(now_us);
        s.connected = self.carrier.connected();
        s.lost_fragments = self.reasm.lost();
        s
    }
}

/// CRTP header bits that the link layer reserves; a sender sets both when it
/// builds a packet (`(port << 4) | 0x0C | channel`).
const HEADER_LINK_BITS: u8 = 0x0C;
/// Largest CRTP payload (the packet is one header byte more).
pub const CRTP_DATA_MAX: usize = 30;

/// Builds the control byte of a first fragment (`start`) or a
/// continuation: bit 7 start, bits 6..5 the packet id, bits 4..0 length.
fn control(start: bool, pid: u8, len_field: u8) -> u8 {
    (u8::from(start) << 7) | ((pid & 0x03) << 5) | (len_field & 0x1F)
}

impl CrtpFraming {
    /// CRTP bytes (header and data) in a first fragment: the BLE value less
    /// its control byte.
    fn first_fragment_crtp(&self) -> usize {
        self.value_max.saturating_sub(1).max(1)
    }

    /// The length field for a CRTP packet of `crtp_len` bytes.
    fn length_field(&self, crtp_len: usize) -> u8 {
        let n = match self.length_rule {
            LengthRule::LenMinusOne => crtp_len.saturating_sub(1),
            LengthRule::Len => crtp_len,
        };
        u8::try_from(n).unwrap_or(0x1F) & 0x1F
    }

    /// The packet length a length field announces.
    fn announced_len(&self, field: u8) -> usize {
        match self.length_rule {
            LengthRule::LenMinusOne => usize::from(field) + 1,
            LengthRule::Len => usize::from(field),
        }
    }

    /// Header of a tunnel packet: the port, the channel and the link bits.
    pub fn tunnel_header(&self) -> u8 {
        (self.tunnel_port << 4) | HEADER_LINK_BITS | self.tunnel_channel
    }

    /// Cuts one CRTP packet (header and data, at most 31 bytes) into BLE
    /// values: one value when it fits the first fragment, else two. `pid` is
    /// the 2-bit packet id, incremented per packet by the caller. An empty
    /// or oversized packet gives nothing.
    pub fn fragments(&self, crtp: &[u8], pid: u8) -> Vec<Vec<u8>> {
        if crtp.is_empty() || crtp.len() > CRTP_DATA_MAX + 1 {
            return Vec::new();
        }
        let split = crtp.len().min(self.first_fragment_crtp());
        let mut first = Vec::with_capacity(self.value_max);
        first.push(control(true, pid, self.length_field(crtp.len())));
        first.extend_from_slice(&crtp[..split]);
        let mut out = vec![first];
        // The rest goes into continuations of at most one value each.
        for chunk in crtp[split..].chunks(self.value_max.saturating_sub(1).max(1)) {
            let mut next = Vec::with_capacity(self.value_max);
            next.push(control(false, pid, 0));
            next.extend_from_slice(chunk);
            out.push(next);
        }
        out
    }

    /// A tunnel packet carrying `bytes` (at most [`CRTP_DATA_MAX`]).
    pub fn tunnel_packet(&self, bytes: &[u8]) -> Vec<u8> {
        let n = bytes.len().min(CRTP_DATA_MAX);
        let mut p = Vec::with_capacity(n + 1);
        p.push(self.tunnel_header());
        p.extend_from_slice(&bytes[..n]);
        p
    }

    /// The null packet (header only).
    pub fn null_packet(&self) -> Vec<u8> {
        vec![self.null_header]
    }

    /// Whether a CRTP header is the null packet (the reserved bits ignored).
    pub fn is_null(&self, header: u8) -> bool {
        header & 0xF3 == self.null_header & 0xF3
    }

    /// The MAVLink bytes of a received CRTP packet: `Some` only on the
    /// tunnel port and channel (never for the null packet).
    pub fn tunnel_payload<'a>(&self, crtp: &'a [u8]) -> Option<&'a [u8]> {
        let (&h, data) = crtp.split_first()?;
        (!self.is_null(h) && h >> 4 == self.tunnel_port && h & 0x03 == self.tunnel_channel)
            .then_some(data)
    }
}

/// Puts CRTP packets back together from BLE notifications.
#[derive(Debug, Clone)]
pub struct Reassembler {
    framing: CrtpFraming,
    /// A first fragment waiting for its continuation: (packet id,
    /// announced length, bytes so far).
    pending: Option<(u8, usize, Vec<u8>)>,
    /// Fragments that could not be used (a continuation without its first
    /// fragment, a first fragment never continued).
    lost: u32,
}

impl Reassembler {
    /// A reassembler for `framing`.
    pub fn new(framing: CrtpFraming) -> Self {
        Self {
            framing,
            pending: None,
            lost: 0,
        }
    }

    /// Fragments dropped so far.
    pub fn lost(&self) -> u32 {
        self.lost
    }

    /// Forgets a half-received packet (the connection was dropped).
    pub fn clear(&mut self) {
        self.pending = None;
    }

    /// Takes one notification value; returns a whole CRTP packet when this
    /// value completes one.
    ///
    /// A first fragment shorter than a full one cannot have a continuation,
    /// so it is a whole packet whichever length rule the sender used: the
    /// announced length only trims padding. Only a full first fragment
    /// waits for its continuation (with the profile's rule).
    pub fn push(&mut self, value: &[u8]) -> Option<Vec<u8>> {
        let (&ctrl, data) = value.split_first()?;
        let start = ctrl & 0x80 != 0;
        let pid = (ctrl >> 5) & 0x03;
        if start {
            if self.pending.take().is_some() {
                self.lost = self.lost.saturating_add(1);
            }
            if data.is_empty() {
                return None;
            }
            let want = self.framing.announced_len(ctrl & 0x1F);
            if data.len() < self.framing.first_fragment_crtp() || want <= data.len() {
                let n = want.clamp(1, data.len());
                return Some(data[..n].to_vec());
            }
            self.pending = Some((pid, want, data.to_vec()));
            return None;
        }
        match self.pending.take() {
            Some((p, want, mut bytes)) if p == pid => {
                bytes.extend_from_slice(data);
                bytes.truncate(want.min(CRTP_DATA_MAX + 1));
                Some(bytes)
            }
            other => {
                // A continuation without its first fragment (or of another
                // packet): both are lost.
                self.lost = self.lost.saturating_add(1 + u32::from(other.is_some()));
                None
            }
        }
    }
}

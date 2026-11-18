// SPDX-License-Identifier: GPL-3.0-or-later
//! MAVLink over a CRTP tunnel: the transport under the Crazyflie's
//! Bluetooth LE link (`docs/plan-ble-crazyflie.md`, sections 2 and 3).
//!
//! Three layers, each pure and tested on its own:
//!
//! - [`CrtpTunnel`]: the MAVLink byte stream cut into pieces of at most
//!   [`crazyflie::PIECE`] bytes on CRTP port 10 channel 0, and the poll
//!   pacing. The vehicle answers each received radio packet with exactly
//!   one packet (a piece of its own stream, or the null packet), so the
//!   ground side must keep sending: whenever no packet went up for
//!   [`crazyflie::NULL_POLL_US`] a CRTP null packet goes up instead.
//!   Uplink packets are spaced [`crazyflie::UPLINK_SPACING_US`] apart on
//!   average, at most [`crazyflie::UPLINK_BURST`] back to back. Received
//!   pieces of the tunnel port are handed on in order; the caller parses
//!   them as from a serial line, so a lost piece costs only the frames it
//!   touched (the MAVLink CRC rejects them). It also measures the link:
//!   answers per packet sent over the last second, and silence.
//! - [`GattCarrier`]: what carries one BLE value (a fragment of a CRTP
//!   packet) each way. The Bluetooth carrier (`ble_link`) and the tests'
//!   fake vehicle implement it.
//! - [`CarrierLink`]: the two put together with the BLE fragmentation of
//!   the Crazyflie profile. Time is an argument: the caller (the MAVLink
//!   source, on the 30 Hz telemetry pump) supplies it.

use crate::crazyflie::{self, Reassembler};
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
    /// [`crazyflie::QUALITY_WINDOW_US`], percent (`None` before a packet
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
    /// MAVLink frames refused because the uplink queue was full.
    pub refused_frames: u32,
    /// MAVLink bytes waiting to go up.
    pub queued_bytes: usize,
}

/// The tunnel and its pacing (no I/O).
#[derive(Debug, Clone, Default)]
pub struct CrtpTunnel {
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
    /// Queues one encoded MAVLink frame, whole or not at all: `false` when
    /// it does not fit in [`UPLINK_QUEUE_MAX`]. An `urgent` frame (virtual
    /// sticks, commands) goes up before the waiting ordinary ones, so a
    /// parameter burst never delays the sticks or a kill.
    pub fn queue(&mut self, frame: &[u8], urgent: bool) -> bool {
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

    /// The next piece of the stream (at most [`crazyflie::PIECE`] bytes).
    fn piece(&mut self) -> Vec<u8> {
        let mut piece = Vec::with_capacity(crazyflie::PIECE);
        while piece.len() < crazyflie::PIECE {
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
            let n = (frame.len() - *sent).min(crazyflie::PIECE - piece.len());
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
        *self = Self {
            refused: self.refused,
            ..Self::default()
        };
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
            None => crazyflie::UPLINK_BURST * crazyflie::UPLINK_SPACING_US,
        };
        self.last_us = Some(now_us);
        let burst_us = crazyflie::UPLINK_BURST * crazyflie::UPLINK_SPACING_US;
        self.up_budget_us = (self.up_budget_us + elapsed).min(burst_us);
        let poll_cap = crazyflie::UPLINK_BURST * crazyflie::NULL_POLL_US;
        self.poll_debt_us = (self.poll_debt_us + elapsed).min(poll_cap);
        let mut out = Vec::new();
        while self.up_budget_us >= crazyflie::UPLINK_SPACING_US {
            let packet = if self.queued == 0 {
                if self.poll_debt_us < crazyflie::NULL_POLL_US {
                    break;
                }
                self.nulls_up += 1;
                crazyflie::null_packet()
            } else {
                let piece = self.piece();
                self.pieces_up += 1;
                crazyflie::tunnel_packet(&piece)
            };
            self.up_budget_us -= crazyflie::UPLINK_SPACING_US;
            self.poll_debt_us = self.poll_debt_us.saturating_sub(crazyflie::NULL_POLL_US);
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
        let bytes = crazyflie::tunnel_payload(crtp)?;
        self.pieces_down += 1;
        Some(bytes)
    }

    fn trim(&mut self, now_us: u64) {
        let old = |t: &u64| now_us.saturating_sub(*t) > crazyflie::QUALITY_WINDOW_US;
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
                .filter(|t| now_us.saturating_sub(**t) <= crazyflie::QUALITY_WINDOW_US)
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

/// Carries BLE values of the Crazyflie's CRTP characteristics: writes to
/// CRTPUP, notifications from CRTPDOWN. Implemented by the Bluetooth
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
    /// What happened to the connection since the last call (connected,
    /// lost, device not found...), for the event log.
    fn take_notes(&mut self) -> Vec<String> {
        Vec::new()
    }
}

/// A [`CrtpTunnel`] over a [`GattCarrier`], with the Crazyflie's BLE
/// fragmentation in between.
pub struct CarrierLink {
    carrier: Box<dyn GattCarrier>,
    tunnel: CrtpTunnel,
    reasm: Reassembler,
    /// 2-bit packet id of the next CRTP packet sent.
    pid: u8,
    was_connected: bool,
}

impl CarrierLink {
    /// Wraps a carrier.
    pub fn new(carrier: Box<dyn GattCarrier>) -> Self {
        Self {
            carrier,
            tunnel: CrtpTunnel::default(),
            reasm: Reassembler::default(),
            pid: 0,
            was_connected: false,
        }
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
        if !self.carrier.connected() {
            return;
        }
        for packet in self.tunnel.take_uplink(now_us) {
            let pid = self.pid;
            self.pid = (self.pid + 1) & 0x03;
            for value in crazyflie::fragments(&packet, pid) {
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

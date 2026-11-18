// SPDX-License-Identifier: GPL-3.0-or-later
//! The Crazyflie 2.x profile: every Bitcraze- and Crazyflie-specific number
//! OxiDeck uses lives here, nowhere else (`docs/plan-ble-crazyflie.md`).
//!
//! - the Bluetooth LE GATT service and characteristics of the stock nRF51
//!   firmware ("Crazyflie 2.X BLE Protocol", Bitcraze, public page),
//! - the control byte that cuts one CRTP packet into 20-byte BLE writes
//!   and notifications, and puts it back together,
//! - the CRTP port and channel of Oxipilot's MAVLink tunnel (port 10,
//!   channel 0, Oxipilot `crates/crtp/src/tunnel.rs`) and its 18-byte
//!   pieces,
//! - how often the ground side must poll a vehicle that answers each
//!   received radio packet with exactly one (Oxipilot `crates/crtp/src/link.rs`).
//!
//! **Not verified on a real vehicle.** Nothing here has talked to a
//! Crazyflie. Items the plan marks "unknown until the desk" are written as
//! the plan's stated assumption and flagged `UNVERIFIED` below; the
//! checks to do on the desk are in the plan, section "Implementation
//! status".
//!
//! Written from Bitcraze's published protocol descriptions only; no code
//! from Bitcraze's clients was read or copied.

/// The Crazyflie CRTP service, `00000201-1C7F-4F9E-947B-43B7C00A9A08`
/// (Bitcraze BLE page).
pub const SERVICE_UUID: u128 = 0x0000_0201_1C7F_4F9E_947B_43B7_C00A_9A08;
/// CRTPUP, writes to the Crazyflie (write / write without response, 20
/// bytes). UNVERIFIED: the page lists it as `00000203-...`; the rest of
/// the UUID is taken to be the service's.
pub const CRTP_UP_UUID: u128 = 0x0000_0203_1C7F_4F9E_947B_43B7_C00A_9A08;
/// CRTPDOWN, notifications from the Crazyflie (read / notify, 20 bytes).
/// UNVERIFIED like [`CRTP_UP_UUID`] (`00000204-...`).
pub const CRTP_DOWN_UUID: u128 = 0x0000_0204_1C7F_4F9E_947B_43B7_C00A_9A08;

/// Advertised names taken for a Crazyflie when the advertisement carries
/// no service list. UNVERIFIED: whether the stock nRF51 firmware puts the
/// service UUID in its advertisement is not published.
pub const NAME_PREFIXES: [&str; 2] = ["Crazyflie", "Bitcraze"];

/// Largest BLE write or notification the nRF51 firmware takes ("limited to
/// 20 bytes" by its BLE stack).
pub const BLE_VALUE_MAX: usize = 20;
/// CRTP bytes (header and data) in the first fragment: the value less its
/// control byte.
pub const FIRST_FRAGMENT_CRTP: usize = BLE_VALUE_MAX - 1;

/// CRTP header bits that the link layer reserves; Oxipilot sets both when
/// it builds a packet (`(port << 4) | 0x0C | channel`).
const HEADER_LINK_BITS: u8 = 0x0C;
/// Port of the MAVLink tunnel (Oxipilot `crtp::port::MAVLINK`).
pub const MAVLINK_PORT: u8 = 10;
/// Channel of the MAVLink tunnel (Oxipilot `crtp::tunnel::CHANNEL`).
pub const MAVLINK_CHANNEL: u8 = 0;
/// Header of a tunnel packet: port 10, channel 0, link bits set (`0xAC`).
pub const MAVLINK_HEADER: u8 = (MAVLINK_PORT << 4) | HEADER_LINK_BITS | MAVLINK_CHANNEL;
/// The CRTP null packet: port 15, channel 3 (header `0xF3`, the reserved
/// bits ignored). It polls the vehicle for one downlink packet.
pub const NULL_HEADER: u8 = 0xF3;
/// Largest CRTP payload.
pub const CRTP_DATA_MAX: usize = 30;
/// MAVLink bytes per tunnel piece sent up: one CRTP header and 18 bytes
/// fill one 20-byte BLE write exactly (plan section 2a; the vehicle cuts
/// its own stream the same way, Oxipilot `tunnel::PIECE`).
pub const PIECE: usize = 18;

/// Poll pacing: send a packet (a null packet when nothing waits) at least
/// once per this period, us. The vehicle sends downlink only as an answer,
/// so this is the floor of the downlink rate (50 slots/s; plan section 2a:
/// "whenever no piece went up for 20 ms").
pub const NULL_POLL_US: u64 = 20_000;
/// Spacing of uplink packets, us: at most 100 packets/s on average.
/// UNVERIFIED: the writes per second the owner's adapter and the nRF51
/// take are unknown until the desk (plan section 5); the plan needs ~52.
pub const UPLINK_SPACING_US: u64 = 10_000;
/// Packets that may go up back to back after a pause: the vehicle keeps
/// at most four answer credits (Oxipilot `link::MAX_CREDITS`), more in one
/// burst would earn no downlink slot.
pub const UPLINK_BURST: u64 = 4;
/// No downlink packet for this long: the link is reported silent, us (the
/// vehicle's own radio timeout, Oxipilot `link::LINK_TIMEOUT_MS`).
pub const LINK_SILENT_US: u64 = 1_000_000;
/// No downlink for this long while connected: drop the BLE connection and
/// connect again, every [`RECONNECT_PERIOD_US`] (plan section 3,
/// "Reconnect").
pub const RECONNECT_SILENCE_US: u64 = 2_000_000;
/// Time between connection attempts, us.
pub const RECONNECT_PERIOD_US: u64 = 2_000_000;
/// Window over which the link quality (answers per packet sent) is
/// measured, us.
pub const QUALITY_WINDOW_US: u64 = 1_000_000;

/// How the 5-bit length field of a first fragment encodes the CRTP packet
/// length (header and data).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LengthRule {
    /// The rule as Bitcraze's page states it: length = packet length - 1.
    LenMinusOne,
    /// What the page's own example shows (`0x95` for a 21-byte packet):
    /// length = packet length.
    Len,
}

/// The rule OxiDeck writes with. UNVERIFIED: Bitcraze's page states
/// `LenMinusOne` and shows an example that reads as `Len` (plan section
/// 1). If the nRF51 reads `Len`, it would cut the last byte off every
/// piece OxiDeck sends; the desk check is to watch the vehicle's parameter
/// download (CRC errors on every frame would mean the other rule). The
/// reader below accepts both for packets that fit one fragment.
pub const LENGTH_RULE: LengthRule = LengthRule::LenMinusOne;

/// Builds the control byte of a first fragment (`start`) or a
/// continuation: bit 7 start, bits 6..5 the packet id, bits 4..0 length.
fn control(start: bool, pid: u8, len_field: u8) -> u8 {
    (u8::from(start) << 7) | ((pid & 0x03) << 5) | (len_field & 0x1F)
}

/// The length field for a CRTP packet of `crtp_len` bytes.
fn length_field(crtp_len: usize, rule: LengthRule) -> u8 {
    let n = match rule {
        LengthRule::LenMinusOne => crtp_len.saturating_sub(1),
        LengthRule::Len => crtp_len,
    };
    u8::try_from(n).unwrap_or(0x1F) & 0x1F
}

/// The packet length a length field announces.
fn announced_len(field: u8, rule: LengthRule) -> usize {
    match rule {
        LengthRule::LenMinusOne => usize::from(field) + 1,
        LengthRule::Len => usize::from(field),
    }
}

/// Cuts one CRTP packet (header and data, at most 31 bytes) into BLE
/// values: one value when it fits [`FIRST_FRAGMENT_CRTP`] bytes, else two.
/// `pid` is the 2-bit packet id, incremented per packet by the caller.
/// An empty or oversized packet gives nothing.
pub fn fragments(crtp: &[u8], pid: u8) -> Vec<Vec<u8>> {
    if crtp.is_empty() || crtp.len() > CRTP_DATA_MAX + 1 {
        return Vec::new();
    }
    let split = crtp.len().min(FIRST_FRAGMENT_CRTP);
    let mut first = Vec::with_capacity(BLE_VALUE_MAX);
    first.push(control(true, pid, length_field(crtp.len(), LENGTH_RULE)));
    first.extend_from_slice(&crtp[..split]);
    let mut out = vec![first];
    if crtp.len() > split {
        let mut second = Vec::with_capacity(BLE_VALUE_MAX);
        second.push(control(false, pid, 0));
        second.extend_from_slice(&crtp[split..]);
        out.push(second);
    }
    out
}

/// Puts CRTP packets back together from BLE notifications.
#[derive(Debug, Default, Clone)]
pub struct Reassembler {
    /// A first fragment waiting for its continuation: (packet id,
    /// announced length, bytes so far).
    pending: Option<(u8, usize, Vec<u8>)>,
    /// Fragments that could not be used (a continuation without its first
    /// fragment, a first fragment never continued).
    lost: u32,
}

impl Reassembler {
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
    /// A first fragment shorter than [`FIRST_FRAGMENT_CRTP`] cannot have a
    /// continuation, so it is a whole packet whichever [`LengthRule`] the
    /// sender used: the announced length only trims padding. Only a full
    /// first fragment waits for its continuation (with [`LENGTH_RULE`]).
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
            let want = announced_len(ctrl & 0x1F, LENGTH_RULE);
            if data.len() < FIRST_FRAGMENT_CRTP || want <= data.len() {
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

/// A CRTP tunnel packet carrying `bytes` (at most [`CRTP_DATA_MAX`]).
pub fn tunnel_packet(bytes: &[u8]) -> Vec<u8> {
    let n = bytes.len().min(CRTP_DATA_MAX);
    let mut p = Vec::with_capacity(n + 1);
    p.push(MAVLINK_HEADER);
    p.extend_from_slice(&bytes[..n]);
    p
}

/// The CRTP null packet (header only).
pub fn null_packet() -> Vec<u8> {
    vec![NULL_HEADER]
}

/// Whether a CRTP header is the null packet.
pub fn is_null(header: u8) -> bool {
    header & 0xF3 == NULL_HEADER
}

/// The MAVLink bytes of a received CRTP packet: `Some` only on the tunnel
/// port and channel (never for the null packet).
pub fn tunnel_payload(crtp: &[u8]) -> Option<&[u8]> {
    let (&h, data) = crtp.split_first()?;
    (!is_null(h) && h >> 4 == MAVLINK_PORT && h & 0x03 == MAVLINK_CHANNEL).then_some(data)
}

/// Whether an advertisement looks like a Crazyflie: it lists the CRTP
/// service, or its name starts with one of [`NAME_PREFIXES`].
pub fn looks_like_crazyflie(name: Option<&str>, advertises_service: bool) -> bool {
    advertises_service || name.is_some_and(|n| NAME_PREFIXES.iter().any(|p| n.starts_with(p)))
}

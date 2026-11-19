// SPDX-License-Identifier: GPL-3.0-or-later
//! Bluetooth LE link profiles: what OxiDeck knows about a family of devices
//! that carry MAVLink over Bluetooth LE, as data.
//!
//! A profile is a TOML file in the repository's `ble-profiles/` directory
//! (one per device family; the file name without `.toml` is its id). The
//! bundled ones are compiled in ([`BUNDLED`]); the format is documented by
//! the files themselves and in `docs/ui.md`, "Adding a BLE device profile".
//! No device-specific number lives in code: the code knows named framings
//! (today `crtp`, see [`crate::crtp_tunnel`]) and takes their parameters,
//! the GATT UUIDs, the sizes and the timings from the profile.
//!
//! Parsing validates everything (UUIDs, zero sizes, unknown framing, unknown
//! keys); an error names the file.

use serde::Deserialize;
use std::sync::OnceLock;
use uuid::Uuid;

/// The bundled profiles: (file name, text), compiled in. This list is the
/// one place to extend; a test compares it with the directory contents so a
/// forgotten file fails.
pub const BUNDLED: &[(&str, &str)] = &[(
    "crazyflie-2.toml",
    include_str!("../../ble-profiles/crazyflie-2.toml"),
)];

/// How the 5-bit length field of a first fragment encodes the packet length
/// (header and data) in the `crtp` framing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LengthRule {
    /// Length field = packet length - 1.
    LenMinusOne,
    /// Length field = packet length.
    Len,
}

/// Parameters of the `crtp` framing (the CRTP packet of Bitcraze's protocol
/// cut into BLE values, MAVLink in a tunnel port).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CrtpFraming {
    /// Port of the MAVLink tunnel (0..=15).
    pub tunnel_port: u8,
    /// Channel of the MAVLink tunnel (0..=3).
    pub tunnel_channel: u8,
    /// MAVLink bytes per tunnel piece sent up.
    pub piece: usize,
    /// Header of the null (poll) packet.
    pub null_header: u8,
    /// The length-field rule written and read.
    pub length_rule: LengthRule,
    /// Largest BLE value (copied from the profile).
    pub value_max: usize,
}

/// A named framing with its parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Framing {
    /// See [`CrtpFraming`].
    Crtp(CrtpFraming),
}

/// Pacing and supervision times, microseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timing {
    /// A packet (a null packet when nothing waits) at least this often.
    pub poll_period_us: u64,
    /// Spacing of uplink packets on average.
    pub uplink_spacing_us: u64,
    /// Packets that may go up back to back after a pause.
    pub uplink_burst: u64,
    /// No downlink for this long: the link is reported silent.
    pub silent_us: u64,
    /// No downlink for this long while connected: reconnect.
    pub reconnect_silence_us: u64,
    /// Time between connection attempts.
    pub reconnect_period_us: u64,
    /// Window of the link-quality measurement.
    pub quality_window_us: u64,
}

/// One device family's Bluetooth LE profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BleProfile {
    /// The file name without `.toml`.
    pub id: String,
    /// Shown next to each device of this family.
    pub display_name: String,
    /// Advertised names taken for this family when no service is listed.
    pub name_prefixes: Vec<String>,
    /// GATT service of the link.
    pub service_uuid: u128,
    /// Characteristic written to.
    pub up_uuid: u128,
    /// Characteristic notified on.
    pub down_uuid: u128,
    /// Largest write or notification, bytes.
    pub value_max: usize,
    /// Write with a response (acknowledged, in order, paced by the
    /// device) instead of without one. For a device whose link drops
    /// unacknowledged writes sent faster than it carries them.
    pub acknowledged_writes: bool,
    /// How packets are cut into values.
    pub framing: Framing,
    /// Pacing and supervision times.
    pub timing: Timing,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawProfile {
    display_name: String,
    name_prefixes: Vec<String>,
    service_uuid: String,
    up_uuid: String,
    down_uuid: String,
    value_max: u64,
    #[serde(default)]
    acknowledged_writes: bool,
    framing: RawFraming,
    timing: RawTiming,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFraming {
    kind: String,
    tunnel_port: u64,
    tunnel_channel: u64,
    piece: u64,
    null_header: u64,
    length_rule: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawTiming {
    poll_period_us: u64,
    uplink_spacing_us: u64,
    uplink_burst: u64,
    silent_us: u64,
    reconnect_silence_us: u64,
    reconnect_period_us: u64,
    quality_window_us: u64,
}

/// Largest BLE value a profile may declare (the ATT maximum).
const VALUE_MAX_LIMIT: u64 = 512;
/// Largest CRTP payload plus its header: a piece never exceeds the payload.
const CRTP_DATA_MAX: u64 = 30;

fn uuid(file: &str, key: &str, text: &str) -> Result<u128, String> {
    Uuid::parse_str(text.trim())
        .map(|u| u.as_u128())
        .map_err(|e| format!("{file}: {key} is not a UUID ({text:?}): {e}"))
}

fn nonzero(file: &str, key: &str, v: u64) -> Result<u64, String> {
    if v == 0 {
        Err(format!("{file}: {key} must not be zero"))
    } else {
        Ok(v)
    }
}

fn ranged(file: &str, key: &str, v: u64, max: u64) -> Result<u8, String> {
    u8::try_from(v)
        .ok()
        .filter(|_| v <= max)
        .ok_or_else(|| format!("{file}: {key} must be at most {max} (is {v})"))
}

fn to_usize(v: u64) -> usize {
    usize::try_from(v).unwrap_or(usize::MAX)
}

impl BleProfile {
    /// Parses and validates one profile. `file` is the file name (it names
    /// the file in every error and gives the id).
    ///
    /// # Errors
    /// Not valid TOML, an unknown or missing key, a bad UUID, a zero size or
    /// time, an unknown framing kind or length rule. The message starts with
    /// the file name.
    pub fn parse(file: &str, text: &str) -> Result<Self, String> {
        let raw: RawProfile =
            toml::from_str(text).map_err(|e| format!("{file}: {}", e.message()))?;
        let id = file.strip_suffix(".toml").unwrap_or(file).to_string();
        if id.is_empty() || id.contains('|') {
            return Err(format!(
                "{file}: the file name gives the id; it must be non-empty and have no '|'"
            ));
        }
        if raw.display_name.trim().is_empty() {
            return Err(format!("{file}: display_name must not be empty"));
        }
        if raw.name_prefixes.iter().any(|p| p.is_empty()) {
            return Err(format!(
                "{file}: name_prefixes must not hold an empty string"
            ));
        }
        let value_max = nonzero(file, "value_max", raw.value_max)?;
        if !(2..=VALUE_MAX_LIMIT).contains(&value_max) {
            return Err(format!(
                "{file}: value_max must be 2..={VALUE_MAX_LIMIT} (is {value_max})"
            ));
        }
        let value_max = to_usize(value_max);
        let framing = match raw.framing.kind.as_str() {
            "crtp" => {
                let f = &raw.framing;
                let piece = nonzero(file, "framing.piece", f.piece)?;
                if piece > CRTP_DATA_MAX {
                    return Err(format!(
                        "{file}: framing.piece must be at most {CRTP_DATA_MAX} (is {piece})"
                    ));
                }
                // A tunnel packet (header and piece) must fit two BLE values.
                if to_usize(piece) + 1 > 2 * (value_max - 1) {
                    return Err(format!(
                        "{file}: framing.piece {piece} does not fit two values of value_max {value_max}"
                    ));
                }
                let length_rule = match f.length_rule.as_str() {
                    "len-minus-one" => LengthRule::LenMinusOne,
                    "len" => LengthRule::Len,
                    other => {
                        return Err(format!(
                            "{file}: framing.length_rule {other:?} is unknown (len-minus-one, len)"
                        ));
                    }
                };
                Framing::Crtp(CrtpFraming {
                    tunnel_port: ranged(file, "framing.tunnel_port", f.tunnel_port, 15)?,
                    tunnel_channel: ranged(file, "framing.tunnel_channel", f.tunnel_channel, 3)?,
                    piece: to_usize(piece),
                    null_header: ranged(file, "framing.null_header", f.null_header, 255)?,
                    length_rule,
                    value_max,
                })
            }
            other => {
                return Err(format!(
                    "{file}: framing.kind {other:?} is unknown (known: crtp)"
                ));
            }
        };
        let t = &raw.timing;
        let timing = Timing {
            poll_period_us: nonzero(file, "timing.poll_period_us", t.poll_period_us)?,
            uplink_spacing_us: nonzero(file, "timing.uplink_spacing_us", t.uplink_spacing_us)?,
            uplink_burst: nonzero(file, "timing.uplink_burst", t.uplink_burst)?,
            silent_us: nonzero(file, "timing.silent_us", t.silent_us)?,
            reconnect_silence_us: nonzero(
                file,
                "timing.reconnect_silence_us",
                t.reconnect_silence_us,
            )?,
            reconnect_period_us: nonzero(
                file,
                "timing.reconnect_period_us",
                t.reconnect_period_us,
            )?,
            quality_window_us: nonzero(file, "timing.quality_window_us", t.quality_window_us)?,
        };
        Ok(Self {
            id,
            display_name: raw.display_name,
            name_prefixes: raw.name_prefixes,
            service_uuid: uuid(file, "service_uuid", &raw.service_uuid)?,
            up_uuid: uuid(file, "up_uuid", &raw.up_uuid)?,
            down_uuid: uuid(file, "down_uuid", &raw.down_uuid)?,
            value_max,
            acknowledged_writes: raw.acknowledged_writes,
            framing,
            timing,
        })
    }

    /// Whether an advertisement belongs to this family by its name.
    fn name_matches(&self, name: Option<&str>) -> bool {
        name.is_some_and(|n| self.name_prefixes.iter().any(|p| n.starts_with(p.as_str())))
    }
}

/// Parses a list of (file name, text) pairs; the first error wins.
///
/// # Errors
/// The first profile that does not parse, or two profiles with one id.
pub fn parse_all(files: &[(&str, &str)]) -> Result<Vec<BleProfile>, String> {
    let mut out: Vec<BleProfile> = Vec::new();
    for (file, text) in files {
        let p = BleProfile::parse(file, text)?;
        if out.iter().any(|o| o.id == p.id) {
            return Err(format!("{file}: duplicate profile id {}", p.id));
        }
        out.push(p);
    }
    Ok(out)
}

/// The bundled profiles. A bundled file that does not parse is left out
/// (a test makes sure none is).
pub fn bundled() -> &'static [BleProfile] {
    static ALL: OnceLock<Vec<BleProfile>> = OnceLock::new();
    ALL.get_or_init(|| parse_all(BUNDLED).unwrap_or_default())
}

/// The profile with this id, among the bundled ones.
pub fn find(id: &str) -> Option<&'static BleProfile> {
    bundled().iter().find(|p| p.id == id)
}

/// Which of `profiles` an advertisement belongs to: a profile whose service
/// the device lists wins; else the first whose name prefix the advertised
/// name starts with. `None` for an unknown device.
pub fn match_device<'a>(
    profiles: &'a [BleProfile],
    name: Option<&str>,
    services: &[u128],
) -> Option<&'a BleProfile> {
    profiles
        .iter()
        .find(|p| services.contains(&p.service_uuid))
        .or_else(|| profiles.iter().find(|p| p.name_matches(name)))
}

/// The value a Device list entry carries: the profile id and the platform's
/// device id (what the front end hands back to connect).
pub fn choice(profile_id: &str, device_id: &str) -> String {
    format!("{profile_id}|{device_id}")
}

/// Splits a [`choice`] into (profile id, device id).
pub fn split_choice(choice: &str) -> Option<(&str, &str)> {
    choice
        .split_once('|')
        .filter(|(p, d)| !p.is_empty() && !d.is_empty())
}

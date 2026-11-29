// SPDX-License-Identifier: GPL-3.0-or-later
//! Reader for Oxipilot's `.oxl` flight log (the log viewer's decoder).
//!
//! Written from the schema as Oxipilot documents it (developer book,
//! "Input-complete log and replay"; the field order of its log crate),
//! without linking that crate: OxiDeck's contract with the autopilot stays
//! the wire and file formats, not code (README "Licence").
//!
//! # File
//!
//! A sequence of frames, `A5 4C | kind u8 | length u16 LE | payload |
//! CRC-32 LE` over kind, length and payload (IEEE, reflected). A corrupt
//! frame, erased flash (`0xFF`) and unit heads of a raw dump are skipped
//! byte by byte up to the next valid frame and counted, so one bad page
//! does not hide the rest of the flight.
//!
//! # Schema versions
//!
//! The header (`HEADER`, kind 0) starts with `OXIL` and the schema version.
//! Only the versions in [`LAYOUTS`] are decoded; any other version is
//! refused with [`OpenError::UnknownSchema`], never read with a guessed
//! layout. What differs between the known versions is one row of
//! [`LAYOUTS`] each ([`Layout`]): schema 25 adds `gyro_clipped` after
//! `temp_c` in every IMU sample of a `STEP` record (a `BLOCK` does not carry
//! it); schema 26 adds `accel_clipped` after it in a `STEP` sample, a flags
//! byte (bit 0 gyro, bit 1 accelerometer clipped, the other bits zero) after
//! `temp_c` in a `BLOCK` IMU item, the events 34 and 35 and the reason 28
//! (and `ARM_POS_REQ` in the header's parameter table, which needs no
//! change here); schema 27 adds the event 37; schema 28 ends the header
//! with the board's default function of 16 outputs (`u16` each) in place
//! of the frame positions of 8 (a byte each); schema 29 adds the events
//! 38 to 41 (the crash guards). A new version is a new row, a field for what it changed
//! and the read keyed on that field (`docs/log-viewer.md`, "Adding a schema
//! version").
//!
//! Frames before the first header cannot be placed in a schema and are
//! counted, not read. **Every header starts a segment**
//! ([`Record::Header`]): a file captured across a processor reset (or a
//! USB capture that restarted) holds several, each with its own reset
//! cause, parameters and possibly schema. A later header of a schema this
//! reader does not know (or one that does not decode) is not guessed
//! either: the frames up to the next readable header are counted as
//! unread.
//!
//! Damage is reported where it is ([`Record::Damage`]): bytes outside
//! valid frames and frames that do not decode, in file order between the
//! records around them, so the viewer can place them in time.
//!
//! Within a known schema an unknown enum tag, a count over its limit or a
//! payload with bytes left over makes that frame "undecodable": it is
//! counted and skipped, never partly used.

use std::fmt;

/// What differs between the schema versions this reader knows. One field
/// per change, named after what was added; the reads key on these fields,
/// never on version numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout {
    /// The schema version.
    pub schema: u16,
    /// A `STEP` IMU sample ends with the `gyro_clipped` byte (25).
    pub step_imu_gyro_clipped: bool,
    /// ... and then the `accel_clipped` byte (26).
    pub step_imu_accel_clipped: bool,
    /// A `BLOCK` IMU item ends with a flags byte: bit 0 `gyro_clipped`,
    /// bit 1 `accel_clipped`, the other bits zero (26).
    pub block_imu_flags: bool,
    /// The highest reject reason tag (27 `NoGroundStation`; 28
    /// `NoPosition` from 26).
    pub last_reason: u8,
    /// The highest event tag (33 `TiltCutoff`; 35 `HomeSetInAir` from 26;
    /// 37 `ReturnStalled` from 27; 41 `UpsideDown` from 29).
    pub last_event: u8,
    /// The header ends with the board file's default function of each of
    /// 16 outputs, `u16` each (`board_functions`, 28), in place of the frame
    /// positions of 8 outputs, a byte each (`board_positions`, 24..27).
    pub header_board_functions: bool,
}

/// The schema versions this reader understands, one row each (read from
/// Oxipilot's `crates/log` and its book's schema history).
pub const LAYOUTS: [Layout; 6] = [
    Layout {
        schema: 24,
        step_imu_gyro_clipped: false,
        step_imu_accel_clipped: false,
        block_imu_flags: false,
        last_reason: 27,
        last_event: 33,
        header_board_functions: false,
    },
    Layout {
        schema: 25,
        step_imu_gyro_clipped: true,
        step_imu_accel_clipped: false,
        block_imu_flags: false,
        last_reason: 27,
        last_event: 33,
        header_board_functions: false,
    },
    Layout {
        schema: 26,
        step_imu_gyro_clipped: true,
        step_imu_accel_clipped: true,
        block_imu_flags: true,
        last_reason: 28,
        last_event: 35,
        header_board_functions: false,
    },
    Layout {
        schema: 27,
        step_imu_gyro_clipped: true,
        step_imu_accel_clipped: true,
        block_imu_flags: true,
        last_reason: 28,
        last_event: 37,
        header_board_functions: false,
    },
    Layout {
        schema: 28,
        step_imu_gyro_clipped: true,
        step_imu_accel_clipped: true,
        block_imu_flags: true,
        last_reason: 28,
        last_event: 37,
        header_board_functions: true,
    },
    Layout {
        schema: 29,
        step_imu_gyro_clipped: true,
        step_imu_accel_clipped: true,
        block_imu_flags: true,
        last_reason: 28,
        last_event: 41,
        header_board_functions: true,
    },
];

/// The schema versions this reader understands (the rows of [`LAYOUTS`]).
pub const KNOWN_SCHEMAS: [u16; LAYOUTS.len()] = {
    let mut v = [0u16; LAYOUTS.len()];
    let mut i = 0;
    while i < LAYOUTS.len() {
        v[i] = LAYOUTS[i].schema;
        i += 1;
    }
    v
};

/// The layout of a schema version (`None`: not one this reader knows).
pub fn layout(schema: u16) -> Option<Layout> {
    LAYOUTS.iter().find(|l| l.schema == schema).copied()
}

const SYNC: [u8; 2] = [0xA5, 0x4C];
const MAGIC: [u8; 4] = *b"OXIL";
const FRAME_OVERHEAD: usize = 9;

/// Record kinds (part of the schema).
pub mod kind {
    /// Magic, schema version, configuration.
    pub const HEADER: u8 = 0;
    /// One step's time and inputs.
    pub const STEP: u8 = 1;
    /// One step's outputs (may be thinned).
    pub const OUTPUTS: u8 = 2;
    /// Consecutive steps in one frame.
    pub const BLOCK: u8 = 3;
    /// A logger note (inputs off, frames dropped).
    pub const NOTE: u8 = 4;
}

const MAX_MOTORS: usize = 12;
const MAX_SERVOS: usize = 8;
const MAX_RC_CHANNELS: usize = 18;
const MAX_EVENTS_PER_STEP: usize = 8;
const MAX_ESC_OUTPUTS: usize = 8;

/// CRC-32 (IEEE 802.3, reflected, polynomial 0xEDB88320).
pub fn crc32(data: &[u8]) -> u32 {
    static TABLE: [u32; 256] = {
        let mut t = [0u32; 256];
        let mut i = 0;
        while i < 256 {
            let mut c = i as u32;
            let mut k = 0;
            while k < 8 {
                c = if c & 1 != 0 {
                    (c >> 1) ^ 0xEDB8_8320
                } else {
                    c >> 1
                };
                k += 1;
            }
            t[i] = c;
            i += 1;
        }
        t
    };
    let mut crc = !0u32;
    for &b in data {
        crc = TABLE[usize::from((crc as u8) ^ b)] ^ (crc >> 8);
    }
    !crc
}

/// A frame whose CRC matched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frame<'a> {
    /// Record kind ([`kind`]).
    pub kind: u8,
    /// The payload.
    pub payload: &'a [u8],
}

/// Iterates over the valid frames of a byte sequence; counts the bytes
/// that belong to none.
pub struct Frames<'a> {
    buf: &'a [u8],
    pos: usize,
    /// Bytes skipped so far (corrupt data, erased flash, unit heads).
    pub skipped: usize,
}

impl<'a> Frames<'a> {
    /// Frames of `buf`.
    pub fn new(buf: &'a [u8]) -> Self {
        Self {
            buf,
            pos: 0,
            skipped: 0,
        }
    }
}

impl<'a> Iterator for Frames<'a> {
    type Item = Frame<'a>;

    fn next(&mut self) -> Option<Frame<'a>> {
        loop {
            let rest = self.buf.get(self.pos..)?;
            if rest.len() < FRAME_OVERHEAD {
                self.skipped += rest.len();
                self.pos = self.buf.len();
                return None;
            }
            if rest[..2] != SYNC {
                self.pos += 1;
                self.skipped += 1;
                continue;
            }
            let len = usize::from(u16::from_le_bytes([rest[3], rest[4]]));
            let Some(frame) = rest.get(..len + FRAME_OVERHEAD) else {
                self.pos += 1;
                self.skipped += 1;
                continue;
            };
            let stored = u32::from_le_bytes([
                frame[5 + len],
                frame[6 + len],
                frame[7 + len],
                frame[8 + len],
            ]);
            if crc32(&frame[2..5 + len]) != stored {
                self.pos += 1;
                self.skipped += 1;
                continue;
            }
            self.pos += len + FRAME_OVERHEAD;
            return Some(Frame {
                kind: frame[2],
                payload: &frame[5..5 + len],
            });
        }
    }
}

/// Why a payload could not be decoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bad {
    /// It ended early.
    Truncated,
    /// An enum tag or a boolean outside the schema.
    Tag(u8),
    /// A count over the schema's limit.
    TooMany,
    /// Bytes left over: the payload does not match the schema.
    Trailing,
}

impl fmt::Display for Bad {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated => f.write_str("payload ends early"),
            Self::Tag(t) => write!(f, "unknown tag {t}"),
            Self::TooMany => f.write_str("count over the schema limit"),
            Self::Trailing => f.write_str("bytes left over"),
        }
    }
}

type R<T> = Result<T, Bad>;

/// Little-endian reader over one payload.
struct Rd<'a> {
    b: &'a [u8],
    p: usize,
}

impl<'a> Rd<'a> {
    fn new(b: &'a [u8]) -> Self {
        Self { b, p: 0 }
    }
    fn bytes(&mut self, n: usize) -> R<&'a [u8]> {
        let s = self.b.get(self.p..self.p + n).ok_or(Bad::Truncated)?;
        self.p += n;
        Ok(s)
    }
    fn arr<const N: usize>(&mut self) -> R<[u8; N]> {
        let mut a = [0u8; N];
        a.copy_from_slice(self.bytes(N)?);
        Ok(a)
    }
    fn u8(&mut self) -> R<u8> {
        Ok(self.bytes(1)?[0])
    }
    fn u16(&mut self) -> R<u16> {
        self.arr().map(u16::from_le_bytes)
    }
    fn u32(&mut self) -> R<u32> {
        self.arr().map(u32::from_le_bytes)
    }
    fn u64(&mut self) -> R<u64> {
        self.arr().map(u64::from_le_bytes)
    }
    fn i16(&mut self) -> R<i16> {
        self.arr().map(i16::from_le_bytes)
    }
    fn i32(&mut self) -> R<i32> {
        self.arr().map(i32::from_le_bytes)
    }
    fn i64(&mut self) -> R<i64> {
        self.arr().map(i64::from_le_bytes)
    }
    fn f32(&mut self) -> R<f32> {
        self.u32().map(f32::from_bits)
    }
    fn bool(&mut self) -> R<bool> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            t => Err(Bad::Tag(t)),
        }
    }
    /// `Option<T>`: a 0/1 tag, then the value.
    fn opt<T>(&mut self, f: impl FnOnce(&mut Self) -> R<T>) -> R<Option<T>> {
        match self.u8()? {
            0 => Ok(None),
            1 => f(self).map(Some),
            t => Err(Bad::Tag(t)),
        }
    }
    /// An enum tag that must be at most `max`.
    fn tag(&mut self, max: u8) -> R<u8> {
        let t = self.u8()?;
        if t > max { Err(Bad::Tag(t)) } else { Ok(t) }
    }
    fn vec3(&mut self) -> R<[f32; 3]> {
        Ok([self.f32()?, self.f32()?, self.f32()?])
    }
    fn quat(&mut self) -> R<[f32; 4]> {
        Ok([self.f32()?, self.f32()?, self.f32()?, self.f32()?])
    }
    fn varint(&mut self) -> R<u64> {
        let mut v = 0u64;
        for shift in (0..64).step_by(7) {
            let b = self.u8()?;
            v |= u64::from(b & 0x7F) << shift;
            if b & 0x80 == 0 {
                return Ok(v);
            }
        }
        Err(Bad::Tag(0xFF))
    }
    fn done(&self) -> bool {
        self.p == self.b.len()
    }
    fn finish(&self) -> R<()> {
        if self.done() {
            Ok(())
        } else {
            Err(Bad::Trailing)
        }
    }
}

/// A parameter name: 16 bytes, NUL padded.
fn param_name(b: &[u8; 16]) -> String {
    let end = b.iter().position(|&c| c == 0).unwrap_or(16);
    String::from_utf8_lossy(&b[..end]).into_owned()
}

/// A logged parameter value.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
#[serde(untagged)]
pub enum ParamValue {
    /// Boolean parameter.
    Bool(bool),
    /// Integer parameter.
    Int(i32),
    /// Real parameter.
    Real(f32),
}

impl fmt::Display for ParamValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Bool(v) => write!(f, "{}", u8::from(*v)),
            Self::Int(v) => write!(f, "{v}"),
            Self::Real(v) => write!(f, "{v}"),
        }
    }
}

fn param_value(r: &mut Rd<'_>) -> R<ParamValue> {
    Ok(match r.u8()? {
        0 => ParamValue::Bool(r.bool()?),
        1 => ParamValue::Int(r.i32()?),
        2 => ParamValue::Real(r.f32()?),
        t => return Err(Bad::Tag(t)),
    })
}

// ---------------------------------------------------------------- names

/// Flight mode names by wire tag.
pub const MODES: [&str; 9] = [
    "Disarmed",
    "Manual",
    "Stabilize",
    "AltHold",
    "PositionHold",
    "Mission",
    "ReturnToLaunch",
    "Land",
    "SafetyOverride",
];
const FRAMES: [&str; 6] = ["QuadX", "QuadPlus", "HexX", "HexPlus", "OctoX", "OctoPlus"];
const RESET_CAUSES: [&str; 6] = [
    "power-on", "pin", "software", "watchdog", "brownout", "unknown",
];
const SENSOR_KINDS: [&str; 6] = [
    "IMU",
    "magnetometer",
    "barometer",
    "GNSS",
    "airspeed",
    "range",
];
const SOURCES: [&str; 5] = ["RC", "ground station", "onboard", "compliance", "failsafe"];
/// Why the core refused an arm or a command (`RejectReason` wire tags).
const REASONS: [&str; 29] = [
    "estimator not ready",
    "mode not supported by the vehicle",
    "a sensor the mode needs is missing",
    "compliance denied",
    "a failsafe is active",
    "already in that state",
    "source not authorised",
    "confirmation required",
    "value out of range",
    "type mismatch",
    "clock fault",
    "no RC",
    "throttle not low",
    "not armed",
    "unexpected reset",
    "motor outputs",
    "RC channels",
    "kill switch",
    "not level",
    "platform fault",
    "not landed",
    "not disarmed",
    "outputs held",
    "system overloaded",
    "battery low",
    "arm switch high",
    "no ESC rpm",
    "no ground station",
    "no position (ARM_POS_REQ 0)",
];
const HOP_ENDS: [&str; 7] = [
    "completed",
    "Land",
    "link lost",
    "battery critical",
    "attitude lost",
    "disarmed",
    "another mode",
];
const MAG_OUTCOMES: [&str; 5] = ["done", "timed out", "bad fit", "out of range", "cancelled"];
const ACCEL_SIDES: [&str; 6] = [
    "level",
    "upside down",
    "nose up",
    "nose down",
    "left side",
    "right side",
];

/// `RunawayTakeoff`'s axis (event 38).
const AXES: [&str; 3] = ["roll", "pitch", "yaw"];

fn name(table: &[&'static str], i: u8) -> &'static str {
    table.get(usize::from(i)).copied().unwrap_or("?")
}

// --------------------------------------------------------------- header

/// The log header: the configuration the flight started with.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Header {
    /// Schema version.
    pub schema: u16,
    /// Nominal control loop rate, Hz.
    pub loop_rate_hz: f32,
    /// The core's RNG seed.
    pub rng_seed: u64,
    /// Frame of the multirotor (`QuadX`, ...).
    pub frame: &'static str,
    /// Vehicle mass, kg.
    pub mass_kg: f32,
    /// Maximum thrust of the vehicle, N.
    pub max_thrust_n: f32,
    /// The bench profile was on (compliance configuration).
    pub bench_profile: bool,
    /// Geofence enabled.
    pub geofence: bool,
    /// Why the processor started.
    pub reset_cause: &'static str,
    /// Motor outputs of the board (0: not known).
    pub board_outputs: u8,
    /// The platform found a fault at boot.
    pub platform_fault: bool,
    /// The parameter table at start-up, as logged.
    pub params: Vec<(String, ParamValue)>,
}

impl Header {
    /// A parameter's value at start-up.
    pub fn param(&self, name: &str) -> Option<ParamValue> {
        self.params.iter().find(|(n, _)| n == name).map(|(_, v)| *v)
    }
}

/// The schema version of a header payload, if it is one.
pub fn header_schema(payload: &[u8]) -> Option<u16> {
    if payload.len() < 6 || payload[..4] != MAGIC {
        return None;
    }
    Some(u16::from_le_bytes([payload[4], payload[5]]))
}

fn decode_header(payload: &[u8]) -> R<Header> {
    let mut r = Rd::new(payload);
    if r.arr::<4>()? != MAGIC {
        return Err(Bad::Tag(0));
    }
    let schema = r.u16()?;
    let lay = layout(schema).ok_or(Bad::Tag(0))?;
    let loop_rate_hz = r.f32()?;
    let rng_seed = r.u64()?;
    // Vehicle: tag 0 = multirotor.
    r.tag(0)?;
    let frame = name(&FRAMES, r.tag(5)?);
    let mass_kg = r.f32()?;
    r.vec3()?; // inertia
    r.f32()?; // arm length
    let max_thrust_n = r.f32()?;
    r.f32()?; // yaw moment per thrust
    r.f32()?; // motor time constant
    r.f32()?; // drag
    // Compliance: geofence, remote id required, traffic required, bench profile.
    let geofence = r.bool()?;
    r.f32()?;
    r.f32()?;
    r.f32()?;
    r.tag(2)?;
    r.bool()?;
    r.bool()?;
    let bench_profile = r.bool()?;
    let n = r.u16()?;
    let mut params = Vec::with_capacity(usize::from(n));
    for _ in 0..n {
        let id = r.arr::<16>()?;
        params.push((param_name(&id), param_value(&mut r)?));
    }
    let reset_cause = name(&RESET_CAUSES, r.tag(5)?);
    let board_outputs = r.u8()?;
    if lay.header_board_functions {
        r.arr::<32>()?; // board functions, 16 x u16
    } else {
        r.arr::<8>()?; // board positions
    }
    let platform_fault = r.bool()?;
    r.finish()?;
    Ok(Header {
        schema,
        loop_rate_hz,
        rng_seed,
        frame,
        mass_kg,
        max_thrust_n,
        bench_profile,
        geofence,
        reset_cause,
        board_outputs,
        platform_fault,
        params,
    })
}

// --------------------------------------------------------------- inputs

/// One IMU sample (the parts the viewer uses).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Imu {
    /// Sample time, us since boot.
    pub t_us: u64,
    /// Sensor id.
    pub id: u8,
    /// Body rates, rad/s.
    pub gyro_rps: [f32; 3],
    /// Specific force, m/s^2.
    pub accel_mps2: [f32; 3],
    /// A gyro axis read its full scale (`None`: the record does not carry
    /// it; carried in `STEP` from schema 25, in `BLOCK` from 26).
    pub gyro_clipped: Option<bool>,
    /// An accelerometer axis read its full scale (`None`: not carried;
    /// carried from schema 26).
    pub accel_clipped: Option<bool>,
}

/// One battery sample.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Battery {
    /// Sample time, us since boot.
    pub t_us: u64,
    /// Voltage, V.
    pub voltage_v: f32,
    /// Current, A, when measured.
    pub current_a: Option<f32>,
}

/// One RC frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rc {
    /// Frame time, us since boot.
    pub t_us: u64,
    /// Channel pulses, us.
    pub channels: [u16; MAX_RC_CHANNELS],
    /// Channels in use.
    pub count: u8,
    /// The receiver reports failsafe.
    pub failsafe: bool,
}

/// A command the core received.
#[derive(Debug, Clone, PartialEq)]
pub struct LoggedCommand {
    /// Time, us since boot.
    pub t_us: u64,
    /// Where it came from.
    pub source: &'static str,
    /// What it asked for, in words.
    pub text: String,
}

/// A parameter change the core received.
#[derive(Debug, Clone, PartialEq)]
pub struct LoggedParam {
    /// Time, us since boot.
    pub t_us: u64,
    /// Parameter name.
    pub name: String,
    /// New value.
    pub value: ParamValue,
}

/// One step's inputs, the parts the viewer uses; every other field is
/// read (to stay in step with the schema) and dropped.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Step {
    /// The time given to `step()`, us since boot.
    pub t_us: u64,
    /// IMU samples.
    pub imu: Vec<Imu>,
    /// Barometer samples: (time, pressure Pa).
    pub baro: Vec<(u64, f32)>,
    /// The RC frame.
    pub rc: Option<Rc>,
    /// Commands.
    pub commands: Vec<LoggedCommand>,
    /// Parameter changes.
    pub params: Vec<LoggedParam>,
    /// The platform held the motor outputs.
    pub motor_outputs_held: bool,
    /// The control loop was overloaded.
    pub system_overloaded: bool,
    /// Battery samples.
    pub battery: Vec<Battery>,
    /// A ground-station heartbeat arrived in this step.
    pub gcs_heartbeat: bool,
}

fn command(r: &mut Rd<'_>) -> R<String> {
    Ok(match r.u8()? {
        0 => "Arm".into(),
        1 => "Disarm".into(),
        2 => format!("Set mode {}", name(&MODES, r.tag(8)?)),
        3 => format!("Take off to {:.2} m", r.f32()?),
        4 => "Land".into(),
        5 => "Return to launch".into(),
        6 => format!("Mission start from item {}", r.u16()?),
        7 => "Mission pause".into(),
        8 => {
            if r.bool()? {
                "Emergency stop (confirmed)".into()
            } else {
                "Emergency stop (not confirmed)".into()
            }
        }
        9 => "Calibrate gyro".into(),
        10 => "Calibrate accelerometer".into(),
        11 => "Calibrate compass".into(),
        12 => {
            let (c, ramp, hold) = (r.f32()?, r.f32()?, r.f32()?);
            format!(
                "Thrust hop to {:.0} %, ramp {ramp:.1} s, hold {hold:.1} s",
                c * 100.0
            )
        }
        t => return Err(Bad::Tag(t)),
    })
}

fn stamped_command(r: &mut Rd<'_>) -> R<LoggedCommand> {
    let t_us = r.u64()?;
    let source = name(&SOURCES, r.tag(4)?);
    let text = command(r)?;
    Ok(LoggedCommand { t_us, source, text })
}

fn param_update(r: &mut Rd<'_>) -> R<LoggedParam> {
    let t_us = r.u64()?;
    let name = param_name(&r.arr::<16>()?);
    let value = param_value(r)?;
    Ok(LoggedParam { t_us, name, value })
}

fn mag(r: &mut Rd<'_>) -> R<()> {
    r.u64()?;
    r.u8()?;
    r.vec3()?;
    Ok(())
}

fn baro(r: &mut Rd<'_>) -> R<(u64, f32)> {
    let t = r.u64()?;
    r.u8()?;
    let p = r.f32()?;
    r.f32()?;
    Ok((t, p))
}

fn gnss(r: &mut Rd<'_>) -> R<()> {
    r.u64()?;
    r.u8()?;
    r.tag(5)?;
    r.i32()?;
    r.i32()?;
    r.i32()?;
    r.vec3()?;
    r.f32()?;
    r.f32()?;
    r.f32()?;
    r.u8()?;
    r.u64()?;
    Ok(())
}

fn airspeed(r: &mut Rd<'_>) -> R<()> {
    r.u64()?;
    r.u8()?;
    r.f32()?;
    r.f32()?;
    Ok(())
}

fn range(r: &mut Rd<'_>) -> R<()> {
    r.u64()?;
    r.u8()?;
    r.f32()?;
    r.u8()?;
    r.vec3()?;
    Ok(())
}

fn battery(r: &mut Rd<'_>) -> R<Battery> {
    let t_us = r.u64()?;
    r.u8()?;
    let voltage_v = r.f32()?;
    let current_a = r.opt(Rd::f32)?;
    Ok(Battery {
        t_us,
        voltage_v,
        current_a,
    })
}

fn esc_rpm(r: &mut Rd<'_>) -> R<()> {
    r.u64()?;
    let n = r.u8()?;
    if usize::from(n) > MAX_ESC_OUTPUTS {
        return Err(Bad::TooMany);
    }
    r.bytes(2 * usize::from(n))?;
    Ok(())
}

fn rc(r: &mut Rd<'_>) -> R<Rc> {
    let t_us = r.u64()?;
    let mut channels = [0u16; MAX_RC_CHANNELS];
    for c in &mut channels {
        *c = r.u16()?;
    }
    let count = r.u8()?;
    r.opt(Rd::i16)?; // rssi
    r.opt(Rd::u8)?; // link quality
    let failsafe = r.bool()?;
    r.u16()?; // lost frames
    Ok(Rc {
        t_us,
        channels,
        count,
        failsafe,
    })
}

fn mission_item(r: &mut Rd<'_>) -> R<()> {
    match r.u8()? {
        0 => {
            r.f32()?;
        }
        1 => {
            r.i32()?;
            r.i32()?;
            r.f32()?;
            r.f32()?;
            r.f32()?;
        }
        2 | 3 => {}
        t => return Err(Bad::Tag(t)),
    }
    Ok(())
}

fn imu_full(r: &mut Rd<'_>, lay: &Layout) -> R<Imu> {
    let t_us = r.u64()?;
    let id = r.u8()?;
    let gyro_rps = r.vec3()?;
    let accel_mps2 = r.vec3()?;
    r.f32()?; // temperature
    let gyro_clipped = if lay.step_imu_gyro_clipped {
        Some(r.bool()?)
    } else {
        None
    };
    let accel_clipped = if lay.step_imu_accel_clipped {
        Some(r.bool()?)
    } else {
        None
    };
    Ok(Imu {
        t_us,
        id,
        gyro_rps,
        accel_mps2,
        gyro_clipped,
        accel_clipped,
    })
}

/// A `u16`-counted list (`STEP` records).
fn list16<T>(r: &mut Rd<'_>, mut f: impl FnMut(&mut Rd<'_>) -> R<T>) -> R<Vec<T>> {
    let n = r.u16()?;
    let mut v = Vec::with_capacity(usize::from(n).min(64));
    for _ in 0..n {
        v.push(f(r)?);
    }
    Ok(v)
}

/// A varint-counted list (`BLOCK` records).
fn listv<T>(r: &mut Rd<'_>, mut f: impl FnMut(&mut Rd<'_>) -> R<T>) -> R<Vec<T>> {
    let n = r.varint()?;
    if n > u64::from(u16::MAX) {
        return Err(Bad::TooMany);
    }
    let mut v = Vec::with_capacity((n as usize).min(64));
    for _ in 0..n {
        v.push(f(r)?);
    }
    Ok(v)
}

/// Decodes a `STEP` payload of schema `schema` (one of [`KNOWN_SCHEMAS`]).
pub fn decode_step(payload: &[u8], schema: u16) -> Result<Step, Bad> {
    let lay = layout(schema).ok_or(Bad::Tag(0))?;
    decode_step_in(payload, &lay)
}

/// Decodes a `STEP` payload laid out as `lay`.
pub fn decode_step_in(payload: &[u8], lay: &Layout) -> Result<Step, Bad> {
    let mut r = Rd::new(payload);
    let t_us = r.u64()?;
    let imu = list16(&mut r, |r| imu_full(r, lay))?;
    list16(&mut r, mag)?;
    let baro = list16(&mut r, baro)?;
    list16(&mut r, gnss)?;
    list16(&mut r, airspeed)?;
    list16(&mut r, range)?;
    let rc = r.opt(rc)?;
    let commands = list16(&mut r, stamped_command)?;
    let params = list16(&mut r, param_update)?;
    r.opt(Rd::bool)?; // remote id report
    match r.u8()? {
        0 => {}
        1 => {
            list16(&mut r, mission_item)?;
        }
        t => return Err(Bad::Tag(t)),
    }
    let motor_outputs_held = r.bool()?;
    let system_overloaded = r.bool()?;
    let battery = list16(&mut r, battery)?;
    list16(&mut r, esc_rpm)?;
    let gcs_heartbeat = r.bool()?;
    r.finish()?;
    Ok(Step {
        t_us,
        imu,
        baro,
        rc,
        commands,
        params,
        motor_outputs_held,
        system_overloaded,
        battery,
        gcs_heartbeat,
    })
}

// Block mask bits.
const B_IMU: u16 = 1 << 0;
const B_MAG: u16 = 1 << 1;
const B_BARO: u16 = 1 << 2;
const B_GNSS: u16 = 1 << 3;
const B_AIRSPEED: u16 = 1 << 4;
const B_RANGE: u16 = 1 << 5;
const B_COMMANDS: u16 = 1 << 6;
const B_PARAMS: u16 = 1 << 7;
const B_MISSION: u16 = 1 << 8;
const B_RC: u16 = 1 << 9;
const B_REMOTE_ID: u16 = 1 << 10;
const B_HELD: u16 = 1 << 11;
const B_OVERLOADED: u16 = 1 << 12;
const B_BATTERY: u16 = 1 << 13;
const B_ESC_RPM: u16 = 1 << 14;
const B_GCS_HEARTBEAT: u16 = 1 << 15;

/// IMU item flags (schema 26): a gyro axis clipped.
const IMU_GYRO_CLIPPED: u8 = 1 << 0;
/// IMU item flags (schema 26): an accelerometer axis clipped.
const IMU_ACCEL_CLIPPED: u8 = 1 << 1;

/// Decodes a `BLOCK` payload laid out as `lay` into its steps, in order.
pub fn decode_block(payload: &[u8], lay: &Layout) -> Result<Vec<Step>, Bad> {
    let mut r = Rd::new(payload);
    let mut t = r.u64()?;
    let mut steps = Vec::new();
    while !r.done() {
        t = t.checked_add(r.varint()?).ok_or(Bad::Truncated)?;
        let mask = r.u16()?;
        let mut s = Step {
            t_us: t,
            ..Step::default()
        };
        if mask & B_IMU != 0 {
            s.imu = listv(&mut r, |r| {
                let z = r.varint()?;
                let d = ((z >> 1) as i64) ^ -((z & 1) as i64);
                let t_us = t.checked_add_signed(d).ok_or(Bad::Truncated)?;
                let id = r.u8()?;
                let gyro_rps = r.vec3()?;
                let accel_mps2 = r.vec3()?;
                r.f32()?;
                let flags = if lay.block_imu_flags {
                    Some(r.u8()?)
                } else {
                    None
                };
                if flags.is_some_and(|f| f & !(IMU_GYRO_CLIPPED | IMU_ACCEL_CLIPPED) != 0) {
                    return Err(Bad::Tag(flags.unwrap_or(0)));
                }
                Ok(Imu {
                    t_us,
                    id,
                    gyro_rps,
                    accel_mps2,
                    gyro_clipped: flags.map(|f| f & IMU_GYRO_CLIPPED != 0),
                    accel_clipped: flags.map(|f| f & IMU_ACCEL_CLIPPED != 0),
                })
            })?;
        }
        if mask & B_MAG != 0 {
            listv(&mut r, mag)?;
        }
        if mask & B_BARO != 0 {
            s.baro = listv(&mut r, baro)?;
        }
        if mask & B_GNSS != 0 {
            listv(&mut r, gnss)?;
        }
        if mask & B_AIRSPEED != 0 {
            listv(&mut r, airspeed)?;
        }
        if mask & B_RANGE != 0 {
            listv(&mut r, range)?;
        }
        if mask & B_COMMANDS != 0 {
            s.commands = listv(&mut r, stamped_command)?;
        }
        if mask & B_PARAMS != 0 {
            s.params = listv(&mut r, param_update)?;
        }
        if mask & B_MISSION != 0 {
            listv(&mut r, mission_item)?;
        }
        if mask & B_RC != 0 {
            s.rc = Some(rc(&mut r)?);
        }
        if mask & B_REMOTE_ID != 0 {
            r.bool()?;
        }
        s.motor_outputs_held = mask & B_HELD != 0;
        s.system_overloaded = mask & B_OVERLOADED != 0;
        s.gcs_heartbeat = mask & B_GCS_HEARTBEAT != 0;
        if mask & B_BATTERY != 0 {
            s.battery = listv(&mut r, battery)?;
        }
        if mask & B_ESC_RPM != 0 {
            listv(&mut r, esc_rpm)?;
        }
        steps.push(s);
    }
    Ok(steps)
}

// -------------------------------------------------------------- outputs

/// What kind of event it is (the event log's colour classes).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub enum EventKind {
    /// Armed, disarmed.
    Arming,
    /// A mode change.
    ModeChange,
    /// A failsafe or a safety cut.
    Failsafe,
    /// A refusal (pre-arm reasons among them).
    Rejected,
    /// A warning that is not a failsafe.
    Warning,
    /// Information.
    Info,
    /// A command the core received.
    Command,
    /// A parameter change.
    Param,
    /// A note of the logger (lost frames, inputs off).
    Logger,
    /// The processor reset: a new log segment starts (made by the viewer
    /// from a second header, not a core event).
    Reset,
}

/// A core event from an `OUTPUTS` record.
#[derive(Debug, Clone, PartialEq)]
pub struct CoreEvent {
    /// Time, us since boot.
    pub t_us: u64,
    /// Category.
    pub kind: EventKind,
    /// In words.
    pub text: String,
}

fn event(r: &mut Rd<'_>, lay: &Layout) -> R<(EventKind, String)> {
    use EventKind::*;
    let reason = lay.last_reason;
    Ok(match r.tag(lay.last_event)? {
        0 => {
            let from = r.tag(8)?;
            let to = r.tag(8)?;
            if from == 0 {
                (Arming, format!("Armed in {}", name(&MODES, to)))
            } else if to == 0 {
                (Arming, format!("Disarmed (was {})", name(&MODES, from)))
            } else {
                (
                    ModeChange,
                    format!("Mode {} -> {}", name(&MODES, from), name(&MODES, to)),
                )
            }
        }
        1 => (
            Rejected,
            format!("Arm refused: {}", name(&REASONS, r.tag(reason)?)),
        ),
        2 => (
            Rejected,
            format!("Command refused: {}", name(&REASONS, r.tag(reason)?)),
        ),
        3 => {
            let id = r.u8()?;
            let k = name(&SENSOR_KINDS, r.tag(5)?);
            (Warning, format!("{k} {id}: sample rejected"))
        }
        4 => {
            let id = r.u8()?;
            let k = name(&SENSOR_KINDS, r.tag(5)?);
            (Failsafe, format!("{k} {id}: timed out"))
        }
        5 => (Failsafe, format!("Geofence breach (zone {})", r.u8()?)),
        6 => (Failsafe, "Estimator diverged".into()),
        7 => (Warning, "Actuators saturated".into()),
        8 => (Warning, format!("Loop overrun by {} us", r.u32()?)),
        9 => (
            Rejected,
            format!("Parameter refused: {}", param_name(&r.arr::<16>()?)),
        ),
        10 => (Warning, format!("Time went back by {} us", r.u32()?)),
        11 => (Failsafe, "RC lost".into()),
        12 => (Info, "RC restored".into()),
        13 => (Info, "Heading reset".into()),
        14 => (Failsafe, "Remote ID failed".into()),
        15 => (Info, "Back inside the geofence".into()),
        16 => (Info, format!("Mission accepted ({} items)", r.u16()?)),
        17 => {
            let why = match r.u8()? {
                0 => "too many items".to_string(),
                1 => format!("item {} invalid", r.u16()?),
                2 => "busy".to_string(),
                t => return Err(Bad::Tag(t)),
            };
            (Rejected, format!("Mission refused: {why}"))
        }
        18 => (Info, format!("Mission item {} started", r.u16()?)),
        19 => (Info, "Mission finished".into()),
        20 => {
            if r.bool()? {
                (Info, "Gyro calibration done".into())
            } else {
                (Warning, "Gyro calibration failed".into())
            }
        }
        21 => {
            let side = r.u8()?;
            let done = r.u8()?;
            (
                Info,
                format!(
                    "Accelerometer calibration: {} done ({done}/6)",
                    name(&ACCEL_SIDES, side)
                ),
            )
        }
        22 => {
            if r.bool()? {
                (Info, "Accelerometer calibration done".into())
            } else {
                (Warning, "Accelerometer calibration failed".into())
            }
        }
        23 => (Info, format!("Hover thrust learned: {:.3}", r.f32()?)),
        24 => {
            let cells = r.u8()?;
            let v = r.f32()?;
            (Info, format!("Battery found: {cells} cells, {v:.2} V"))
        }
        25 => (Warning, format!("Battery low: {:.2} V", r.f32()?)),
        26 => (Failsafe, format!("Battery critical: {:.2} V", r.f32()?)),
        27 => (Info, format!("Compass calibration {} %", r.u8()?)),
        28 => {
            let code = r.tag(4)?;
            let mg = r.u16()?;
            let k = if code == 0 { Info } else { Warning };
            (
                k,
                format!(
                    "Compass calibration {}: field {mg} mG",
                    name(&MAG_OUTCOMES, code)
                ),
            )
        }
        29 => (Failsafe, "Ground station lost".into()),
        30 => (Info, "Ground station restored".into()),
        31 => {
            let (c, ramp, hold) = (r.f32()?, r.f32()?, r.f32()?);
            (
                Info,
                format!(
                    "Thrust hop started: {:.0} %, ramp {ramp:.1} s, hold {hold:.1} s",
                    c * 100.0
                ),
            )
        }
        32 => {
            let code = r.tag(6)?;
            let k = if code == 0 { Info } else { Warning };
            (k, format!("Thrust hop ended: {}", name(&HOP_ENDS, code)))
        }
        33 => (Failsafe, format!("Tilt cut-off at {} deg", r.u8()?)),
        34 => (
            Warning,
            "Armed without a position: horizontal fence and Return off".into(),
        ),
        35 => (
            Warning,
            "Home set in the air, not at the take-off point".into(),
        ),
        36 => {
            let zone = r.u8()?;
            let what = if r.bool()? {
                "level descent"
            } else {
                "forced landing"
            };
            (
                Failsafe,
                format!("Geofence escalated (zone {zone}): {what}"),
            )
        }
        37 => {
            let what = if r.bool()? {
                "its climb gained nothing"
            } else {
                "no progress toward home"
            };
            (Failsafe, format!("Return stalled ({what}): landing here"))
        }
        38 => {
            let axis = name(&AXES, r.u8()?);
            (Failsafe, format!("Runaway take-off ({axis}): disarmed"))
        }
        39 => (Info, "No take-off after arming: disarmed".into()),
        40 => {
            let jerk = r.u16()?;
            let what = if r.bool()? { "disarmed" } else { "landed" };
            (Warning, format!("Impact ({jerk} g/s): {what}"))
        }
        41 => (Warning, "Upside down: disarmed".into()),
        t => return Err(Bad::Tag(t)),
    })
}

/// One step's outputs, the parts the viewer uses.
#[derive(Debug, Clone, PartialEq)]
pub struct Outputs {
    /// The estimator's time, us since boot.
    pub t_us: u64,
    /// Motor commands (the first `motor_count`), 0..1.
    pub motors: [f32; MAX_MOTORS],
    /// Motors in use.
    pub motor_count: u8,
    /// Allocator saturation: roll, pitch, yaw, thrust upper, thrust lower.
    pub saturation: [bool; 5],
    /// Position, NED, m.
    pub pos_ned_m: [f32; 3],
    /// Velocity, NED, m/s.
    pub vel_ned_mps: [f32; 3],
    /// Attitude quaternion (w, x, y, z), body to NED.
    pub att: [f32; 4],
    /// Body rates the estimator used, rad/s.
    pub gyro_rps: [f32; 3],
    /// The estimator's attitude is valid.
    pub attitude_valid: bool,
    /// Flight mode tag ([`MODES`]).
    pub mode: u8,
    /// Demanded force, body, N.
    pub force_n: [f32; 3],
    /// Demanded torque, body, N m.
    pub torque_nm: [f32; 3],
    /// Core events of this step.
    pub events: Vec<CoreEvent>,
    /// Events the queue had to drop.
    pub events_dropped: u16,
    /// Time the step took, us (when measured).
    pub step_us: Option<i64>,
    /// The rate loop's target, body, rad/s.
    pub rate_sp_rps: [f32; 3],
    /// Height above the ground reference, m.
    pub height_m: f32,
}

/// Decodes an `OUTPUTS` payload laid out as `lay`.
pub fn decode_outputs(payload: &[u8], lay: &Layout) -> Result<Outputs, Bad> {
    let mut r = Rd::new(payload);
    let mut motors = [0f32; MAX_MOTORS];
    for m in &mut motors {
        *m = r.f32()?;
    }
    for _ in 0..MAX_SERVOS {
        r.f32()?;
    }
    let motor_count = r.u8()?;
    r.u8()?; // servo count
    let saturation = [r.bool()?, r.bool()?, r.bool()?, r.bool()?, r.bool()?];
    // State.
    let t_us = r.u64()?;
    let pos_ned_m = r.vec3()?;
    let vel_ned_mps = r.vec3()?;
    let att = r.quat()?;
    let gyro_rps = r.vec3()?;
    r.vec3()?; // gyro bias
    r.vec3()?; // accel bias
    r.vec3()?; // wind
    r.i32()?; // origin
    r.i32()?;
    r.i32()?;
    let attitude_valid = r.bool()?;
    for _ in 0..5 {
        r.bool()?;
    }
    let mode = r.tag(8)?;
    r.tag(4)?; // control mode
    let force_n = r.vec3()?;
    let torque_nm = r.vec3()?;
    // Compliance verdict.
    r.u64()?;
    match r.u8()? {
        0 | 1 => {}
        2 => {
            r.f32()?;
            r.u8()?;
        }
        3 => {
            r.u8()?;
        }
        t => return Err(Bad::Tag(t)),
    }
    r.tag(3)?;
    r.tag(3)?;
    r.opt(Rd::f32)?;
    r.opt(Rd::f32)?;
    // Events.
    let n = usize::from(r.u8()?);
    if n > MAX_EVENTS_PER_STEP {
        return Err(Bad::TooMany);
    }
    let mut events = Vec::with_capacity(n);
    for _ in 0..n {
        let t = r.u64()?;
        let (kind, text) = event(&mut r, lay)?;
        events.push(CoreEvent {
            t_us: t,
            kind,
            text,
        });
    }
    let events_dropped = r.u16()?;
    let step_us = r.opt(Rd::i64)?;
    let rate_sp_rps = r.vec3()?;
    let height_m = r.f32()?;
    r.finish()?;
    Ok(Outputs {
        t_us,
        motors,
        motor_count,
        saturation,
        pos_ned_m,
        vel_ned_mps,
        att,
        gyro_rps,
        attitude_valid,
        mode,
        force_n,
        torque_nm,
        events,
        events_dropped,
        step_us,
        rate_sp_rps,
        height_m,
    })
}

/// Decodes a `NOTE` payload into (reason code, count).
pub fn decode_note(payload: &[u8]) -> Result<(u8, u32), Bad> {
    let mut r = Rd::new(payload);
    let v = (r.u8()?, r.u32()?);
    r.finish()?;
    Ok(v)
}

/// Roll, pitch, yaw (rad) of a body-to-NED quaternion (w, x, y, z).
pub fn euler(q: [f32; 4]) -> [f32; 3] {
    let [w, x, y, z] = q;
    let roll = (2.0 * (w * x + y * z)).atan2(1.0 - 2.0 * (x * x + y * y));
    let pitch = (2.0 * (w * y - z * x)).clamp(-1.0, 1.0).asin();
    let yaw = (2.0 * (w * z + x * y)).atan2(1.0 - 2.0 * (y * y + z * z));
    [roll, pitch, yaw]
}

// ------------------------------------------------------------- the walk

/// Why a file is not shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenError {
    /// No valid header frame anywhere in the file.
    NoHeader,
    /// The header names a schema this reader does not know.
    UnknownSchema(u16),
    /// The header frame of a known schema does not decode.
    BadHeader(String),
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoHeader => f.write_str(
                "no Oxipilot log header in this file: it is not an .oxl flight log, or its start is missing",
            ),
            Self::UnknownSchema(v) => {
                let all = KNOWN_SCHEMAS.map(|s| s.to_string());
                let known = match all.split_last() {
                    Some((last, rest)) if !rest.is_empty() => {
                        format!("{} and {last}", rest.join(", "))
                    }
                    _ => all.join(""),
                };
                let hint = if KNOWN_SCHEMAS.iter().all(|k| v < k) {
                    "it is older than this OxiDeck reads: decode it with Oxipilot's logdec of the version that wrote it"
                } else {
                    "it is newer than this OxiDeck reads: use an OxiDeck that knows it"
                };
                write!(
                    f,
                    "log schema {v} is not supported (this OxiDeck reads schema {known}); \
                     it is not shown rather than read wrongly; {hint}"
                )
            }
            Self::BadHeader(why) => write!(f, "the log header does not decode: {why}"),
        }
    }
}

/// What the walk hands to its consumer, in file order.
pub enum Record {
    /// A header: a new segment starts (the first one too).
    Header(Header),
    /// A step's inputs.
    Step(Step),
    /// A step's outputs.
    Outputs(Outputs),
    /// A logger note: reason code, count.
    Note(u8, u32),
    /// Something here was not read: `bytes` outside valid frames, `frames`
    /// that did not decode (or belong to a segment whose header could not
    /// be read). Between the records before and after it.
    Damage {
        /// Bytes outside valid frames.
        bytes: u64,
        /// Frames not read.
        frames: u32,
    },
}

/// Frame counts and damage found while reading.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct Stats {
    /// Header frames (repeats included).
    pub headers: u32,
    /// `STEP` frames.
    pub step_frames: u32,
    /// `BLOCK` frames.
    pub block_frames: u32,
    /// `OUTPUTS` frames.
    pub output_frames: u32,
    /// `NOTE` frames.
    pub note_frames: u32,
    /// Frames of a kind this reader does not know.
    pub unknown_frames: u32,
    /// Frames of a known kind whose payload did not decode.
    pub undecodable_frames: u32,
    /// Frames before the first header (no schema to read them with).
    pub before_header: u32,
    /// Frames after a later header that could not be read (an unknown
    /// schema, or a header that does not decode), up to the next readable
    /// one.
    pub unread_frames: u32,
    /// Segments read (one per readable header).
    pub segments: u32,
    /// Bytes that belonged to no valid frame.
    pub skipped_bytes: u64,
    /// Steps decoded.
    pub steps: u64,
}

/// Reads `bytes` and hands every decodable record to `f` in order, a
/// [`Record::Header`] at the start of every segment and a
/// [`Record::Damage`] where something was not read. Returns the first
/// header, the counts and warnings for the user.
///
/// # Errors
/// No header, or a first header of an unknown schema or that does not
/// decode.
pub fn walk(
    bytes: &[u8],
    mut f: impl FnMut(Record),
) -> Result<(Header, Stats, Vec<String>), OpenError> {
    let mut frames = Frames::new(bytes);
    let mut stats = Stats::default();
    let mut warnings = Vec::new();
    let mut first: Option<Header> = None;
    // The layout of the segment being read (`None` before the first header
    // and after one that could not be read).
    let mut current: Option<Layout> = None;
    let mut skipped_seen = 0usize;
    while let Some(fr) = frames.next() {
        if frames.skipped > skipped_seen && first.is_some() {
            f(Record::Damage {
                bytes: (frames.skipped - skipped_seen) as u64,
                frames: 0,
            });
        }
        skipped_seen = frames.skipped;
        if fr.kind == kind::HEADER {
            stats.headers += 1;
            let Some(v) = header_schema(fr.payload) else {
                stats.undecodable_frames += 1;
                if first.is_some() {
                    f(Record::Damage {
                        bytes: 0,
                        frames: 1,
                    });
                }
                continue;
            };
            let decoded = match layout(v) {
                None => Err(OpenError::UnknownSchema(v)),
                Some(l) => decode_header(fr.payload)
                    .map(|h| (l, h))
                    .map_err(|e| OpenError::BadHeader(e.to_string())),
            };
            match decoded {
                Ok((l, h)) => {
                    stats.segments += 1;
                    first.get_or_insert_with(|| h.clone());
                    current = Some(l);
                    f(Record::Header(h));
                }
                Err(e) if first.is_none() => return Err(e),
                Err(e) => {
                    warnings.push(format!("segment {} is not read: {e}", stats.segments + 1));
                    current = None;
                    f(Record::Damage {
                        bytes: 0,
                        frames: 1,
                    });
                }
            }
            continue;
        }
        let Some(lay) = current else {
            if first.is_none() {
                stats.before_header += 1;
            } else {
                stats.unread_frames += 1;
                f(Record::Damage {
                    bytes: 0,
                    frames: 1,
                });
            }
            continue;
        };
        let ok = match fr.kind {
            kind::STEP => {
                stats.step_frames += 1;
                decode_step_in(fr.payload, &lay).map(|s| {
                    stats.steps += 1;
                    f(Record::Step(s));
                })
            }
            kind::BLOCK => {
                stats.block_frames += 1;
                decode_block(fr.payload, &lay).map(|steps| {
                    stats.steps += steps.len() as u64;
                    for s in steps {
                        f(Record::Step(s));
                    }
                })
            }
            kind::OUTPUTS => {
                stats.output_frames += 1;
                decode_outputs(fr.payload, &lay).map(|o| f(Record::Outputs(o)))
            }
            kind::NOTE => {
                stats.note_frames += 1;
                decode_note(fr.payload).map(|(r, n)| f(Record::Note(r, n)))
            }
            _ => {
                stats.unknown_frames += 1;
                Ok(())
            }
        };
        if ok.is_err() {
            stats.undecodable_frames += 1;
            f(Record::Damage {
                bytes: 0,
                frames: 1,
            });
        }
    }
    if frames.skipped > skipped_seen && first.is_some() {
        f(Record::Damage {
            bytes: (frames.skipped - skipped_seen) as u64,
            frames: 0,
        });
    }
    stats.skipped_bytes = frames.skipped as u64;
    let header = first.ok_or(OpenError::NoHeader)?;
    if stats.unread_frames > 0 {
        warnings.push(format!(
            "{} frames after a header this OxiDeck cannot read were not read",
            stats.unread_frames
        ));
    }
    if stats.before_header > 0 {
        warnings.push(format!(
            "{} frames before the first header were not read (no schema for them)",
            stats.before_header
        ));
    }
    if stats.undecodable_frames > 0 {
        warnings.push(if stats.segments > 1 {
            format!(
                "{} frames did not match their segment's schema and were skipped",
                stats.undecodable_frames
            )
        } else {
            format!(
                "{} frames did not match schema {} and were skipped",
                stats.undecodable_frames, header.schema
            )
        });
    }
    if stats.unknown_frames > 0 {
        warnings.push(format!(
            "{} frames of an unknown kind were skipped",
            stats.unknown_frames
        ));
    }
    if stats.skipped_bytes > 0 {
        warnings.push(format!(
            "{} bytes outside valid frames (damage, erased flash or unit heads) were skipped",
            stats.skipped_bytes
        ));
    }
    Ok((header, stats, warnings))
}

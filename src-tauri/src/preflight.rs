// SPDX-License-Identifier: GPL-3.0-or-later
//! Pre-flight checklist (Oxipilot roadmap B7): one list of readiness items,
//! each ready, not ready or unknown, with the reason when it is not ready.
//! The list as a whole is ready only when every item is.
//!
//! Every item is derived from what the vehicle really sends: the HEARTBEAT
//! (through the link state and the CRITICAL flag), the rotating STATUSTEXT
//! lines of the Oxipilot firmware (boot and reset cause, firmware CRC,
//! parameter storage, step load), its arming refusals ("arm refused: ..."),
//! RC_CHANNELS, ATTITUDE, SYS_STATUS and the parameters. What the vehicle
//! does not report is **unknown**, never ready: the list must never say
//! "ready" from missing or stale data.
//!
//! Freshness: a rotating STATUSTEXT line counts for [`STATUS_LINE_FRESH_US`]
//! (the rotation repeats every 20 s, 21 s with a syslink port, twice that
//! with the bench profile); RC_CHANNELS and ATTITUDE for
//! [`STREAM_FRESH_US`]; SYS_STATUS for [`SYS_STATUS_FRESH_US`]. An arming
//! refusal marks its item not ready for [`REFUSAL_HOLD_US`]. Without a live
//! link every vehicle item is unknown, and the tracker is emptied when the
//! link drops (the vehicle may come back restarted).
//!
//! The pre-arm report (Oxipilot B7a): while disarmed and an arm would be
//! refused, the firmware sends `prearm: <reason>` every 2 s (in the words
//! of `arm refused: <reason>`) and clears the SYS_STATUS pre-arm bit; when
//! an arm would be accepted the lines stop and the bit is healthy. The
//! reason marks its item and the vehicle's own checks not ready, and is
//! shown on the card ([`Checklist::prearm`]); it is forgotten when no line
//! came for [`PREARM_FRESH_US`] or a SYS_STATUS reports the pre-arm bit
//! healthy.
//!
//! The logic is independent of MAVLink framing and of the wall clock (time
//! is an argument), so it is tested directly (`tests/birim.rs`, module
//! `preflight`).

use serde::Serialize;
use std::collections::BTreeMap;

/// A rotating STATUSTEXT line older than this is stale. Oxipilot firmware
/// sends one line per second over 20 slots (21 while a syslink port runs),
/// and one every two seconds while the bench profile is on (40 s, 42 s);
/// this is above all of them.
pub const STATUS_LINE_FRESH_US: u64 = 45_000_000;
/// A `prearm: <reason>` line older than this no longer counts: the firmware
/// repeats it every 2 s while an arm would be refused.
pub const PREARM_FRESH_US: u64 = 3_000_000;
/// RC_CHANNELS and ATTITUDE (sent several times a second) older than this
/// are stale.
pub const STREAM_FRESH_US: u64 = 1_000_000;
/// SYS_STATUS older than this is stale (a vehicle sends it at 1 Hz or more).
pub const SYS_STATUS_FRESH_US: u64 = 3_000_000;
/// How long an arming refusal keeps its item "not ready".
pub const REFUSAL_HOLD_US: u64 = 10_000_000;

/// Pulse at or above which a switch is high (the core's 1700 us).
pub const SWITCH_HIGH_US: u16 = 1700;
/// Pulse under which a switch is low (the core's 1300 us).
pub const SWITCH_LOW_US: u16 = 1300;
/// The throttle counts as low under this pulse: the core refuses to arm
/// when `0.5 * (stick + 1) >= 0.05` with `stick = (us - 1500) / 500`.
pub const THROTTLE_LOW_US: u16 = 1050;
/// Tilt above which the core refuses to arm (`ARM_TILT_MAX_RAD`, 30 deg).
pub const ARM_TILT_MAX_RAD: f32 = 30.0 * core::f32::consts::PI / 180.0;

/// `SYS_STATUS` sensor bit of the gyroscope (MAVLink
/// `MAV_SYS_STATUS_SENSOR_3D_GYRO`): present when the board image has an
/// IMU, healthy while it reads without errors.
pub const SENSOR_GYRO: u32 = 0x0000_0001;
/// `SYS_STATUS` sensor bit of the accelerometer (MAVLink
/// `MAV_SYS_STATUS_SENSOR_3D_ACCEL`), the same rule as the gyroscope.
pub const SENSOR_ACCEL: u32 = 0x0000_0002;
/// `SYS_STATUS` sensor bit of the RC input (MAVLink
/// `MAV_SYS_STATUS_SENSOR_RC_RECEIVER`): a receiver port, or ground-station
/// sticks (`MANUAL_CONTROL`) on a board without one; healthy with frames
/// within 500 ms.
pub const SENSOR_RC_RECEIVER: u32 = 0x0001_0000;
/// `SYS_STATUS` sensor bit of the battery (MAVLink `MAV_SYS_STATUS_SENSOR_BATTERY`).
pub const SENSOR_BATTERY: u32 = 0x0200_0000;
/// `SYS_STATUS` sensor bit of the attitude estimator (MAVLink
/// `MAV_SYS_STATUS_AHRS`).
pub const SENSOR_AHRS: u32 = 0x0020_0000;
/// `SYS_STATUS` sensor bit of the pre-arm checks (MAVLink
/// `MAV_SYS_STATUS_PREARM_CHECK`): healthy when the vehicle would arm.
pub const SENSOR_PREARM: u32 = 0x1000_0000;

/// State of one item, or of the whole list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum CheckState {
    /// Reported and good.
    Ready,
    /// Reported and not good: `reason` says why.
    NotReady,
    /// Not reported, or no longer fresh: `reason` says what is missing.
    Unknown,
}

/// One readiness item.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CheckItem {
    /// Stable id (`link`, `rc`, `battery`, ...).
    pub id: &'static str,
    /// Label shown in the card.
    pub label: &'static str,
    /// State.
    pub state: CheckState,
    /// Why it is not ready or unknown; a short detail when it is ready
    /// (may be empty).
    pub reason: String,
    /// Where the item comes from (message names), for the card's note.
    pub source: &'static str,
}

/// The whole checklist.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Checklist {
    /// Ready only when every item is; not ready when any item is; else
    /// unknown.
    pub state: CheckState,
    /// `state == Ready`.
    pub ready: bool,
    /// The items, in display order.
    pub items: Vec<CheckItem>,
    /// Why the vehicle would refuse an arm request now, from its fresh
    /// `prearm: <reason>` line (`None`: no such line).
    pub prearm: Option<String>,
}

impl Checklist {
    /// Builds the overall state from the items.
    pub fn from_items(items: Vec<CheckItem>) -> Self {
        let state = if items.is_empty() {
            CheckState::Unknown
        } else if items.iter().all(|i| i.state == CheckState::Ready) {
            CheckState::Ready
        } else if items.iter().any(|i| i.state == CheckState::NotReady) {
            CheckState::NotReady
        } else {
            CheckState::Unknown
        };
        Self {
            ready: state == CheckState::Ready,
            state,
            items,
            prearm: None,
        }
    }

    /// The item with this id.
    pub fn item(&self, id: &str) -> Option<&CheckItem> {
        self.items.iter().find(|i| i.id == id)
    }

    /// The list without a source (not connected).
    pub fn disconnected() -> Self {
        Preflight::new().evaluate(&VehicleView {
            now_us: 0,
            linked: false,
            gcs_log: false,
            critical: false,
            params: None,
            params_progress: (0, 0),
        })
    }
}

/// What the ground station knows apart from the tracked messages.
#[derive(Debug, Clone, Copy)]
pub struct VehicleView<'a> {
    /// Source time, us (the same clock the tracker was fed with).
    pub now_us: u64,
    /// Vehicle messages are arriving (link `Connected`).
    pub linked: bool,
    /// The GCS log is recording (OxiDeck refuses to arm without it).
    pub gcs_log: bool,
    /// The last HEARTBEAT said `MAV_STATE_CRITICAL`.
    pub critical: bool,
    /// The vehicle's parameters by name, only once the whole list arrived.
    pub params: Option<&'a BTreeMap<String, f32>>,
    /// (received, total) parameters, for the "loading" reason.
    pub params_progress: (u16, u16),
}

#[derive(Debug, Clone, Copy)]
struct RcSample {
    at_us: u64,
    channels: [u16; 16],
    count: u8,
    rssi: u8,
}

#[derive(Debug, Clone, Copy)]
struct SysSample {
    at_us: u64,
    present: u32,
    enabled: u32,
    health: u32,
    voltage_mv: u16,
    remaining_pct: i8,
}

/// Remembers the messages the checklist is built from.
#[derive(Debug, Clone, Default)]
pub struct Preflight {
    /// Line kind -> (time, text) of the last rotating line of that kind.
    lines: BTreeMap<&'static str, (u64, String)>,
    /// The last "arm refused: <reason>" (time, reason).
    refusal: Option<(u64, String)>,
    /// The last "prearm: <reason>" (time, reason), until a SYS_STATUS says
    /// the pre-arm checks pass.
    prearm: Option<(u64, String)>,
    rc: Option<RcSample>,
    /// (time, roll, pitch) of the last ATTITUDE.
    attitude: Option<(u64, f32, f32)>,
    sys: Option<SysSample>,
}

/// Kind of a rotating STATUSTEXT line the checklist reads (`None`: not one).
fn line_kind(text: &str) -> Option<&'static str> {
    const KINDS: [(&str, &[&str]); 5] = [
        (
            "boot",
            &["Oxipilot ", "no board image", "board image ", "imu "],
        ),
        ("firmware", &["firmware ", "FIRMWARE "]),
        ("params", &["params: "]),
        ("load", &["load 1s avg "]),
        ("bench", &["BENCH PROFILE"]),
    ];
    // "params: <n> stored values not applied" alternates with the store's
    // boot outcome (Oxipilot ADR-0043): a kind of its own, so it does not
    // hide the outcome.
    if text.starts_with("params: ") && text.trim_end().ends_with("stored values not applied") {
        return Some("params_skipped");
    }
    KINDS
        .iter()
        .find(|(_, starts)| starts.iter().any(|s| text.starts_with(s)))
        .map(|(k, _)| *k)
}

/// A boot line taken apart: (the boot problem, `None` when the boot went
/// well; the reset cause, `None` when the line carries none). The firmware
/// ends every boot line with the cause (B7a): `Oxipilot ready, reset:
/// <cause>` or `<problem>; reset: <cause>`, for example `board image has
/// no crystal; reset: pin`.
fn boot_parts(text: &str) -> (Option<&str>, Option<&str>) {
    if let Some(cause) = text.strip_prefix("Oxipilot ready, reset: ") {
        return (None, Some(cause.trim()));
    }
    match text.rsplit_once("; reset: ") {
        Some((problem, cause)) if problem.starts_with("Oxipilot ready") => {
            (None, Some(cause.trim()))
        }
        Some((problem, cause)) => (Some(problem.trim()), Some(cause.trim())),
        None if text.starts_with("Oxipilot ready") => (None, None),
        None => (Some(text), None),
    }
}

/// Which item an arming refusal reason (the firmware's wording after
/// "arm refused: ") belongs to.
fn refusal_item(reason: &str) -> &'static str {
    const MAP: [(&str, &str); 21] = [
        ("kill switch", "switches"),
        ("two RC functions", "switches"),
        ("arm switch", "switches"),
        // A syslink power co-processor reports charging or USB power.
        ("charging", "battery"),
        ("unexpected reset", "boot"),
        ("board setup fault", "boot"),
        ("firmware CRC", "firmware"),
        ("params reset", "param_store"),
        ("params of newer firmware", "param_store"),
        // MOT_BIDIR 1: the vehicle waits for the ESCs' rpm replies.
        ("ESC rpm", "outputs"),
        // RC_NEED 0: the ground station's heartbeat supervises the flight.
        ("ground station heartbeat", "link"),
        ("param save failed", "param_store"),
        ("ESC link in use", "outputs"),
        ("motor outputs", "outputs"),
        ("system overloaded", "load"),
        ("estimator", "estimator"),
        ("not level", "level"),
        ("compliance", "compliance"),
        ("no RC", "rc"),
        ("throttle", "throttle"),
        ("battery", "battery"),
    ];
    MAP.iter()
        .find(|(s, _)| reason.contains(s))
        .map_or("vehicle", |(_, id)| id)
}

/// Where the firmware runs, from its `firmware` line (Oxipilot ADR-0042
/// OB3): `firmware crc ok; L1 slot A` (under OxiBoot), `...; slot A,
/// interim` (a shipped bootloader), `...; at 0x08000000` (no layout).
/// Returned as `, L1 slot A` for the reason; empty on older firmware.
fn firmware_place(line: &str) -> String {
    line.split_once("; ")
        .map(|(_, place)| format!(", {}", place.trim()))
        .unwrap_or_default()
}

/// A battery voltage for the card and the status bar: `11.62 V`, with
/// `cells` (`BAT_CELLS`, 0 not set) `11.62 V (3S, 3.87 V/cell)`.
pub fn battery_text(volts: f32, cells: u8) -> String {
    if cells == 0 {
        format!("{volts:.2} V")
    } else {
        format!(
            "{volts:.2} V ({cells}S, {:.2} V/cell)",
            volts / f32::from(cells)
        )
    }
}

/// Seconds between two source times, rounded down, for reasons.
fn ago_s(now_us: u64, then_us: u64) -> u64 {
    now_us.saturating_sub(then_us) / 1_000_000
}

/// Builder for one item.
fn item(
    id: &'static str,
    label: &'static str,
    source: &'static str,
    state: CheckState,
    reason: impl Into<String>,
) -> CheckItem {
    CheckItem {
        id,
        label,
        state,
        reason: reason.into(),
        source,
    }
}

use CheckState::{NotReady, Ready, Unknown};

/// The parameters each item needs; the four sticks and four switches share
/// their channels with nothing else (the core's `rc_channels_valid`).
const RC_FUNCTIONS: [(&str, &str); 8] = [
    ("RC_MAP_ROLL", "roll"),
    ("RC_MAP_PITCH", "pitch"),
    ("RC_MAP_THR", "throttle"),
    ("RC_MAP_YAW", "yaw"),
    ("RC_ARM_CH", "arm switch"),
    ("RC_MODE_CH", "mode switch"),
    ("RC_RTL_CH", "return switch"),
    ("RC_KILL_CH", "kill switch"),
];

/// The motor positions each frame has (`FRAME_TYPE` 0..5: quad X, quad +,
/// hexa X, hexa +, octo X, octo +) and the names used in reasons. The
/// same order as the vehicle's frame tables (OxiDeck's Motors card).
const FRAME_MOTORS: [(&str, &[&str]); 6] = [
    (
        "quad X",
        &["front right", "rear left", "front left", "rear right"],
    ),
    ("quad +", &["rear", "right", "left", "front"]),
    (
        "hexa X",
        &[
            "rear right",
            "front right",
            "rear left",
            "front left",
            "right",
            "left",
        ],
    ),
    (
        "hexa +",
        &[
            "rear right",
            "front right",
            "rear left",
            "front left",
            "front",
            "rear",
        ],
    ),
    (
        "octo X",
        &[
            "mid-front left",
            "front right",
            "mid-rear right",
            "rear left",
            "front left",
            "mid-front right",
            "rear right",
            "mid-rear left",
        ],
    ),
    (
        "octo +",
        &[
            "front left",
            "front right",
            "rear right",
            "rear left",
            "front",
            "right",
            "rear",
            "left",
        ],
    ),
];

/// `OUTn_FUNC` = -1 as the vehicle resolves it (`default_out`): quad X
/// follows Betaflight's numbering, the other frames output n -> motor n.
fn default_out(frame: usize, k: usize, motors: usize) -> i32 {
    const QUAD_X: [i32; 4] = [4, 1, 2, 3];
    if frame == 0 {
        QUAD_X.get(k).copied().unwrap_or(0)
    } else if k < motors {
        i32::try_from(k + 1).unwrap_or(0)
    } else {
        0
    }
}

impl Preflight {
    /// Nothing seen yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Forgets everything (the link dropped: the vehicle may come back
    /// restarted, with another boot state).
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// A STATUSTEXT from the vehicle.
    pub fn status(&mut self, now_us: u64, text: &str) {
        if let Some(reason) = text.strip_prefix("arm refused: ") {
            self.refusal = Some((now_us, reason.trim().to_string()));
        } else if let Some(reason) = text.strip_prefix("prearm: ") {
            self.prearm = Some((now_us, reason.trim().to_string()));
        } else if let Some(kind) = line_kind(text) {
            self.lines.insert(kind, (now_us, text.trim().to_string()));
        }
    }

    /// An RC_CHANNELS: the 16 raw channels (us, `u16::MAX` unused), the
    /// channel count (0: no receiver frames) and `rssi` (0..254, 255 unknown).
    pub fn rc(&mut self, now_us: u64, channels: [u16; 16], count: u8, rssi: u8) {
        self.rc = Some(RcSample {
            at_us: now_us,
            channels,
            count,
            rssi,
        });
    }

    /// An ATTITUDE (roll and pitch, rad).
    pub fn attitude(&mut self, now_us: u64, roll_rad: f32, pitch_rad: f32) {
        self.attitude = Some((now_us, roll_rad, pitch_rad));
    }

    /// A SYS_STATUS: the sensor bit fields, the battery voltage (mV,
    /// `u16::MAX` none) and the remaining charge (%, -1 unknown).
    pub fn sys_status(
        &mut self,
        now_us: u64,
        present: u32,
        enabled: u32,
        health: u32,
        voltage_mv: u16,
        remaining_pct: i8,
    ) {
        // The vehicle says an arm would be accepted now: its last reason
        // no longer holds.
        let bit = SENSOR_PREARM;
        if present & bit != 0 && enabled & bit != 0 && health & bit != 0 {
            self.prearm = None;
        }
        self.sys = Some(SysSample {
            at_us: now_us,
            present,
            enabled,
            health,
            voltage_mv,
            remaining_pct,
        });
    }

    /// The fresh line of `kind`, or the reason it is missing.
    fn line(&self, now_us: u64, kind: &str) -> Result<&str, String> {
        match self.lines.get(kind) {
            Some((t, text)) if now_us.saturating_sub(*t) <= STATUS_LINE_FRESH_US => Ok(text),
            Some((t, _)) => Err(format!(
                "status line not seen for {} s (it rotates about every 20 s)",
                ago_s(now_us, *t)
            )),
            None => Err("no status line from the vehicle yet (it rotates about every 20 s)".into()),
        }
    }

    /// Fresh RC, or the reason (state, text) it cannot be used.
    fn fresh_rc(&self, now_us: u64) -> Result<RcSample, (CheckState, String)> {
        match self.rc {
            None => Err((
                Unknown,
                "the vehicle sends no RC_CHANNELS (no receiver reported)".into(),
            )),
            Some(r) if now_us.saturating_sub(r.at_us) > STREAM_FRESH_US => Err((
                Unknown,
                format!(
                    "RC_CHANNELS not seen for {} s",
                    ago_s(now_us, r.at_us).max(1)
                ),
            )),
            Some(r) if r.count == 0 => Err((
                NotReady,
                "no receiver frames (RC_CHANNELS chancount 0): transmitter off, receiver not bound or wired".into(),
            )),
            Some(r) => Ok(r),
        }
    }

    fn fresh_sys(&self, now_us: u64) -> Option<SysSample> {
        self.sys
            .filter(|s| now_us.saturating_sub(s.at_us) <= SYS_STATUS_FRESH_US)
    }

    /// The fresh `prearm:` reason, if any.
    fn fresh_prearm(&self, now_us: u64) -> Option<&str> {
        self.prearm
            .as_ref()
            .filter(|(t, _)| now_us.saturating_sub(*t) <= PREARM_FRESH_US)
            .map(|(_, r)| r.as_str())
    }

    /// The vehicle reports its pre-arm checks passing (fresh SYS_STATUS).
    fn prearm_passes(&self, now_us: u64) -> bool {
        self.sensor(now_us, SENSOR_PREARM) == Some(true)
    }

    /// The checklist at `v.now_us`.
    pub fn evaluate(&self, v: &VehicleView<'_>) -> Checklist {
        let now = v.now_us;
        let mut items = Vec::with_capacity(18);
        items.push(if v.linked {
            item(
                "link",
                "Link to the vehicle",
                "HEARTBEAT",
                Ready,
                "messages arriving",
            )
        } else {
            item(
                "link",
                "Link to the vehicle",
                "HEARTBEAT",
                NotReady,
                "no vehicle messages (not connected, or nothing for 2 s)",
            )
        });
        items.push(if v.gcs_log {
            item(
                "gcs_log",
                "GCS log recording",
                "OxiDeck",
                Ready,
                "recording",
            )
        } else {
            item(
                "gcs_log",
                "GCS log recording",
                "OxiDeck",
                NotReady,
                "not recording: OxiDeck refuses to send Arm without its log",
            )
        });
        if !v.linked {
            for (id, label, source) in VEHICLE_ITEMS {
                items.push(item(id, label, source, Unknown, "no link"));
            }
            return Checklist::from_items(items);
        }
        let (got, total) = v.params_progress;
        items.push(match v.params {
            Some(p) => item(
                "params",
                "Parameters loaded",
                "PARAM_VALUE",
                Ready,
                format!("{} parameters", p.len()),
            ),
            None => item(
                "params",
                "Parameters loaded",
                "PARAM_VALUE",
                NotReady,
                if total == 0 {
                    "not read yet (they are read on connect)".to_string()
                } else {
                    format!(
                        "still loading ({got}/{total}); OxiDeck holds Arm until all have arrived"
                    )
                },
            ),
        });
        items.push(self.boot(now, v.critical));
        items.push(self.firmware(now));
        items.push(self.param_store(now));
        items.push(self.load(now));
        items.push(calibration(v.params));
        items.push(self.rc_item(now, v.params));
        items.push(self.switches(now, v.params));
        items.push(self.throttle(now, v.params));
        items.push(self.level(now));
        items.push(outputs(v.params));
        items.push(self.estimator(now));
        items.push(self.compliance(now));
        items.push(self.battery(now, v.params));
        items.push(self.vehicle_checks(now));
        // A fresh pre-arm reason: the vehicle says it would refuse an arm
        // now; its item and the vehicle's checks are not ready.
        let prearm = self.fresh_prearm(now).map(str::to_string);
        if let Some(reason) = &prearm {
            let id = refusal_item(reason);
            let why = format!("the vehicle would refuse to arm: {reason}");
            for it in items.iter_mut().filter(|i| i.id == id || i.id == "vehicle") {
                it.state = NotReady;
                it.reason = why.clone();
            }
        }
        // A fresh arming refusal: its item is not ready, whatever the
        // other data says, until it is older than REFUSAL_HOLD_US.
        if let Some((t, reason)) = &self.refusal
            && now.saturating_sub(*t) <= REFUSAL_HOLD_US
        {
            let id = refusal_item(reason);
            let why = format!(
                "the vehicle refused to arm {} s ago: {reason}",
                ago_s(now, *t)
            );
            for it in items.iter_mut().filter(|i| i.id == id || i.id == "vehicle") {
                it.state = NotReady;
                it.reason = why.clone();
            }
        }
        let mut list = Checklist::from_items(items);
        list.prearm = prearm;
        list
    }

    fn boot(&self, now: u64, critical: bool) -> CheckItem {
        let mk = |s, r: String| {
            item(
                "boot",
                "Boot and reset cause",
                "STATUSTEXT, HEARTBEAT",
                s,
                r,
            )
        };
        let line = self.line(now, "boot");
        let it = match &line {
            Err(e) => mk(Unknown, e.clone()),
            Ok(text) => match boot_parts(text) {
                (_, Some(cause)) if cause.contains("WATCHDOG") || cause.contains("BROWNOUT") => mk(
                    NotReady,
                    format!(
                        "unexpected reset ({cause}): the vehicle refuses to arm until a deliberate restart"
                    ),
                ),
                (None, Some(cause)) => mk(Ready, format!("booted, reset: {cause}")),
                // No crystal: a warning, the firmware still arms (its
                // `boot_fault` leaves it out).
                (Some(p), Some(cause)) if p.starts_with("board image has no crystal") => mk(
                    Ready,
                    format!("booted with a warning: {p} (USB clock inexact), reset: {cause}"),
                ),
                (Some(p), Some(cause)) => {
                    mk(NotReady, format!("boot failed: {p} (reset: {cause})"))
                }
                // Older firmware: boot lines without the reset cause.
                (_, None) if text.starts_with("board image has no crystal") => mk(
                    Unknown,
                    format!("{text}; this boot line carries no reset cause"),
                ),
                (_, None) if text.starts_with("Oxipilot ready") => {
                    mk(Unknown, "boot line carries no reset cause".into())
                }
                (_, None) => mk(NotReady, format!("boot failed: {text}")),
            },
        };
        if critical && it.state != NotReady {
            return mk(
                NotReady,
                "the vehicle reports CRITICAL (HEARTBEAT system status)".into(),
            );
        }
        it
    }

    fn firmware(&self, now: u64) -> CheckItem {
        let mk = |s, r: String| item("firmware", "Firmware integrity", "STATUSTEXT", s, r);
        match self.line(now, "firmware") {
            Err(e) => mk(Unknown, e),
            Ok(t) if t.contains("MISMATCH") => mk(NotReady, t.to_string()),
            Ok(t) if t.contains("not stamped") => mk(
                Ready,
                format!("not stamped (dev build){}", firmware_place(t)),
            ),
            Ok(t) if t.contains("crc ok") => mk(Ready, format!("CRC ok{}", firmware_place(t))),
            Ok(t) => mk(Unknown, format!("unknown firmware line: {t}")),
        }
    }

    fn param_store(&self, now: u64) -> CheckItem {
        let mk = |s, r: String| item("param_store", "Parameter storage", "STATUSTEXT", s, r);
        match self.line(now, "params") {
            Err(e) => mk(Unknown, e),
            Ok(t) => {
                let what = t.trim_start_matches("params: ");
                // The firmware refuses to arm on these (its `store_fault`):
                // a corrupt store, a failed save, a newer format not loaded.
                if what.contains("FAILED")
                    || what.contains("corrupt")
                    || what.contains("newer format")
                {
                    return mk(NotReady, format!("{what}: check the values, then Save"));
                }
                // Values the stored table had that this firmware does not
                // take (a parameter renamed, removed or out of range):
                // the vehicle flies on the rest, said as a warning.
                let skipped = self
                    .line(now, "params_skipped")
                    .ok()
                    .map(|s| format!("; {}", s.trim_start_matches("params: ")))
                    .unwrap_or_default();
                mk(Ready, format!("{what}{skipped}"))
            }
        }
    }

    fn load(&self, now: u64) -> CheckItem {
        let mk = |s, r: String| item("load", "Control loop load", "STATUSTEXT", s, r);
        let text = match self.line(now, "load") {
            Err(e) => return mk(Unknown, e),
            Ok(t) => t,
        };
        // "load 1s avg 20% max 23%, arm limit 80%" or "load 1s avg -, arm limit 80%".
        let pct = |key: &str| -> Option<u32> {
            let rest = &text[text.find(key)? + key.len()..];
            rest.split('%').next()?.trim().parse().ok()
        };
        match (pct("avg "), pct("limit ")) {
            (Some(avg), Some(limit)) if avg < limit => {
                mk(Ready, format!("{avg} % of the period (limit {limit} %)"))
            }
            (Some(avg), Some(limit)) => mk(
                NotReady,
                format!("{avg} % of the period, at or over the arming limit {limit} %"),
            ),
            _ if text.contains("avg -") => mk(Unknown, "no full 1 s window measured yet".into()),
            _ => mk(Unknown, format!("unknown load line: {text}")),
        }
    }

    fn rc_item(&self, now: u64, params: Option<&BTreeMap<String, f32>>) -> CheckItem {
        let mk = |s, r: String| item("rc", "RC receiver", "RC_CHANNELS", s, r);
        let it = self.rc_frames(now);
        // `RC_NEED` 0: the vehicle arms and flies without RC frames (the
        // ground station's heartbeat supervises it), so none is not a
        // fault; frames that do arrive are still shown.
        let not_needed = params
            .and_then(|p| p.get("RC_NEED"))
            .is_some_and(|v| *v == 0.0);
        if not_needed && it.state != Ready {
            return mk(
                Ready,
                "no RC frames, not needed: RC_NEED 0 (the ground station's heartbeat supervises the flight)"
                    .into(),
            );
        }
        it
    }

    /// The RC item from the frames alone.
    fn rc_frames(&self, now: u64) -> CheckItem {
        let mk = |s, r: String| item("rc", "RC receiver", "RC_CHANNELS", s, r);
        match self.fresh_rc(now) {
            // No RC_CHANNELS (the radio link sends none): the SYS_STATUS
            // RC bit, which ground-station sticks set too.
            Err((Unknown, r)) => match self.sensor(now, SENSOR_RC_RECEIVER) {
                Some(true) => mk(
                    Ready,
                    "the vehicle reports RC frames (SYS_STATUS; no RC_CHANNELS on this link)".into(),
                ),
                Some(false) => mk(
                    NotReady,
                    "the vehicle reports no RC frames within 500 ms (receiver, or a ground station's MANUAL_CONTROL)"
                        .into(),
                ),
                None => mk(Unknown, r),
            },
            Err((s, r)) => mk(s, r),
            Ok(r) => {
                let lq = if r.rssi == 255 {
                    String::new()
                } else {
                    format!(", link quality {} %", u16::from(r.rssi) * 100 / 254)
                };
                mk(Ready, format!("{} channels{lq}", r.count))
            }
        }
    }

    fn switches(&self, now: u64, params: Option<&BTreeMap<String, f32>>) -> CheckItem {
        let mk = |s, r: String| {
            item(
                "switches",
                "Switches",
                "RC_*_CH, RC_MAP_*, RC_CHANNELS",
                s,
                r,
            )
        };
        let Some(p) = params else {
            return mk(Unknown, "needs the parameters".into());
        };
        let mut chans = Vec::new();
        for (name, what) in RC_FUNCTIONS {
            let Some(&v) = p.get(name) else {
                return mk(Unknown, format!("no {name} from the vehicle"));
            };
            #[allow(clippy::cast_possible_truncation, reason = "channel numbers")]
            chans.push((v.round() as i32, what));
        }
        for (i, (c, what)) in chans.iter().enumerate() {
            if *c == 0 {
                continue;
            }
            if !(1..=16).contains(c) {
                return mk(
                    NotReady,
                    format!("{what} on channel {c}: not a receiver channel"),
                );
            }
            if let Some((_, other)) = chans[..i].iter().find(|(o, _)| o == c) {
                return mk(
                    NotReady,
                    format!("{other} and {what} share channel {c}: the vehicle refuses to arm"),
                );
            }
        }
        let rc = match self.fresh_rc(now) {
            Ok(r) => r,
            // The vehicle's pre-arm answer includes the kill switch (the
            // channel clash is checked above); the arm switch's position
            // belongs to one arm attempt and is not part of it.
            Err((Unknown, _)) if self.prearm_passes(now) => {
                return mk(
                    Ready,
                    "implied: the vehicle's pre-arm checks pass (no RC_CHANNELS on this link; arm switch position not reported)"
                        .into(),
                );
            }
            Err((_, why)) => return mk(Unknown, format!("positions need RC: {why}")),
        };
        let at = |c: i32| -> Option<u16> {
            let i = usize::try_from(c - 1).ok()?;
            (i < usize::from(rc.count))
                .then(|| rc.channels.get(i).copied())
                .flatten()
                .filter(|&us| us != u16::MAX)
        };
        let ch = |what: &str| {
            chans
                .iter()
                .find(|(_, w)| *w == what)
                .map_or(0, |(c, _)| *c)
        };
        let mut notes = Vec::new();
        let kill = ch("kill switch");
        if kill > 0 {
            match at(kill) {
                None => {
                    return mk(
                        Unknown,
                        format!("kill switch channel {kill} is not in the receiver's frames"),
                    );
                }
                Some(us) if us >= SWITCH_HIGH_US => {
                    return mk(NotReady, "kill switch is on: every arm is refused".into());
                }
                Some(_) => notes.push("kill off"),
            }
        }
        let arm = ch("arm switch");
        if arm > 0 {
            match at(arm) {
                None => {
                    return mk(
                        Unknown,
                        format!("arm switch channel {arm} is not in the receiver's frames"),
                    );
                }
                Some(us) if us >= SWITCH_HIGH_US => {
                    return mk(
                        NotReady,
                        "arm switch is high: set it low (arming takes a low-to-high move)".into(),
                    );
                }
                Some(us) if us >= SWITCH_LOW_US => {
                    return mk(NotReady, format!("arm switch between positions ({us} us)"));
                }
                Some(_) => notes.push("arm low"),
            }
        }
        let rtl = ch("return switch");
        if rtl > 0 {
            match at(rtl) {
                None => {
                    return mk(
                        Unknown,
                        format!("return switch channel {rtl} is not in the receiver's frames"),
                    );
                }
                Some(us) if us >= SWITCH_HIGH_US => {
                    return mk(NotReady, "return switch is high: cycle it (arming with it high does not start Return)".into());
                }
                Some(_) => notes.push("return low"),
            }
        }
        if notes.is_empty() {
            notes.push("channels assigned, no clash");
        }
        mk(Ready, notes.join(", "))
    }

    fn throttle(&self, now: u64, params: Option<&BTreeMap<String, f32>>) -> CheckItem {
        let mk = |s, r: String| item("throttle", "Throttle low", "RC_MAP_THR, RC_CHANNELS", s, r);
        let Some(&thr) = params.and_then(|p| p.get("RC_MAP_THR")) else {
            return mk(Unknown, "needs RC_MAP_THR from the vehicle".into());
        };
        let rc = match self.fresh_rc(now) {
            Ok(r) => r,
            // The vehicle's pre-arm answer includes the throttle rule.
            Err((Unknown, _)) if self.prearm_passes(now) => {
                return mk(
                    Ready,
                    "implied: the vehicle's pre-arm checks pass (no RC_CHANNELS on this link)"
                        .into(),
                );
            }
            Err((_, why)) => return mk(Unknown, format!("needs RC: {why}")),
        };
        #[allow(clippy::cast_possible_truncation, reason = "channel numbers")]
        let c = thr.round() as i32;
        let us = usize::try_from(c - 1)
            .ok()
            .filter(|&i| i < usize::from(rc.count))
            .and_then(|i| rc.channels.get(i).copied())
            .filter(|&us| us != u16::MAX);
        match us {
            None => mk(
                NotReady,
                format!("throttle channel {c} is not in the receiver's frames"),
            ),
            Some(us) if us < THROTTLE_LOW_US => mk(Ready, format!("{us} us")),
            Some(us) => mk(
                NotReady,
                format!("throttle at {us} us; arming needs it under {THROTTLE_LOW_US} us"),
            ),
        }
    }

    fn level(&self, now: u64) -> CheckItem {
        let mk = |s, r: String| item("level", "Level (tilt under 30 deg)", "ATTITUDE", s, r);
        match self.attitude {
            None => mk(Unknown, "no ATTITUDE from the vehicle".into()),
            Some((t, _, _)) if now.saturating_sub(t) > STREAM_FRESH_US => mk(
                Unknown,
                format!("ATTITUDE not seen for {} s", ago_s(now, t).max(1)),
            ),
            Some((_, r, p)) if !(r.is_finite() && p.is_finite()) => {
                mk(Unknown, "ATTITUDE carries no valid angles".into())
            }
            Some((_, r, p)) => {
                let tilt = (r.cos() * p.cos()).clamp(-1.0, 1.0).acos();
                let deg = tilt.to_degrees();
                if tilt > ARM_TILT_MAX_RAD {
                    mk(
                        NotReady,
                        format!("tilted {deg:.0} deg: the vehicle refuses to arm over 30 deg"),
                    )
                } else {
                    mk(Ready, format!("tilt {deg:.0} deg"))
                }
            }
        }
    }

    /// The state of one SYS_STATUS sensor bit: `Some(healthy)` when the
    /// vehicle says the sensor is present and enabled, in a fresh message.
    fn sensor(&self, now: u64, bit: u32) -> Option<bool> {
        self.fresh_sys(now)
            .filter(|s| s.present & bit != 0 && s.enabled & bit != 0)
            .map(|s| s.health & bit != 0)
    }

    fn estimator(&self, now: u64) -> CheckItem {
        let mk = |s, r: &str| item("estimator", "Estimator ready", "SYS_STATUS", s, r);
        if self.sensor(now, SENSOR_GYRO) == Some(false)
            || self.sensor(now, SENSOR_ACCEL) == Some(false)
        {
            return mk(
                NotReady,
                "the vehicle reports an IMU fault (SYS_STATUS gyro or accelerometer unhealthy)",
            );
        }
        match (
            self.sensor(now, SENSOR_AHRS),
            self.sensor(now, SENSOR_PREARM),
        ) {
            (Some(true), _) => mk(Ready, "the vehicle reports its attitude estimate healthy"),
            (Some(false), _) => mk(
                NotReady,
                "the vehicle reports its attitude estimate unhealthy",
            ),
            // The core's pre-arm checks include the estimator.
            (None, Some(true)) => mk(Ready, "implied: the vehicle's pre-arm checks pass"),
            _ => mk(
                Unknown,
                "the vehicle does not report its estimator state over MAVLink",
            ),
        }
    }

    fn compliance(&self, now: u64) -> CheckItem {
        let mk = |s, r: &str| {
            item(
                "compliance",
                "Compliance (Remote ID, fence)",
                "SYS_STATUS, STATUSTEXT",
                s,
                r,
            )
        };
        if self.sensor(now, SENSOR_PREARM) == Some(true) {
            // The core's pre-arm checks include the compliance verdict.
            return mk(Ready, "implied: the vehicle's pre-arm checks pass");
        }
        mk(
            Unknown,
            if self.line(now, "bench").is_ok() {
                BENCH_ON_TEXT
            } else {
                "not reported over MAVLink (Remote ID and fence state)"
            },
        )
    }

    fn battery(&self, now: u64, params: Option<&BTreeMap<String, f32>>) -> CheckItem {
        let mk = |s, r: String| item("battery", "Battery", "SYS_STATUS", s, r);
        let Some(s) = self.fresh_sys(now) else {
            return mk(
                Unknown,
                if self.sys.is_some() {
                    "SYS_STATUS no longer arriving".into()
                } else {
                    "the vehicle sends no SYS_STATUS (no battery reported)".into()
                },
            );
        };
        let cells = params
            .and_then(|p| p.get("BAT_CELLS"))
            .map_or(0, |v| crate::mavlink_link::battery_cells(*v));
        let volts = if s.voltage_mv == u16::MAX {
            String::new()
        } else {
            battery_text(f32::from(s.voltage_mv) * 1e-3, cells)
        };
        let pct = if s.remaining_pct >= 0 {
            format!(" {} %", s.remaining_pct)
        } else {
            String::new()
        };
        let value = format!("{volts}{pct}").trim().to_string();
        if s.present & SENSOR_BATTERY == 0 || s.enabled & SENSOR_BATTERY == 0 {
            return mk(
                Unknown,
                if value.is_empty() {
                    "SYS_STATUS reports no battery sensor".to_string()
                } else {
                    format!(
                        "{value}, but the vehicle gives no battery health (SYS_STATUS battery bit not set)"
                    )
                },
            );
        }
        if s.health & SENSOR_BATTERY == 0 {
            return mk(
                NotReady,
                format!("the vehicle reports the battery unhealthy {value}")
                    .trim()
                    .to_string(),
            );
        }
        mk(
            Ready,
            if value.is_empty() {
                "healthy".into()
            } else {
                value
            },
        )
    }

    fn vehicle_checks(&self, now: u64) -> CheckItem {
        let mk = |s, r: &str| item("vehicle", "Vehicle's own arming checks", "SYS_STATUS", s, r);
        match self.sensor(now, SENSOR_PREARM) {
            Some(true) => mk(Ready, "the vehicle reports its pre-arm checks pass"),
            Some(false) => mk(
                NotReady,
                "the vehicle reports a pre-arm check failing (its prearm: line names it every 2 s)",
            ),
            None => mk(
                Unknown,
                "the vehicle sends no pre-arm summary (SYS_STATUS pre-arm check bit)",
            ),
        }
    }
}

/// The compliance item's words while the vehicle's bench profile is on
/// (its `BENCH PROFILE` status line came lately; 50 % is the vehicle's cap).
const BENCH_ON_TEXT: &str = "not reported over MAVLink; the vehicle says the bench profile is on (no Remote ID, motors capped at 50 %, arm timed to 60 s)";

/// Items after `params` (shown as unknown without a link).
const VEHICLE_ITEMS: [(&str, &str, &str); 15] = [
    ("params", "Parameters loaded", "PARAM_VALUE"),
    ("boot", "Boot and reset cause", "STATUSTEXT, HEARTBEAT"),
    ("firmware", "Firmware integrity", "STATUSTEXT"),
    ("param_store", "Parameter storage", "STATUSTEXT"),
    ("load", "Control loop load", "STATUSTEXT"),
    (
        "calibration",
        "Accelerometer calibration",
        "ACC_OFF_*, ACC_SCALE_*",
    ),
    ("rc", "RC receiver", "RC_CHANNELS"),
    ("switches", "Switches", "RC_*_CH, RC_MAP_*, RC_CHANNELS"),
    ("throttle", "Throttle low", "RC_MAP_THR, RC_CHANNELS"),
    ("level", "Level (tilt under 30 deg)", "ATTITUDE"),
    ("outputs", "Motor outputs", "FRAME_TYPE, OUTn_FUNC"),
    ("estimator", "Estimator ready", "SYS_STATUS"),
    (
        "compliance",
        "Compliance (Remote ID, fence)",
        "SYS_STATUS, STATUSTEXT",
    ),
    ("battery", "Battery", "SYS_STATUS"),
    ("vehicle", "Vehicle's own arming checks", "SYS_STATUS"),
];

fn calibration(params: Option<&BTreeMap<String, f32>>) -> CheckItem {
    let mk = |s, r: String| {
        item(
            "calibration",
            "Accelerometer calibration",
            "ACC_OFF_*, ACC_SCALE_*",
            s,
            r,
        )
    };
    let Some(p) = params else {
        return mk(Unknown, "needs the parameters".into());
    };
    let names = [
        ("ACC_OFF_X", 0.0),
        ("ACC_OFF_Y", 0.0),
        ("ACC_OFF_Z", 0.0),
        ("ACC_SCALE_X", 1.0),
        ("ACC_SCALE_Y", 1.0),
        ("ACC_SCALE_Z", 1.0),
    ];
    let mut default = true;
    for (n, d) in names {
        let Some(&v) = p.get(n) else {
            return mk(Unknown, format!("no {n} from the vehicle"));
        };
        if !v.is_finite() {
            return mk(NotReady, format!("{n} is not a number"));
        }
        if (v - d).abs() > 1e-6 {
            default = false;
        }
    }
    if default {
        mk(
            NotReady,
            "not calibrated (offsets 0, scales 1): VEHICLE -> Sensors, six-side calibration".into(),
        )
    } else {
        mk(
            Ready,
            "calibrated (the gyro is measured at every start)".into(),
        )
    }
}

fn outputs(params: Option<&BTreeMap<String, f32>>) -> CheckItem {
    let mk = |s, r: String| item("outputs", "Motor outputs", "FRAME_TYPE, OUTn_FUNC", s, r);
    let Some(p) = params else {
        return mk(Unknown, "needs the parameters".into());
    };
    let Some(&ft) = p.get("FRAME_TYPE") else {
        return mk(Unknown, "no FRAME_TYPE from the vehicle".into());
    };
    #[allow(clippy::cast_possible_truncation, reason = "small codes")]
    let frame = ft.round() as i32;
    let Some((fname, motors)) = usize::try_from(frame)
        .ok()
        .and_then(|f| FRAME_MOTORS.get(f))
    else {
        return mk(
            NotReady,
            format!("FRAME_TYPE {frame} is not a frame this OxiDeck knows"),
        );
    };
    let fidx = usize::try_from(frame).unwrap_or(0);
    let mut seen = vec![0u8; motors.len()];
    for k in 0..8 {
        let name = format!("OUT{}_FUNC", k + 1);
        let Some(&v) = p.get(&name) else {
            return mk(Unknown, format!("no {name} from the vehicle"));
        };
        #[allow(clippy::cast_possible_truncation, reason = "small codes")]
        let code = match v.round() as i32 {
            -1 => default_out(fidx, k, motors.len()),
            c => c,
        };
        if code == 0 {
            continue;
        }
        match usize::try_from(code - 1).ok().filter(|&m| m < motors.len()) {
            Some(m) => seen[m] = seen[m].saturating_add(1),
            None => {
                return mk(
                    NotReady,
                    format!("{name} names motor {code}, which a {fname} does not have"),
                );
            }
        }
    }
    let bad: Vec<&str> = motors
        .iter()
        .zip(&seen)
        .filter(|(_, n)| **n != 1)
        .map(|(m, _)| *m)
        .collect();
    if bad.is_empty() {
        mk(Ready, format!("{fname}: each motor has one output"))
    } else {
        mk(
            NotReady,
            format!(
                "{fname}: not exactly one output for {} (VEHICLE -> Motors)",
                bad.join(", ")
            ),
        )
    }
}

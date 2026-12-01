// SPDX-License-Identifier: GPL-3.0-or-later
//! MAVLink 2 telemetry source (UDP or a serial / USB port).
//!
//! Turns the vehicle's HEARTBEAT, ATTITUDE, GLOBAL_POSITION_INT,
//! LOCAL_POSITION_NED, SYS_STATUS, GPS_RAW_INT, RC_CHANNELS,
//! SERVO_OUTPUT_RAW, STATUSTEXT, PARAM_VALUE and COMMAND_ACK messages into a
//! [`TelemetryFrame`], sends the operator's commands as `COMMAND_LONG` /
//! `PARAM_SET` and a GCS HEARTBEAT every [`HEARTBEAT_PERIOD_US`].
//!
//! **GCS heartbeat:** a vehicle with `RC_NEED` 0 refuses to arm without
//! one in the last 3 s and, armed, takes 3 s without one as its link-loss
//! failsafe (it lands). So it goes out at 2 Hz (the 30 Hz pump cannot keep
//! an exact 1 s, which ends up just under 1 Hz) on every transport while
//! one is open, from `step` alone, independent of parameter and log
//! traffic; on the Bluetooth tunnel it is an urgent frame, ahead of the
//! parameter requests and never refused for a full queue.
//!
//! Encoding and decoding use the `mavlink` crate (MIT/Apache-2.0), all of it
//! in this file behind the [`TelemetrySource`] contract; moving to the
//! project's own `oxi-mavlink` crate would only touch this module.
//!
//! **Commands and answers:** every `COMMAND_LONG` gets a ticket and waits
//! for the vehicle's `COMMAND_ACK` for [`ACK_TIMEOUT_US`]; the answer (or
//! "no answer") is handed out by [`TelemetrySource::drain_results`] and
//! logged, so the UI never reports a command as done just because its bytes
//! were written.
//!
//! **Mode numbers** follow the Oxipilot contract (`oxi_mavlink::custom_mode`,
//! ADR-0011): 0 Disarmed, 1 Manual, 2 Stabilize, 3 AltHold, 4 PositionHold,
//! 5 Mission, 6 Return, 7 Land, 8 SafetyOverride. Mode changes are sent as
//! `MAV_CMD_DO_SET_MODE` (param1 = custom mode enabled, param2 = number).
//! The numbers are the same for every vehicle class; which of them can be
//! commanded depends on the class ([`VehicleClass::modes`]), taken from the
//! HEARTBEAT's `MAV_TYPE` ([`vehicle_class`]).
//!
//! **Parameters:** as soon as the vehicle's HEARTBEAT is seen the whole list
//! is requested (`PARAM_REQUEST_LIST`), as Mission Planner and QGroundControl
//! do; indices still missing after a pause are asked one by one
//! (`PARAM_REQUEST_READ`). Commands that act on the vehicle wait until the
//! list is complete; disarm (forced or not) and the bootloader reboot never wait. When the
//! link goes silent the list is dropped and read again on return, because
//! the vehicle may have restarted with other values. Every
//! `PARAM_VALUE` is kept by index in a table of its sending component
//! ([`ParamTable`]): the autopilot's is the one the parameter page, the
//! checks and the commands use; another component's (the OSD settings,
//! component 157) is read only when asked
//! ([`Command::RequestComponentParams`]) and then kept complete the same
//! way. `PARAM_SET` is answered by the vehicle with the value in effect,
//! which replaces the stored one.
//!
//! **Position:** `LOCAL_POSITION_NED` is used as is (NaN x/y: height only). Without it,
//! `GLOBAL_POSITION_INT` gives north/east from latitude/longitude relative
//! to the session's first fix (equirectangular, in `f64`) and down from
//! `relative_alt`; the origin is taken again when the vehicle restarts
//! (its `time_boot_ms` goes back) and with every new source. Until a fix
//! exists the position is not reported.
//!
//! **STATUSTEXT:** the frame carries the latest one; every one, in order,
//! is handed out by [`TelemetrySource::drain_status`].
//!
//! **Pre-flight checklist:** STATUSTEXT, RC_CHANNELS, ATTITUDE and
//! SYS_STATUS also feed [`Preflight`], which builds the checklist with the
//! link, log and parameter state ([`TelemetrySource::preflight`]).
//!
//! **Vehicle logs:** LOG_ENTRY and LOG_DATA go to the [`LogClient`]; its
//! LOG_REQUEST_* messages are sent from `step`, and a finished download is
//! written to the file the user chose.
//!
//! **Air traffic:** `ADSB_VEHICLE` goes to the [`TrafficTable`], from any
//! system id on the link (the vehicle forwards what its receiver hears; a
//! receiver sharing the link has an id of its own); `GLOBAL_POSITION_INT`
//! gives the table our position, MSL altitude and ground velocity.
//! Only the fields the message's flags mark valid are used ([`adsb_report`]).

use crate::crtp_tunnel::{CarrierLink, GattCarrier, LinkStats};
use crate::identity::BoardIdentity;
use crate::port_opener::{PortLink, PortOpener};
use crate::preflight::{Checklist, Preflight, VehicleView};
use crate::telemetry::FlyStatus;
use crate::telemetry::{
    AckOutcome, Command, CommandResult, ComponentParams, ComponentState, Event, EventKind,
    FlightMode, FlightPhase, LinkState, MetadataRef, ParamEntry, SensorBits, StatusText,
    TelemetryFrame, TelemetrySource, VehicleClass,
};
use crate::traffic::{AdsbReport, AltDatum, OwnShip, TrafficTable};
use crate::vehicle_logs::{LogClient, LogCommand, LogPhase, LogStatus};
use mavlink::dialects::common::{
    ADSB_VEHICLE_DATA, AdsbAltitudeType, AdsbFlags, COMMAND_LONG_DATA, HEARTBEAT_DATA,
    MavAutopilot, MavCmd, MavMessage, MavModeFlag, MavParamType, MavResult, MavState, MavType,
    PARAM_REQUEST_LIST_DATA, PARAM_REQUEST_READ_DATA, PARAM_SET_DATA, PARAM_VALUE_DATA,
};
use mavlink::{MavHeader, MavlinkReader};
use std::collections::BTreeMap;
use std::net::{SocketAddr, UdpSocket};
use std::sync::Arc;
use std::time::Duration;

/// Default listen address (MAVLink GCS convention).
pub const DEFAULT_LISTEN: &str = "0.0.0.0:14550";
/// If no data arrives for this long, the link counts as "waiting".
pub const LINK_TIMEOUT_US: u64 = 2_000_000;
/// The GCS's MAVLink system id (the usual value for ground stations).
pub const GCS_SYSTEM_ID: u8 = 255;
const GCS_COMPONENT_ID: u8 = 190; // MAV_COMP_ID_MISSIONPLANNER range: generic GCS
/// The GCS HEARTBEAT is sent this often while a transport is open, us
/// (2 Hz: twice the rate the vehicle's 3 s ground-station timeout counts
/// on, see the module notes).
pub const HEARTBEAT_PERIOD_US: u64 = 500_000;
/// Stop motors sends a forced disarm this often while the vehicle still
/// reports armed, us (the first [`STOP_WINDOW_US`]).
pub const STOP_REPEAT_US: u64 = 100_000;
/// Stop motors repeats at [`STOP_REPEAT_US`] for this long, us; then, while
/// no answer comes (a degraded link) and the vehicle is still seen armed,
/// at [`STOP_SLOW_REPEAT_US`] until [`STOP_GIVE_UP_US`].
pub const STOP_WINDOW_US: u64 = 2_000_000;
/// The slower repeat after [`STOP_WINDOW_US`], us.
pub const STOP_SLOW_REPEAT_US: u64 = 500_000;
/// Stop motors gives up repeating after this long, us.
pub const STOP_GIVE_UP_US: u64 = 30_000_000;
/// No new parameter for this long: ask again (list, or the missing ones).
const PARAM_RETRY_US: u64 = 1_500_000;
/// Missing parameters asked for at once.
const PARAM_READ_BATCH: usize = 16;

/// How long a command waits for the vehicle's `COMMAND_ACK` before it is
/// reported as "no answer".
pub const ACK_TIMEOUT_US: u64 = 1_500_000;

/// `COMPONENT_ARM_DISARM` param2 that forces a disarm in the air (the
/// PX4 / ArduPilot convention; Oxipilot takes it as an emergency stop).
pub const FORCE_DISARM_PARAM2: f32 = 21196.0;

/// After the vehicle ACCEPTED a save or a bootloader reboot it may answer
/// once more (DENIED, about 50 ms later, when it armed in between and did
/// not reset); a second answer is matched this long after the first.
pub const SECOND_ACK_WINDOW_US: u64 = 1_000_000;

/// A `LOCAL_POSITION_NED` this recent wins over `GLOBAL_POSITION_INT`.
pub const LOCAL_POSITION_WINS_US: u64 = 1_000_000;

/// STATUSTEXT lines kept for [`TelemetrySource::drain_status`] at most.
const STATUS_QUEUE_MAX: usize = 64;

/// Metres per degree of latitude (and of longitude at the equator), the
/// constant the Oxipilot SITL uses for its GLOBAL_POSITION_INT.
const M_PER_DEG: f64 = 111_320.0;

/// Latitude/longitude in degrees from `*_1e7` integers, or `None` when
/// they carry no fix (0/0, or out of range such as `i32::MAX`).
pub fn fix_deg(lat_1e7: i32, lon_1e7: i32) -> Option<(f64, f64)> {
    if (lat_1e7, lon_1e7) == (0, 0)
        || lat_1e7.unsigned_abs() > 900_000_000
        || lon_1e7.unsigned_abs() > 1_800_000_000
    {
        return None;
    }
    Some((f64::from(lat_1e7) * 1e-7, f64::from(lon_1e7) * 1e-7))
}

/// North/east metres of `fix` from `origin` (both in degrees),
/// equirectangular: well under 1 % off within a few kilometres.
pub fn north_east_m(origin: (f64, f64), fix: (f64, f64)) -> (f32, f32) {
    let north = (fix.0 - origin.0) * M_PER_DEG;
    let mut dlon = fix.1 - origin.1;
    if dlon > 180.0 {
        dlon -= 360.0;
    } else if dlon < -180.0 {
        dlon += 360.0;
    }
    let east = dlon * M_PER_DEG * origin.0.to_radians().cos();
    #[allow(clippy::cast_possible_truncation, reason = "metres near home")]
    (north as f32, east as f32)
}

/// One `ADSB_VEHICLE` as a [`AdsbReport`]: a field only when its flag says
/// valid and it does not carry the message's "no value" number
/// (`INT32_MAX` position or altitude, `UINT16_MAX` heading, `INT16_MAX`
/// climb). Climb counts as valid with `VERTICAL_VELOCITY_VALID` or, for
/// senders that only set the older flag, `VALID_VELOCITY`.
pub fn adsb_report(a: &ADSB_VEHICLE_DATA) -> AdsbReport {
    let has = |f: AdsbFlags| a.flags.contains(f);
    let lat_lon =
        if has(AdsbFlags::ADSB_FLAGS_VALID_COORDS) && a.lat != i32::MAX && a.lon != i32::MAX {
            fix_deg(a.lat, a.lon)
        } else {
            None
        };
    #[allow(clippy::cast_precision_loss, reason = "millimetres of altitude")]
    let alt_m = (has(AdsbFlags::ADSB_FLAGS_VALID_ALTITUDE) && a.altitude != i32::MAX)
        .then_some(a.altitude as f32 * 1e-3);
    let heading_deg = (has(AdsbFlags::ADSB_FLAGS_VALID_HEADING) && a.heading != u16::MAX)
        .then(|| f32::from(a.heading) * 0.01);
    let speed_mps =
        has(AdsbFlags::ADSB_FLAGS_VALID_VELOCITY).then(|| f32::from(a.hor_velocity) * 0.01);
    let climb_ok = has(AdsbFlags::ADSB_FLAGS_VERTICAL_VELOCITY_VALID)
        || has(AdsbFlags::ADSB_FLAGS_VALID_VELOCITY);
    let climb_mps =
        (climb_ok && a.ver_velocity != i16::MAX).then(|| f32::from(a.ver_velocity) * 0.01);
    let raw: [u8; 9] = a.callsign.into();
    let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
    let callsign = String::from_utf8_lossy(&raw[..end]).trim().to_string();
    let callsign =
        (has(AdsbFlags::ADSB_FLAGS_VALID_CALLSIGN) && !callsign.is_empty()).then_some(callsign);
    AdsbReport {
        icao: a.ICAO_address,
        lat_lon,
        alt_m,
        datum: match a.altitude_type {
            AdsbAltitudeType::ADSB_ALTITUDE_TYPE_PRESSURE_QNH => AltDatum::Qnh,
            AdsbAltitudeType::ADSB_ALTITUDE_TYPE_GEOMETRIC => AltDatum::Gnss,
        },
        heading_deg,
        speed_mps,
        climb_mps,
        callsign,
        squawk: has(AdsbFlags::ADSB_FLAGS_VALID_SQUAWK).then_some(a.squawk),
        emitter: a.emitter_type as u8,
        tslc_s: a.tslc,
        simulated: has(AdsbFlags::ADSB_FLAGS_SIMULATED),
    }
}

/// `custom_mode` -> mode (Oxipilot contract; unknown numbers are `None`).
pub fn mode_from_custom(custom_mode: u32) -> Option<FlightMode> {
    match custom_mode {
        0 => Some(FlightMode::Disarmed),
        1 => Some(FlightMode::Manual),
        2 => Some(FlightMode::Stabilize),
        3 => Some(FlightMode::AltHold),
        4 => Some(FlightMode::PositionHold),
        5 => Some(FlightMode::Mission),
        6 => Some(FlightMode::ReturnToLaunch),
        7 => Some(FlightMode::Land),
        8 => Some(FlightMode::SafetyOverride),
        _ => None,
    }
}

/// HEARTBEAT `MAV_TYPE` -> vehicle class. VTOL types are `Other`: the
/// plane pages would be wrong for them and so would the multirotor ones.
pub fn vehicle_class(t: MavType) -> VehicleClass {
    match t {
        MavType::MAV_TYPE_FIXED_WING => VehicleClass::FixedWing,
        MavType::MAV_TYPE_QUADROTOR
        | MavType::MAV_TYPE_COAXIAL
        | MavType::MAV_TYPE_HEXAROTOR
        | MavType::MAV_TYPE_OCTOROTOR
        | MavType::MAV_TYPE_TRICOPTER
        | MavType::MAV_TYPE_DECAROTOR
        | MavType::MAV_TYPE_DODECAROTOR
        | MavType::MAV_TYPE_GENERIC_MULTIROTOR => VehicleClass::Multirotor,
        _ => VehicleClass::Other,
    }
}

/// Mode -> `custom_mode` (Oxipilot contract).
pub fn custom_from_mode(m: FlightMode) -> u32 {
    match m {
        FlightMode::Disarmed => 0,
        FlightMode::Manual => 1,
        FlightMode::Stabilize => 2,
        FlightMode::AltHold => 3,
        FlightMode::PositionHold => 4,
        FlightMode::Mission => 5,
        FlightMode::ReturnToLaunch => 6,
        FlightMode::Land => 7,
        FlightMode::SafetyOverride => 8,
    }
}

/// Maps a `COMMAND_ACK` result; `None` for `IN_PROGRESS` (keep waiting).
pub fn ack_outcome(r: MavResult) -> Option<AckOutcome> {
    Some(match r {
        MavResult::MAV_RESULT_ACCEPTED => AckOutcome::Accepted,
        MavResult::MAV_RESULT_TEMPORARILY_REJECTED => AckOutcome::TemporarilyRejected,
        MavResult::MAV_RESULT_DENIED | MavResult::MAV_RESULT_NOT_IN_CONTROL => AckOutcome::Denied,
        MavResult::MAV_RESULT_FAILED => AckOutcome::Failed,
        MavResult::MAV_RESULT_IN_PROGRESS => return None,
        MavResult::MAV_RESULT_CANCELLED => AckOutcome::Cancelled,
        _ => AckOutcome::Unsupported,
    })
}

/// A command sent and not answered yet.
#[derive(Debug, Clone)]
struct PendingAck {
    id: u32,
    command: MavCmd,
    label: String,
    sent_us: u64,
}

/// Messages only a ground station sends (never the vehicle): another GCS on
/// the same network must not be taken for the vehicle.
fn gcs_only(msg: &MavMessage) -> bool {
    matches!(
        msg,
        MavMessage::COMMAND_LONG(_)
            | MavMessage::COMMAND_INT(_)
            | MavMessage::PARAM_SET(_)
            | MavMessage::PARAM_REQUEST_LIST(_)
            | MavMessage::PARAM_REQUEST_READ(_)
            | MavMessage::LOG_REQUEST_LIST(_)
            | MavMessage::LOG_REQUEST_DATA(_)
            | MavMessage::LOG_REQUEST_END(_)
            | MavMessage::LOG_ERASE(_)
    )
}

/// One component's parameters as it reported them (`PARAM_VALUE`), by
/// index. Indices are per component: the OSD's index 3 is not the
/// autopilot's index 3, so every component has a table of its own.
///
/// Values are kept as the `param_value` float they arrived in. For an
/// integer parameter that is the integer C-cast into the float (Oxipilot,
/// like ArduPilot; not the bytes of the integer), so `1066` arrives as
/// `1066.0` and is sent back the same way.
#[derive(Debug, Clone, Default)]
pub struct ParamTable {
    by_index: BTreeMap<u16, (ParamEntry, MavParamType)>,
    /// Values by index when the list first became complete on this link,
    /// or at the last save the vehicle accepted: what it has stored.
    stored: Option<BTreeMap<u16, f32>>,
}

impl ParamTable {
    fn insert(&mut self, p: &PARAM_VALUE_DATA) {
        let name = p.param_id.to_str().unwrap_or("").to_string();
        let updates = self
            .by_index
            .get(&p.param_index)
            .map_or(0, |(e, _)| e.updates)
            .wrapping_add(1);
        let entry = ParamEntry {
            name,
            value: p.param_value,
            index: p.param_index,
            count: p.param_count,
            updates,
        };
        self.by_index.insert(p.param_index, (entry, p.param_type));
        if self.stored.is_none() && self.complete() {
            self.mark_stored();
        }
    }

    /// The values now are what the vehicle has stored.
    fn mark_stored(&mut self) {
        self.stored = Some(
            self.by_index
                .iter()
                .map(|(&i, (e, _))| (i, e.value))
                .collect(),
        );
    }

    /// (received, total); total is 0 until the first `PARAM_VALUE`.
    pub fn progress(&self) -> (u16, u16) {
        let total = self
            .by_index
            .values()
            .map(|(e, _)| e.count)
            .max()
            .unwrap_or(0);
        let got = self.by_index.keys().filter(|&&i| i < total).count();
        (u16::try_from(got).unwrap_or(u16::MAX), total)
    }

    /// The whole list has arrived.
    pub fn complete(&self) -> bool {
        let (got, total) = self.progress();
        total > 0 && got >= total
    }

    /// Indices not received yet, at most `n`.
    pub fn missing(&self, n: usize) -> Vec<u16> {
        let (_, total) = self.progress();
        (0..total)
            .filter(|i| !self.by_index.contains_key(i))
            .take(n)
            .collect()
    }

    /// The parameters, by index.
    pub fn entries(&self) -> Vec<ParamEntry> {
        self.by_index.values().map(|(e, _)| e.clone()).collect()
    }

    /// Name -> value.
    pub fn by_name(&self) -> BTreeMap<String, f32> {
        self.by_index
            .values()
            .map(|(e, _)| (e.name.clone(), e.value))
            .collect()
    }

    /// The MAVLink type of parameter `name`, if it was reported.
    /// The value of the parameter called `name`, if it arrived.
    pub fn value(&self, name: &str) -> Option<f32> {
        self.by_index
            .values()
            .find(|(e, _)| e.name == name)
            .map(|(e, _)| e.value)
    }

    pub fn param_type(&self, name: &str) -> Option<MavParamType> {
        self.by_index
            .values()
            .find(|(e, _)| e.name == name)
            .map(|(_, t)| *t)
    }

    /// Names whose value differs from the stored one (none before the
    /// list was first complete).
    pub fn unsaved(&self) -> Vec<String> {
        let Some(stored) = &self.stored else {
            return Vec::new();
        };
        self.by_index
            .iter()
            .filter(|(i, (e, _))| {
                stored
                    .get(i)
                    .is_none_or(|v| v.to_bits() != e.value.to_bits())
            })
            .map(|(_, (e, _))| e.name.clone())
            .collect()
    }
}

/// Whether a MAVLink parameter type holds an integer (then only whole
/// numbers are sent; the vehicle would truncate a fraction).
pub fn integer_type(t: MavParamType) -> bool {
    !matches!(
        t,
        MavParamType::MAV_PARAM_TYPE_REAL32 | MavParamType::MAV_PARAM_TYPE_REAL64
    )
}

/// Vehicle state built from the messages. Independent of the network, so
/// it can be tested.
#[derive(Debug, Clone)]
pub struct MavlinkState {
    frame: TelemetryFrame,
    /// Time of the last message from the vehicle (us); `None` before one.
    last_rx_us: Option<u64>,
    /// The vehicle's system/component id (from its first autopilot
    /// HEARTBEAT).
    target: Option<(u8, u8)>,
    events: Vec<Event>,
    /// Parameters per (system, component), each table by index.
    params: BTreeMap<(u8, u8), ParamTable>,
    /// STATUSTEXT kinds (see [`status_key`]) and when each was last seen.
    status_seen: Vec<(String, u64)>,
    /// Messages accepted from the vehicle so far (the UDP source learns
    /// the vehicle's address only from these).
    vehicle_msgs: u64,
    /// Commands waiting for their `COMMAND_ACK`, oldest first.
    acks: Vec<PendingAck>,
    /// When the vehicle last ACCEPTED an arm or disarm command (Stop motors
    /// ends on it).
    arm_disarm_accepted_us: Option<u64>,
    /// Saves and bootloader reboots the vehicle ACCEPTED (`sent_us` = when),
    /// kept for [`SECOND_ACK_WINDOW_US`] in case a second answer follows.
    settled: Vec<PendingAck>,
    /// Answers not handed out yet.
    results: Vec<CommandResult>,
    /// STATUSTEXT lines not handed out yet, oldest first.
    status_queue: Vec<StatusText>,
    /// First GLOBAL_POSITION_INT fix of this session (degrees): the origin
    /// of north/east.
    origin: Option<(f64, f64)>,
    /// `time_boot_ms` of the last GLOBAL_POSITION_INT (restart detection).
    global_boot_ms: Option<u32>,
    /// When LOCAL_POSITION_NED last arrived.
    local_pos_us: Option<u64>,
    /// What the pre-flight checklist is built from.
    preflight: Preflight,
    /// Listing and downloading the vehicle's flight logs.
    logs: LogClient,
    /// Air traffic from `ADSB_VEHICLE`.
    traffic: TrafficTable,
    /// The vehicle's last `COMPONENT_METADATA`.
    metadata: Option<MetadataRef>,
    /// Which board it is and what it runs.
    identity: BoardIdentity,
}

/// Most STATUSTEXT kinds remembered.
const STATUS_KINDS_MAX: usize = 64;
/// A warning or error repeated within this time (since it was last seen)
/// is logged once: the firmware may send the same refusal in a burst, but a
/// second refusal a few seconds later is a new event.
pub const STATUS_REPEAT_ALERT_US: u64 = 2_000_000;
/// Informational lines: Oxipilot firmware rotates its status lines (boot,
/// loop timing, baro, parameters, ports...) every 14 s, so an informational
/// kind seen again within this time is the rotation, not news.
pub const STATUS_REPEAT_INFO_US: u64 = 20_000_000;

/// Kind of a STATUSTEXT line: its text with the digits removed, plus whether
/// it is an error. The rotating status lines carry changing numbers, so the
/// event log compares kinds, not texts; the latest text stays in the frame.
pub fn status_key(severity: u8, text: &str) -> String {
    let mut k: String = text.chars().filter(|c| !c.is_ascii_digit()).collect();
    k.push(if severity <= 3 { '!' } else { '.' });
    k
}

impl Default for MavlinkState {
    fn default() -> Self {
        Self::new()
    }
}

impl MavlinkState {
    /// Empty state.
    pub fn new() -> Self {
        Self {
            frame: TelemetryFrame::grounded("mavlink-udp"),
            last_rx_us: None,
            target: None,
            events: Vec::new(),
            params: BTreeMap::new(),
            status_seen: Vec::new(),
            vehicle_msgs: 0,
            acks: Vec::new(),
            arm_disarm_accepted_us: None,
            settled: Vec::new(),
            results: Vec::new(),
            status_queue: Vec::new(),
            origin: None,
            global_boot_ms: None,
            local_pos_us: None,
            preflight: Preflight::new(),
            logs: LogClient::default(),
            traffic: TrafficTable::new(),
            metadata: None,
            identity: BoardIdentity::default(),
        }
    }

    /// Which board the vehicle is and what it runs, as said so far.
    pub fn board_identity(&self) -> &BoardIdentity {
        &self.identity
    }

    /// The vehicle's last `COMPONENT_METADATA` (general file URI and CRC).
    pub fn component_metadata(&self) -> Option<&MetadataRef> {
        self.metadata.as_ref()
    }

    /// Air traffic received so far.
    pub fn traffic(&self) -> &TrafficTable {
        &self.traffic
    }

    /// The pre-flight tracker (STATUSTEXT, RC, attitude, SYS_STATUS seen).
    pub fn preflight_tracker(&self) -> &Preflight {
        &self.preflight
    }

    /// The vehicle log client.
    pub fn logs(&self) -> &LogClient {
        &self.logs
    }

    /// The vehicle log client, to start, cancel or poll it.
    pub fn logs_mut(&mut self) -> &mut LogClient {
        &mut self.logs
    }

    /// Target vehicle (system, component).
    pub fn target(&self) -> Option<(u8, u8)> {
        self.target
    }

    /// When the vehicle last ACCEPTED an arm or disarm command.
    pub fn arm_disarm_accepted_us(&self) -> Option<u64> {
        self.arm_disarm_accepted_us
    }

    /// When the last vehicle message arrived (`None`: none yet).
    pub fn last_rx_us(&self) -> Option<u64> {
        self.last_rx_us
    }

    /// When the last LOCAL_POSITION_NED with a height arrived.
    pub fn local_position_us(&self) -> Option<u64> {
        self.local_pos_us
    }

    /// STATUSTEXT lines not handed out yet, oldest first.
    pub fn queued_status(&self) -> &[StatusText] {
        &self.status_queue
    }

    /// Messages accepted from the vehicle's own system id so far.
    pub fn vehicle_messages(&self) -> u64 {
        self.vehicle_msgs
    }

    /// Current frame.
    pub fn frame(&self) -> &TelemetryFrame {
        &self.frame
    }

    fn push(&mut self, now_us: u64, kind: EventKind, text: String) {
        self.events.push(Event {
            time_us: now_us,
            kind,
            text,
        });
    }

    /// Whether a STATUSTEXT of this kind is news (and remembers it).
    fn status_is_new(&mut self, now_us: u64, severity: u8, key: String) -> bool {
        let window = if severity <= 4 {
            STATUS_REPEAT_ALERT_US
        } else {
            STATUS_REPEAT_INFO_US
        };
        if let Some((_, seen)) = self.status_seen.iter_mut().find(|(k, _)| *k == key) {
            let new = now_us.saturating_sub(*seen) >= window;
            *seen = now_us;
            return new;
        }
        if self.status_seen.len() >= STATUS_KINDS_MAX
            && let Some(i) = (0..self.status_seen.len()).min_by_key(|&i| self.status_seen[i].1)
        {
            // Forget the kind seen longest ago.
            self.status_seen.swap_remove(i);
        }
        self.status_seen.push((key, now_us));
        true
    }

    /// Waits for the vehicle's answer to a command sent at `now_us`.
    pub fn expect_ack(&mut self, now_us: u64, id: u32, command: MavCmd, label: String) {
        self.acks.push(PendingAck {
            id,
            command,
            label,
            sent_us: now_us,
        });
    }

    fn resolve(&mut self, now_us: u64, p: PendingAck, outcome: AckOutcome) {
        if outcome == AckOutcome::Accepted && p.command == MavCmd::MAV_CMD_PREFLIGHT_STORAGE {
            self.params_stored();
        }
        if outcome == AckOutcome::Accepted
            && matches!(
                p.command,
                MavCmd::MAV_CMD_PREFLIGHT_STORAGE | MavCmd::MAV_CMD_PREFLIGHT_REBOOT_SHUTDOWN
            )
        {
            self.settled.push(PendingAck {
                sent_us: now_us,
                ..p.clone()
            });
        }
        // A held motor test repeats every 250 ms: only its problems are logged.
        let quiet = p.command == MavCmd::MAV_CMD_DO_MOTOR_TEST && outcome == AckOutcome::Accepted;
        if !quiet {
            let (kind, text) = match outcome {
                AckOutcome::Accepted => (EventKind::Link, format!("Vehicle accepted: {}", p.label)),
                AckOutcome::NoAnswer => (
                    EventKind::Rejected,
                    format!("No answer from the vehicle to: {}", p.label),
                ),
                o => (
                    EventKind::Rejected,
                    format!("Vehicle {}: {}", o.describe(), p.label),
                ),
            };
            self.push(now_us, kind, text);
        }
        self.results.push(CommandResult {
            id: p.id,
            command: p.label,
            outcome,
        });
    }

    /// Reports the commands that waited longer than [`ACK_TIMEOUT_US`] as
    /// "no answer".
    pub fn expire_acks(&mut self, now_us: u64) {
        self.settled
            .retain(|p| now_us.saturating_sub(p.sent_us) <= SECOND_ACK_WINDOW_US);
        while let Some(i) = self
            .acks
            .iter()
            .position(|p| now_us.saturating_sub(p.sent_us) > ACK_TIMEOUT_US)
        {
            let p = self.acks.remove(i);
            self.resolve(now_us, p, AckOutcome::NoAnswer);
        }
    }

    /// Takes the answers received or timed out since the last call.
    pub fn drain_results(&mut self) -> Vec<CommandResult> {
        core::mem::take(&mut self.results)
    }

    /// Takes the STATUSTEXT lines received since the last call, oldest first.
    pub fn drain_status(&mut self) -> Vec<StatusText> {
        core::mem::take(&mut self.status_queue)
    }

    /// A `COMMAND_ACK` with no command waiting for it: if it is a second
    /// answer to a save or bootloader reboot the vehicle already accepted,
    /// a refusal is logged and handed out under the same ticket (the
    /// vehicle armed in between and did not reset).
    fn second_answer(&mut self, now_us: u64, command: MavCmd, outcome: AckOutcome) {
        let Some(i) = self.settled.iter().position(|p| {
            p.command == command && now_us.saturating_sub(p.sent_us) <= SECOND_ACK_WINDOW_US
        }) else {
            return;
        };
        let p = self.settled.remove(i);
        if outcome == AckOutcome::Accepted {
            return;
        }
        self.push(
            now_us,
            EventKind::Rejected,
            format!(
                "Vehicle {} after accepting: {} (it armed in between; nothing was reset)",
                outcome.describe(),
                p.label
            ),
        );
        self.results.push(CommandResult {
            id: p.id,
            command: p.label,
            outcome,
        });
    }

    /// Applies one message. Returns whether it came from the vehicle (its
    /// system id, once its autopilot HEARTBEAT named it).
    pub fn apply(&mut self, now_us: u64, header: &MavHeader, msg: &MavMessage) -> bool {
        // Another ground station on the network (its HEARTBEAT, its
        // commands) or a component that is not an autopilot is not the
        // vehicle.
        if let MavMessage::HEARTBEAT(hb) = msg
            && (hb.mavtype == MavType::MAV_TYPE_GCS
                || hb.autopilot == MavAutopilot::MAV_AUTOPILOT_INVALID)
        {
            return false;
        }
        if gcs_only(msg) {
            return false;
        }
        if let MavMessage::ADSB_VEHICLE(a) = msg {
            self.traffic.update(now_us, adsb_report(a));
        }
        if let Some((sys, _)) = self.target
            && header.system_id != sys
        {
            return false;
        }
        self.last_rx_us = Some(now_us);
        let f = &mut self.frame;
        match msg {
            MavMessage::HEARTBEAT(hb) => {
                if self.target.is_none() {
                    self.target = Some((header.system_id, header.component_id));
                    self.events.push(Event {
                        time_us: now_us,
                        kind: EventKind::Link,
                        text: format!(
                            "Vehicle found: system {}, component {}",
                            header.system_id, header.component_id
                        ),
                    });
                }
                let class = vehicle_class(hb.mavtype);
                self.frame.mav_type = hb.mavtype as u8;
                if class != self.frame.vehicle {
                    self.frame.vehicle = class;
                    self.frame.modes = class.modes();
                    self.events.push(Event {
                        time_us: now_us,
                        kind: EventKind::Link,
                        text: format!(
                            "Vehicle type: {} (MAV_TYPE {})",
                            class.label(),
                            hb.mavtype as u8
                        ),
                    });
                }
                let f = &mut self.frame;
                let armed = hb
                    .base_mode
                    .contains(MavModeFlag::MAV_MODE_FLAG_SAFETY_ARMED);
                if armed != f.armed {
                    f.armed = armed;
                    let t = if armed { "Armed" } else { "Disarmed" };
                    self.push(now_us, EventKind::Arming, t.into());
                    if armed {
                        self.logs.on_armed();
                    }
                }
                let critical = hb.system_status == MavState::MAV_STATE_CRITICAL;
                if critical != self.frame.vehicle_critical {
                    self.frame.vehicle_critical = critical;
                    if critical {
                        self.push(
                            now_us,
                            EventKind::Failsafe,
                            "Vehicle reports CRITICAL state".into(),
                        );
                    }
                }
                let m = mode_from_custom(hb.custom_mode);
                self.frame.reported.mode = m.is_some();
                if let Some(m) = m
                    && m != self.frame.mode
                {
                    self.frame.mode = m;
                    self.push(
                        now_us,
                        EventKind::ModeChange,
                        format!("Mode: {}", m.label()),
                    );
                }
            }
            MavMessage::COMMAND_ACK(ack) => match ack_outcome(ack.result) {
                Some(outcome) => {
                    if ack.command == MavCmd::MAV_CMD_COMPONENT_ARM_DISARM
                        && outcome == AckOutcome::Accepted
                    {
                        self.arm_disarm_accepted_us = Some(now_us);
                    }
                    if let Some(i) = self.acks.iter().position(|p| p.command == ack.command) {
                        let p = self.acks.remove(i);
                        self.resolve(now_us, p, outcome);
                    } else {
                        self.second_answer(now_us, ack.command, outcome);
                    }
                }
                None => {
                    // IN_PROGRESS: the vehicle is working on it.
                    if let Some(p) = self.acks.iter_mut().find(|p| p.command == ack.command) {
                        p.sent_us = now_us;
                    }
                }
            },
            MavMessage::ATTITUDE(a) => {
                f.roll_rad = a.roll;
                f.pitch_rad = a.pitch;
                f.yaw_rad = a.yaw;
                f.rate_rps = [a.rollspeed, a.pitchspeed, a.yawspeed];
                f.attitude_us = now_us;
                self.preflight.attitude(now_us, a.roll, a.pitch);
            }
            MavMessage::LOCAL_POSITION_NED(p) => {
                // Height is `-z`. NaN x/y mean no horizontal fix: they are
                // never copied (north/east stay 0 and are not reported). A
                // NaN z is no height at all: the message is ignored.
                if p.z.is_finite() {
                    let horizontal = p.x.is_finite() && p.y.is_finite();
                    let finite = |v: f32| if v.is_finite() { v } else { 0.0 };
                    f.pos_ned_m = if horizontal {
                        [p.x, p.y, p.z]
                    } else {
                        [0.0, 0.0, p.z]
                    };
                    f.vel_ned_mps = [finite(p.vx), finite(p.vy), finite(p.vz)];
                    f.reported.position = true;
                    f.reported.horizontal = horizontal;
                    self.local_pos_us = Some(now_us);
                }
            }
            MavMessage::GLOBAL_POSITION_INT(g) => {
                let local = self
                    .local_pos_us
                    .is_some_and(|t| now_us.saturating_sub(t) <= LOCAL_POSITION_WINS_US);
                // A restarted vehicle counts its boot time from zero again
                // (and may stand somewhere else): its next fix is the origin.
                if self
                    .global_boot_ms
                    .is_some_and(|t| g.time_boot_ms.saturating_add(1_000) < t)
                {
                    self.origin = None;
                    self.traffic.clear_own();
                    f.reported.global = false;
                    if !f.reported.home_from_vehicle {
                        f.reported.home = false;
                    }
                    if !local {
                        f.reported.position = false;
                        f.reported.horizontal = false;
                    }
                }
                self.global_boot_ms = Some(g.time_boot_ms);
                // Latitude/longitude for the map, whichever source gives
                // north/east.
                if let Some(fix) = fix_deg(g.lat, g.lon) {
                    #[allow(clippy::cast_precision_loss, reason = "millimetres of altitude")]
                    self.traffic.set_own(OwnShip {
                        lat_lon: fix,
                        alt_msl_m: (g.alt != i32::MAX).then_some(g.alt as f32 * 1e-3),
                        vel_ne_mps: [f32::from(g.vx) * 0.01, f32::from(g.vy) * 0.01],
                    });
                    f.lat_1e7 = g.lat;
                    f.lon_1e7 = g.lon;
                    f.reported.global = true;
                    if !f.reported.home {
                        f.home_lat_1e7 = g.lat;
                        f.home_lon_1e7 = g.lon;
                        f.reported.home = true;
                    }
                }
                if let (false, Some(fix)) = (local, fix_deg(g.lat, g.lon)) {
                    let origin = *self.origin.get_or_insert(fix);
                    let (north, east) = north_east_m(origin, fix);
                    #[allow(clippy::cast_precision_loss, reason = "millimetres of height")]
                    let down = -(g.relative_alt as f32) * 1e-3;
                    f.pos_ned_m = [north, east, down];
                    f.vel_ned_mps = [
                        f32::from(g.vx) * 0.01,
                        f32::from(g.vy) * 0.01,
                        f32::from(g.vz) * 0.01,
                    ];
                    f.reported.position = true;
                    f.reported.horizontal = true;
                }
            }
            MavMessage::HOME_POSITION(h) => {
                if fix_deg(h.latitude, h.longitude).is_some() {
                    f.home_lat_1e7 = h.latitude;
                    f.home_lon_1e7 = h.longitude;
                    f.reported.home = true;
                    f.reported.home_from_vehicle = true;
                }
            }
            MavMessage::SERVO_OUTPUT_RAW(o) => {
                f.motor_out = [
                    o.servo1_raw,
                    o.servo2_raw,
                    o.servo3_raw,
                    o.servo4_raw,
                    o.servo5_raw,
                    o.servo6_raw,
                    o.servo7_raw,
                    o.servo8_raw,
                ];
            }
            MavMessage::RC_CHANNELS(r) => {
                f.reported.rc = true;
                f.rc_channels = [
                    r.chan1_raw,
                    r.chan2_raw,
                    r.chan3_raw,
                    r.chan4_raw,
                    r.chan5_raw,
                    r.chan6_raw,
                    r.chan7_raw,
                    r.chan8_raw,
                    r.chan9_raw,
                    r.chan10_raw,
                    r.chan11_raw,
                    r.chan12_raw,
                    r.chan13_raw,
                    r.chan14_raw,
                    r.chan15_raw,
                    r.chan16_raw,
                ];
                f.rc_count = r.chancount;
                // MAVLink rssi is 0..=254 (255 unknown); shown as percent.
                f.rc_lq_pct = if r.rssi == 255 {
                    255
                } else {
                    u8::try_from(u16::from(r.rssi) * 100 / 254).unwrap_or(100)
                };
                self.preflight
                    .rc(now_us, f.rc_channels, r.chancount, r.rssi);
            }
            MavMessage::SYS_STATUS(s) => {
                if s.voltage_battery != u16::MAX {
                    f.battery_v = f32::from(s.voltage_battery) * 1e-3;
                    f.reported.battery = true;
                }
                // -1: the vehicle does not know its remaining charge.
                f.reported.battery_pct = f.reported.battery && s.battery_remaining >= 0;
                f.battery_pct = if f.reported.battery_pct {
                    f32::from(s.battery_remaining.min(100))
                } else {
                    0.0
                };
                f.sensors = SensorBits {
                    present: s.onboard_control_sensors_present.bits(),
                    enabled: s.onboard_control_sensors_enabled.bits(),
                    health: s.onboard_control_sensors_health.bits(),
                };
                f.sensors_us = now_us;
                f.reported.sensors = true;
                self.preflight.sys_status(
                    now_us,
                    s.onboard_control_sensors_present.bits(),
                    s.onboard_control_sensors_enabled.bits(),
                    s.onboard_control_sensors_health.bits(),
                    s.voltage_battery,
                    s.battery_remaining,
                );
            }
            MavMessage::STATUSTEXT(st) => {
                let mut text = [0u8; 50];
                let raw: [u8; 50] = st.text.into();
                text.copy_from_slice(&raw);
                self.frame.status_text = text;
                let end = text.iter().position(|&b| b == 0).unwrap_or(50);
                let msg = String::from_utf8_lossy(&text[..end]).into_owned();
                let sev = st.severity as u8;
                self.preflight.status(now_us, &msg);
                self.logs.on_status_text(&msg);
                self.identity.on_status_text(&msg);
                if self.status_queue.len() >= STATUS_QUEUE_MAX {
                    self.status_queue.remove(0);
                }
                self.status_queue.push(StatusText {
                    time_us: now_us,
                    severity: sev,
                    text: msg.clone(),
                });
                // Repeats of a kind are logged once (see `status_is_new`).
                if self.status_is_new(now_us, sev, status_key(sev, &msg)) {
                    let kind = if sev <= 3 {
                        EventKind::Failsafe
                    } else {
                        EventKind::Link
                    };
                    self.push(now_us, kind, format!("Vehicle: {msg}"));
                }
            }
            MavMessage::PARAM_VALUE(p) => {
                // Kept per sending component: the OSD settings (component
                // 157) have indices of their own.
                self.params
                    .entry((header.system_id, header.component_id))
                    .or_default()
                    .insert(p);
            }
            MavMessage::GPS_RAW_INT(g) => {
                f.reported.gnss = true;
                f.gnss_sats = if g.satellites_visible == u8::MAX {
                    0
                } else {
                    g.satellites_visible
                };
            }
            MavMessage::COMPONENT_METADATA(m) => {
                let raw: [u8; 100] = m.uri.into();
                let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
                let r = MetadataRef {
                    file_crc: m.file_crc,
                    uri: String::from_utf8_lossy(&raw[..end]).into_owned(),
                    time_boot_ms: m.time_boot_ms,
                };
                if self.metadata.as_ref() != Some(&r) {
                    self.push(
                        now_us,
                        EventKind::Link,
                        format!(
                            "Vehicle metadata: {} (CRC {:08x})",
                            if r.uri.is_empty() { "no URI" } else { &r.uri },
                            r.file_crc
                        ),
                    );
                }
                self.metadata = Some(r);
            }
            MavMessage::AUTOPILOT_VERSION(v) => {
                // Only the autopilot's own (a camera or gimbal answers too).
                if self
                    .target
                    .is_none_or(|t| t == (header.system_id, header.component_id))
                {
                    let custom: [u8; 8] = v.flight_custom_version;
                    let changed = self.identity.on_autopilot_version(
                        v.flight_sw_version,
                        custom,
                        v.uid,
                        v.vendor_id,
                        v.product_id,
                        v.board_version,
                    );
                    if changed {
                        let i = &self.identity;
                        self.push(
                            now_us,
                            EventKind::Link,
                            format!(
                                "Vehicle firmware: Oxipilot {}{}",
                                i.version.as_deref().unwrap_or("?"),
                                i.commit
                                    .as_deref()
                                    .map(|c| format!(" ({c})"))
                                    .unwrap_or_default()
                            ),
                        );
                    }
                }
            }
            MavMessage::LOG_ENTRY(e) => self.logs.on_entry(now_us, e),
            MavMessage::LOG_DATA(d) => self.logs.on_data(now_us, d),
            _ => {}
        }
        if self.target.is_some() {
            self.vehicle_msgs += 1;
            true
        } else {
            false
        }
    }

    /// Applies all MAVLink frames in one UDP datagram; returns the number of
    /// messages decoded. Corrupt data is skipped silently.
    pub fn apply_datagram(&mut self, now_us: u64, bytes: &[u8]) -> usize {
        self.apply_datagram_with(now_us, bytes, |_, _| {})
    }

    /// Like [`apply_datagram`](Self::apply_datagram), also handing every
    /// decoded message to `sink` (the GCS log).
    pub fn apply_datagram_with(
        &mut self,
        now_us: u64,
        bytes: &[u8],
        mut sink: impl FnMut(&MavHeader, &MavMessage),
    ) -> usize {
        let mut reader = MavlinkReader::new(bytes);
        let mut n = 0;
        // The reader skips bytes whose CRC does not match and looks for the next
        // valid frame; when the data ends it returns an I/O error (EOF). A
        // message that cannot be decoded (not in this dialect) is skipped.
        // Upper bound against an endless loop.
        for _ in 0..bytes.len() {
            match reader.read_any_message::<MavMessage>() {
                Ok((h, m)) => {
                    sink(&h, &m);
                    self.apply(now_us, &h, &m);
                    n += 1;
                }
                Err(mavlink::error::MessageReadError::Io(_)) => break,
                Err(_) => continue,
            }
        }
        n
    }

    /// Applies the frames completed by `bytes`, a piece of a byte stream
    /// (serial port): a frame split across reads is finished from `rx`,
    /// which keeps the unfinished tail for the next call. Returns the
    /// number of messages decoded.
    pub fn apply_stream_with(
        &mut self,
        now_us: u64,
        rx: &mut FrameBuffer,
        bytes: &[u8],
        mut sink: impl FnMut(&MavHeader, &MavMessage),
    ) -> usize {
        let mut n = 0;
        rx.feed(bytes, |frame| {
            let mut reader = MavlinkReader::new(frame);
            match reader.read_any_message::<MavMessage>() {
                Ok((h, m)) => {
                    sink(&h, &m);
                    self.apply(now_us, &h, &m);
                    n += 1;
                    true
                }
                // No CRC-valid frame here: a start byte inside other data.
                Err(mavlink::error::MessageReadError::Io(_)) => false,
                // A valid frame this dialect cannot decode: skip it whole.
                Err(_) => true,
            }
        });
        n
    }

    /// Link state at `now_us`.
    pub fn link_state(&self, now_us: u64) -> LinkState {
        match self.last_rx_us {
            Some(t) if now_us.saturating_sub(t) <= LINK_TIMEOUT_US => LinkState::Connected,
            _ => LinkState::Waiting,
        }
    }
}

impl MavlinkState {
    /// Takes the queued events (tests; sources drain them in `drain_events`).
    pub fn drain_events_for_test(&mut self) -> Vec<Event> {
        core::mem::take(&mut self.events)
    }

    /// Who the autopilot's table belongs to: the vehicle named by its
    /// HEARTBEAT, or before that system 1, component 1 (the usual
    /// autopilot, so a list that arrives first is not lost).
    fn autopilot_key(&self) -> (u8, u8) {
        self.target.unwrap_or((1, 1))
    }

    /// The autopilot's parameter table (`None` before any of it arrived).
    pub fn param_table(&self) -> Option<&ParamTable> {
        self.params.get(&self.autopilot_key())
    }

    /// The parameter table of `component` of the vehicle's system (`None`
    /// before any of it arrived).
    pub fn component_table(&self, component: u8) -> Option<&ParamTable> {
        self.params.get(&(self.autopilot_key().0, component))
    }

    /// (received, total) of the autopilot's parameter list; total is 0
    /// until the first `PARAM_VALUE`.
    pub fn param_progress(&self) -> (u16, u16) {
        self.param_table().map_or((0, 0), ParamTable::progress)
    }

    /// Drops the parameters received so far, of every component (the link
    /// was lost).
    pub fn forget_params(&mut self) {
        self.params.clear();
    }

    /// The vehicle stored its parameters (an accepted
    /// `MAV_CMD_PREFLIGHT_STORAGE`): every component's values now are the
    /// stored ones (Oxipilot saves the OSD table with the core's).
    fn params_stored(&mut self) {
        for t in self.params.values_mut() {
            t.mark_stored();
        }
    }

    /// The link was lost: the vehicle may come back restarted, so what the
    /// checklist knew is dropped and a log transfer stops.
    pub fn link_lost(&mut self) {
        // What it said stays shown; it is asked again on return (the
        // board may come back with new firmware).
        self.identity.answered = false;
        self.preflight.clear();
        self.traffic.clear_own();
        self.logs.on_link_lost();
    }

    /// The parameters by name, only once the whole list has arrived.
    pub fn params_by_name(&self) -> Option<BTreeMap<String, f32>> {
        self.params_complete()
            .then(|| self.param_table().map(ParamTable::by_name))
            .flatten()
    }

    /// The autopilot's whole list has arrived.
    pub fn params_complete(&self) -> bool {
        self.param_table().is_some_and(ParamTable::complete)
    }

    /// The autopilot's indices not received yet, at most `n`.
    pub fn missing_params(&self, n: usize) -> Vec<u16> {
        self.param_table().map_or_else(Vec::new, |t| t.missing(n))
    }

    /// The autopilot's parameters received so far, by index.
    pub fn params(&self) -> Vec<ParamEntry> {
        self.param_table()
            .map_or_else(Vec::new, ParamTable::entries)
    }

    fn param_type(&self, name: &str) -> MavParamType {
        self.param_table()
            .and_then(|t| t.param_type(name))
            .unwrap_or(MavParamType::MAV_PARAM_TYPE_REAL32)
    }
}

/// `BAT_CELLS` as a cell count: 1..=12, else 0 (not set).
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "checked to be in 1..=12 first"
)]
pub fn battery_cells(v: f32) -> u8 {
    if v.is_finite() && (1.0..=12.0).contains(&v) {
        v.round() as u8
    } else {
        0
    }
}

/// Reassembles MAVLink frames from a byte stream whose reads can end in the
/// middle of a frame (a serial port): the unfinished tail is kept for the
/// next read instead of being dropped.
#[derive(Debug, Default, Clone)]
pub struct FrameBuffer {
    buf: Vec<u8>,
}

const STX_V1: u8 = 0xFE;
const STX_V2: u8 = 0xFD;
/// Bytes kept at most; a MAVLink frame is at most 280 bytes.
const FRAME_BUFFER_MAX: usize = 4096;

/// Length of the frame starting at `b[0]` (a start byte), or `None` while
/// its header is not complete.
fn frame_len(b: &[u8]) -> Option<usize> {
    match *b.first()? {
        STX_V2 => {
            let len = usize::from(*b.get(1)?);
            let signed = *b.get(2)? & 0x01 != 0;
            Some(10 + len + 2 + if signed { 13 } else { 0 })
        }
        STX_V1 => Some(6 + usize::from(*b.get(1)?) + 2),
        _ => None,
    }
}

impl FrameBuffer {
    /// Bytes waiting for the rest of their frame.
    pub fn pending(&self) -> usize {
        self.buf.len()
    }

    /// Drops what is kept (the port was reopened).
    pub fn clear(&mut self) {
        self.buf.clear();
    }

    /// Appends `bytes` and hands every complete candidate frame to `frame`,
    /// which says whether it was a real frame. If not, the search goes on
    /// from the byte after its start byte.
    pub fn feed(&mut self, bytes: &[u8], mut frame: impl FnMut(&[u8]) -> bool) {
        self.buf.extend_from_slice(bytes);
        let mut start = 0;
        loop {
            let Some(off) = self.buf[start..]
                .iter()
                .position(|&b| b == STX_V1 || b == STX_V2)
            else {
                start = self.buf.len();
                break;
            };
            start += off;
            let rest = &self.buf[start..];
            let Some(len) = frame_len(rest) else { break };
            if rest.len() < len {
                // Either the frame is still arriving, or this start byte
                // was noise with a large length: a complete, valid frame
                // after it proves the latter, so the wait does not stall.
                let later = (start + 1..self.buf.len()).find_map(|j| {
                    let r = &self.buf[j..];
                    let l = frame_len(r)?;
                    (r.len() >= l && frame(&r[..l])).then_some(j + l)
                });
                match later {
                    Some(end) => {
                        start = end;
                        continue;
                    }
                    None => break,
                }
            }
            if frame(&rest[..len]) {
                start += len;
            } else {
                start += 1;
            }
        }
        self.buf.drain(..start);
        if self.buf.len() > FRAME_BUFFER_MAX {
            self.buf.clear();
        }
    }
}

/// `MAV_CMD_DO_SET_MODE` with an Oxipilot custom mode.
pub fn mode_command(target: (u8, u8), m: FlightMode) -> MavMessage {
    #[allow(clippy::cast_precision_loss, reason = "small mode numbers")]
    let custom = custom_from_mode(m) as f32;
    MavMessage::COMMAND_LONG(COMMAND_LONG_DATA {
        param1: 1.0, // MAV_MODE_FLAG_CUSTOM_MODE_ENABLED
        param2: custom,
        command: MavCmd::MAV_CMD_DO_SET_MODE,
        target_system: target.0,
        target_component: target.1,
        ..COMMAND_LONG_DATA::DEFAULT
    })
}

/// `MAV_CMD_PREFLIGHT_REBOOT_SHUTDOWN` param1 that restarts into OxiBoot
/// and stays there on USB DFU (MAVLink: "reboot and keep it in the
/// bootloader").
pub const REBOOT_OXIBOOT_PARAM1: f32 = 3.0;
/// `MAV_CMD_PREFLIGHT_REBOOT_SHUTDOWN` param1 that restarts into the chip's
/// ROM loader (Oxipilot's value, not a MAVLink one; ADR-0042).
pub const REBOOT_ROM_LOADER_PARAM1: f32 = 97.0;

/// `MAV_CMD_PREFLIGHT_REBOOT_SHUTDOWN` with param1 = 3: restart into
/// OxiBoot and stay on USB DFU (firmware update).
pub fn reboot_to_oxiboot(target: (u8, u8)) -> MavMessage {
    reboot_command(target, REBOOT_OXIBOOT_PARAM1)
}

/// `MAV_CMD_PREFLIGHT_REBOOT_SHUTDOWN` with param1 = 97: restart into the
/// chip's ROM loader (OxiBoot's install and recovery).
pub fn reboot_to_rom_loader(target: (u8, u8)) -> MavMessage {
    reboot_command(target, REBOOT_ROM_LOADER_PARAM1)
}

/// `MAV_CMD_PREFLIGHT_REBOOT_SHUTDOWN` with param1 = 1: a plain restart.
pub fn reboot(target: (u8, u8)) -> MavMessage {
    reboot_command(target, 1.0)
}

fn reboot_command(target: (u8, u8), param1: f32) -> MavMessage {
    MavMessage::COMMAND_LONG(COMMAND_LONG_DATA {
        param1,
        command: MavCmd::MAV_CMD_PREFLIGHT_REBOOT_SHUTDOWN,
        target_system: target.0,
        target_component: target.1,
        ..COMMAND_LONG_DATA::DEFAULT
    })
}

/// Serial ports present on this computer, in natural order (COM3 before
/// COM10), for the connection picker.
pub fn serial_ports() -> Vec<String> {
    let names = serial2::SerialPort::available_ports()
        .unwrap_or_default()
        .into_iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    sort_ports(names)
}

/// Sorts port names by their text, then by their trailing number.
pub fn sort_ports(mut names: Vec<String>) -> Vec<String> {
    let key = |s: &String| {
        let digits = s.len() - s.trim_end_matches(|c: char| c.is_ascii_digit()).len();
        let (head, num) = s.split_at(s.len() - digits);
        (head.to_string(), num.parse::<u32>().unwrap_or(0))
    };
    names.sort_by_key(key);
    names.dedup();
    names
}

/// PARAM_REQUEST_READ for one parameter by index.
pub fn param_read(system: u8, component: u8, index: u16) -> MavMessage {
    MavMessage::PARAM_REQUEST_READ(PARAM_REQUEST_READ_DATA {
        param_index: i16::try_from(index).unwrap_or(-1),
        target_system: system,
        target_component: component,
        param_id: "".into(),
    })
}

/// COMMAND_LONG that stores the parameters in the vehicle's flash.
pub fn save_params(target: (u8, u8)) -> MavMessage {
    MavMessage::COMMAND_LONG(COMMAND_LONG_DATA {
        param1: 1.0,
        command: MavCmd::MAV_CMD_PREFLIGHT_STORAGE,
        target_system: target.0,
        target_component: target.1,
        ..COMMAND_LONG_DATA::DEFAULT
    })
}

/// COMMAND_LONG that starts a gyro calibration (param1 1).
pub fn calibrate_gyro(target: (u8, u8)) -> MavMessage {
    MavMessage::COMMAND_LONG(COMMAND_LONG_DATA {
        param1: 1.0,
        command: MavCmd::MAV_CMD_PREFLIGHT_CALIBRATION,
        target_system: target.0,
        target_component: target.1,
        ..COMMAND_LONG_DATA::DEFAULT
    })
}

/// COMMAND_LONG that starts the six-side accelerometer calibration
/// (param5 1).
pub fn calibrate_accel(target: (u8, u8)) -> MavMessage {
    MavMessage::COMMAND_LONG(COMMAND_LONG_DATA {
        param5: 1.0,
        command: MavCmd::MAV_CMD_PREFLIGHT_CALIBRATION,
        target_system: target.0,
        target_component: target.1,
        ..COMMAND_LONG_DATA::DEFAULT
    })
}

/// `MAV_CMD_DO_MOTOR_TEST`: output in board order (param6 = 2), throttle in
/// percent (param2 = 0).
pub fn motor_test(target: (u8, u8), output: u8, percent: f32, timeout_s: f32) -> MavMessage {
    MavMessage::COMMAND_LONG(COMMAND_LONG_DATA {
        param1: f32::from(output),
        param2: 0.0,
        param3: percent,
        param4: timeout_s,
        param5: 1.0,
        param6: 2.0,
        command: MavCmd::MAV_CMD_DO_MOTOR_TEST,
        target_system: target.0,
        target_component: target.1,
        ..COMMAND_LONG_DATA::DEFAULT
    })
}

/// Asks for `AUTOPILOT_VERSION`: `MAV_CMD_REQUEST_MESSAGE` param1 148, or
/// on every other try the older `MAV_CMD_REQUEST_AUTOPILOT_CAPABILITIES`
/// (Oxipilot answers both; the older command is kept for that).
#[allow(deprecated)]
pub fn request_autopilot_version(target: (u8, u8), older: bool) -> MavMessage {
    MavMessage::COMMAND_LONG(COMMAND_LONG_DATA {
        param1: if older { 1.0 } else { 148.0 },
        command: if older {
            MavCmd::MAV_CMD_REQUEST_AUTOPILOT_CAPABILITIES
        } else {
            MavCmd::MAV_CMD_REQUEST_MESSAGE
        },
        target_system: target.0,
        target_component: target.1,
        ..COMMAND_LONG_DATA::DEFAULT
    })
}

/// How often `AUTOPILOT_VERSION` is asked for until it comes.
pub const VERSION_RETRY_US: u64 = 1_500_000;
/// How many times per link (older firmware never answers).
pub const VERSION_TRIES: u8 = 6;

/// `MAV_CMD_REQUEST_MESSAGE` for `COMPONENT_METADATA` (param1 397).
pub fn request_component_metadata(target: (u8, u8)) -> MavMessage {
    MavMessage::COMMAND_LONG(COMMAND_LONG_DATA {
        param1: 397.0,
        command: MavCmd::MAV_CMD_REQUEST_MESSAGE,
        target_system: target.0,
        target_component: target.1,
        ..COMMAND_LONG_DATA::DEFAULT
    })
}

/// COMMAND_LONG message for arm/disarm.
pub fn arm_command(target: (u8, u8), arm: bool) -> MavMessage {
    MavMessage::COMMAND_LONG(COMMAND_LONG_DATA {
        param1: if arm { 1.0 } else { 0.0 },
        command: MavCmd::MAV_CMD_COMPONENT_ARM_DISARM,
        target_system: target.0,
        target_component: target.1,
        ..COMMAND_LONG_DATA::DEFAULT
    })
}

/// COMMAND_LONG that disarms even in the air (param1 0, param2
/// [`FORCE_DISARM_PARAM2`]): the motors stop at once.
pub fn force_disarm_command(target: (u8, u8)) -> MavMessage {
    MavMessage::COMMAND_LONG(COMMAND_LONG_DATA {
        param1: 0.0,
        param2: FORCE_DISARM_PARAM2,
        command: MavCmd::MAV_CMD_COMPONENT_ARM_DISARM,
        target_system: target.0,
        target_component: target.1,
        ..COMMAND_LONG_DATA::DEFAULT
    })
}

/// `MAV_CMD_NAV_TAKEOFF`: param7 the height above the ground the vehicle
/// stands on, m (a relative take-off, as ArduPilot and PX4 ground stations
/// send it); params 1..6 are unused by Oxipilot and sent as 0.
pub fn takeoff_command(target: (u8, u8), height_m: f32) -> MavMessage {
    MavMessage::COMMAND_LONG(COMMAND_LONG_DATA {
        param7: height_m,
        command: MavCmd::MAV_CMD_NAV_TAKEOFF,
        target_system: target.0,
        target_component: target.1,
        ..COMMAND_LONG_DATA::DEFAULT
    })
}

/// `MAV_CMD_NAV_LAND`: land where it is (the position parameters 0).
pub fn land_command(target: (u8, u8)) -> MavMessage {
    MavMessage::COMMAND_LONG(COMMAND_LONG_DATA {
        command: MavCmd::MAV_CMD_NAV_LAND,
        target_system: target.0,
        target_component: target.1,
        ..COMMAND_LONG_DATA::DEFAULT
    })
}

/// The GCS HEARTBEAT.
pub fn gcs_heartbeat() -> MavMessage {
    MavMessage::HEARTBEAT(HEARTBEAT_DATA {
        custom_mode: 0,
        mavtype: MavType::MAV_TYPE_GCS,
        autopilot: MavAutopilot::MAV_AUTOPILOT_INVALID,
        base_mode: MavModeFlag::empty(),
        system_status: MavState::MAV_STATE_ACTIVE,
        mavlink_version: 3,
    })
}

/// Encodes the message into a MAVLink 2 frame.
pub fn encode(seq: u8, msg: &MavMessage) -> Vec<u8> {
    let mut out = Vec::with_capacity(64);
    let header = MavHeader {
        system_id: GCS_SYSTEM_ID,
        component_id: GCS_COMPONENT_ID,
        sequence: seq,
    };
    // Writing to a Vec cannot fail.
    let _ = mavlink::write_v2_msg(&mut out, header, msg);
    out
}

/// How MAVLink bytes reach the vehicle.
enum Transport {
    /// UDP (SITL, telemetry radios with UDP bridges); replies go to the
    /// address the vehicle last sent from.
    Udp {
        socket: UdpSocket,
        peer: Option<SocketAddr>,
    },
    /// USB virtual COM port or serial radio (Oxipilot firmware on a board).
    /// A USB port disappears when the board restarts (saving parameters,
    /// new firmware, a watchdog reset) and comes back as a new device: the
    /// old handle is dead, so the port is opened again by name.
    Serial {
        /// The open port with its reader and writer threads (`None` while
        /// the port is gone). The step never reads, writes or closes the
        /// port itself: any of those can block for seconds.
        port: Option<PortLink>,
        name: String,
        /// When the port was last (re)opened or tried, source time.
        tried_us: u64,
        /// Bytes of a frame not complete yet (reads end anywhere).
        rx: FrameBuffer,
        /// Closes and reopens the port off the hub lock; the step only
        /// polls it.
        opener: PortOpener<serial2::SerialPort>,
        /// A link whose port failed, waiting to be closed by the opener.
        closing: Option<PortLink>,
    },
    /// MAVLink in a CRTP tunnel (port 10, channel 0) over a BLE carrier:
    /// the Bluetooth link (`crtp_tunnel`, `ble_link`). Serviced on every
    /// step: what arrived is read first, what is due is written last.
    Tunnel {
        link: Box<CarrierLink>,
        /// The tunnelled stream, reassembled into frames.
        rx: FrameBuffer,
        /// The tunnel reported silence (no packet for 1 s).
        silent: bool,
    },
}

/// While there is no vehicle data on a serial source, the port is closed
/// and opened again this often.
const SERIAL_REOPEN_US: u64 = 1_000_000;

/// How long the port's reader waits for data before it looks whether it
/// is to stop (it runs on its own thread).
const SERIAL_READ_TIMEOUT: Duration = Duration::from_millis(50);
/// How long one write may wait for the port; the frame is dropped then.
/// (A Bluetooth serial port's driver may hold a write longer than this:
/// only the writer thread waits.)
const SERIAL_WRITE_TIMEOUT: Duration = Duration::from_millis(500);

fn open_port(name: &str) -> std::io::Result<serial2::SerialPort> {
    let mut p = serial2::SerialPort::open(name, 115_200)?;
    p.set_read_timeout(SERIAL_READ_TIMEOUT)?;
    p.set_write_timeout(SERIAL_WRITE_TIMEOUT)?;
    // USB CDC devices often send only after the host raises DTR.
    let _ = p.set_dtr(true);
    Ok(p)
}

/// MAVLink telemetry source over UDP or a serial port.
pub struct MavlinkSource {
    transport: Transport,
    state: MavlinkState,
    time_us: u64,
    last_hb_us: Option<u64>,
    seq: u8,
    last_link: LinkState,
    /// GCS log of this connection (`None` if it could not be opened).
    rec: Option<crate::recorder::Recorder>,
    /// Parameter download: time of the last request or progress, and how
    /// many had arrived then (`None`: not started).
    param_sync: Option<(u64, u16)>,
    /// Ticket of the command just sent (see `take_ticket`).
    ticket: Option<u32>,
    /// Next ticket number.
    next_ticket: u32,
    /// Stop motors: forced disarms repeat until this source time, or
    /// until the vehicle reports disarmed (`None`: not running).
    stop_until_us: Option<u64>,
    /// Stop motors has logged that it went over to the slow repeat.
    stop_slow: bool,
    /// When Stop motors was pressed.
    stop_from_us: u64,
    /// When Stop motors last sent a forced disarm.
    stop_sent_us: u64,
    /// Other components whose parameter list was asked for, kept complete
    /// like the autopilot's (component id -> download state).
    followed: BTreeMap<u8, Follow>,
    /// `AUTOPILOT_VERSION` asked for on this link: when last, how often.
    version_ask: Option<(u64, u8)>,
}

/// List requests sent to a component that never answered before it counts
/// as not answering ([`ComponentState::NoAnswer`]); asking again starts
/// over.
pub const COMPONENT_LIST_TRIES: u8 = 3;

/// Download of another component's parameter list.
#[derive(Debug, Clone, Copy, Default)]
struct Follow {
    /// As `MavlinkSource::param_sync`.
    sync: Option<(u64, u16)>,
    /// List requests sent while nothing had arrived.
    lists: u8,
}

/// What to ask a component for next.
enum ParamAsk {
    /// The whole list.
    List,
    /// These indices.
    Read(Vec<u16>),
}

/// The download step shared by every component: nothing while the list is
/// complete or arrivals are recent; otherwise the whole list the first
/// time (or when nothing is known to be missing), else the missing indices.
fn param_ask(
    sync: &mut Option<(u64, u16)>,
    now: u64,
    table: Option<&ParamTable>,
) -> Option<ParamAsk> {
    if table.is_some_and(ParamTable::complete) {
        return None;
    }
    let (got, _) = table.map_or((0, 0), ParamTable::progress);
    match *sync {
        Some((_, n)) if n != got => {
            *sync = Some((now, got));
            None
        }
        Some((t, _)) if now.saturating_sub(t) < PARAM_RETRY_US => None,
        _ => {
            let first = sync.is_none();
            *sync = Some((now, got));
            let missing = table.map_or_else(Vec::new, |t| t.missing(PARAM_READ_BATCH));
            Some(if first || missing.is_empty() {
                ParamAsk::List
            } else {
                ParamAsk::Read(missing)
            })
        }
    }
}

/// The UDP flavour keeps its old name for callers and tests.
pub type MavlinkUdpSource = MavlinkSource;

impl MavlinkSource {
    /// Listens on UDP `addr` (e.g. `0.0.0.0:14550`).
    pub fn bind(addr: &str) -> std::io::Result<Self> {
        let socket = UdpSocket::bind(addr)?;
        socket.set_nonblocking(true)?;
        let text = format!("MAVLink UDP listening: {}", socket.local_addr()?);
        Ok(Self::with(
            Transport::Udp { socket, peer: None },
            "mavlink-udp",
            text,
        ))
    }

    /// Opens a serial port (`COM6`, `/dev/ttyACM0`). The baud rate does not
    /// matter for USB CDC; 115200 suits serial radios.
    ///
    /// This open blocks (it can take seconds): call it without holding the
    /// hub lock. Later reopens run on their own thread.
    pub fn open_serial(port: &str) -> std::io::Result<Self> {
        let p = PortLink::start(open_port(port)?)?;
        Ok(Self::serial(Some(p), port, Arc::new(open_port)))
    }

    /// A serial source on `port` whose reopens call `open` (tests give a
    /// fake that blocks); `None`: not open yet, the first step starts an
    /// attempt.
    #[doc(hidden)]
    pub fn serial_with_opener(
        port: &str,
        open: crate::port_opener::OpenFn<serial2::SerialPort>,
    ) -> Self {
        Self::serial(None, port, open)
    }

    fn serial(
        p: Option<PortLink>,
        port: &str,
        open: crate::port_opener::OpenFn<serial2::SerialPort>,
    ) -> Self {
        let text = format!("MAVLink serial opened: {port}");
        Self::with(
            Transport::Serial {
                port: p,
                name: port.to_string(),
                tried_us: 0,
                rx: FrameBuffer::default(),
                opener: PortOpener::new(open),
                closing: None,
            },
            "mavlink-serial",
            text,
        )
    }

    /// Connects over Bluetooth LE to device `id` (from
    /// [`crate::ble_link::scan`]) with the profile it matched and runs
    /// MAVLink in the profile's framing.
    ///
    /// # Errors
    /// The Bluetooth thread could not start.
    pub fn open_ble(profile: &crate::ble_profile::BleProfile, id: &str) -> Result<Self, String> {
        let carrier = crate::ble_link::BleCarrier::start(profile, id)?;
        Ok(Self::open_tunnel(
            Box::new(carrier),
            profile,
            format!(
                "MAVLink over Bluetooth ({} {id}): connecting",
                profile.display_name
            ),
        ))
    }

    /// MAVLink in a profile's framing over any carrier (the Bluetooth one,
    /// or a test's fake vehicle).
    pub fn open_tunnel(
        carrier: Box<dyn GattCarrier>,
        profile: &crate::ble_profile::BleProfile,
        text: String,
    ) -> Self {
        Self::with(
            Transport::Tunnel {
                link: Box::new(CarrierLink::new(carrier, profile)),
                rx: FrameBuffer::default(),
                silent: false,
            },
            "mavlink-ble",
            text,
        )
    }

    fn with(transport: Transport, source: &'static str, text: String) -> Self {
        let mut state = MavlinkState::new();
        state.frame.source = source;
        state.push(0, EventKind::Link, text);
        let rec = match crate::recorder::Recorder::start(&crate::recorder::log_dir()) {
            Ok(r) => {
                state.push(
                    0,
                    EventKind::Link,
                    format!("GCS log: {}", r.path().display()),
                );
                Some(r)
            }
            Err(e) => {
                state.push(0, EventKind::Rejected, format!("GCS log not recorded: {e}"));
                None
            }
        };
        Self {
            rec,
            transport,
            state,
            time_us: 0,
            last_hb_us: None,
            seq: 0,
            last_link: LinkState::Waiting,
            param_sync: None,
            ticket: None,
            next_ticket: 1,
            stop_until_us: None,
            stop_slow: false,
            stop_from_us: 0,
            stop_sent_us: 0,
            followed: BTreeMap::new(),
            version_ask: None,
        }
    }

    /// Asks for `AUTOPILOT_VERSION` once the vehicle is known, again every
    /// [`VERSION_RETRY_US`] until it answers, at most [`VERSION_TRIES`]
    /// times per link.
    fn ask_version(&mut self) {
        let Some(t) = self.state.target() else {
            return;
        };
        if self.state.board_identity().answered {
            return;
        }
        let now = self.time_us;
        let (last, tries) = self.version_ask.unwrap_or((0, 0));
        if tries >= VERSION_TRIES || (tries > 0 && now.saturating_sub(last) < VERSION_RETRY_US) {
            return;
        }
        self.version_ask = Some((now, tries + 1));
        let _ = self.send(&request_autopilot_version(t, tries % 2 == 1));
    }

    /// Downloads the parameter list once the vehicle is known: the whole
    /// list first, then the missing indices whenever arrivals stall. The
    /// same for every other component asked for, except that one that
    /// never answered is asked [`COMPONENT_LIST_TRIES`] times only.
    fn sync_params(&mut self) {
        let Some((s, c)) = self.state.target() else {
            return;
        };
        let now = self.time_us;
        let mut out = Vec::new();
        let ask = |out: &mut Vec<MavMessage>, comp: u8, a: ParamAsk| match a {
            ParamAsk::List => out.push(MavMessage::PARAM_REQUEST_LIST(PARAM_REQUEST_LIST_DATA {
                target_system: s,
                target_component: comp,
            })),
            ParamAsk::Read(missing) => {
                out.extend(missing.into_iter().map(|i| param_read(s, comp, i)));
            }
        };
        if let Some(a) = param_ask(&mut self.param_sync, now, self.state.param_table()) {
            ask(&mut out, c, a);
        }
        for (&comp, f) in &mut self.followed {
            let table = self.state.component_table(comp);
            let silent = table.is_none_or(|t| t.progress().0 == 0);
            if silent && f.lists >= COMPONENT_LIST_TRIES {
                continue;
            }
            if let Some(a) = param_ask(&mut f.sync, now, table) {
                if silent && matches!(a, ParamAsk::List) {
                    f.lists += 1;
                }
                ask(&mut out, comp, a);
            }
        }
        for m in out {
            let _ = self.send(&m);
        }
    }

    /// `PARAM_SET` of `name` to component `comp` of system `s`: only once
    /// that component's whole list is known (the type comes from it, and
    /// the stored values are known), and a whole number for an integer
    /// parameter (sent as the integer C-cast into the float).
    fn component_set(&self, s: u8, comp: u8, name: &str, value: f32) -> Result<MavMessage, String> {
        let table = self
            .state
            .component_table(comp)
            .filter(|t| t.complete())
            .ok_or_else(|| {
                let (got, total) = self
                    .state
                    .component_table(comp)
                    .map_or((0, 0), ParamTable::progress);
                format!(
                    "the parameters of component {comp} are not read yet ({got}/{total}); ask for them first"
                )
            })?;
        let ty = table
            .param_type(name)
            .ok_or_else(|| format!("{name} is not a parameter of component {comp}"))?;
        if !value.is_finite() || (integer_type(ty) && value.fract() != 0.0) {
            return Err(format!("{name} takes a whole number, not {value}"));
        }
        Ok(MavMessage::PARAM_SET(PARAM_SET_DATA {
            param_value: value,
            target_system: s,
            target_component: comp,
            param_id: name.into(),
            param_type: ty,
        }))
    }

    /// The download state of `component`'s list.
    fn component_state(&self, component: u8) -> ComponentState {
        let Some(f) = self.followed.get(&component) else {
            return ComponentState::NotRequested;
        };
        let table = self.state.component_table(component);
        if table.is_some_and(ParamTable::complete) {
            return ComponentState::Complete;
        }
        if table.is_some_and(|t| t.progress().0 > 0) {
            return ComponentState::Loading;
        }
        let waited = f
            .sync
            .is_some_and(|(t, _)| self.time_us.saturating_sub(t) >= PARAM_RETRY_US);
        if f.lists >= COMPONENT_LIST_TRIES && waited {
            ComponentState::NoAnswer
        } else {
            ComponentState::Waiting
        }
    }

    /// Bound local address (UDP only; tests bind port 0).
    pub fn local_addr(&self) -> std::io::Result<SocketAddr> {
        match &self.transport {
            Transport::Udp { socket, .. } => socket.local_addr(),
            Transport::Serial { .. } => Err(std::io::Error::other("serial source has no address")),
            Transport::Tunnel { .. } => Err(std::io::Error::other("tunnel source has no address")),
        }
    }

    fn connected(&self) -> bool {
        match &self.transport {
            Transport::Udp { peer, .. } => peer.is_some(),
            Transport::Serial { port, .. } => port.is_some(),
            Transport::Tunnel { link, .. } => link.connected(),
        }
    }

    fn send(&mut self, msg: &MavMessage) -> Result<(), String> {
        if let Some(r) = self.rec.as_mut() {
            r.message(
                MavHeader {
                    system_id: GCS_SYSTEM_ID,
                    component_id: GCS_COMPONENT_ID,
                    sequence: self.seq,
                },
                msg,
            );
        }
        let bytes = encode(self.seq, msg);
        self.seq = self.seq.wrapping_add(1);
        match &mut self.transport {
            Transport::Udp { socket, peer } => {
                let peer =
                    peer.ok_or("No data from the vehicle yet; the target address is unknown")?;
                socket
                    .send_to(&bytes, peer)
                    .map(|_| ())
                    .map_err(|e| format!("UDP send failed: {e}"))
            }
            // Queued for the writer thread: never waits for the port.
            Transport::Serial { port, name, .. } => match port.as_ref() {
                Some(p) => p.send(bytes).map_err(|e| format!("{name}: {e}")),
                None => Err(format!("{name} is not there (vehicle restarting?)")),
            },
            Transport::Tunnel { link, .. } => {
                // Commands and the heartbeat (the vehicle's supervision of
                // the link) before parameter traffic.
                let urgent = matches!(msg, MavMessage::COMMAND_LONG(_) | MavMessage::HEARTBEAT(_));
                link.send(&bytes, urgent)
            }
        }
    }

    /// Serial only: while no vehicle data arrives, closes the port and
    /// opens it again by name once a second, so a board that restarted
    /// (and came back as a new USB device) is picked up without the user
    /// disconnecting and connecting. The close and open run on the
    /// opener's thread (they can block for seconds, and the step runs
    /// under the hub lock); this only starts an attempt and takes its
    /// result, one attempt at a time.
    fn reopen_serial(&mut self, link: LinkState) {
        let Transport::Serial {
            port,
            name,
            tried_us,
            rx,
            opener,
            closing,
        } = &mut self.transport
        else {
            return;
        };
        if let Some(done) = opener.poll() {
            // The next attempt is a full period after this one ended.
            *tried_us = self.time_us;
            match done.result.and_then(PortLink::start) {
                Ok(p) => {
                    *port = Some(p);
                    rx.clear();
                    if !done.had {
                        self.state.push(
                            self.time_us,
                            EventKind::Link,
                            format!("{name} is back: port opened again"),
                        );
                    }
                }
                Err(_) if done.had => {
                    self.state.push(
                        self.time_us,
                        EventKind::Link,
                        format!("{name} is gone (vehicle restarting or unplugged); waiting for it"),
                    );
                }
                Err(_) => {}
            }
            return;
        }
        if opener.busy() {
            return;
        }
        if link == LinkState::Connected && port.is_some() {
            *tried_us = self.time_us;
            return;
        }
        if self.time_us.saturating_sub(*tried_us) < SERIAL_REOPEN_US {
            return;
        }
        *tried_us = self.time_us;
        // The old handle is closed on the opener's thread before the open:
        // Windows refuses a second open.
        let had = port.is_some();
        let old = port.take().or_else(|| closing.take());
        if let Err(old) = opener.start(name, old, had) {
            if had {
                *port = old;
            } else {
                *closing = old;
            }
        }
    }

    /// Sends what the log client asks for, writes a finished download and
    /// logs the end of every log operation.
    fn pump_logs(&mut self) {
        let before = self.state.logs().status().phase;
        for m in self.state.logs_mut().poll(self.time_us) {
            let _ = self.send(&m);
        }
        if let Some((path, bytes)) = self.state.logs_mut().take_finished() {
            let r = std::fs::write(&path, &bytes).map_err(|e| e.to_string());
            self.state.logs_mut().saved(&path, r);
        }
        let st = self.state.logs().status();
        if st.phase == before {
            return;
        }
        let (kind, text) = match st.phase {
            LogPhase::Idle => (EventKind::Link, format!("Vehicle logs: {}", st.message)),
            LogPhase::Done => (EventKind::Link, format!("Vehicle log {}", st.message)),
            LogPhase::Failed => (
                EventKind::Rejected,
                format!("Vehicle log transfer failed: {}", st.message),
            ),
            LogPhase::Cancelled => (EventKind::Link, "Vehicle log transfer cancelled".into()),
            LogPhase::Listing | LogPhase::Downloading | LogPhase::Saving => return,
        };
        self.state.push(self.time_us, kind, text);
    }

    /// Drains whatever arrived (never blocks for long).
    fn receive(&mut self) {
        let mut buf = [0u8; 2048];
        match &mut self.transport {
            Transport::Udp { socket, peer } => {
                while let Ok((n, from)) = socket.recv_from(&mut buf) {
                    let rec = &mut self.rec;
                    let before = self.state.vehicle_messages();
                    self.state
                        .apply_datagram_with(self.time_us, &buf[..n], |h, m| {
                            if let Some(r) = rec.as_mut() {
                                r.message(*h, m);
                            }
                        });
                    // Replies go only where the vehicle itself sends from,
                    // never to another ground station on the network.
                    if self.state.vehicle_messages() > before {
                        *peer = Some(from);
                    }
                }
            }
            Transport::Serial {
                port, rx, closing, ..
            } => {
                let Some(p) = port.as_ref() else { return };
                // What the reader thread got since the last step.
                let rec = &mut self.rec;
                let (state, time_us) = (&mut self.state, self.time_us);
                p.receive(|chunk| {
                    state.apply_stream_with(time_us, rx, chunk, |h, m| {
                        if let Some(r) = rec.as_mut() {
                            r.message(*h, m);
                        }
                    });
                });
                if p.is_dead() {
                    // The device is gone (unplugged or restarting): the
                    // link is closed on the opener's thread.
                    *closing = port.take();
                    rx.clear();
                }
            }
            Transport::Tunnel { link, rx, silent } => {
                let (bytes, notes) = link.receive(self.time_us);
                for n in notes {
                    self.state.push(self.time_us, EventKind::Link, n);
                }
                if !link.connected() {
                    rx.clear();
                }
                if !bytes.is_empty() {
                    let rec = &mut self.rec;
                    self.state
                        .apply_stream_with(self.time_us, rx, &bytes, |h, m| {
                            if let Some(r) = rec.as_mut() {
                                r.message(*h, m);
                            }
                        });
                }
                let quiet = link.connected()
                    && link
                        .stats(self.time_us)
                        .silent_us
                        .is_some_and(|s| s > link.silent_limit_us());
                if quiet != *silent {
                    *silent = quiet;
                    let t = if quiet {
                        "Tunnel silent: no packet from the vehicle for 1 s"
                    } else {
                        "Tunnel: packets from the vehicle again"
                    };
                    self.state.push(self.time_us, EventKind::Link, t.into());
                }
            }
        }
    }

    /// Tunnel only: writes what is due (pieces, null packets) at the end
    /// of a step, so this step's commands go out now.
    fn flush(&mut self) {
        if let Transport::Tunnel { link, .. } = &mut self.transport {
            link.flush(self.time_us);
        }
    }

    /// The tunnel's measurements (`None` for UDP and serial).
    pub fn link_stats(&self) -> Option<LinkStats> {
        match &self.transport {
            Transport::Tunnel { link, .. } => Some(link.stats(self.time_us)),
            _ => None,
        }
    }

    /// The reported height and its age, from LOCAL_POSITION_NED only.
    fn height(&self) -> Option<(f32, u64)> {
        let t = self.state.local_position_us()?;
        Some((
            self.state.frame().altitude_m(),
            self.time_us.saturating_sub(t),
        ))
    }

    /// A parameter of the autopilot, once the whole list is known.
    fn param(&self, name: &str) -> Option<f32> {
        self.state
            .params_by_name()
            .and_then(|p| p.get(name).copied())
    }

    /// Stop motors for this step: a forced disarm every [`STOP_REPEAT_US`]
    /// for [`STOP_WINDOW_US`], then every [`STOP_SLOW_REPEAT_US`], until the
    /// vehicle accepts one or reports disarmed, for at most
    /// [`STOP_GIVE_UP_US`]. It goes on over a degraded link: the frame keeps
    /// the arm state last reported, and sending needs only the transport.
    fn run_stop(&mut self) {
        let Some(until) = self.stop_until_us else {
            return;
        };
        let now = self.time_us;
        let accepted = self
            .state
            .arm_disarm_accepted_us()
            .is_some_and(|t| t >= self.stop_from_us);
        let armed = self.state.frame().armed && !accepted;
        if !armed || now >= until {
            self.stop_until_us = None;
            let (kind, text) = if armed {
                (
                    EventKind::Failsafe,
                    "Stop motors: the vehicle still reports armed after 30 s; stopped repeating",
                )
            } else {
                (EventKind::ModeChange, "Stop motors: disarmed")
            };
            self.state.push(now, kind, text.into());
            return;
        }
        let slow = now.saturating_sub(self.stop_from_us) >= STOP_WINDOW_US;
        if slow && !self.stop_slow {
            self.stop_slow = true;
            self.state.push(
                now,
                EventKind::Failsafe,
                "Stop motors: the vehicle still reports armed after 2 s; repeating every 0.5 s, no acknowledgement yet".into(),
            );
        }
        let every = if slow {
            STOP_SLOW_REPEAT_US
        } else {
            STOP_REPEAT_US
        };
        if now.saturating_sub(self.stop_sent_us) >= every
            && let Some(t) = self.state.target()
            && self.send(&force_disarm_command(t)).is_ok()
        {
            self.stop_sent_us = now;
        }
    }
}

/// Short name of a command for the event log and the UI.
fn command_label(cmd: &Command) -> String {
    match cmd {
        Command::Arm => "Arm".into(),
        Command::Disarm => "Disarm".into(),
        Command::ForceDisarm => "Force disarm".into(),
        Command::SetMode(m) => format!("mode {}", m.label()),
        Command::Takeoff { height_m } => format!("take off to {height_m:.2} m"),
        Command::Land => "land".into(),
        Command::RebootToOxiBoot => "restart into OxiBoot".into(),
        Command::RebootToRomLoader => "restart into the ROM loader".into(),
        Command::Reboot => "restart".into(),
        Command::RequestParams => "read parameters".into(),
        Command::SaveParams => "save parameters".into(),
        Command::CalibrateGyro => "gyro calibration".into(),
        Command::CalibrateAccel => "accelerometer calibration".into(),
        Command::MotorTest {
            output, percent, ..
        } => format!("motor test M{output} {percent:.0} %"),
        Command::RequestComponentMetadata => "read the component metadata".into(),
        Command::SetParam { name, value } => format!("set {name} = {value}"),
        Command::RequestComponentParams(c) => format!("read the parameters of component {c}"),
        Command::SetComponentParam {
            component,
            name,
            value,
        } => format!("set {name} = {value} (component {component})"),
    }
}

impl TelemetrySource for MavlinkSource {
    fn step(&mut self, dt_s: f32) -> TelemetryFrame {
        if dt_s.is_finite() && dt_s > 0.0 {
            self.time_us += (dt_s.min(0.5) * 1e6) as u64;
        }
        self.receive();
        self.state.expire_acks(self.time_us);
        let link = self.state.link_state(self.time_us);
        self.reopen_serial(link);
        if link != self.last_link {
            let t = match link {
                LinkState::Connected => "MAVLink data flowing",
                _ => "MAVLink data stopped (2 s)",
            };
            self.state.push(self.time_us, EventKind::Link, t.into());
            if link != LinkState::Connected {
                // The vehicle may come back restarted (Save and reboot, a
                // watchdog reset, new firmware): what it has is read again
                // rather than trusted from before the silence.
                self.state.forget_params();
                self.state.link_lost();
                self.param_sync = None;
                self.version_ask = None;
                // Components asked for are read again on return.
                for f in self.followed.values_mut() {
                    *f = Follow::default();
                }
            }
            self.last_link = link;
        }
        let due = self
            .last_hb_us
            .is_none_or(|t| self.time_us.saturating_sub(t) >= HEARTBEAT_PERIOD_US);
        if self.connected() && due {
            self.last_hb_us = Some(self.time_us);
            let _ = self.send(&gcs_heartbeat());
        }
        if link == LinkState::Connected {
            self.ask_version();
            self.sync_params();
        }
        self.pump_logs();
        self.run_stop();
        self.flush();
        let mut f = *self.state.frame();
        f.time_us = self.time_us;
        f.link = link;
        f.phase = FlightPhase::Unknown;
        f.rc_ok = if f.reported.rc {
            link == LinkState::Connected && f.rc_count > 0
        } else {
            link == LinkState::Connected
        };
        f.logging = self.rec.is_some();
        (f.params_received, f.params_total) = self.state.param_progress();
        f.battery_cells = self
            .state
            .param_table()
            .and_then(|t| t.value("BAT_CELLS"))
            .map_or(0, battery_cells);
        f
    }

    fn drain_events(&mut self) -> Vec<Event> {
        let ev = core::mem::take(&mut self.state.events);
        if let Some(r) = self.rec.as_mut() {
            r.events(&ev);
            r.maybe_flush();
        }
        ev
    }

    fn params(&self) -> Vec<ParamEntry> {
        self.state.params()
    }

    fn component_metadata(&self) -> Option<MetadataRef> {
        self.state.component_metadata().cloned()
    }

    fn board_identity(&self) -> Option<BoardIdentity> {
        Some(self.state.board_identity().clone())
    }

    fn component_params(&self, component: u8) -> Option<ComponentParams> {
        let table = self.state.component_table(component);
        let (received, total) = table.map_or((0, 0), ParamTable::progress);
        Some(ComponentParams {
            system: self.state.target().map_or(1, |t| t.0),
            component,
            state: self.component_state(component),
            received,
            total,
            params: table.map_or_else(Vec::new, ParamTable::entries),
            unsaved: table.map_or_else(Vec::new, ParamTable::unsaved),
        })
    }

    fn take_ticket(&mut self) -> Option<u32> {
        self.ticket.take()
    }

    fn drain_results(&mut self) -> Vec<CommandResult> {
        self.state.drain_results()
    }

    fn drain_status(&mut self) -> Vec<StatusText> {
        self.state.drain_status()
    }

    fn record_events(&mut self, events: &[Event]) {
        if let Some(r) = self.rec.as_mut() {
            r.events(events);
        }
    }

    fn preflight(&self) -> Checklist {
        let params = self.state.params_by_name();
        self.state.preflight_tracker().evaluate(&VehicleView {
            now_us: self.time_us,
            linked: self.state.link_state(self.time_us) == LinkState::Connected,
            gcs_log: self.rec.is_some(),
            critical: self.state.frame().vehicle_critical,
            params: params.as_ref(),
            params_progress: self.state.param_progress(),
        })
    }

    fn log_command(&mut self, cmd: LogCommand) -> Result<(), String> {
        let now = self.time_us;
        let armed = self.state.frame().armed;
        let target = self.state.target();
        let r = match cmd {
            LogCommand::Cancel => {
                self.state.logs_mut().cancel();
                Ok(())
            }
            _ if self.state.link_state(now) != LinkState::Connected => {
                Err("no link to the vehicle".to_string())
            }
            LogCommand::List => match target {
                None => Err("no vehicle HEARTBEAT yet".into()),
                Some(t) => self.state.logs_mut().start_list(now, t, armed),
            },
            LogCommand::Download { entry, path } => match target {
                None => Err("no vehicle HEARTBEAT yet".into()),
                Some(t) => {
                    let label = format!(
                        "Vehicle log {} download started ({} bytes) to {}",
                        entry.id,
                        entry.size,
                        path.display()
                    );
                    let r = self
                        .state
                        .logs_mut()
                        .start_download(now, t, armed, entry, path);
                    if r.is_ok() {
                        self.state.push(now, EventKind::Link, label);
                    }
                    r
                }
            },
        };
        // The first request goes out now rather than on the next tick.
        self.pump_logs();
        r
    }

    fn log_status(&self) -> Option<LogStatus> {
        Some(self.state.logs().status())
    }

    fn stop_motors(&mut self) -> Result<(), String> {
        let now = self.time_us;
        // The first forced disarm goes through the command path (logged,
        // answered); the repeats go out quietly from `run_stop`.
        self.command(Command::ForceDisarm)?;
        self.stop_until_us = Some(now + STOP_GIVE_UP_US);
        self.stop_slow = false;
        self.stop_from_us = now;
        self.stop_sent_us = now;
        self.state.push(
            now,
            EventKind::Link,
            "Stop motors pressed: forced disarm repeating".into(),
        );
        self.flush();
        Ok(())
    }

    fn traffic(
        &self,
        settings: &crate::traffic::AlertSettings,
    ) -> Option<crate::traffic::TrafficSnapshot> {
        Some(self.state.traffic().snapshot(self.time_us, settings))
    }

    fn fly_status(&self) -> Option<FlyStatus> {
        let f = self.state.frame();
        let h = self.height();
        #[allow(clippy::cast_precision_loss, reason = "seconds")]
        let age = h.map(|(_, a)| a as f32 * 1e-6);
        Some(FlyStatus {
            armed: f.armed,
            mode: f.reported.mode.then(|| f.mode.label().to_string()),
            vehicle: f.vehicle,
            height_m: h.map(|(m, _)| m),
            height_age_s: age,
            battery_v: f.reported.battery.then_some(f.battery_v),
            battery_pct: f.reported.battery_pct.then_some(f.battery_pct),
            rc_need: self.param("RC_NEED"),
            tko_alt_max_m: self.param("TKO_ALT_MAX"),
            params_complete: self.state.params_complete(),
            stopping_motors: self.stop_until_us.is_some(),
            link: self.link_stats(),
        })
    }

    fn command(&mut self, cmd: Command) -> Result<(), String> {
        self.ticket = None;
        let target = self.state.target();
        let need = || target.ok_or_else(|| String::from("no vehicle HEARTBEAT yet"));
        let msg: Result<MavMessage, String> = match &cmd {
            // GCS interlock: no arming without a ground-station log, so a
            // flight can always be reconstructed from the ground side.
            // Disarm is never blocked.
            Command::Arm if self.rec.is_none() => Err(
                "arming blocked: the GCS log is not recording (see the log folder event)".into(),
            ),
            Command::SetMode(FlightMode::SafetyOverride) => {
                Err("safety override is entered by the vehicle; it cannot be commanded".into())
            }
            Command::SetMode(FlightMode::Disarmed) => Err(
                "mode 0 (Disarmed) is not a mode the vehicle accepts; disarming is the Disarm command"
                    .into(),
            ),
            Command::SetMode(m) if !self.state.frame().modes.contains(m) => Err(format!(
                "{} is not a mode of this vehicle ({})",
                m.label(),
                self.state.frame().vehicle.label()
            )),
            // Like Mission Planner / QGroundControl: act on the vehicle only
            // once its parameters are known. Disarm (forced or not) and the
            // bootloader reboot never wait.
            // Land never waits either.
            Command::Arm
            | Command::SetMode(_)
            | Command::Takeoff { .. }
            | Command::SetParam { .. }
            | Command::SaveParams
                if target.is_some() && !self.state.params_complete() =>
            {
                let (got, total) = self.state.param_progress();
                Err(format!(
                    "parameters still loading ({got}/{total}); commands wait for the full list"
                ))
            }
            Command::Arm | Command::Disarm => need().map(|t| arm_command(t, cmd == Command::Arm)),
            Command::ForceDisarm => need().map(force_disarm_command),
            Command::SetMode(m) => need().map(|t| mode_command(t, *m)),
            Command::Takeoff { height_m } if !(height_m.is_finite() && *height_m > 0.0) => Err(
                format!("take-off height must be a positive number of metres, not {height_m}"),
            ),
            Command::Takeoff { height_m } => need().map(|t| takeoff_command(t, *height_m)),
            Command::Land => need().map(land_command),
            Command::RebootToOxiBoot => need().map(reboot_to_oxiboot),
            Command::RebootToRomLoader => need().map(reboot_to_rom_loader),
            Command::Reboot => need().map(reboot),
            Command::SaveParams => need().map(save_params),
            Command::CalibrateGyro => need().map(calibrate_gyro),
            Command::CalibrateAccel => need().map(calibrate_accel),
            Command::MotorTest {
                output,
                percent,
                timeout_s,
            } => {
                // Never spin a motor of an armed vehicle (ADR-0048 3.3 rule
                // 4); the stop (0 %) always goes out.
                if self.state.frame.armed && *percent > 0.0 {
                    Err("motor test refused: the vehicle is armed".into())
                } else {
                    need().map(|t| motor_test(t, *output, *percent, *timeout_s))
                }
            }
            Command::RequestComponentMetadata => need().map(request_component_metadata),
            Command::RequestParams => need().map(|(s, c)| {
                MavMessage::PARAM_REQUEST_LIST(PARAM_REQUEST_LIST_DATA {
                    target_system: s,
                    target_component: c,
                })
            }),
            Command::SetParam { name, value } => need().map(|(s, c)| {
                MavMessage::PARAM_SET(PARAM_SET_DATA {
                    param_value: *value,
                    target_system: s,
                    target_component: c,
                    param_id: name.as_str().into(),
                    param_type: self.state.param_type(name),
                })
            }),
            Command::RequestComponentParams(comp) => need().and_then(|(s, c)| {
                if *comp == 0 || *comp == c {
                    return Err(format!(
                        "component {comp} is not another component (0 is the broadcast, {c} the autopilot)"
                    ));
                }
                Ok(MavMessage::PARAM_REQUEST_LIST(PARAM_REQUEST_LIST_DATA {
                    target_system: s,
                    target_component: *comp,
                }))
            }),
            Command::SetComponentParam {
                component,
                name,
                value,
            } => need().and_then(|(s, _)| self.component_set(s, *component, name, *value)),
        };
        let now = self.time_us;
        let label = command_label(&cmd);
        match msg.and_then(|m| self.send(&m).map(|()| m)) {
            Ok(m) => {
                if let Command::RequestComponentParams(comp) = cmd {
                    // Asked now: the retries and the missing indices follow
                    // from `sync_params`.
                    let got = self
                        .state
                        .component_table(comp)
                        .map_or(0, |t| t.progress().0);
                    self.followed.insert(
                        comp,
                        Follow {
                            sync: Some((now, got)),
                            lists: u8::from(got == 0),
                        },
                    );
                }
                if let MavMessage::COMMAND_LONG(c) = &m {
                    let id = self.next_ticket;
                    self.next_ticket = self.next_ticket.wrapping_add(1).max(1);
                    self.state.expect_ack(now, id, c.command, label.clone());
                    self.ticket = Some(id);
                }
                // A held motor test repeats every 250 ms: not logged.
                if !matches!(cmd, Command::MotorTest { .. }) {
                    self.state
                        .push(now, EventKind::Link, format!("Command sent: {label}"));
                }
                Ok(())
            }
            Err(e) => {
                self.state.push(
                    now,
                    EventKind::Rejected,
                    format!("Command refused: {label}: {e}"),
                );
                Err(e)
            }
        }
    }
}

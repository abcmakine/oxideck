// SPDX-License-Identifier: GPL-3.0-or-later
//! Source-independent telemetry types and the source contract.
//!
//! The front end only sees these types (as JSON). Every data source (MAVLink
//! over UDP or serial) implements the same [`TelemetrySource`] contract, so
//! sources plug in without changing the UI.
//!
//! Units are the suffix of the field name (`_rad`, `_m`, `_mps`, `_v`), and so is the frame
//! (`_ned`). The contract with the autopilot is MAVLink 2, not code, so a
//! separate small set of types is kept here instead of the core's `core-types`.

use serde::{Deserialize, Serialize};

/// Flight mode, as the Oxipilot contract numbers them (`custom_mode`,
/// ADR-0011). The names match the core's Phase 1 modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FlightMode {
    /// Disarmed (custom mode 0): motors off.
    Disarmed,
    /// Rate mode: the sticks command body rates, nothing levels the vehicle.
    Manual,
    /// Self-levelling attitude control.
    Stabilize,
    /// Altitude hold.
    AltHold,
    /// Position hold.
    PositionHold,
    /// Landing (commanded or failsafe).
    Land,
    /// Return to launch.
    ReturnToLaunch,
    /// Mission.
    Mission,
    /// Safety override (custom mode 8): the vehicle's own failsafe has
    /// taken over; entered by the vehicle, never commanded.
    SafetyOverride,
}

impl FlightMode {
    /// Name shown in the UI and the event log.
    pub fn label(self) -> &'static str {
        match self {
            FlightMode::Disarmed => "Disarmed",
            FlightMode::Manual => "Manual",
            FlightMode::Stabilize => "Stabilize",
            FlightMode::AltHold => "Altitude hold",
            FlightMode::PositionHold => "Position hold",
            FlightMode::Land => "Land",
            FlightMode::ReturnToLaunch => "Return",
            FlightMode::Mission => "Mission",
            FlightMode::SafetyOverride => "Safety override",
        }
    }

    /// Mode from the name the front end sends (the serde name); an unknown
    /// name is `None`.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "Disarmed" => Some(FlightMode::Disarmed),
            "Manual" => Some(FlightMode::Manual),
            "Stabilize" => Some(FlightMode::Stabilize),
            "AltHold" => Some(FlightMode::AltHold),
            "PositionHold" => Some(FlightMode::PositionHold),
            "Land" => Some(FlightMode::Land),
            "ReturnToLaunch" => Some(FlightMode::ReturnToLaunch),
            "Mission" => Some(FlightMode::Mission),
            "SafetyOverride" => Some(FlightMode::SafetyOverride),
            _ => None,
        }
    }
}

/// The vehicle class, from the autopilot HEARTBEAT's `MAV_TYPE`. It picks
/// the symbol the UI draws, the modes offered and which setup pages apply.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum VehicleClass {
    /// No autopilot HEARTBEAT yet.
    Unknown,
    /// Quadrotor, hexarotor and the other rotor counts.
    Multirotor,
    /// A plane (`MAV_TYPE_FIXED_WING`; Oxipilot ADR-0052).
    FixedWing,
    /// Any other type (helicopter, VTOL, rover...): drawn generically, no
    /// class-specific page.
    Other,
}

impl VehicleClass {
    /// Name shown in the UI and the event log.
    pub fn label(self) -> &'static str {
        match self {
            VehicleClass::Unknown => "Unknown",
            VehicleClass::Multirotor => "Multirotor",
            VehicleClass::FixedWing => "Plane",
            VehicleClass::Other => "Other vehicle",
        }
    }

    /// The modes the operator may command on this class, in ribbon order.
    /// The one table to change when a class gains a mode.
    ///
    /// Plane: Oxipilot ADR-0052 section 4 orders its modes Manual (FW2),
    /// Stabilize (FW5), then AltHold (FW8); it fixes no new numbers, so the
    /// shared `custom_mode` contract applies (1 Manual, 2 Stabilize).
    /// AltHold is left out until FW8 flies. Everything else keeps the
    /// multirotor list it always had.
    pub fn modes(self) -> &'static [FlightMode] {
        match self {
            VehicleClass::FixedWing => &[FlightMode::Manual, FlightMode::Stabilize],
            VehicleClass::Unknown | VehicleClass::Multirotor | VehicleClass::Other => &[
                FlightMode::Manual,
                FlightMode::Stabilize,
                FlightMode::AltHold,
                FlightMode::PositionHold,
                FlightMode::Mission,
                FlightMode::ReturnToLaunch,
                FlightMode::Land,
            ],
        }
    }
}

/// Flight phase (display only). No source reports one today (MAVLink has
/// no phase message); the frame keeps the field so the JSON stays stable
/// for the UI and the MCP interface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FlightPhase {
    /// The source does not report a phase (e.g. MAVLink).
    Unknown,
}

/// Link state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LinkState {
    /// Data flowing.
    Connected,
    /// Source open but no data for a while.
    Waiting,
    /// Source closed.
    Disconnected,
}

/// Which frame fields the vehicle has actually reported. A field whose flag
/// is false holds its start-up placeholder and must not be shown as data
/// (e.g. Oxipilot firmware sends no SYS_STATUS, so there is no battery).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub struct Reported {
    /// A HEARTBEAT carried a flight mode the UI knows.
    pub mode: bool,
    /// SYS_STATUS carried a battery voltage.
    pub battery: bool,
    /// SYS_STATUS carried a remaining percentage (MAVLink sends -1 when
    /// the vehicle does not know it; then only the voltage is reported).
    pub battery_pct: bool,
    /// LOCAL_POSITION_NED arrived, or GLOBAL_POSITION_INT with a fix
    /// (latitude/longitude not 0/0), so north, east and down are known.
    pub position: bool,
    /// North and east are known too. LOCAL_POSITION_NED from the Oxipilot
    /// board carries NaN x/y while there is no horizontal fix; then only
    /// the height (`position`) is known.
    pub horizontal: bool,
    /// GPS_RAW_INT arrived.
    pub gnss: bool,
    /// RC_CHANNELS arrived (the vehicle reports its receiver).
    pub rc: bool,
    /// GLOBAL_POSITION_INT carried a fix: `lat_1e7` / `lon_1e7` hold it.
    pub global: bool,
    /// `home_lat_1e7` / `home_lon_1e7` are known: from HOME_POSITION, or
    /// else the session's first fix (the origin of north/east).
    pub home: bool,
    /// The home came from the vehicle's HOME_POSITION (not the first fix).
    pub home_from_vehicle: bool,
    /// SYS_STATUS arrived: `sensors` holds its sensor bits.
    pub sensors: bool,
}

/// The SYS_STATUS sensor bits (`MAV_SYS_STATUS_SENSOR`) as the vehicle last
/// sent them: present, enabled and healthy. The title bar's sensor lamps
/// read them (`docs/configurator-design.md` 1.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub struct SensorBits {
    /// `onboard_control_sensors_present`.
    pub present: u32,
    /// `onboard_control_sensors_enabled`.
    pub enabled: u32,
    /// `onboard_control_sensors_health`.
    pub health: u32,
}

/// One telemetry frame, sent to the front end at about 30 Hz.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct TelemetryFrame {
    /// Time since the source started (µs).
    pub time_us: u64,
    /// Source name ("none", "mavlink-udp", "mavlink-serial").
    pub source: &'static str,
    /// Link state.
    pub link: LinkState,
    /// Armed state.
    pub armed: bool,
    /// Flight mode.
    pub mode: FlightMode,
    /// The vehicle class from the autopilot HEARTBEAT (`Unknown` before).
    pub vehicle: VehicleClass,
    /// The HEARTBEAT's `MAV_TYPE` number (0 before one arrived).
    pub mav_type: u8,
    /// The modes the operator may command on this class
    /// ([`VehicleClass::modes`]); the ribbon shows these.
    pub modes: &'static [FlightMode],
    /// Flight phase.
    pub phase: FlightPhase,
    /// Roll (right wing down positive).
    pub roll_rad: f32,
    /// Pitch (nose up positive).
    pub pitch_rad: f32,
    /// Yaw (clockwise from north).
    pub yaw_rad: f32,
    /// Position relative to home, NED. From LOCAL_POSITION_NED, or from
    /// GLOBAL_POSITION_INT relative to the session's first fix.
    pub pos_ned_m: [f32; 3],
    /// Velocity, NED.
    pub vel_ned_mps: [f32; 3],
    /// Battery voltage.
    pub battery_v: f32,
    /// Remaining battery percent (0..100; meaningful only with
    /// `reported.battery_pct`).
    pub battery_pct: f32,
    /// Cells in series as the vehicle is set (`BAT_CELLS` parameter);
    /// 0 when not known (not read yet, or `BAT_CELLS` 0: the vehicle counts
    /// them from the voltage and does not report the count).
    pub battery_cells: u8,
    /// RC receiver delivering channels (from RC_CHANNELS). Until a vehicle
    /// reports RC_CHANNELS this follows the link, as before.
    pub rc_ok: bool,
    /// RC channels, us, as the vehicle sees them (`u16::MAX`: unused).
    pub rc_channels: [u16; 16],
    /// Channels the receiver delivers (0: no RC).
    pub rc_count: u8,
    /// Body rates as the vehicle reports them (ATTITUDE roll/pitch/yaw
    /// speed), rad/s: the gyro with the estimated bias taken off.
    pub rate_rps: [f32; 3],
    /// When the last ATTITUDE arrived, on the `time_us` clock (0: none yet).
    /// The board alignment tool averages only fresh attitudes.
    pub attitude_us: u64,
    /// What the first eight outputs get, us (SERVO_OUTPUT_RAW; 1000 = stop
    /// or idle, 2000 = full; 0 until the vehicle reports it).
    pub motor_out: [u16; 8],
    /// RC link quality 0..=100 percent (255: unknown).
    pub rc_lq_pct: u8,
    /// GNSS satellite count.
    pub gnss_sats: u8,
    /// The vehicle reports a critical state (MAVLink `MAV_STATE_CRITICAL`,
    /// e.g. a failed boot check on Oxipilot firmware).
    pub vehicle_critical: bool,
    /// The GCS log is recording (arming needs it).
    pub logging: bool,
    /// Parameters received from the vehicle so far.
    pub params_received: u16,
    /// Parameters the vehicle has (0: not known yet).
    pub params_total: u16,
    /// Last STATUSTEXT from the vehicle (empty if none). Every STATUSTEXT,
    /// in order, is handed out by [`TelemetrySource::drain_status`].
    #[serde(serialize_with = "text50")]
    pub status_text: [u8; 50],
    /// Latitude of the last GLOBAL_POSITION_INT fix, degrees x 1e7
    /// (meaningful only with `reported.global`).
    pub lat_1e7: i32,
    /// Longitude of the last fix, degrees x 1e7.
    pub lon_1e7: i32,
    /// Home latitude, degrees x 1e7 (with `reported.home`).
    pub home_lat_1e7: i32,
    /// Home longitude, degrees x 1e7.
    pub home_lon_1e7: i32,
    /// SYS_STATUS sensor bits (meaningful only with `reported.sensors`).
    pub sensors: SensorBits,
    /// When the last SYS_STATUS arrived, on the `time_us` clock (0: none
    /// yet), so the lamps can be marked old.
    pub sensors_us: u64,
    /// Which of the fields above the vehicle has reported.
    pub reported: Reported,
}

impl TelemetryFrame {
    /// Frame of a vehicle on the ground, disarmed.
    pub fn grounded(source: &'static str) -> Self {
        Self {
            time_us: 0,
            source,
            link: LinkState::Waiting,
            armed: false,
            mode: FlightMode::Stabilize,
            vehicle: VehicleClass::Unknown,
            mav_type: 0,
            modes: VehicleClass::Unknown.modes(),
            phase: FlightPhase::Unknown,
            roll_rad: 0.0,
            pitch_rad: 0.0,
            yaw_rad: 0.0,
            pos_ned_m: [0.0; 3],
            vel_ned_mps: [0.0; 3],
            battery_v: 0.0,
            battery_pct: 0.0,
            battery_cells: 0,
            rc_ok: false,
            rc_channels: [u16::MAX; 16],
            rc_count: 0,
            rate_rps: [0.0; 3],
            attitude_us: 0,
            motor_out: [0; 8],
            rc_lq_pct: 255,
            gnss_sats: 0,
            vehicle_critical: false,
            logging: false,
            params_received: 0,
            params_total: 0,
            status_text: [0; 50],
            lat_1e7: 0,
            lon_1e7: 0,
            home_lat_1e7: 0,
            home_lon_1e7: 0,
            sensors: SensorBits::default(),
            sensors_us: 0,
            reported: Reported::default(),
        }
    }

    /// Height above ground (inverse of the NED down axis).
    pub fn altitude_m(&self) -> f32 {
        -self.pos_ned_m[2]
    }

    /// Vertical speed, up positive.
    pub fn climb_rate_mps(&self) -> f32 {
        -self.vel_ned_mps[2]
    }
}

/// Event kind; the front end uses it to pick a color/icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EventKind {
    /// Arm / disarm.
    Arming,
    /// Mode change.
    ModeChange,
    /// The vehicle reports a failure or a severe STATUSTEXT.
    Failsafe,
    /// Link / source.
    Link,
    /// Refused command.
    Rejected,
    /// Air traffic rose to an alert level (station-side, display only).
    Traffic,
}

/// Event log entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    /// Source time (µs).
    pub time_us: u64,
    /// Kind.
    pub kind: EventKind,
    /// Description.
    pub text: String,
}

/// One STATUSTEXT as the vehicle sent it. The frame carries only the
/// latest; these are all of them, in order, so a burst (a calibration
/// side followed by the result) is not lost between two frames.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StatusText {
    /// Source time (µs) it arrived.
    pub time_us: u64,
    /// MAVLink severity (0 emergency .. 7 debug).
    pub severity: u8,
    /// The text.
    pub text: String,
}

/// One vehicle parameter as last reported (MAVLink PARAM_VALUE).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ParamEntry {
    /// Name (at most 16 characters).
    pub name: String,
    /// Value.
    pub value: f32,
    /// Index on the vehicle.
    pub index: u16,
    /// Number of parameters on the vehicle.
    pub count: u16,
    /// How many times the vehicle has reported this parameter. It changes
    /// with every PARAM_VALUE, so the UI sees the answer to a PARAM_SET even
    /// when the value stayed the same (a refused change).
    pub updates: u32,
}

/// Download state of one component's parameter list (a component other
/// than the autopilot, read only when asked: the OSD settings, Oxipilot
/// ADR-0027).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum ComponentState {
    /// Nobody asked for this component's list since the source opened.
    NotRequested,
    /// Asked; nothing has arrived yet.
    Waiting,
    /// Asked several times; the component never answered (no such
    /// component on this vehicle, or older firmware).
    NoAnswer,
    /// Some of the list has arrived.
    Loading,
    /// The whole list has arrived.
    Complete,
}

/// What the vehicle's `COMPONENT_METADATA` (#397) said: the general
/// metadata file's URI and CRC-32. The file itself is not served by the
/// vehicle (Oxipilot ADR-0048 section 4): the ground station finds it by
/// this CRC among the files it was given.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MetadataRef {
    /// CRC-32 of the general file.
    pub file_crc: u32,
    /// Its URI (Oxipilot: `general.json`).
    pub uri: String,
    /// The vehicle's `time_boot_ms` in the message.
    pub time_boot_ms: u32,
}

/// The parameters of one MAVLink component of the vehicle, kept apart from
/// every other component's (indices are per component).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ComponentParams {
    /// The vehicle's system id.
    pub system: u8,
    /// The component.
    pub component: u8,
    /// Download state.
    pub state: ComponentState,
    /// Parameters received so far.
    pub received: u16,
    /// Parameters the component has (0 until one arrived).
    pub total: u16,
    /// The parameters, by index.
    pub params: Vec<ParamEntry>,
    /// Names whose value differs from what the vehicle has stored: the
    /// values when the list first completed on this link, or at the last
    /// save the vehicle accepted.
    pub unsaved: Vec<String>,
}

/// How the vehicle answered a command (MAVLink `COMMAND_ACK`), or that it
/// did not answer in time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum AckOutcome {
    /// `MAV_RESULT_ACCEPTED`.
    Accepted,
    /// `MAV_RESULT_TEMPORARILY_REJECTED`.
    TemporarilyRejected,
    /// `MAV_RESULT_DENIED`.
    Denied,
    /// `MAV_RESULT_UNSUPPORTED` (and the other "not this way" results).
    Unsupported,
    /// `MAV_RESULT_FAILED`.
    Failed,
    /// `MAV_RESULT_CANCELLED`.
    Cancelled,
    /// No `COMMAND_ACK` within the timeout (link lost, vehicle restarted
    /// before answering, or the vehicle ignores the command).
    NoAnswer,
}

impl AckOutcome {
    /// Short English description for the event log.
    pub fn describe(self) -> &'static str {
        match self {
            AckOutcome::Accepted => "accepted",
            AckOutcome::TemporarilyRejected => "temporarily rejected",
            AckOutcome::Denied => "denied",
            AckOutcome::Unsupported => "not supported",
            AckOutcome::Failed => "failed",
            AckOutcome::Cancelled => "cancelled",
            AckOutcome::NoAnswer => "no answer",
        }
    }
}

/// The vehicle's answer to one command sent by the GCS, matched by the
/// ticket [`TelemetrySource::take_ticket`] handed out when it was sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CommandResult {
    /// Ticket of the command.
    pub id: u32,
    /// What was sent (e.g. "Arm", "SaveParams").
    pub command: String,
    /// The answer.
    pub outcome: AckOutcome,
}

fn text50<S: serde::Serializer>(t: &[u8; 50], s: S) -> Result<S::Ok, S::Error> {
    let end = t.iter().position(|&b| b == 0).unwrap_or(50);
    s.serialize_str(core::str::from_utf8(&t[..end]).unwrap_or(""))
}

/// Command sent to the vehicle.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    /// Arm the motors.
    Arm,
    /// Disarm the motors (`COMPONENT_ARM_DISARM` param1 0). Oxipilot
    /// refuses it in the air (DENIED).
    Disarm,
    /// Emergency stop: disarm even in the air (`COMPONENT_ARM_DISARM`
    /// param1 0, param2 21196). The motors stop at once; a flying vehicle
    /// falls. The vehicle always accepts it.
    ForceDisarm,
    /// Change mode.
    SetMode(FlightMode),
    /// Take off by the vehicle's own command (`MAV_CMD_NAV_TAKEOFF`, param7
    /// the height above the ground it stands on, m; params 1..6 unused).
    /// Oxipilot: armed and landed, in Stabilize or AltHold; it climbs in
    /// AltHold to the height, kept below its fence ceiling. OxiDeck always
    /// gives a height: without one the vehicle climbs to `TKO_ALT_MAX`, but
    /// today's firmware refuses a NaN param7 before its core does.
    Takeoff {
        /// Height above the ground the vehicle stands on, m (> 0).
        height_m: f32,
    },
    /// Land where it is (`MAV_CMD_NAV_LAND`; the position parameters are
    /// unused); Oxipilot disarms on the ground by itself.
    Land,
    /// Restart into OxiBoot, the board's own bootloader, and stay there on
    /// USB DFU (`MAV_CMD_PREFLIGHT_REBOOT_SHUTDOWN` param1 3; Oxipilot
    /// ADR-0042): the way to update the firmware or the board image
    /// (DFU regions `firmware`, `board`, `oxiboot`). A board still on an
    /// interim bootloader stays in that one; a board without a layout goes
    /// to the chip's ROM loader (the firmware's `firmware` line says which).
    RebootToOxiBoot,
    /// Restart into the chip's ROM loader (`MAV_CMD_PREFLIGHT_REBOOT_SHUTDOWN`
    /// param1 97, an Oxipilot value): for installing or recovering OxiBoot
    /// itself. The ROM loader can overwrite OxiBoot; the UI asks first.
    RebootToRomLoader,
    /// Plain restart (`MAV_CMD_PREFLIGHT_REBOOT_SHUTDOWN` param1 1): values
    /// read at boot (the board mounting `BRD_*`) take effect. Oxipilot
    /// refuses it while armed.
    Reboot,
    /// Ask the vehicle for all parameters.
    RequestParams,
    /// Store the vehicle's parameters in its flash
    /// (`MAV_CMD_PREFLIGHT_STORAGE`, param1 1); Oxipilot firmware restarts
    /// to write them, so choices that apply at boot take effect.
    SaveParams,
    /// Measure the gyro bias again (`MAV_CMD_PREFLIGHT_CALIBRATION`,
    /// param1 1). The vehicle must be disarmed and still; it reports the
    /// result about two seconds later as a STATUSTEXT ("gyro calibration
    /// done" / "... failed: vehicle moved"). Nothing is stored.
    CalibrateGyro,
    /// Start the six-side accelerometer calibration
    /// (`MAV_CMD_PREFLIGHT_CALIBRATION`, param5 1). Disarmed; the vehicle
    /// reports each measured side and the end as STATUSTEXT ("accel cal
    /// 3/6: nose up done [x-x--x]", "accel calibration done: Save to keep
    /// it"). The result is in `ACC_OFF_*` / `ACC_SCALE_*`, live until
    /// saved.
    CalibrateAccel,
    /// Spin one output while disarmed (`MAV_CMD_DO_MOTOR_TEST`, Oxipilot
    /// ADR-0015); `percent` 0 stops it. The UI repeats it while the button
    /// is held, so a lost link stops the motor within `timeout_s`.
    MotorTest {
        /// Output, 1-based in board order.
        output: u8,
        /// Throttle, percent.
        percent: f32,
        /// How long this command lasts, s (the vehicle caps it at 3 s).
        timeout_s: f32,
    },
    /// Ask the autopilot for its `COMPONENT_METADATA` (#397) with
    /// `MAV_CMD_REQUEST_MESSAGE` param1 397: the URI and CRC-32 of its
    /// general metadata file (Oxipilot ADR-0048 AO1), which names the
    /// `actuators.json` of its image.
    RequestComponentMetadata,
    /// Change a parameter of the autopilot; the vehicle answers with the
    /// value in effect.
    SetParam {
        /// Name.
        name: String,
        /// Requested value.
        value: f32,
    },
    /// Ask another component of the vehicle (not the autopilot) for its
    /// whole parameter list (`PARAM_REQUEST_LIST` addressed to it); the
    /// source then keeps that list complete like the autopilot's.
    RequestComponentParams(u8),
    /// Change a parameter of another component; the component answers
    /// with the value in effect. Needs that component's whole list (the
    /// type of the value comes from it); an integer parameter takes whole
    /// numbers only.
    SetComponentParam {
        /// Component.
        component: u8,
        /// Name.
        name: String,
        /// Requested value (for an integer parameter, the integer itself).
        value: f32,
    },
}

/// What the fly view and the MCP tool `get_flight_status` show besides the
/// frame: the height and its age, the take-off height, Stop motors and the
/// Bluetooth LE link's measurements.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FlyStatus {
    /// The vehicle reports armed.
    pub armed: bool,
    /// The reported mode's name (`None`: no HEARTBEAT yet).
    pub mode: Option<String>,
    /// The vehicle class (`Unknown` before the first HEARTBEAT).
    pub vehicle: VehicleClass,
    /// Height above home from LOCAL_POSITION_NED, m (`None`: never sent).
    pub height_m: Option<f32>,
    /// Age of that height, s.
    pub height_age_s: Option<f32>,
    /// Battery voltage, V.
    pub battery_v: Option<f32>,
    /// Battery charge, percent.
    pub battery_pct: Option<f32>,
    /// The vehicle's `RC_NEED` (1: it arms only with RC frames).
    pub rc_need: Option<f32>,
    /// The vehicle's `TKO_ALT_MAX`, m: the height Take off asks for.
    pub tko_alt_max_m: Option<f32>,
    /// The parameter list is complete (commands wait for it).
    pub params_complete: bool,
    /// Stop motors is repeating its forced disarm.
    pub stopping_motors: bool,
    /// The Bluetooth LE tunnel's measurements (`None` on serial and UDP).
    pub link: Option<crate::crtp_tunnel::LinkStats>,
}

/// Telemetry source contract.
///
/// Time is an argument (same discipline as the core): the source does not
/// look at the wall clock itself, the caller supplies the elapsed time. This
/// keeps the producer deterministic and testable.
pub trait TelemetrySource: Send {
    /// Advances the source by `dt_s` and returns the current frame.
    fn step(&mut self, dt_s: f32) -> TelemetryFrame;
    /// Drains the events accumulated since the last call.
    fn drain_events(&mut self) -> Vec<Event>;
    /// Sends a command; a refusal comes back as an English reason.
    fn command(&mut self, cmd: Command) -> Result<(), String>;
    /// The autopilot's parameters known so far (the component whose
    /// HEARTBEAT named the vehicle), by index (empty if the source has
    /// none). Other components' parameters are never mixed in.
    fn params(&self) -> Vec<ParamEntry> {
        Vec::new()
    }
    /// The parameters of another component of the vehicle (`None`: this
    /// source has no vehicle components).
    fn component_params(&self, _component: u8) -> Option<ComponentParams> {
        None
    }
    /// The vehicle's last `COMPONENT_METADATA` answer (`None`: none yet, or
    /// a source without a vehicle).
    fn component_metadata(&self) -> Option<MetadataRef> {
        None
    }
    /// Which board the vehicle is and what it runs (`None`: a source
    /// without a vehicle).
    fn board_identity(&self) -> Option<crate::identity::BoardIdentity> {
        None
    }
    /// Ticket of the command the last successful [`command`](Self::command)
    /// sent, when the vehicle is expected to answer it (`COMMAND_ACK`);
    /// its answer comes later from [`drain_results`](Self::drain_results).
    fn take_ticket(&mut self) -> Option<u32> {
        None
    }
    /// Answers (or timeouts) of ticketed commands since the last call.
    fn drain_results(&mut self) -> Vec<CommandResult> {
        Vec::new()
    }
    /// Every STATUSTEXT received since the last call, oldest first.
    fn drain_status(&mut self) -> Vec<StatusText> {
        Vec::new()
    }
    /// Writes events that did not come from this source (GCS-side notes)
    /// to its log, as [`drain_events`](Self::drain_events) does for its own.
    fn record_events(&mut self, _events: &[Event]) {}
    /// The pre-flight checklist now (without a vehicle: everything but the
    /// link and the GCS log is unknown).
    fn preflight(&self) -> crate::preflight::Checklist {
        crate::preflight::Checklist::disconnected()
    }
    /// Lists, downloads or cancels the vehicle's flight logs.
    ///
    /// # Errors
    /// No vehicle, armed, or an operation already running.
    fn log_command(&mut self, _cmd: crate::vehicle_logs::LogCommand) -> Result<(), String> {
        Err("not connected: choose a MAVLink source and press Connect".into())
    }
    /// The log client's state (`None`: this source has no vehicle logs).
    fn log_status(&self) -> Option<crate::vehicle_logs::LogStatus> {
        None
    }
    /// Stop motors: a forced disarm now, repeated every 100 ms while the
    /// vehicle still reports armed, every 500 ms after 2 s, for at most
    /// 30 s. No confirmation (the UI guards it with a press-and-hold); a
    /// flying vehicle falls.
    ///
    /// # Errors
    /// Why the first forced disarm was not sent (no vehicle).
    fn stop_motors(&mut self) -> Result<(), String> {
        Err("not connected: choose a MAVLink source and press Connect".into())
    }
    /// Air traffic the vehicle forwards, with distances and levels from
    /// `settings` (`None`: this source carries none).
    fn traffic(
        &self,
        _settings: &crate::traffic::AlertSettings,
    ) -> Option<crate::traffic::TrafficSnapshot> {
        None
    }
    /// What the fly view shows besides the frame (`None`: no MAVLink
    /// source).
    fn fly_status(&self) -> Option<FlyStatus> {
        None
    }
}

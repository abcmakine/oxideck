// SPDX-License-Identifier: GPL-3.0-or-later
//! MAVLink 2 / UDP telemetri kaynağı (hazırlık katmanı).
//!
//! Firmware'de henüz MAVLink yok; bu modül GCS tarafını hazır tutar:
//! gelen HEARTBEAT, ATTITUDE, GLOBAL_POSITION_INT, LOCAL_POSITION_NED,
//! SYS_STATUS, GPS_RAW_INT iletilerini [`TelemetryFrame`]'e çevirir; Arm /
//! Disarm komutunu `COMMAND_LONG(MAV_CMD_COMPONENT_ARM_DISARM)` olarak yollar
//! ve 1 Hz GCS HEARTBEAT'i gönderir.
//!
//! Kodlama/çözme `mavlink` crate'iyle (MIT/Apache-2.0) yapılır; tamamı bu
//! dosyada, [`TelemetrySource`] arayüzünün arkasındadır. Projenin kendi
//! `oxi-mavlink` crate'i (crates/mavlink, Apache-2.0) commit edilince yalnızca
//! bu modül ona geçirilir; arayüz ve ön yüz değişmez.
//!
//! **Mode numbers** follow the Oxipilot contract (`oxi_mavlink::custom_mode`,
//! ADR-0011): 0 Disarmed, 1 Manual, 2 Stabilize, 3 AltHold, 4 PositionHold,
//! 5 Mission, 6 Return, 7 Land, 8 SafetyOverride. Mode changes are sent as
//! `MAV_CMD_DO_SET_MODE` (param1 = custom mode enabled, param2 = number).
//!
//! **Parameters:** as soon as the vehicle's HEARTBEAT is seen the whole list
//! is requested (`PARAM_REQUEST_LIST`), as Mission Planner and QGroundControl
//! do; indices still missing after a pause are asked one by one
//! (`PARAM_REQUEST_READ`). Commands that act on the vehicle wait until the
//! list is complete; disarm and the bootloader reboot never wait. When the
//! link goes silent the list is dropped and read again on return, because
//! the vehicle may have restarted with other values. Every
//! `PARAM_VALUE` is kept by index; `PARAM_SET` is answered by the vehicle with the value in
//! effect, which replaces the stored one.

use crate::telemetry::{
    Command, Event, EventKind, FlightMode, FlightPhase, LinkState, ParamEntry, TelemetryFrame,
    TelemetrySource,
};
use mavlink::dialects::common::{
    COMMAND_LONG_DATA, HEARTBEAT_DATA, MavAutopilot, MavCmd, MavMessage, MavModeFlag, MavParamType,
    MavState, MavType, PARAM_REQUEST_LIST_DATA, PARAM_REQUEST_READ_DATA, PARAM_SET_DATA,
};
use mavlink::{MavHeader, MavlinkReader};
use std::collections::BTreeMap;
use std::net::{SocketAddr, UdpSocket};
use std::time::Duration;

/// Varsayılan dinleme adresi (MAVLink GCS geleneği).
pub const DEFAULT_LISTEN: &str = "0.0.0.0:14550";
/// Bu süre veri gelmezse bağlantı "bekleniyor" sayılır.
pub const LINK_TIMEOUT_US: u64 = 2_000_000;
/// GCS'nin MAVLink sistem kimliği (yer istasyonları için alışılmış değer).
pub const GCS_SYSTEM_ID: u8 = 255;
const GCS_COMPONENT_ID: u8 = 190; // MAV_COMP_ID_MISSIONPLANNER aralığı: genel GCS
const HEARTBEAT_PERIOD_US: u64 = 1_000_000;
/// No new parameter for this long: ask again (list, or the missing ones).
const PARAM_RETRY_US: u64 = 1_500_000;
/// Missing parameters asked for at once.
const PARAM_READ_BATCH: usize = 16;

/// `custom_mode` -> mode shown in the UI (Oxipilot contract; modes the UI
/// does not show are `None`).
pub fn mode_from_custom(custom_mode: u32) -> Option<FlightMode> {
    match custom_mode {
        1 => Some(FlightMode::Manual),
        2 => Some(FlightMode::Stabilize),
        3 => Some(FlightMode::AltHold),
        4 => Some(FlightMode::PositionHold),
        5 => Some(FlightMode::Mission),
        6 => Some(FlightMode::ReturnToLaunch),
        7 | 8 => Some(FlightMode::Land),
        _ => None,
    }
}

/// Mode -> `custom_mode` (Oxipilot contract).
pub fn custom_from_mode(m: FlightMode) -> u32 {
    match m {
        FlightMode::Manual => 1,
        FlightMode::Stabilize => 2,
        FlightMode::AltHold => 3,
        FlightMode::PositionHold => 4,
        FlightMode::Mission => 5,
        FlightMode::ReturnToLaunch => 6,
        FlightMode::Land => 7,
    }
}

/// İletilerden derlenen araç durumu. Ağdan bağımsızdır; test edilebilir.
#[derive(Debug, Clone)]
pub struct MavlinkState {
    frame: TelemetryFrame,
    /// Son alınan iletinin zamanı (µs); hiç alınmadıysa `None`.
    last_rx_us: Option<u64>,
    /// Aracın sistem/bileşen kimliği (ilk HEARTBEAT'ten).
    target: Option<(u8, u8)>,
    events: Vec<Event>,
    /// Parameters by index.
    params: BTreeMap<u16, (ParamEntry, MavParamType)>,
    /// STATUSTEXT kinds already logged (see [`status_key`]).
    status_seen: Vec<String>,
}

/// Most STATUSTEXT kinds remembered before the memory is reset.
const STATUS_KINDS_MAX: usize = 64;

/// Kind of a STATUSTEXT line: its text with the digits removed, plus whether
/// it is an error. Oxipilot firmware rotates several 1 Hz status lines (boot,
/// loop timing, baro, parameters, firmware CRC) whose numbers change, so
/// comparing with the previous text logged every line again; the event log
/// now gets each kind once and the latest text stays in the frame.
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
    /// Boş durum.
    pub fn new() -> Self {
        Self {
            frame: TelemetryFrame::grounded("mavlink-udp"),
            last_rx_us: None,
            target: None,
            events: Vec::new(),
            params: BTreeMap::new(),
            status_seen: Vec::new(),
        }
    }

    /// Hedef araç (sistem, bileşen).
    pub fn target(&self) -> Option<(u8, u8)> {
        self.target
    }

    /// Güncel kare.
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

    /// Tek bir iletiyi duruma uygular.
    pub fn apply(&mut self, now_us: u64, header: &MavHeader, msg: &MavMessage) {
        // Başka bir GCS'nin yayınını araç sanma.
        if let MavMessage::HEARTBEAT(hb) = msg
            && hb.mavtype == MavType::MAV_TYPE_GCS
        {
            return;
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
                            "Araç bulundu: sistem {}, bileşen {}",
                            header.system_id, header.component_id
                        ),
                    });
                }
                let armed = hb
                    .base_mode
                    .contains(MavModeFlag::MAV_MODE_FLAG_SAFETY_ARMED);
                if armed != f.armed {
                    f.armed = armed;
                    let t = if armed { "Arm edildi" } else { "Disarm" };
                    self.push(now_us, EventKind::Arming, t.into());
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
            MavMessage::ATTITUDE(a) => {
                f.roll_rad = a.roll;
                f.pitch_rad = a.pitch;
                f.yaw_rad = a.yaw;
            }
            MavMessage::LOCAL_POSITION_NED(p) => {
                f.pos_ned_m = [p.x, p.y, p.z];
                f.vel_ned_mps = [p.vx, p.vy, p.vz];
                f.reported.position = true;
            }
            MavMessage::GLOBAL_POSITION_INT(g) => {
                // Without a local position, at least show height and velocity.
                f.reported.position = true;
                f.pos_ned_m[2] = -(g.relative_alt as f32) * 1e-3;
                f.vel_ned_mps = [
                    f32::from(g.vx) * 0.01,
                    f32::from(g.vy) * 0.01,
                    f32::from(g.vz) * 0.01,
                ];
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
            }
            MavMessage::SYS_STATUS(s) => {
                if s.voltage_battery != u16::MAX {
                    f.battery_v = f32::from(s.voltage_battery) * 1e-3;
                    f.reported.battery = true;
                }
                if s.battery_remaining >= 0 {
                    f.battery_pct = f32::from(s.battery_remaining);
                }
            }
            MavMessage::STATUSTEXT(st) => {
                let mut text = [0u8; 50];
                let raw: [u8; 50] = st.text.into();
                text.copy_from_slice(&raw);
                self.frame.status_text = text;
                let end = text.iter().position(|&b| b == 0).unwrap_or(50);
                let msg = String::from_utf8_lossy(&text[..end]).into_owned();
                // Each kind of status line is logged once (see `status_key`).
                let key = status_key(st.severity as u8, &msg);
                if !self.status_seen.contains(&key) {
                    if self.status_seen.len() >= STATUS_KINDS_MAX {
                        self.status_seen.clear();
                    }
                    self.status_seen.push(key);
                    let kind = if (st.severity as u8) <= 3 {
                        EventKind::Failsafe
                    } else {
                        EventKind::Link
                    };
                    self.push(now_us, kind, format!("Vehicle: {msg}"));
                }
            }
            MavMessage::PARAM_VALUE(p) => {
                let name = p.param_id.to_str().unwrap_or("").to_string();
                let entry = ParamEntry {
                    name,
                    value: p.param_value,
                    index: p.param_index,
                    count: p.param_count,
                };
                self.params.insert(p.param_index, (entry, p.param_type));
            }
            MavMessage::GPS_RAW_INT(g) => {
                f.reported.gnss = true;
                f.gnss_sats = if g.satellites_visible == u8::MAX {
                    0
                } else {
                    g.satellites_visible
                };
            }
            _ => {}
        }
    }

    /// Bir UDP datagramındaki tüm MAVLink çerçevelerini uygular; çözülen
    /// ileti sayısını döndürür. Bozuk veri sessizce atlanır.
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
        // Okuyucu CRC'si tutmayan baytları atlayarak bir sonraki geçerli
        // çerçeveyi arar; veri bitince G/Ç hatası (EOF) döner. Çözülemeyen
        // (bu lehçede olmayan) ileti atlanır. Sonsuz döngüye karşı üst sınır.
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

    /// `now_us` anındaki bağlantı durumu.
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

    /// (received, total) of the vehicle's parameter list; total is 0 until
    /// the first `PARAM_VALUE`.
    pub fn param_progress(&self) -> (u16, u16) {
        let total = self
            .params
            .values()
            .map(|(e, _)| e.count)
            .max()
            .unwrap_or(0);
        let got = self.params.keys().filter(|&&i| i < total).count();
        (u16::try_from(got).unwrap_or(u16::MAX), total)
    }

    /// Drops the parameters received so far (the link was lost).
    pub fn forget_params(&mut self) {
        self.params.clear();
    }

    /// The whole list has arrived.
    pub fn params_complete(&self) -> bool {
        let (got, total) = self.param_progress();
        total > 0 && got >= total
    }

    /// Indices not received yet, at most `n`.
    pub fn missing_params(&self, n: usize) -> Vec<u16> {
        let (_, total) = self.param_progress();
        (0..total)
            .filter(|i| !self.params.contains_key(i))
            .take(n)
            .collect()
    }

    /// Parameters received so far, by index.
    pub fn params(&self) -> Vec<ParamEntry> {
        self.params.values().map(|(e, _)| e.clone()).collect()
    }

    fn param_type(&self, name: &str) -> MavParamType {
        self.params
            .values()
            .find(|(e, _)| e.name == name)
            .map_or(MavParamType::MAV_PARAM_TYPE_REAL32, |(_, t)| *t)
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

/// `MAV_CMD_PREFLIGHT_REBOOT_SHUTDOWN` with param1 = 3: reboot and stay in
/// the bootloader (Oxipilot firmware enters USB DFU).
pub fn reboot_to_bootloader(target: (u8, u8)) -> MavMessage {
    MavMessage::COMMAND_LONG(COMMAND_LONG_DATA {
        param1: 3.0,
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

/// Arm/disarm için COMMAND_LONG iletisi.
pub fn arm_command(target: (u8, u8), arm: bool) -> MavMessage {
    MavMessage::COMMAND_LONG(COMMAND_LONG_DATA {
        param1: if arm { 1.0 } else { 0.0 },
        command: MavCmd::MAV_CMD_COMPONENT_ARM_DISARM,
        target_system: target.0,
        target_component: target.1,
        ..COMMAND_LONG_DATA::DEFAULT
    })
}

/// GCS HEARTBEAT'i.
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

/// İletiyi MAVLink 2 çerçevesine kodlar.
pub fn encode(seq: u8, msg: &MavMessage) -> Vec<u8> {
    let mut out = Vec::with_capacity(64);
    let header = MavHeader {
        system_id: GCS_SYSTEM_ID,
        component_id: GCS_COMPONENT_ID,
        sequence: seq,
    };
    // Vec'e yazma başarısız olamaz.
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
        /// `None` while the port is gone.
        port: Option<serial2::SerialPort>,
        name: String,
        /// When the port was last (re)opened or tried, source time.
        tried_us: u64,
    },
}

/// While there is no vehicle data on a serial source, the port is closed
/// and opened again this often.
const SERIAL_REOPEN_US: u64 = 1_000_000;

fn open_port(name: &str) -> std::io::Result<serial2::SerialPort> {
    let mut p = serial2::SerialPort::open(name, 115_200)?;
    p.set_read_timeout(Duration::from_millis(1))?;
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
}

/// The UDP flavour keeps its old name for callers and tests.
pub type MavlinkUdpSource = MavlinkSource;

impl MavlinkSource {
    /// Listens on UDP `addr` (e.g. `0.0.0.0:14550`).
    pub fn bind(addr: &str) -> std::io::Result<Self> {
        let socket = UdpSocket::bind(addr)?;
        socket.set_nonblocking(true)?;
        let text = format!("MAVLink UDP dinleniyor: {}", socket.local_addr()?);
        Ok(Self::with(
            Transport::Udp { socket, peer: None },
            "mavlink-udp",
            text,
        ))
    }

    /// Opens a serial port (`COM6`, `/dev/ttyACM0`). The baud rate does not
    /// matter for USB CDC; 115200 suits serial radios.
    pub fn open_serial(port: &str) -> std::io::Result<Self> {
        let p = open_port(port)?;
        let text = format!("MAVLink serial opened: {port}");
        Ok(Self::with(
            Transport::Serial {
                port: Some(p),
                name: port.to_string(),
                tried_us: 0,
            },
            "mavlink-serial",
            text,
        ))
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
        }
    }

    /// Downloads the parameter list once the vehicle is known: the whole
    /// list first, then the missing indices whenever arrivals stall.
    fn sync_params(&mut self) {
        let Some((s, c)) = self.state.target() else {
            return;
        };
        if self.state.params_complete() {
            return;
        }
        let (got, _) = self.state.param_progress();
        let now = self.time_us;
        match self.param_sync {
            Some((_, n)) if n != got => self.param_sync = Some((now, got)),
            Some((t, _)) if now.saturating_sub(t) < PARAM_RETRY_US => {}
            _ => {
                let first = self.param_sync.is_none();
                self.param_sync = Some((now, got));
                let missing = self.state.missing_params(PARAM_READ_BATCH);
                if first || missing.is_empty() {
                    let _ = self.send(&MavMessage::PARAM_REQUEST_LIST(PARAM_REQUEST_LIST_DATA {
                        target_system: s,
                        target_component: c,
                    }));
                } else {
                    for i in missing {
                        let _ = self.send(&param_read(s, c, i));
                    }
                }
            }
        }
    }

    /// Bound local address (UDP only; tests bind port 0).
    pub fn local_addr(&self) -> std::io::Result<SocketAddr> {
        match &self.transport {
            Transport::Udp { socket, .. } => socket.local_addr(),
            Transport::Serial { .. } => Err(std::io::Error::other("serial source has no address")),
        }
    }

    fn connected(&self) -> bool {
        match &self.transport {
            Transport::Udp { peer, .. } => peer.is_some(),
            Transport::Serial { port, .. } => port.is_some(),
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
        match &self.transport {
            Transport::Udp { socket, peer } => {
                let peer = peer.ok_or("Henüz araçtan veri gelmedi; hedef adres bilinmiyor")?;
                socket
                    .send_to(&bytes, peer)
                    .map(|_| ())
                    .map_err(|e| format!("UDP gönderilemedi: {e}"))
            }
            Transport::Serial { port, name, .. } => match port.as_ref() {
                Some(p) => p
                    .write_all(&bytes)
                    .map_err(|e| format!("serial write failed: {e}")),
                None => Err(format!("{name} is not there (vehicle restarting?)")),
            },
        }
    }

    /// Serial only: while no vehicle data arrives, closes the port and
    /// opens it again by name once a second, so a board that restarted
    /// (and came back as a new USB device) is picked up without the user
    /// disconnecting and connecting.
    fn reopen_serial(&mut self, link: LinkState) {
        let Transport::Serial {
            port,
            name,
            tried_us,
        } = &mut self.transport
        else {
            return;
        };
        if link == LinkState::Connected && port.is_some() {
            *tried_us = self.time_us;
            return;
        }
        if self.time_us.saturating_sub(*tried_us) < SERIAL_REOPEN_US {
            return;
        }
        *tried_us = self.time_us;
        // Drop the old handle first: Windows refuses a second open.
        let had = port.take().is_some();
        match open_port(name) {
            Ok(p) => {
                *port = Some(p);
                if !had {
                    self.state.push(
                        self.time_us,
                        EventKind::Link,
                        format!("{name} is back: port opened again"),
                    );
                }
            }
            Err(_) if had => {
                self.state.push(
                    self.time_us,
                    EventKind::Link,
                    format!("{name} is gone (vehicle restarting or unplugged); waiting for it"),
                );
            }
            Err(_) => {}
        }
    }

    /// Drains whatever arrived (never blocks for long).
    fn receive(&mut self) {
        let mut buf = [0u8; 2048];
        match &mut self.transport {
            Transport::Udp { socket, peer } => {
                while let Ok((n, from)) = socket.recv_from(&mut buf) {
                    let rec = &mut self.rec;
                    let got = self
                        .state
                        .apply_datagram_with(self.time_us, &buf[..n], |h, m| {
                            if let Some(r) = rec.as_mut() {
                                r.message(*h, m);
                            }
                        });
                    if got > 0 {
                        *peer = Some(from);
                    }
                }
            }
            Transport::Serial { port, .. } => {
                let Some(p) = port.as_mut() else { return };
                // 1 ms read timeout: stop at the first empty read.
                loop {
                    match p.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            let rec = &mut self.rec;
                            self.state
                                .apply_datagram_with(self.time_us, &buf[..n], |h, m| {
                                    if let Some(r) = rec.as_mut() {
                                        r.message(*h, m);
                                    }
                                });
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::TimedOut => break,
                        Err(_) => {
                            // The device is gone (unplugged or restarting).
                            *port = None;
                            break;
                        }
                    }
                }
            }
        }
    }
}

impl TelemetrySource for MavlinkSource {
    fn step(&mut self, dt_s: f32) -> TelemetryFrame {
        if dt_s.is_finite() && dt_s > 0.0 {
            self.time_us += (dt_s.min(0.5) * 1e6) as u64;
        }
        self.receive();
        let link = self.state.link_state(self.time_us);
        self.reopen_serial(link);
        if link != self.last_link {
            let t = match link {
                LinkState::Connected => "MAVLink verisi alınıyor",
                _ => "MAVLink verisi kesildi (2 s)",
            };
            self.state.push(self.time_us, EventKind::Link, t.into());
            if link != LinkState::Connected {
                // The vehicle may come back restarted (Save and reboot, a
                // watchdog reset, new firmware): what it has is read again
                // rather than trusted from before the silence.
                self.state.forget_params();
                self.param_sync = None;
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
            self.sync_params();
        }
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

    fn command(&mut self, cmd: Command) -> Result<(), String> {
        let r = match cmd {
            // GCS interlock: no arming without a ground-station log, so a
            // flight can always be reconstructed from the ground side.
            // Disarm is never blocked.
            Command::Arm if self.rec.is_none() => Err(
                "arming blocked: the GCS log is not recording (see the log folder event)".into(),
            ),
            // Like Mission Planner / QGroundControl: act on the vehicle only
            // once its parameters are known. Disarm and the bootloader
            // reboot never wait.
            Command::Arm | Command::SetMode(_) | Command::SetParam { .. } | Command::SaveParams
                if self.state.target().is_some() && !self.state.params_complete() =>
            {
                let (got, total) = self.state.param_progress();
                Err(format!(
                    "parameters still loading ({got}/{total}); commands wait for the full list"
                ))
            }
            Command::Arm | Command::Disarm => match self.state.target() {
                Some(t) => self.send(&arm_command(t, cmd == Command::Arm)),
                None => Err("Araç HEARTBEAT'i alınmadı".into()),
            },
            Command::SetMode(m) => match self.state.target() {
                Some(t) => self.send(&mode_command(t, m)),
                None => Err("Araç HEARTBEAT'i alınmadı".into()),
            },
            Command::RebootToBootloader => match self.state.target() {
                Some(t) => self.send(&reboot_to_bootloader(t)),
                None => Err("Araç HEARTBEAT'i alınmadı".into()),
            },
            Command::SaveParams => match self.state.target() {
                Some(t) => self.send(&save_params(t)),
                None => Err("Araç HEARTBEAT'i alınmadı".into()),
            },
            Command::MotorTest {
                output,
                percent,
                timeout_s,
            } => match self.state.target() {
                Some(t) => self.send(&motor_test(t, output, percent, timeout_s)),
                None => Err("no vehicle HEARTBEAT yet".into()),
            },
            Command::RequestParams => match self.state.target() {
                Some((s, c)) => {
                    self.send(&MavMessage::PARAM_REQUEST_LIST(PARAM_REQUEST_LIST_DATA {
                        target_system: s,
                        target_component: c,
                    }))
                }
                None => Err("Araç HEARTBEAT'i alınmadı".into()),
            },
            Command::SetParam { ref name, value } => match self.state.target() {
                Some((s, c)) => {
                    let ty = self.state.param_type(name);
                    self.send(&MavMessage::PARAM_SET(PARAM_SET_DATA {
                        param_value: value,
                        target_system: s,
                        target_component: c,
                        param_id: name.as_str().into(),
                        param_type: ty,
                    }))
                }
                None => Err("Araç HEARTBEAT'i alınmadı".into()),
            },
        };
        let now = self.time_us;
        match &r {
            Ok(()) => self
                .state
                .push(now, EventKind::Link, format!("Komut gönderildi: {cmd:?}")),
            Err(e) => self
                .state
                .push(now, EventKind::Rejected, format!("Komut reddedildi: {e}")),
        }
        r
    }
}

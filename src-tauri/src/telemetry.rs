// SPDX-License-Identifier: GPL-3.0-or-later
//! Kaynaktan bağımsız telemetri tipleri ve kaynak sözleşmesi.
//!
//! The front end only sees these types (as JSON). Every data source (MAVLink
//! over UDP or serial) implements the same [`TelemetrySource`] contract, so
//! sources plug in without changing the UI.
//!
//! Birimler alan adının son ekindedir (`_rad`, `_m`, `_mps`, `_v`), çerçeve de
//! (`_ned`). Otopilotla sözleşme kod değil MAVLink 2 olduğu için çekirdeğin
//! `core-types`'ı yerine burada ayrı, küçük bir tip kümesi tutulur.

use serde::{Deserialize, Serialize};

/// Uçuş modu. Adlar çekirdekteki Faz 1 modlarıyla aynı anlamı taşır.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FlightMode {
    /// Rate mode: the sticks command body rates, nothing levels the vehicle.
    Manual,
    /// Elle yönelim kontrolü.
    Stabilize,
    /// İrtifa tutma.
    AltHold,
    /// Konum tutma.
    PositionHold,
    /// İniş (elle veya failsafe).
    Land,
    /// Return to launch.
    ReturnToLaunch,
    /// Mission.
    Mission,
}

impl FlightMode {
    /// Arayüzde gösterilen Türkçe ad.
    pub fn label(self) -> &'static str {
        match self {
            FlightMode::Manual => "Manual",
            FlightMode::Stabilize => "Stabilize",
            FlightMode::AltHold => "İrtifa tutma",
            FlightMode::PositionHold => "Konum tutma",
            FlightMode::Land => "İniş",
            FlightMode::ReturnToLaunch => "Return",
            FlightMode::Mission => "Mission",
        }
    }

    /// Ön yüzden gelen metni moda çevirir; bilinmeyen ad `None` döner.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "Manual" => Some(FlightMode::Manual),
            "Stabilize" => Some(FlightMode::Stabilize),
            "AltHold" => Some(FlightMode::AltHold),
            "PositionHold" => Some(FlightMode::PositionHold),
            "Land" => Some(FlightMode::Land),
            "ReturnToLaunch" => Some(FlightMode::ReturnToLaunch),
            "Mission" => Some(FlightMode::Mission),
            _ => None,
        }
    }
}

/// Flight phase (display only).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FlightPhase {
    /// Yerde, disarm.
    Idle,
    /// Arm edildi, motorlar dönüyor, henüz kalkmadı.
    Spool,
    /// Kalkış / tırmanış.
    Climb,
    /// Hedef irtifada tutma.
    Hold,
    /// Alçalma.
    Descend,
    /// Yere değdi, otomatik disarm bekleniyor.
    Landed,
    /// Kaynak evre bildirmiyor (ör. MAVLink).
    Unknown,
}

/// Bağlantı durumu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LinkState {
    /// Veri akıyor.
    Connected,
    /// Kaynak açık ama bir süredir veri yok.
    Waiting,
    /// Kaynak kapalı.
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
    /// LOCAL_POSITION_NED or GLOBAL_POSITION_INT arrived.
    pub position: bool,
    /// GPS_RAW_INT arrived.
    pub gnss: bool,
    /// RC_CHANNELS arrived (the vehicle reports its receiver).
    pub rc: bool,
}

/// One telemetry frame, sent to the front end at about 30 Hz.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct TelemetryFrame {
    /// Kaynağın başlangıcından beri geçen süre (µs).
    pub time_us: u64,
    /// Source name ("none", "mavlink-udp", "mavlink-serial").
    pub source: &'static str,
    /// Bağlantı durumu.
    pub link: LinkState,
    /// Arm durumu.
    pub armed: bool,
    /// Uçuş modu.
    pub mode: FlightMode,
    /// Uçuş evresi.
    pub phase: FlightPhase,
    /// Yatış (sağ kanat aşağı pozitif).
    pub roll_rad: f32,
    /// Yunuslama (burun yukarı pozitif).
    pub pitch_rad: f32,
    /// Sapma (kuzeyden saat yönünde).
    pub yaw_rad: f32,
    /// Ev noktasına göre konum, NED.
    pub pos_ned_m: [f32; 3],
    /// Hız, NED.
    pub vel_ned_mps: [f32; 3],
    /// Pil gerilimi.
    pub battery_v: f32,
    /// Kalan pil yüzdesi (0..100).
    pub battery_pct: f32,
    /// RC receiver delivering channels (from RC_CHANNELS). Until a vehicle
    /// reports RC_CHANNELS this follows the link, as before.
    pub rc_ok: bool,
    /// RC channels, us, as the vehicle sees them (`u16::MAX`: unused).
    pub rc_channels: [u16; 16],
    /// Channels the receiver delivers (0: no RC).
    pub rc_count: u8,
    /// What the first eight outputs get, us (SERVO_OUTPUT_RAW; 1000 = stop
    /// or idle, 2000 = full; 0 until the vehicle reports it).
    pub motor_out: [u16; 8],
    /// RC link quality 0..=100 percent (255: unknown).
    pub rc_lq_pct: u8,
    /// GNSS uydu sayısı.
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
    /// Last STATUSTEXT from the vehicle (empty if none).
    #[serde(serialize_with = "text50")]
    pub status_text: [u8; 50],
    /// Which of the fields above the vehicle has reported.
    pub reported: Reported,
}

impl TelemetryFrame {
    /// Yerdeki, disarm bir aracın karesi.
    pub fn grounded(source: &'static str) -> Self {
        Self {
            time_us: 0,
            source,
            link: LinkState::Waiting,
            armed: false,
            mode: FlightMode::Stabilize,
            phase: FlightPhase::Unknown,
            roll_rad: 0.0,
            pitch_rad: 0.0,
            yaw_rad: 0.0,
            pos_ned_m: [0.0; 3],
            vel_ned_mps: [0.0; 3],
            battery_v: 0.0,
            battery_pct: 0.0,
            rc_ok: false,
            rc_channels: [u16::MAX; 16],
            rc_count: 0,
            motor_out: [0; 8],
            rc_lq_pct: 255,
            gnss_sats: 0,
            vehicle_critical: false,
            logging: false,
            params_received: 0,
            params_total: 0,
            status_text: [0; 50],
            reported: Reported::default(),
        }
    }

    /// Yerden yükseklik (NED aşağı ekseninin tersi).
    pub fn altitude_m(&self) -> f32 {
        -self.pos_ned_m[2]
    }

    /// Dikey hız, yukarı pozitif.
    pub fn climb_rate_mps(&self) -> f32 {
        -self.vel_ned_mps[2]
    }
}

/// Olay türü; ön yüz renk/simge seçimi için kullanır.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EventKind {
    /// Arm / disarm.
    Arming,
    /// Mod değişimi.
    ModeChange,
    /// Evre değişimi (kalkış, iniş...).
    Phase,
    /// RC kaybı veya geri gelişi.
    Rc,
    /// Failsafe tetiklendi.
    Failsafe,
    /// Pil uyarısı.
    Battery,
    /// Bağlantı / kaynak.
    Link,
    /// Reddedilen komut.
    Rejected,
}

/// Olay günlüğü kaydı.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    /// Kaynak zamanı (µs).
    pub time_us: u64,
    /// Tür.
    pub kind: EventKind,
    /// Türkçe açıklama.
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
}

fn text50<S: serde::Serializer>(t: &[u8; 50], s: S) -> Result<S::Ok, S::Error> {
    let end = t.iter().position(|&b| b == 0).unwrap_or(50);
    s.serialize_str(core::str::from_utf8(&t[..end]).unwrap_or(""))
}

/// Araca gönderilen komut.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    /// Motorları arm et.
    Arm,
    /// Motorları disarm et.
    Disarm,
    /// Mod değiştir.
    SetMode(FlightMode),
    /// Reboot the flight controller into its USB DFU bootloader (for
    /// flashing firmware or a board image).
    RebootToBootloader,
    /// Ask the vehicle for all parameters.
    RequestParams,
    /// Store the vehicle's parameters in its flash
    /// (`MAV_CMD_PREFLIGHT_STORAGE`, param1 1); Oxipilot firmware restarts
    /// to write them, so choices that apply at boot take effect.
    SaveParams,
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
    /// Change a parameter; the vehicle answers with the value in effect.
    SetParam {
        /// Name.
        name: String,
        /// Requested value.
        value: f32,
    },
}

/// Telemetri kaynağı sözleşmesi.
///
/// Zaman argümandır (çekirdekle aynı disiplin): kaynak duvar saatine kendisi
/// bakmaz, çağıran geçen süreyi verir. Bu, üreticiyi deterministik ve
/// test edilebilir kılar.
pub trait TelemetrySource: Send {
    /// Kaynağı `dt_s` kadar ilerletir ve güncel kareyi döndürür.
    fn step(&mut self, dt_s: f32) -> TelemetryFrame;
    /// Son çağrıdan beri biriken olayları boşaltır.
    fn drain_events(&mut self) -> Vec<Event>;
    /// Komut uygular; reddedilirse Türkçe gerekçe döner.
    fn command(&mut self, cmd: Command) -> Result<(), String>;
    /// Parameters known so far, by index (empty if the source has none).
    fn params(&self) -> Vec<ParamEntry> {
        Vec::new()
    }
}

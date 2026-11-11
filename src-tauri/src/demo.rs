// SPDX-License-Identifier: Apache-2.0
//! Demo telemetri üreticisi: kalkış → 5 m tutma → iniş profili.
//!
//! Bu bir fizik simülasyonu **değildir**; yalnızca arayüzü beslemek için
//! inandırıcı görünen, deterministik bir profil üretir. Gerçek uçuş verisi
//! için `sim-runner`/`oxi-simlink` veya MAVLink kaynağı kullanılmalıdır.
//!
//! Durum makinesi:
//! `Idle --arm--> Spool --1 s--> Climb --5 m--> Hold --süre/Land--> Descend
//!  --yer--> Landed --2 s--> Idle (otomatik disarm)`
//!
//! Tutma evresinin ortasında bir kez RC kaybı canlandırılır: RC failsafe
//! (çekirdekteki F1/F5 davranışına benzer şekilde) aracı iniş moduna alır.

use crate::telemetry::{
    Command, Event, EventKind, FlightMode, FlightPhase, LinkState, TelemetryFrame, TelemetrySource,
};
use core::f32::consts::PI;

/// Hedef tutma irtifası.
pub const HOLD_ALT_M: f32 = 5.0;
/// Tırmanma hızı.
pub const CLIMB_RATE_MPS: f32 = 1.0;
/// Alçalma hızı.
pub const DESCEND_RATE_MPS: f32 = 0.6;
/// Motorların kalkıştan önce dönme süresi.
pub const SPOOL_S: f32 = 1.0;
/// Tutma evresinin süresi (RC kaybı canlandırılmazsa).
pub const HOLD_S: f32 = 14.0;
/// Yere değdikten sonra otomatik disarm gecikmesi.
pub const AUTO_DISARM_S: f32 = 2.0;
/// Otomatik döngüde disarm sonrası yeniden arm bekleme süresi.
pub const AUTO_REARM_S: f32 = 4.0;
/// Tutmanın kaçıncı saniyesinde RC kaybı canlandırılır.
pub const RC_LOSS_AT_S: f32 = 8.0;
/// RC kaybının süresi.
pub const RC_LOSS_S: f32 = 1.5;

const G_MPS2: f32 = 9.81;
const BATTERY_FULL_V: f32 = 16.8;
const BATTERY_EMPTY_V: f32 = 13.6;
const LOW_BATTERY_PCT: f32 = 30.0;

/// Demo kaynağı ayarları.
#[derive(Debug, Clone, Copy)]
pub struct DemoConfig {
    /// Disarm sonrası kendiliğinden yeniden arm et (canlı akış için).
    pub auto_cycle: bool,
    /// Tutmada bir kez RC kaybı canlandır.
    pub simulate_rc_loss: bool,
}

impl Default for DemoConfig {
    fn default() -> Self {
        Self {
            auto_cycle: true,
            simulate_rc_loss: true,
        }
    }
}

/// Demo telemetri üreticisi.
#[derive(Debug, Clone)]
pub struct DemoSource {
    cfg: DemoConfig,
    time_us: u64,
    phase: FlightPhase,
    phase_s: f32,
    mode: FlightMode,
    armed: bool,
    rc_ok: bool,
    rc_loss_done: bool,
    rc_loss_left_s: f32,
    low_batt_warned: bool,
    pos_ned_m: [f32; 3],
    vel_ned_mps: [f32; 3],
    yaw_rad: f32,
    battery_pct: f32,
    noise: u32,
    events: Vec<Event>,
}

impl DemoSource {
    /// Yeni demo kaynağı: yerde, disarm.
    pub fn new(cfg: DemoConfig) -> Self {
        let mut s = Self {
            cfg,
            time_us: 0,
            phase: FlightPhase::Idle,
            phase_s: 0.0,
            mode: FlightMode::AltHold,
            armed: false,
            rc_ok: true,
            rc_loss_done: false,
            rc_loss_left_s: 0.0,
            low_batt_warned: false,
            pos_ned_m: [0.0; 3],
            vel_ned_mps: [0.0; 3],
            yaw_rad: 0.0,
            battery_pct: 100.0,
            noise: 0x1234_5678,
            events: Vec::new(),
        };
        s.push(
            EventKind::Link,
            "Demo kaynağı başlatıldı (sahte veri)".into(),
        );
        s
    }

    /// Geçerli evre.
    pub fn phase(&self) -> FlightPhase {
        self.phase
    }

    fn push(&mut self, kind: EventKind, text: String) {
        self.events.push(Event {
            time_us: self.time_us,
            kind,
            text,
        });
    }

    fn set_phase(&mut self, p: FlightPhase) {
        if self.phase == p {
            return;
        }
        self.phase = p;
        self.phase_s = 0.0;
        let text = match p {
            FlightPhase::Idle => "Yerde, beklemede",
            FlightPhase::Spool => "Motorlar dönüyor",
            FlightPhase::Climb => "Kalkış",
            FlightPhase::Hold => "Hedef irtifa: tutma",
            FlightPhase::Descend => "Alçalma",
            FlightPhase::Landed => "Yere değdi",
            FlightPhase::Unknown => "Evre bilinmiyor",
        };
        self.push(EventKind::Phase, text.into());
    }

    fn set_mode(&mut self, m: FlightMode, why: &str) {
        if self.mode == m {
            return;
        }
        self.mode = m;
        self.push(EventKind::ModeChange, format!("Mod: {}{why}", m.label()));
    }

    fn arm(&mut self) -> Result<(), String> {
        if self.armed {
            return Err("Zaten arm durumunda".into());
        }
        if self.pos_ned_m[2] < -0.05 {
            return Err("Havada arm edilemez".into());
        }
        if !self.rc_ok {
            return Err("RC yok: arm reddedildi".into());
        }
        self.armed = true;
        self.rc_loss_done = false;
        self.push(EventKind::Arming, "Arm edildi".into());
        if self.mode == FlightMode::Land {
            self.set_mode(FlightMode::AltHold, "");
        }
        self.set_phase(FlightPhase::Spool);
        Ok(())
    }

    fn disarm(&mut self, why: &str) {
        if !self.armed {
            return;
        }
        self.armed = false;
        self.vel_ned_mps = [0.0; 3];
        self.push(EventKind::Arming, format!("Disarm{why}"));
        self.set_phase(FlightPhase::Idle);
    }

    /// Deterministik küçük gürültü, [-1, 1].
    fn rand(&mut self) -> f32 {
        // xorshift32
        let mut x = self.noise;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.noise = x;
        (x as f32 / u32::MAX as f32) * 2.0 - 1.0
    }

    fn advance(&mut self, dt: f32) {
        self.phase_s += dt;
        let alt = -self.pos_ned_m[2];

        // RC kaybı canlandırması: tutmanın ortasında, bir kez.
        if self.cfg.simulate_rc_loss
            && !self.rc_loss_done
            && self.phase == FlightPhase::Hold
            && self.phase_s >= RC_LOSS_AT_S
        {
            self.rc_loss_done = true;
            self.rc_ok = false;
            self.rc_loss_left_s = RC_LOSS_S;
            self.push(EventKind::Rc, "RC sinyali kayboldu".into());
            self.push(
                EventKind::Failsafe,
                "RC failsafe: konumda iniş başlatıldı".into(),
            );
            self.set_mode(FlightMode::Land, " (failsafe)");
        }
        if !self.rc_ok {
            self.rc_loss_left_s -= dt;
            if self.rc_loss_left_s <= 0.0 {
                self.rc_ok = true;
                self.push(EventKind::Rc, "RC sinyali geri geldi".into());
            }
        }

        let mut vd = 0.0; // NED aşağı hız hedefi
        match self.phase {
            FlightPhase::Idle => {
                if self.cfg.auto_cycle && self.phase_s >= AUTO_REARM_S {
                    // Otomatik döngü: hata olursa (ör. RC yok) sonraki adımda yeniden dener.
                    let _ = self.arm();
                }
            }
            FlightPhase::Spool => {
                if self.phase_s >= SPOOL_S {
                    self.set_phase(FlightPhase::Climb);
                }
            }
            FlightPhase::Climb => {
                if self.mode == FlightMode::Land {
                    self.set_phase(FlightPhase::Descend);
                } else if alt >= HOLD_ALT_M {
                    self.pos_ned_m[2] = -HOLD_ALT_M;
                    self.set_phase(FlightPhase::Hold);
                } else {
                    // Hedefe yaklaşırken yumuşat.
                    vd = -(CLIMB_RATE_MPS).min((HOLD_ALT_M - alt) * 1.5 + 0.1);
                }
            }
            FlightPhase::Hold => {
                if self.mode == FlightMode::Land || self.phase_s >= HOLD_S {
                    self.set_mode(FlightMode::Land, "");
                    self.set_phase(FlightPhase::Descend);
                } else {
                    vd = (HOLD_ALT_M - alt) * -0.8;
                }
            }
            FlightPhase::Descend => {
                if self.mode != FlightMode::Land {
                    // Pilot iniş yerine tutma istedi: yeniden tırman.
                    self.set_phase(FlightPhase::Climb);
                } else if alt <= 0.02 {
                    self.pos_ned_m[2] = 0.0;
                    self.set_phase(FlightPhase::Landed);
                } else {
                    // Yere yakın yavaşla.
                    vd = DESCEND_RATE_MPS.min(alt * 0.8 + 0.15);
                }
            }
            FlightPhase::Landed => {
                if self.phase_s >= AUTO_DISARM_S {
                    self.disarm(" (iniş algılandı, otomatik)");
                    self.set_mode(FlightMode::AltHold, "");
                }
            }
            FlightPhase::Unknown => {}
        }

        // Yatay hareket: tutmada yavaş bir daire (PositionHold'da yok).
        let airborne = matches!(
            self.phase,
            FlightPhase::Climb | FlightPhase::Hold | FlightPhase::Descend
        );
        let (mut vn, mut ve) = (0.0, 0.0);
        if airborne && self.phase == FlightPhase::Hold && self.mode != FlightMode::PositionHold {
            let w = 2.0 * PI / 12.0;
            let r = 1.5;
            let t = self.phase_s * w;
            vn = r * w * t.cos();
            ve = r * w * -t.sin() + 0.0;
            self.yaw_rad += 0.15 * dt;
        } else if airborne {
            // Konum tutmada eve doğru yavaşça geri çekil.
            vn = -self.pos_ned_m[0] * 0.5;
            ve = -self.pos_ned_m[1] * 0.5;
        }
        if self.yaw_rad > PI {
            self.yaw_rad -= 2.0 * PI;
        }

        self.vel_ned_mps = if self.armed && self.phase != FlightPhase::Landed {
            [vn, ve, vd]
        } else {
            [0.0; 3]
        };
        for i in 0..3 {
            self.pos_ned_m[i] += self.vel_ned_mps[i] * dt;
        }
        if self.pos_ned_m[2] > 0.0 {
            self.pos_ned_m[2] = 0.0;
        }

        // Pil: arm iken boşalır.
        if self.armed {
            let rate = if airborne { 0.35 } else { 0.05 };
            self.battery_pct = (self.battery_pct - rate * dt).max(0.0);
        }
        if self.battery_pct < LOW_BATTERY_PCT && !self.low_batt_warned {
            self.low_batt_warned = true;
            self.push(EventKind::Battery, "Pil düşük (%30 altı)".into());
        }
        // Demo sonsuz döngüde akabilsin diye yerde "pil değişimi".
        if !self.armed && self.battery_pct < 40.0 {
            self.battery_pct = 100.0;
            self.low_batt_warned = false;
            self.push(EventKind::Battery, "Pil değiştirildi (demo)".into());
        }
    }

    fn frame(&mut self) -> TelemetryFrame {
        let airborne = self.armed
            && matches!(
                self.phase,
                FlightPhase::Climb | FlightPhase::Hold | FlightPhase::Descend
            );
        // Yönelim: yatay hız komutunu üretmek için gereken eğim + küçük titreşim.
        let (sy, cy) = self.yaw_rad.sin_cos();
        let (vn, ve) = (self.vel_ned_mps[0], self.vel_ned_mps[1]);
        // Hızı gövde çerçevesine çevir (ileri, sağ).
        let v_fwd = vn * cy + ve * sy;
        let v_right = -vn * sy + ve * cy;
        let k = 1.2 / G_MPS2; // ~7°/(m/s): görsel olarak makul eğim
        let jitter = if airborne { 0.012 } else { 0.0 };
        let wobble = if self.mode == FlightMode::Stabilize {
            3.0
        } else {
            1.0
        };
        let roll = v_right * k + self.rand() * jitter * wobble;
        let pitch = -v_fwd * k + self.rand() * jitter * wobble;
        let battery_v =
            BATTERY_EMPTY_V + (BATTERY_FULL_V - BATTERY_EMPTY_V) * self.battery_pct / 100.0;
        TelemetryFrame {
            time_us: self.time_us,
            source: "demo",
            link: LinkState::Connected,
            armed: self.armed,
            mode: self.mode,
            phase: self.phase,
            roll_rad: roll,
            pitch_rad: pitch,
            yaw_rad: self.yaw_rad,
            pos_ned_m: self.pos_ned_m,
            vel_ned_mps: self.vel_ned_mps,
            battery_v: battery_v - if airborne { 0.4 } else { 0.0 },
            battery_pct: self.battery_pct,
            rc_ok: self.rc_ok,
            gnss_sats: 14,
            vehicle_critical: false,
            status_text: [0; 50],
        }
    }
}

impl TelemetrySource for DemoSource {
    fn step(&mut self, dt_s: f32) -> TelemetryFrame {
        // NaN veya negatif adım güvenli tarafa çekilir: zaman ilerlemez.
        let dt = if dt_s.is_finite() && dt_s > 0.0 {
            dt_s.min(0.5)
        } else {
            0.0
        };
        // Mikrosaniye tamsayı biriktirilir; f32 saniye uzun koşuda kayar.
        self.time_us += (dt * 1e6) as u64;
        self.advance(dt);
        self.frame()
    }

    fn drain_events(&mut self) -> Vec<Event> {
        core::mem::take(&mut self.events)
    }

    fn command(&mut self, cmd: Command) -> Result<(), String> {
        let r = match cmd {
            Command::Arm => self.arm(),
            Command::Disarm => {
                if !self.armed {
                    Err("Zaten disarm".into())
                } else if -self.pos_ned_m[2] > 0.3 {
                    // Gösterim için: havada disarm = motor kesme. Demo bunu reddeder.
                    Err("Havada disarm reddedildi (önce iniş)".into())
                } else {
                    self.cfg.auto_cycle = false;
                    self.disarm(" (komut)");
                    Ok(())
                }
            }
            Command::SetMode(m) => {
                self.set_mode(m, " (komut)");
                Ok(())
            }
            Command::RebootToBootloader => Err("The demo source has no bootloader".into()),
            Command::RequestParams | Command::SetParam { .. } => {
                Err("The demo source has no parameters".into())
            }
        };
        if let Err(e) = &r {
            self.push(EventKind::Rejected, format!("Komut reddedildi: {e}"));
        }
        r
    }
}

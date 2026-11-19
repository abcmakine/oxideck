// SPDX-License-Identifier: GPL-3.0-or-later
//! The stick-driven hop: take off, hover, land on virtual sticks, as a
//! small explicit state machine (plan section 4, "Take-off and land
//! procedure"). It works for any Oxipilot vehicle that takes
//! ground-station sticks, over any link.
//!
//! **Not the panel's Take off any more** (2026-11-19): the vehicle now
//! takes off by its own command and the Hop panel runs the commanded
//! flight ([`crate::flight`]). This module, its wiring in the MAVLink
//! source (`HopCommand::Start`, `HopCommand::Sticks`, the `hop_start` and
//! `sticks_enable` Tauri commands) and its tests stay: the vehicle still
//! takes virtual sticks (ADR-0024 D2 option A). The two never run at once.
//!
//! Started **only** by the operator's button ([`Hop::start`]), never
//! again by itself: every phase that ends (done, aborted, killed) waits for
//! a fresh press, and no step is retried.
//!
//! | Phase | Sticks `z` | Sends | Leaves when |
//! |---|---|---|---|
//! | `Arming` | 0 | Arm | ACK ACCEPTED and the heartbeat armed: `AltHold`; a refusal: `Aborted` (not armed) |
//! | `AltHold` | 0 | DO_SET_MODE 3 | ACK and heartbeat mode 3: `Climb`; else `Land` |
//! | `Climb` | 700 | - | reported height (`-z` of LOCAL_POSITION_NED) reaches the target, aimed one sample early, or the climb time runs out (the timed climb when no height arrives): `Hover` |
//! | `Hover` | 500 | - | the hover time: `Land` |
//! | `Land` | 500 | DO_SET_MODE 7 | the heartbeat disarmed: `Done` |
//! | `Kill` | 0 | forced disarm every 100 ms | the heartbeat disarmed, or 2 s: `Killed` |
//!
//! **Abort rules.** Kill is honoured in every phase, idle included. From
//! `Arming` to `Hover`: a refusal or no answer, telemetry older than
//! [`TELEMETRY_LOST_US`], a stale height once the climb used it, a tilt
//! over [`TILT_LIMIT_RAD`], the vehicle leaving AltHold by itself, the
//! link dropping, the page going silent or a timeout all go to `Land`
//! (before the vehicle armed: to `Aborted`, nothing to land). In `Land`,
//! without fresh telemetry or once the Land command was not confirmed, the
//! sticks stop: the vehicle's own RC-loss chain lands it (`FS_HOLD_T` 0).
//! After [`LAND_DISARM_TIMEOUT_US`] still armed: the panel says so and
//! offers Kill (no automatic kill).
//!
//! Pure: time and every observation are arguments ([`HopInput`]); what
//! to send comes back ([`HopOutput`]).

use crate::sticks::{THROTTLE_CLIMB, THROTTLE_DOWN, THROTTLE_HOLD};
use crate::telemetry::{AckOutcome, CommandResult, FlightMode};
use serde::Serialize;

/// Default target height of the climb, m (ADR-0024: the first hop is
/// 0.3 m).
pub const TARGET_HEIGHT_DEFAULT_M: f32 = 0.3;
/// Smallest target height, m.
pub const TARGET_HEIGHT_MIN_M: f32 = 0.1;
/// Largest target height, m (plan Stage 4: 0.3 m, then 0.5 m; the
/// vehicle's own geofence ceiling is 1.5 m).
pub const TARGET_HEIGHT_MAX_M: f32 = 0.5;
/// Default hover time, s (ADR-0024 §6.4: 3 s for the first hops).
pub const HOVER_DEFAULT_S: f32 = 3.0;
/// Shortest hover, s.
pub const HOVER_MIN_S: f32 = 1.0;
/// Longest hover, s (a short test, not a flight).
pub const HOVER_MAX_S: f32 = 10.0;
/// Default climb time, s: the cap of the height-closed climb and the
/// whole timed climb when no height arrives (0.3 s at the SITL nano
/// plant's ~1 m/s for the 0.3 m hop, plan section 4).
pub const CLIMB_DEFAULT_S: f32 = 0.3;
/// Shortest climb time, s.
pub const CLIMB_MIN_S: f32 = 0.1;
/// Longest climb time, s (plan Q7 proposal: at most 1 s).
pub const CLIMB_MAX_S: f32 = 1.0;

/// How long the vehicle has to confirm Arm or a mode change, us: the
/// `COMMAND_ACK` wait (OxiDeck's 1.5 s, plan steps 2 and 3), and the
/// heartbeat showing the new state once the ACK came (the radio sends the
/// heartbeat at 1 Hz, plus margin).
pub const CONFIRM_TIMEOUT_US: u64 = 1_500_000;
/// After a refusal (DENIED and the like) the vehicle's reason is waited
/// for this long, us: the firmware sends the `COMMAND_ACK` first and the
/// `arm refused: <reason>` STATUSTEXT after it (Oxipilot book,
/// `reference/mavlink.md`, `COMPONENT_ARM_DISARM`), and on the radio they
/// may come a few downlink slots apart.
pub const REFUSAL_TEXT_WAIT_US: u64 = 500_000;
/// Still armed this long after Land was sent: say so and offer Kill, us
/// (plan step 6).
pub const LAND_DISARM_TIMEOUT_US: u64 = 20_000_000;
/// No vehicle message for this long: telemetry lost, us (about 8
/// ATTITUDE missed; the vehicle's own radio timeout is the same 1 s,
/// Oxipilot `crtp::link::LINK_TIMEOUT_MS`).
pub const TELEMETRY_LOST_US: u64 = 1_000_000;
/// A height this old is stale once the climb has used it, us (three
/// samples of the 5 Hz LOCAL_POSITION_NED).
pub const HEIGHT_STALE_US: u64 = 600_000;
/// Period of the height message, s (5 Hz on the radio): the climb stops
/// this much climb early (plan section 4).
pub const HEIGHT_SAMPLE_S: f32 = 0.2;
/// Tilt that ends the climb or hover (plan step 4: 20 degrees).
pub const TILT_LIMIT_RAD: f32 = 20.0 * core::f32::consts::PI / 180.0;
/// Kill: the forced disarm is repeated this often, us (plan section 2a).
pub const KILL_REPEAT_US: u64 = 100_000;
/// Kill: repeated until the heartbeat shows disarmed or this long, us.
pub const KILL_WINDOW_US: u64 = 2_000_000;

/// Phase of the hop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum HopPhase {
    /// Not started (or reset by a new source).
    Idle,
    /// Arm sent; waiting for the ACK and the heartbeat.
    Arming,
    /// AltHold sent; waiting for the ACK and the heartbeat.
    AltHold,
    /// Throttle up.
    Climb,
    /// Sticks centred: holding height.
    Hover,
    /// Land sent; waiting for the vehicle to land and disarm.
    Land,
    /// Landed and disarmed.
    Done,
    /// Stopped before the vehicle armed (a refusal, a gate).
    Aborted,
    /// Forced disarm being repeated.
    Kill,
    /// The kill ended (disarmed, or not confirmed within 2 s).
    Killed,
}

impl HopPhase {
    /// Whether the hop drives the vehicle in this phase.
    pub fn active(self) -> bool {
        matches!(
            self,
            Self::Arming | Self::AltHold | Self::Climb | Self::Hover | Self::Land | Self::Kill
        )
    }

    /// Whether a new start may be pressed.
    pub fn startable(self) -> bool {
        matches!(self, Self::Idle | Self::Done | Self::Aborted | Self::Killed)
    }
}

/// What the operator confirmed for this hop.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct HopSettings {
    /// Target height above the take-off point, m.
    pub height_m: f32,
    /// Hover time, s.
    pub hover_s: f32,
    /// Climb time, s: the cap with a height, the whole climb without.
    pub climb_s: f32,
}

impl Default for HopSettings {
    fn default() -> Self {
        Self {
            height_m: TARGET_HEIGHT_DEFAULT_M,
            hover_s: HOVER_DEFAULT_S,
            climb_s: CLIMB_DEFAULT_S,
        }
    }
}

impl HopSettings {
    /// Checks every value against its range.
    ///
    /// # Errors
    /// The first value out of range (or not a number).
    pub fn validate(&self) -> Result<(), String> {
        let check = |v: f32, lo: f32, hi: f32, what: &str, unit: &str| {
            if v.is_finite() && (lo..=hi).contains(&v) {
                Ok(())
            } else {
                Err(format!("{what} must be {lo}..{hi} {unit}"))
            }
        };
        check(
            self.height_m,
            TARGET_HEIGHT_MIN_M,
            TARGET_HEIGHT_MAX_M,
            "target height",
            "m",
        )?;
        check(self.hover_s, HOVER_MIN_S, HOVER_MAX_S, "hover time", "s")?;
        check(self.climb_s, CLIMB_MIN_S, CLIMB_MAX_S, "climb time", "s")
    }
}

/// A height report: `-z` of LOCAL_POSITION_NED and its climb rate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Height {
    /// Height above the take-off point, m.
    pub height_m: f32,
    /// Climb rate, m/s (up positive).
    pub climb_mps: f32,
    /// Age of the report, us.
    pub age_us: u64,
}

/// What the source knows at one tick.
#[derive(Debug, Clone, Copy)]
pub struct HopInput<'a> {
    /// Source time, us.
    pub now_us: u64,
    /// Age of the last vehicle message, us (`None`: none yet).
    pub telemetry_age_us: Option<u64>,
    /// The heartbeat says armed.
    pub armed: bool,
    /// The heartbeat's mode (`None`: not reported).
    pub mode: Option<FlightMode>,
    /// The last height report (`None`: none this connection).
    pub height: Option<Height>,
    /// Tilt from vertical, rad (`None`: no attitude).
    pub tilt_rad: Option<f32>,
    /// Command answers since the last tick.
    pub results: &'a [CommandResult],
    /// The latest "arm refused: ..." / "refused: ..." line and when it came.
    pub refusal: Option<(u64, &'a str)>,
    /// The latest line the vehicle says about its thrust hop or its tilt
    /// cut-off (`thrust hop...`, `TILT CUT-OFF...`) and when it came.
    pub vehicle_text: Option<(u64, &'a str)>,
    /// The transport is connected (BLE: the carrier holds a connection).
    pub link_up: bool,
    /// The page pinged the back end recently.
    pub ui_alive: bool,
}

/// What the hop wants sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HopSend {
    /// `COMPONENT_ARM_DISARM` param1 1.
    Arm,
    /// `DO_SET_MODE` 3.
    AltHold,
    /// `DO_SET_MODE` 7.
    Land,
    /// The forced disarm (param2 21196).
    Kill,
}

/// The hop's wishes for this tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HopOutput {
    /// Throttle `z` to stream (`x = y = r = 0`); `None`: the hop does not
    /// drive the sticks (idle, the source's own rule applies) or wants
    /// them stopped ([`HopOutput::stop_sticks`]).
    pub throttle: Option<i16>,
    /// The hop wants the stick stream stopped (the vehicle's RC-loss
    /// landing takes over).
    pub stop_sticks: bool,
    /// A command to send now.
    pub send: Option<HopSend>,
}

/// A command waiting for its answer.
#[derive(Debug, Clone, Copy)]
struct Waiting {
    /// Ticket (`None` until [`Hop::sent`] gives it).
    ticket: Option<u32>,
    /// When it was sent, us.
    sent_us: u64,
    /// When the vehicle ACCEPTED it, us.
    accepted_us: Option<u64>,
    /// When and how the vehicle refused it (its reason may follow).
    refused: Option<(u64, AckOutcome)>,
}

/// Status for the panel.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HopStatus {
    /// Phase.
    pub phase: HopPhase,
    /// The hop drives the vehicle.
    pub active: bool,
    /// What it is doing, in words.
    pub step: String,
    /// Why it stopped early (abort, kill, refusal), if it did.
    pub reason: Option<String>,
    /// A warning that does not end the phase (still armed after Land).
    pub warning: Option<String>,
    /// Seconds in this phase.
    pub phase_s: f32,
    /// The climb closes on the reported height (else: timed).
    pub height_closed: bool,
    /// The settings of this (or the last) hop.
    pub settings: HopSettings,
}

/// Everything the Hop panel shows, from the source.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HopPanel {
    /// The commanded flight (the panel's Take off, `crate::flight`).
    pub flight: crate::flight::FlightStatus,
    /// Why the panel's Take off cannot be pressed now with the thrust hop
    /// selected (`None`: it can).
    pub start_blocked: Option<String>,
    /// The same with the height take-off selected.
    pub height_start_blocked: Option<String>,
    /// Pre-flight items a thrust hop starts with as warnings (an
    /// uncalibrated accelerometer); the height take-off blocks on them.
    pub start_warnings: Vec<String>,
    /// The vehicle reports its bench profile on (its status line).
    pub bench_profile: bool,
    /// The vehicle's bench cap, percent ([`crate::flight::BENCH_CAP_PCT`]).
    pub bench_cap_pct: f32,
    /// The vehicle's `RC_NEED` (`None`: not reported, or the list not
    /// complete yet). 1: arming needs RC frames, a transmitter or virtual
    /// sticks; 0: the ground station's heartbeat supervises.
    pub rc_need: Option<f32>,
    /// The vehicle's `TKO_ALT_MAX`, m: it clamps the take-off height.
    pub tko_alt_max_m: Option<f32>,
    /// The parameter list is complete (so a missing `RC_NEED` is missing).
    pub params_complete: bool,
    /// The stick-driven hop (no control in the panel; kept for its module
    /// and tests).
    pub hop: HopStatus,
    /// Why the stick-driven hop cannot start now (`None`: it can).
    pub stick_hop_blocked: Option<String>,
    /// The operator's virtual sticks switch.
    pub sticks_on: bool,
    /// Stick frames are going out now.
    pub sticks_streaming: bool,
    /// Stick frames sent in the last second.
    pub sticks_hz: u32,
    /// Throttle `z` of the last stick frame.
    pub throttle: Option<i16>,
    /// Reported height (`-z` of LOCAL_POSITION_NED), m.
    pub height_m: Option<f32>,
    /// Age of that report, s.
    pub height_age_s: Option<f32>,
    /// Battery voltage, V (`None`: not reported).
    pub battery_v: Option<f32>,
    /// Remaining charge, percent (`None`: not reported).
    pub battery_pct: Option<f32>,
    /// Armed (heartbeat).
    pub armed: bool,
    /// The tunnel's link measurements (`None`: not a tunnel source).
    pub link: Option<crate::crtp_tunnel::LinkStats>,
}

/// The state machine.
#[derive(Debug, Clone)]
pub struct Hop {
    phase: HopPhase,
    since_us: u64,
    settings: HopSettings,
    waiting: Option<Waiting>,
    /// Kill: when the forced disarm was last sent.
    kill_sent_us: Option<u64>,
    /// The climb closes on the reported height.
    height_closed: bool,
    /// The sticks are stopped for the rest of this Land.
    land_sticks_stopped: bool,
    reason: Option<String>,
    warning: Option<String>,
    /// The hop's own send waiting to be handed out.
    pending: Option<HopSend>,
}

impl Default for Hop {
    fn default() -> Self {
        Self::new()
    }
}

/// Tilt from vertical of roll and pitch, rad (`None` for a non-number).
pub fn tilt_rad(roll_rad: f32, pitch_rad: f32) -> Option<f32> {
    let c = (roll_rad.cos() * pitch_rad.cos()).clamp(-1.0, 1.0);
    let t = c.acos();
    t.is_finite().then_some(t)
}

impl Hop {
    /// Idle.
    pub fn new() -> Self {
        Self {
            phase: HopPhase::Idle,
            since_us: 0,
            settings: HopSettings::default(),
            waiting: None,
            kill_sent_us: None,
            height_closed: false,
            land_sticks_stopped: false,
            reason: None,
            warning: None,
            pending: None,
        }
    }

    /// The phase.
    pub fn phase(&self) -> HopPhase {
        self.phase
    }

    /// Why the hop stopped early, if it did.
    pub fn reason(&self) -> Option<&str> {
        self.reason.as_deref()
    }

    fn enter(&mut self, now_us: u64, phase: HopPhase, send: Option<HopSend>) {
        self.phase = phase;
        self.since_us = now_us;
        self.waiting = send.filter(|s| *s != HopSend::Kill).map(|_| Waiting {
            ticket: None,
            sent_us: now_us,
            accepted_us: None,
            refused: None,
        });
        self.pending = send;
        if phase == HopPhase::Land {
            self.land_sticks_stopped = false;
        }
    }

    /// Ends the climb/hover early: to Land when armed (else Aborted).
    fn abort(&mut self, now_us: u64, armed: bool, why: String) {
        self.reason = Some(why);
        if armed {
            self.enter(now_us, HopPhase::Land, Some(HopSend::Land));
        } else {
            self.enter(now_us, HopPhase::Aborted, None);
        }
    }

    /// The operator pressed Take off with `settings`; `gate` is the
    /// source's verdict on starting now (`Err`: why not). Never called by
    /// the hop itself.
    ///
    /// # Errors
    /// A hop is running, a setting is out of range, or the gate refuses.
    pub fn start(
        &mut self,
        now_us: u64,
        settings: HopSettings,
        gate: Result<(), String>,
    ) -> Result<(), String> {
        if !self.phase.startable() {
            return Err(format!("a hop is running ({:?})", self.phase));
        }
        settings.validate()?;
        gate?;
        self.settings = settings;
        self.reason = None;
        self.warning = None;
        self.height_closed = false;
        self.kill_sent_us = None;
        self.enter(now_us, HopPhase::Arming, Some(HopSend::Arm));
        Ok(())
    }

    /// The operator pressed Land.
    ///
    /// # Errors
    /// No hop in the air to land (the ribbon's Land mode button is for that).
    pub fn land(&mut self, now_us: u64) -> Result<(), String> {
        match self.phase {
            HopPhase::Arming | HopPhase::AltHold | HopPhase::Climb | HopPhase::Hover => {
                self.reason = Some("operator pressed Land".into());
                self.enter(now_us, HopPhase::Land, Some(HopSend::Land));
                Ok(())
            }
            HopPhase::Land => Ok(()),
            p => Err(format!("no hop to land ({p:?})")),
        }
    }

    /// The operator pressed Kill: honoured in every phase.
    pub fn kill(&mut self, now_us: u64) {
        if self.phase != HopPhase::Kill {
            self.reason = Some("operator pressed KILL".into());
            self.warning = None;
            self.kill_sent_us = None;
            self.enter(now_us, HopPhase::Kill, None);
        }
    }

    /// The source switched or closed: back to idle.
    pub fn reset(&mut self) {
        *self = Self {
            settings: self.settings,
            ..Self::new()
        };
    }

    /// The ticket of the command handed out by the last [`update`](Self::update)
    /// (`Err`: it could not be sent).
    pub fn sent(&mut self, now_us: u64, armed: bool, r: Result<Option<u32>, String>) {
        match r {
            Ok(t) => {
                if let Some(w) = self.waiting.as_mut() {
                    w.ticket = t;
                }
            }
            Err(e) if self.phase == HopPhase::Kill => {
                // Kill repeats anyway; the next try may go through.
                self.warning = Some(format!("forced disarm not sent: {e}"));
            }
            Err(e) if self.phase == HopPhase::Land => {
                self.land_sticks_stopped = true;
                self.warning = Some(format!(
                    "Land not sent ({e}): sticks stopped, the vehicle's RC-loss landing takes over"
                ));
            }
            Err(e) => {
                let what = format!("{:?} not sent: {e}", self.phase);
                self.abort(now_us, armed, what);
            }
        }
    }

    /// The answer to the waiting command among `results`, if any.
    fn answer(&self, results: &[CommandResult]) -> Option<AckOutcome> {
        let t = self.waiting?.ticket?;
        results.iter().find(|r| r.id == t).map(|r| r.outcome)
    }

    /// A refusal line received since the waiting command was sent.
    fn refusal_text<'a>(&self, inp: &HopInput<'a>) -> Option<&'a str> {
        let sent = self.waiting.map_or(self.since_us, |w| w.sent_us);
        inp.refusal.filter(|(t, _)| *t >= sent).map(|(_, s)| s)
    }

    /// One tick.
    pub fn update(&mut self, inp: &HopInput<'_>) -> HopOutput {
        let now = inp.now_us;
        let fresh = inp.telemetry_age_us.is_some_and(|a| a <= TELEMETRY_LOST_US);
        // Safety checks shared by every phase that flies.
        if matches!(
            self.phase,
            HopPhase::Arming | HopPhase::AltHold | HopPhase::Climb | HopPhase::Hover
        ) && let Some(why) = self.lost(inp, fresh)
        {
            self.abort(now, inp.armed, why);
        }
        match self.phase {
            HopPhase::Idle | HopPhase::Done | HopPhase::Aborted | HopPhase::Killed => {}
            HopPhase::Kill => self.tick_kill(inp, fresh),
            HopPhase::Arming => self.tick_confirm(inp, HopPhase::AltHold, |i| i.armed),
            HopPhase::AltHold => {
                self.tick_confirm(inp, HopPhase::Climb, |i| {
                    i.mode == Some(FlightMode::AltHold)
                });
                if self.phase == HopPhase::Climb {
                    self.height_closed = inp.height.is_some_and(|h| h.age_us <= HEIGHT_STALE_US);
                }
            }
            HopPhase::Climb => self.tick_climb(inp),
            HopPhase::Hover => {
                if self.flying_fault(inp).is_none()
                    && secs(now, self.since_us) >= self.settings.hover_s
                {
                    self.enter(now, HopPhase::Land, Some(HopSend::Land));
                }
            }
            HopPhase::Land => self.tick_land(inp, fresh),
        }
        self.output(fresh, inp)
    }

    /// Telemetry, link or page lost (`Some`: why).
    fn lost(&self, inp: &HopInput<'_>, fresh: bool) -> Option<String> {
        if !inp.link_up {
            Some("link lost: the vehicle lands by itself".into())
        } else if !fresh {
            Some(format!(
                "telemetry lost (nothing from the vehicle for {:.1} s)",
                inp.telemetry_age_us.unwrap_or(0) as f32 * 1e-6
            ))
        } else if !inp.ui_alive {
            Some("the OxiDeck page stopped responding".into())
        } else {
            None
        }
    }

    /// In the climb or hover: tilt, stale height, mode or disarm faults.
    /// Moves to Land / Aborted itself and returns why.
    fn flying_fault(&mut self, inp: &HopInput<'_>) -> Option<String> {
        let now = inp.now_us;
        let why = if !inp.armed {
            Some("the vehicle disarmed by itself".to_string())
        } else if inp.tilt_rad.is_some_and(|t| t > TILT_LIMIT_RAD) {
            Some(format!(
                "tilt {:.0} deg over the {:.0} deg limit",
                inp.tilt_rad.unwrap_or(0.0).to_degrees(),
                TILT_LIMIT_RAD.to_degrees()
            ))
        } else if inp.mode.is_some_and(|m| m != FlightMode::AltHold) {
            Some(format!(
                "the vehicle left AltHold ({})",
                inp.mode.map_or("?", |m| m.label())
            ))
        } else if self.height_closed && inp.height.is_none_or(|h| h.age_us > HEIGHT_STALE_US) {
            Some("height report stale".to_string())
        } else {
            None
        };
        if let Some(w) = &why {
            if inp.armed {
                self.abort(now, true, w.clone());
            } else {
                // Disarmed in the air or on the ground: nothing to land.
                self.reason = Some(w.clone());
                self.enter(now, HopPhase::Aborted, None);
            }
        }
        why
    }

    /// Arming / AltHold: wait for the ACK, then for the heartbeat.
    fn tick_confirm(
        &mut self,
        inp: &HopInput<'_>,
        next: HopPhase,
        done: impl Fn(&HopInput<'_>) -> bool,
    ) {
        let now = inp.now_us;
        let what = if self.phase == HopPhase::Arming {
            "arm"
        } else {
            "AltHold"
        };
        if let Some(outcome) = self.answer(inp.results)
            && let Some(w) = self.waiting.as_mut()
        {
            w.ticket = None;
            if outcome == AckOutcome::Accepted {
                w.accepted_us = Some(now);
            } else {
                w.refused = Some((now, outcome));
            }
        }
        let Some(w) = self.waiting else { return };
        // A refusal: the vehicle's reason follows the ACK as a STATUSTEXT
        // ("arm refused: ..."); it is waited for a moment, then the hop
        // stops with it (or with the bare answer).
        if let Some((at, outcome)) = w.refused {
            if let Some(t) = self.refusal_text(inp) {
                self.abort(now, inp.armed, t.to_string());
            } else if now.saturating_sub(at) >= REFUSAL_TEXT_WAIT_US {
                self.abort(now, inp.armed, format!("{what} {}", outcome.describe()));
            }
            return;
        }
        if w.accepted_us.is_some() && done(inp) {
            let send = (next == HopPhase::AltHold).then_some(HopSend::AltHold);
            self.enter(now, next, send);
            return;
        }
        let deadline = w.accepted_us.unwrap_or(w.sent_us) + CONFIRM_TIMEOUT_US;
        if now > deadline {
            let why = if w.accepted_us.is_some() {
                format!("{what} accepted but the heartbeat did not confirm it")
            } else {
                format!("{what}: no answer from the vehicle")
            };
            self.abort(now, inp.armed, why);
        }
    }

    fn tick_climb(&mut self, inp: &HopInput<'_>) {
        let now = inp.now_us;
        if self.flying_fault(inp).is_some() {
            return;
        }
        // A height that arrives during a timed climb is used from then on.
        let h = inp.height.filter(|h| h.age_us <= HEIGHT_STALE_US);
        if h.is_some() {
            self.height_closed = true;
        }
        let reached = h.is_some_and(|h| {
            let lead = h.climb_mps.max(0.0) * HEIGHT_SAMPLE_S;
            h.height_m >= self.settings.height_m - lead
        });
        if reached || secs(now, self.since_us) >= self.settings.climb_s {
            self.enter(now, HopPhase::Hover, None);
        }
    }

    fn tick_land(&mut self, inp: &HopInput<'_>, fresh: bool) {
        let now = inp.now_us;
        if fresh && !inp.armed {
            self.enter(now, HopPhase::Done, None);
            return;
        }
        if let Some(outcome) = self.answer(inp.results) {
            if let Some(w) = self.waiting.as_mut() {
                w.ticket = None;
                if outcome == AckOutcome::Accepted {
                    w.accepted_us = Some(now);
                }
            }
            if outcome != AckOutcome::Accepted {
                self.land_sticks_stopped = true;
                self.warning = Some(format!(
                    "Land {}: sticks stopped, the vehicle's RC-loss landing takes over",
                    outcome.describe()
                ));
            }
        }
        if let Some(w) = self.waiting
            && !self.land_sticks_stopped
            && inp.mode != Some(FlightMode::Land)
            && now > w.accepted_us.unwrap_or(w.sent_us) + CONFIRM_TIMEOUT_US
        {
            self.land_sticks_stopped = true;
            self.warning = Some(
                "Land not confirmed by the heartbeat: sticks stopped, the vehicle's RC-loss landing takes over"
                    .into(),
            );
        }
        if now.saturating_sub(self.since_us) > LAND_DISARM_TIMEOUT_US {
            self.warning = Some(format!(
                "still armed {} s after Land: press KILL if it is on the ground",
                LAND_DISARM_TIMEOUT_US / 1_000_000
            ));
        }
    }

    fn tick_kill(&mut self, inp: &HopInput<'_>, fresh: bool) {
        let now = inp.now_us;
        if fresh && !inp.armed && self.kill_sent_us.is_some() {
            self.enter(now, HopPhase::Killed, None);
            return;
        }
        if now.saturating_sub(self.since_us) > KILL_WINDOW_US {
            self.reason = Some(if inp.armed || !fresh {
                "KILL not confirmed by the heartbeat within 2 s: check the vehicle".into()
            } else {
                "operator pressed KILL".into()
            });
            self.enter(now, HopPhase::Killed, None);
            return;
        }
        if self
            .kill_sent_us
            .is_none_or(|t| now.saturating_sub(t) >= KILL_REPEAT_US)
        {
            self.kill_sent_us = Some(now);
            self.pending = Some(HopSend::Kill);
        }
    }

    fn output(&mut self, fresh: bool, inp: &HopInput<'_>) -> HopOutput {
        let send = self.pending.take();
        let (throttle, stop) = match self.phase {
            HopPhase::Arming | HopPhase::AltHold | HopPhase::Kill => (Some(THROTTLE_DOWN), false),
            HopPhase::Climb => (Some(THROTTLE_CLIMB), false),
            HopPhase::Hover => (Some(THROTTLE_HOLD), false),
            HopPhase::Land if self.land_sticks_stopped || !fresh || !inp.link_up => (None, true),
            HopPhase::Land => (Some(THROTTLE_HOLD), false),
            HopPhase::Idle | HopPhase::Done | HopPhase::Aborted | HopPhase::Killed => (None, false),
        };
        HopOutput {
            throttle,
            stop_sticks: stop,
            send,
        }
    }

    /// Status for the panel at `now_us`.
    pub fn status(&self, now_us: u64) -> HopStatus {
        let step = match self.phase {
            HopPhase::Idle => "ready for a fresh Take off press".to_string(),
            HopPhase::Arming => "arming (sticks down)".into(),
            HopPhase::AltHold => "switching to AltHold".into(),
            HopPhase::Climb if self.height_closed => format!(
                "climbing to {:.2} m on the reported height (cap {:.1} s)",
                self.settings.height_m, self.settings.climb_s
            ),
            HopPhase::Climb => format!(
                "timed climb {:.1} s (no height report)",
                self.settings.climb_s
            ),
            HopPhase::Hover => format!("hovering {:.0} s (sticks centred)", self.settings.hover_s),
            HopPhase::Land if self.land_sticks_stopped => {
                "landing: sticks stopped, the vehicle lands by itself".into()
            }
            HopPhase::Land => "landing, waiting for the vehicle to disarm".into(),
            HopPhase::Done => "landed and disarmed".into(),
            HopPhase::Aborted => "stopped before take-off".into(),
            HopPhase::Kill => "KILL: forced disarm repeating".into(),
            HopPhase::Killed => "killed".into(),
        };
        HopStatus {
            phase: self.phase,
            active: self.phase.active(),
            step,
            reason: self.reason.clone(),
            warning: self.warning.clone(),
            phase_s: secs(now_us, self.since_us),
            height_closed: self.height_closed,
            settings: self.settings,
        }
    }
}

/// Seconds from `then_us` to `now_us`.
#[allow(clippy::cast_precision_loss, reason = "seconds of a short hop")]
fn secs(now_us: u64, then_us: u64) -> f32 {
    now_us.saturating_sub(then_us) as f32 * 1e-6
}

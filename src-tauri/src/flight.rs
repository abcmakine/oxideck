// SPDX-License-Identifier: GPL-3.0-or-later
//! The commanded flight: arm, then one of two ways off the ground, as a
//! small explicit state machine. The vehicle flies itself (Oxipilot
//! ADR-0024 D2 option B and 6.7, 2026-11-19; the book's `reference/
//! mavlink.md`, "Commanded flight without RC"); OxiDeck keeps its 2 Hz
//! ground-station heartbeat going and streams no stick. This replaces the
//! stick-driven hop ([`crate::hop`]) as the Hop panel's Take off.
//!
//! - **Thrust hop** ([`HopMethod::Thrust`], the default): no height in
//!   the loop, for a vehicle whose height is not trusted near the ground
//!   (the Crazyflie's barometer reads up to 1.2 m low under its
//!   propellers). OxiDeck sends `COMPONENT_ARM_DISARM` and Oxipilot's
//!   thrust hop (`COMMAND_LONG` 31012: ceiling, ramp, hold); the vehicle
//!   ramps its motors from idle to the ceiling, holds, ramps down and
//!   disarms by itself. Land during it makes the vehicle ramp down early.
//! - **Height take-off** ([`HopMethod::Height`]): `NAV_TAKEOFF` (param7
//!   the height), hold, `NAV_LAND`.
//!
//! Started **only** by the operator ([`Flight::start`]); a phase that ends
//! waits for a fresh press. Each command is sent through the source's
//! ticketed command path and **repeated until acknowledged**: a missing
//! answer ([`AckOutcome::NoAnswer`], after the source's ACK timeout) sends
//! it again, [`SEND_TRIES`] times in all. The heartbeat showing the state a
//! command asks for counts as its answer (the ACK may be the frame the
//! radio lost; a repeated take-off in the air is refused "already so").
//!
//! | Phase | Sends | Leaves when |
//! |---|---|---|
//! | `Arming` | Arm | ACK ACCEPTED or the heartbeat armed: `HopStarting` (thrust hop) or `TakingOff`; refused or unanswered: `Aborted` |
//! | `HopStarting` | thrust hop (31012) | ACK ACCEPTED or the vehicle's `thrust hop: to` line: `Hopping`; refused or unanswered: `Landing`; the vehicle disarmed itself: `Aborted` |
//! | `Hopping` | - | the vehicle disarmed by itself (the end of its ramp down): `Landed`; a fault: `Landing` |
//! | `TakingOff` | NAV_TAKEOFF | ACK ACCEPTED or the heartbeat in AltHold: `Climbing`; refused or unanswered: `Landing`; the vehicle disarmed itself (no take-off within its idle time): `Aborted` |
//! | `Climbing` | - | the reported height reaches [`REACHED_FRACTION`] of the target, or [`CLIMB_TIMEOUT_US`] (a warning): `Holding` |
//! | `Holding` | - | the hold time: `Landing` |
//! | `Landing` | NAV_LAND | the heartbeat disarmed: `Landed` (`Aborted` if it never took off) |
//! | `LinkLost` | nothing | the link is back: `Landing` if armed, else `Landed` / `Aborted` |
//! | `StoppingMotors` | forced disarm every [`STOP_REPEAT_US`] | disarmed (ACK or heartbeat), or [`STOP_WINDOW_US`]: `MotorsStopped` |
//!
//! **How each failure ends.** In the air or armed on the ground, any fault
//! (a refusal, no answer after the tries, lost telemetry, a stale height,
//! a tilt over [`TILT_LIMIT_RAD`], a height over the target by
//! [`OVERSHOOT_M`], the vehicle leaving AltHold (the thrust hop: leaving
//! Stabilize), the page going silent, the operator's Land) sends Land; in
//! a thrust hop Land makes the vehicle ramp down from where it is. With the
//! transport down nothing can be sent: `LinkLost` says so, and the vehicle
//! lands (a thrust hop: ramps down) by itself once it has heard no
//! ground-station heartbeat for 3 s (on the ground it disarms). The thrust
//! hop watches no height: it reads only the armed flag, the mode, the tilt
//! and the vehicle's `thrust hop` lines.
//! Before the vehicle armed a fault ends in `Aborted` with nothing to land.
//! The operator's Stop motors (the forced disarm) is honoured in every
//! phase, idle included.
//!
//! Pure: time and every observation are arguments ([`HopInput`], shared
//! with the stick hop); what to send comes back ([`FlightSend`]).

use crate::hop::{
    HopInput, LAND_DISARM_TIMEOUT_US, REFUSAL_TEXT_WAIT_US, TELEMETRY_LOST_US, TILT_LIMIT_RAD,
};
use crate::telemetry::{AckOutcome, CommandResult, FlightMode};
use serde::Serialize;

/// Default take-off height above the ground the vehicle stands on, m.
/// Low on purpose (owner, 2026-11-19): the first flights only have to
/// leave the ground by a few centimetres and stay level.
pub const HEIGHT_DEFAULT_M: f32 = 0.1;
/// Lowest take-off height, m. The vehicle holds its take-off request
/// until it has left the ground, so a few centimetres are a valid
/// target; a barometer cannot hold that exactly, the height will wander.
pub const HEIGHT_MIN_M: f32 = 0.05;
/// Highest take-off height, m (ADR-0024 6.4: 0.5..1 m later; a short test
/// with no position stays low).
pub const HEIGHT_MAX_M: f32 = 1.0;
/// Default hold time, s (ADR-0024 6.4: 3..5 s).
pub const HOLD_DEFAULT_S: f32 = 3.0;
/// Shortest hold, s.
pub const HOLD_MIN_S: f32 = 1.0;
/// Longest hold, s (a short test, not a flight).
pub const HOLD_MAX_S: f32 = 10.0;

/// Times each command is sent at most (the first and two repeats). With
/// the source's 1.5 s ACK timeout three arm tries end within 4.5 s, under
/// the vehicle's 5 s idle disarm.
pub const SEND_TRIES: u8 = 3;
/// A command the source could not send is tried again after this, us.
pub const RESEND_AFTER_ERROR_US: u64 = 500_000;
/// The climb counts as done at this fraction of the target height.
pub const REACHED_FRACTION: f32 = 0.8;
/// The climb gives up waiting for the height after this, us, and the hold
/// starts with a warning (propellers off on the bench, or a vehicle limit
/// lower than the target).
pub const CLIMB_TIMEOUT_US: u64 = 6_000_000;
/// A reported height this far over the target ends the flight, m
/// (ADR-0024 6.4: target + 0.3 m).
pub const OVERSHOOT_M: f32 = 0.3;
/// A height report this old in the air ends the flight, us
/// (LOCAL_POSITION_NED is 5 Hz on the vehicle; about 3 Hz arrived over
/// Bluetooth on the desk, plan-ble-crazyflie.md).
pub const HEIGHT_STALE_US: u64 = 1_500_000;
/// The forced disarm is repeated this often, us.
pub const STOP_REPEAT_US: u64 = 100_000;
/// The forced disarm is repeated until disarmed or this long, us.
pub const STOP_WINDOW_US: u64 = 2_000_000;
/// Landing: a disarmed heartbeat is believed after this even if none
/// showed armed in this flight, us (two of the vehicle's 1 Hz heartbeats).
pub const DISARM_SEEN_US: u64 = 2_000_000;
/// How long the vehicle waits for a ground-station heartbeat before it
/// lands by itself, s (Oxipilot `GCS_TIMEOUT`; for the panel's words).
pub const VEHICLE_GCS_TIMEOUT_S: u32 = 3;

/// Default thrust-hop ceiling, percent of the motor range (the level motor
/// command the vehicle ramps to). Low on purpose: the first tries start
/// below the hover and go up in small steps.
pub const THRUST_PCT_DEFAULT: f32 = 20.0;
/// Lowest ceiling, percent.
pub const THRUST_PCT_MIN: f32 = 1.0;
/// Highest ceiling, percent (the vehicle clamps it again: to 100 %, or to
/// its bench cap).
pub const THRUST_PCT_MAX: f32 = 100.0;
/// The vehicle's bench-profile motor cap, percent: a mirror of Oxipilot's
/// `BENCH_MOTOR_MAX` (50 % since 2026-11-19, 30 % before), which clamps the
/// hop's ceiling while the vehicle's bench profile is on. Kept here as the
/// one place OxiDeck knows it.
pub const BENCH_CAP_PCT: f32 = 50.0;
/// Default ramp time from idle to the ceiling, s (the ramp down takes as
/// long).
pub const RAMP_DEFAULT_S: f32 = 1.5;
/// Shortest ramp, s (Oxipilot's own bound).
pub const RAMP_MIN_S: f32 = 0.2;
/// Longest ramp, s (Oxipilot's own bound).
pub const RAMP_MAX_S: f32 = 5.0;
/// Default hold at the ceiling, s. Open loop: the longer the hold above
/// hover, the higher it goes.
pub const THRUST_HOLD_DEFAULT_S: f32 = 1.0;
/// Longest thrust-hop hold, s (Oxipilot's own bound; 0 is allowed).
pub const THRUST_HOLD_MAX_S: f32 = 10.0;
/// A thrust hop still armed this long after its planned end (two ramps
/// and the hold) is worth a warning, us.
pub const HOP_OVERRUN_US: u64 = 5_000_000;

/// Phase of the commanded flight.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum FlightPhase {
    /// Not started (or reset by a new source).
    Idle,
    /// Arm sent; waiting for the answer.
    Arming,
    /// The thrust hop sent; waiting for the answer.
    HopStarting,
    /// The vehicle runs its thrust hop (ramp, hold, ramp down) by itself.
    Hopping,
    /// NAV_TAKEOFF sent; waiting for the answer.
    TakingOff,
    /// The vehicle climbs to the target by itself.
    Climbing,
    /// Holding the height for the hold time.
    Holding,
    /// NAV_LAND sent (or the vehicle landing by itself); waiting for the
    /// disarm.
    Landing,
    /// The transport is down: nothing can be sent; the vehicle lands by
    /// itself.
    LinkLost,
    /// Forced disarm being repeated.
    StoppingMotors,
    /// Landed and disarmed (early if a reason is given).
    Landed,
    /// Ended before the take-off; the vehicle is not armed.
    Aborted,
    /// The forced disarm ended.
    MotorsStopped,
}

impl FlightPhase {
    /// Whether the sequence drives the vehicle in this phase.
    pub fn active(self) -> bool {
        matches!(
            self,
            Self::Arming
                | Self::HopStarting
                | Self::Hopping
                | Self::TakingOff
                | Self::Climbing
                | Self::Holding
                | Self::Landing
                | Self::LinkLost
                | Self::StoppingMotors
        )
    }

    /// Whether a new Take off may be pressed.
    pub fn startable(self) -> bool {
        matches!(
            self,
            Self::Idle | Self::Landed | Self::Aborted | Self::MotorsStopped
        )
    }
}

/// The panel's two ways off the ground.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum HopMethod {
    /// Oxipilot's thrust hop: an open-loop ramp, hold and ramp down, no
    /// height used (the default: the first flights have no trusted
    /// height near the ground).
    Thrust,
    /// The vehicle's take-off to a height (`NAV_TAKEOFF`), hold, Land.
    Height,
}

impl HopMethod {
    /// From the panel's and the MCP's words.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "thrust" | "thrust_hop" | "Thrust" => Some(Self::Thrust),
            "height" | "takeoff" | "Height" => Some(Self::Height),
            _ => None,
        }
    }
}

/// What the operator chose for this flight.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct FlightSettings {
    /// Which way off the ground.
    pub method: HopMethod,
    /// Height take-off: height above the ground the vehicle stands on, m.
    pub height_m: f32,
    /// Height take-off: hold time at the height, s.
    pub hold_s: f32,
    /// Thrust hop: the ceiling, percent of the motor range.
    pub thrust_pct: f32,
    /// Thrust hop: ramp time from idle to the ceiling, s.
    pub ramp_s: f32,
    /// Thrust hop: hold time at the ceiling, s.
    pub thrust_hold_s: f32,
}

impl Default for FlightSettings {
    /// The thrust hop with its defaults (and the height take-off's
    /// defaults kept for a switch of the selector).
    fn default() -> Self {
        Self {
            method: HopMethod::Thrust,
            height_m: HEIGHT_DEFAULT_M,
            hold_s: HOLD_DEFAULT_S,
            thrust_pct: THRUST_PCT_DEFAULT,
            ramp_s: RAMP_DEFAULT_S,
            thrust_hold_s: THRUST_HOLD_DEFAULT_S,
        }
    }
}

impl FlightSettings {
    /// The height take-off with the defaults.
    pub fn height() -> Self {
        Self {
            method: HopMethod::Height,
            ..Self::default()
        }
    }

    /// The height take-off to `height_m`, holding `hold_s`.
    pub fn height_of(height_m: f32, hold_s: f32) -> Self {
        Self {
            height_m,
            hold_s,
            ..Self::height()
        }
    }

    /// The thrust hop to `thrust_pct`, ramping `ramp_s`, holding `hold_s`.
    pub fn thrust(thrust_pct: f32, ramp_s: f32, hold_s: f32) -> Self {
        Self {
            method: HopMethod::Thrust,
            thrust_pct,
            ramp_s,
            thrust_hold_s: hold_s,
            ..Self::default()
        }
    }

    /// Checks every value of the chosen method against its range.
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
        match self.method {
            HopMethod::Height => {
                check(
                    self.height_m,
                    HEIGHT_MIN_M,
                    HEIGHT_MAX_M,
                    "take-off height",
                    "m",
                )?;
                check(self.hold_s, HOLD_MIN_S, HOLD_MAX_S, "hold time", "s")
            }
            HopMethod::Thrust => {
                check(
                    self.thrust_pct,
                    THRUST_PCT_MIN,
                    THRUST_PCT_MAX,
                    "thrust ceiling",
                    "%",
                )?;
                check(self.ramp_s, RAMP_MIN_S, RAMP_MAX_S, "ramp time", "s")?;
                check(self.thrust_hold_s, 0.0, THRUST_HOLD_MAX_S, "hold time", "s")
            }
        }
    }

    /// The thrust hop's planned length: up, hold, down, us.
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "validated: under 21 s"
    )]
    fn hop_length_us(&self) -> u64 {
        ((2.0 * self.ramp_s + self.thrust_hold_s).max(0.0) * 1e6) as u64
    }
}

/// The warning for a thrust-hop ceiling over the vehicle's bench cap while
/// it reports its bench profile on (`None`: nothing to say). The vehicle
/// clamps the ceiling to the cap itself; this only says so beforehand.
pub fn bench_cap_warning(thrust_pct: f32, bench_on: bool) -> Option<String> {
    (bench_on && thrust_pct > BENCH_CAP_PCT).then(|| {
        format!(
            "the vehicle's bench profile caps the motors at {BENCH_CAP_PCT:.0} %: the {thrust_pct:.0} % ceiling is clamped to it"
        )
    })
}

/// What the sequence wants sent.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FlightSend {
    /// `COMPONENT_ARM_DISARM` param1 1.
    Arm,
    /// `NAV_TAKEOFF`, param7 this height, m.
    Takeoff(f32),
    /// Oxipilot's thrust hop (31012): the ceiling as a fraction of the
    /// motor range, the ramp and the hold, s.
    ThrustHop {
        /// Level motor command, `(0, 1]`.
        ceiling: f32,
        /// Ramp time, s.
        ramp_s: f32,
        /// Hold time, s.
        hold_s: f32,
    },
    /// `NAV_LAND`.
    Land,
    /// The forced disarm (param2 21196).
    StopMotors,
}

impl FlightSend {
    fn what(self) -> &'static str {
        match self {
            Self::Arm => "arm",
            Self::Takeoff(_) => "take-off",
            Self::ThrustHop { .. } => "thrust hop",
            Self::Land => "Land",
            Self::StopMotors => "forced disarm",
        }
    }
}

/// A command and its answer so far.
#[derive(Debug, Clone, Copy)]
struct Pending {
    send: FlightSend,
    /// Ticket of the latest try (`None` until [`Flight::sent`] gives it).
    ticket: Option<u32>,
    /// Tries so far.
    tries: u8,
    /// When the first try was handed out, us (refusal lines from then on
    /// belong to it).
    first_us: u64,
    /// When to hand out the next try (a send error).
    retry_at: Option<u64>,
    /// The vehicle accepted it.
    accepted: bool,
    /// When and how the vehicle refused it (its reason may follow).
    refused: Option<(u64, AckOutcome)>,
}

/// Where a command stands.
enum Answer {
    Waiting,
    Accepted,
    /// Refused, with the vehicle's reason (or the bare answer).
    Refused(String),
    /// Not answered after every try.
    Unanswered(String),
}

/// Status for the panel and the MCP tool.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FlightStatus {
    /// Phase.
    pub phase: FlightPhase,
    /// The sequence drives the vehicle.
    pub active: bool,
    /// What it is doing, in words.
    pub step: String,
    /// Why it ended early or what the vehicle refused, if anything.
    pub reason: Option<String>,
    /// A warning that does not end the phase.
    pub warning: Option<String>,
    /// Seconds in this phase.
    pub phase_s: f32,
    /// The settings of this (or the last) flight.
    pub settings: FlightSettings,
    /// The height the climb is checked against, m (the setting, or the
    /// vehicle's `TKO_ALT_MAX` when that is lower).
    pub target_m: f32,
    /// The take-off was accepted in this flight.
    pub took_off: bool,
    /// Tries of the command now waiting (0: none waiting).
    pub tries: u8,
}

/// The state machine.
#[derive(Debug, Clone)]
pub struct Flight {
    phase: FlightPhase,
    since_us: u64,
    settings: FlightSettings,
    target_m: f32,
    pending: Option<Pending>,
    /// The send handed out by the next [`update`](Self::update).
    out: Option<FlightSend>,
    took_off: bool,
    /// The heartbeat showed armed / AltHold in this flight (a frame older
    /// than the ACK is not read as the vehicle changing its mind).
    seen_armed: bool,
    seen_althold: bool,
    /// When a usable height was last seen in the air.
    height_ok_us: u64,
    /// Stop motors: the first forced disarm's ticket and when the last
    /// one went out.
    stop_ticket: Option<u32>,
    stop_sent_us: Option<u64>,
    reason: Option<String>,
    warning: Option<String>,
    /// The vehicle's latest `thrust hop` / `TILT CUT-OFF` line in this hop.
    vehicle_note: Option<String>,
}

impl Default for Flight {
    fn default() -> Self {
        Self::new()
    }
}

impl Flight {
    /// Idle.
    pub fn new() -> Self {
        Self {
            phase: FlightPhase::Idle,
            since_us: 0,
            settings: FlightSettings::default(),
            target_m: HEIGHT_DEFAULT_M,
            pending: None,
            out: None,
            took_off: false,
            seen_armed: false,
            seen_althold: false,
            height_ok_us: 0,
            stop_ticket: None,
            stop_sent_us: None,
            reason: None,
            warning: None,
            vehicle_note: None,
        }
    }

    /// The phase.
    pub fn phase(&self) -> FlightPhase {
        self.phase
    }

    /// Why it ended early, if it did.
    pub fn reason(&self) -> Option<&str> {
        self.reason.as_deref()
    }

    /// A warning, if any.
    pub fn warning(&self) -> Option<&str> {
        self.warning.as_deref()
    }

    /// Sets a warning that does not end the phase (a gate item waived for
    /// the thrust hop, the bench cap).
    pub fn warn(&mut self, text: String) {
        self.warning = Some(text);
    }

    fn enter(&mut self, now_us: u64, phase: FlightPhase, send: Option<FlightSend>) {
        self.phase = phase;
        self.since_us = now_us;
        self.pending = send.map(|send| Pending {
            send,
            ticket: None,
            tries: 1,
            first_us: now_us,
            retry_at: None,
            accepted: false,
            refused: None,
        });
        self.out = send;
        if phase == FlightPhase::Climbing {
            self.height_ok_us = now_us;
        }
    }

    /// Ends what runs: Land when the vehicle is (or may be) armed, else
    /// `Aborted`.
    fn end(&mut self, now_us: u64, armed: bool, why: String) {
        self.reason = Some(why);
        if armed || self.took_off {
            self.enter(now_us, FlightPhase::Landing, Some(FlightSend::Land));
        } else {
            self.enter(now_us, FlightPhase::Aborted, None);
        }
    }

    /// The operator pressed Take off with `settings`. `ceiling_m` is the
    /// vehicle's `TKO_ALT_MAX` when known (it clamps the height to it);
    /// `gate` is the source's verdict on starting now (`Err`: why not).
    ///
    /// # Errors
    /// A flight is running, a setting is out of range, or the gate refuses.
    pub fn start(
        &mut self,
        now_us: u64,
        settings: FlightSettings,
        ceiling_m: Option<f32>,
        gate: Result<(), String>,
    ) -> Result<(), String> {
        if !self.phase.startable() {
            return Err(format!("a flight is running ({:?})", self.phase));
        }
        settings.validate()?;
        gate?;
        self.settings = settings;
        self.target_m = ceiling_m
            .filter(|c| c.is_finite() && *c > 0.0)
            .map_or(settings.height_m, |c| settings.height_m.min(c));
        self.reason = None;
        self.warning = None;
        self.vehicle_note = None;
        self.took_off = false;
        self.seen_armed = false;
        self.seen_althold = false;
        self.stop_ticket = None;
        self.stop_sent_us = None;
        self.enter(now_us, FlightPhase::Arming, Some(FlightSend::Arm));
        Ok(())
    }

    /// The operator pressed Land: in a running flight it ends it (Land
    /// sent; before the vehicle armed, nothing to land); with no flight
    /// running it lands an armed vehicle (`armed`, from the heartbeat).
    ///
    /// # Errors
    /// Nothing to land (disarmed, no flight), the link is down (the
    /// vehicle lands by itself), or the motors are being stopped.
    pub fn land(&mut self, now_us: u64, armed: bool) -> Result<(), String> {
        match self.phase {
            FlightPhase::Arming if !armed && !self.seen_armed => {
                self.reason = Some(
                    "operator pressed Land before the vehicle armed (if the arm still reaches it, it disarms itself within 5 s)"
                        .into(),
                );
                self.enter(now_us, FlightPhase::Aborted, None);
                Ok(())
            }
            FlightPhase::Arming
            | FlightPhase::HopStarting
            | FlightPhase::Hopping
            | FlightPhase::TakingOff
            | FlightPhase::Climbing
            | FlightPhase::Holding => {
                self.reason = Some("operator pressed Land".into());
                self.enter(now_us, FlightPhase::Landing, Some(FlightSend::Land));
                Ok(())
            }
            FlightPhase::Landing => {
                // Pressed again: Land once more unless one is waiting.
                if self.pending.is_none() {
                    self.warning = None;
                    self.enter(now_us, FlightPhase::Landing, Some(FlightSend::Land));
                }
                Ok(())
            }
            FlightPhase::LinkLost => Err(format!(
                "the link is down: nothing can be sent; the vehicle lands (a thrust hop: ramps down) by itself after {VEHICLE_GCS_TIMEOUT_S} s without OxiDeck's heartbeat"
            )),
            FlightPhase::StoppingMotors => Err("the motors are being stopped".into()),
            FlightPhase::Idle
            | FlightPhase::Landed
            | FlightPhase::Aborted
            | FlightPhase::MotorsStopped => {
                if !armed {
                    return Err("the vehicle is not armed: nothing to land".into());
                }
                self.reason = None;
                self.warning = None;
                self.took_off = true;
                self.enter(now_us, FlightPhase::Landing, Some(FlightSend::Land));
                Ok(())
            }
        }
    }

    /// The operator pressed Stop motors: honoured in every phase. The
    /// motors stop at once; a flying vehicle falls.
    pub fn stop_motors(&mut self, now_us: u64) {
        if self.phase != FlightPhase::StoppingMotors {
            self.reason = Some("operator pressed Stop motors".into());
            self.warning = None;
            self.stop_ticket = None;
            self.stop_sent_us = None;
            self.enter(now_us, FlightPhase::StoppingMotors, None);
        }
    }

    /// The source switched or closed: back to idle.
    pub fn reset(&mut self) {
        *self = Self {
            settings: self.settings,
            ..Self::new()
        };
    }

    /// The ticket of the command handed out by the last
    /// [`update`](Self::update) (`Err`: it could not be sent).
    pub fn sent(&mut self, now_us: u64, r: Result<Option<u32>, String>) {
        if self.phase == FlightPhase::StoppingMotors {
            match r {
                Ok(t) => {
                    if self.stop_ticket.is_none() {
                        self.stop_ticket = t;
                    }
                }
                // Repeated anyway; the next try may go through.
                Err(e) => self.warning = Some(format!("forced disarm not sent: {e}")),
            }
            return;
        }
        let Some(p) = self.pending.as_mut() else {
            return;
        };
        match r {
            Ok(t) => p.ticket = t,
            Err(e) => {
                self.warning = Some(format!("{} not sent: {e}", p.send.what()));
                p.ticket = None;
                p.retry_at = Some(now_us + RESEND_AFTER_ERROR_US);
            }
        }
    }

    /// Hands out the next try of the waiting command, or says it ran out.
    fn retry(&mut self) -> bool {
        let Some(p) = self.pending.as_mut() else {
            return false;
        };
        if p.tries >= SEND_TRIES {
            return false;
        }
        p.tries += 1;
        p.ticket = None;
        p.retry_at = None;
        self.out = Some(p.send);
        true
    }

    /// The waiting command's state after this tick's answers.
    fn answer(&mut self, inp: &HopInput<'_>) -> Answer {
        let now = inp.now_us;
        let Some(p) = self.pending else {
            return Answer::Waiting;
        };
        if p.accepted {
            return Answer::Accepted;
        }
        if let Some((at, outcome)) = p.refused {
            let text = inp
                .refusal
                .filter(|(t, _)| *t >= p.first_us)
                .map(|(_, s)| s.to_string());
            if let Some(t) = text {
                return Answer::Refused(t);
            }
            if now.saturating_sub(at) >= REFUSAL_TEXT_WAIT_US {
                return Answer::Refused(format!("{} {}", p.send.what(), outcome.describe()));
            }
            return Answer::Waiting;
        }
        let got = p
            .ticket
            .and_then(|t| find(inp.results, t))
            .map(|r| r.outcome);
        match got {
            Some(AckOutcome::Accepted) => {
                if let Some(q) = self.pending.as_mut() {
                    q.accepted = true;
                }
                Answer::Accepted
            }
            Some(AckOutcome::NoAnswer) => {
                if self.retry() {
                    Answer::Waiting
                } else {
                    Answer::Unanswered(format!(
                        "{}: no answer from the vehicle after {SEND_TRIES} tries",
                        p.send.what()
                    ))
                }
            }
            Some(o) => {
                if let Some(q) = self.pending.as_mut() {
                    q.ticket = None;
                    q.refused = Some((now, o));
                }
                // The reason may already be here.
                self.answer(inp)
            }
            None => {
                if p.retry_at.is_some_and(|t| now >= t) {
                    if self.retry() {
                        return Answer::Waiting;
                    }
                    return Answer::Unanswered(format!(
                        "{}: could not be sent in {SEND_TRIES} tries",
                        p.send.what()
                    ));
                }
                Answer::Waiting
            }
        }
    }

    /// Stops waiting for the command (its state was seen in the heartbeat).
    fn settle(&mut self) {
        self.pending = None;
        self.out = None;
    }

    /// One tick; what to send now.
    pub fn update(&mut self, inp: &HopInput<'_>) -> Option<FlightSend> {
        let now = inp.now_us;
        let fresh = inp.telemetry_age_us.is_some_and(|a| a <= TELEMETRY_LOST_US);
        if fresh && inp.armed {
            self.seen_armed = true;
        }
        if fresh && inp.mode == Some(FlightMode::AltHold) {
            self.seen_althold = true;
        }
        // The transport is down: nothing can be sent.
        if !inp.link_up
            && matches!(
                self.phase,
                FlightPhase::Arming
                    | FlightPhase::HopStarting
                    | FlightPhase::Hopping
                    | FlightPhase::TakingOff
                    | FlightPhase::Climbing
                    | FlightPhase::Holding
                    | FlightPhase::Landing
            )
        {
            self.reason = Some(if self.settings.method == HopMethod::Thrust {
                format!(
                    "link lost: nothing can be sent; the vehicle ramps its thrust hop down by itself {VEHICLE_GCS_TIMEOUT_S} s after OxiDeck's last heartbeat and disarms (on the ground it disarms)"
                )
            } else {
                format!(
                    "link lost: nothing can be sent; the vehicle lands by itself {VEHICLE_GCS_TIMEOUT_S} s after OxiDeck's last heartbeat (on the ground it disarms)"
                )
            });
            self.enter(now, FlightPhase::LinkLost, None);
        }
        if let Some((t, text)) = inp.vehicle_text
            && t >= self.since_us.min(self.hop_start_us())
            && matches!(self.phase, FlightPhase::HopStarting | FlightPhase::Hopping)
        {
            self.vehicle_note = Some(text.to_string());
        }
        match self.phase {
            FlightPhase::Idle
            | FlightPhase::Landed
            | FlightPhase::Aborted
            | FlightPhase::MotorsStopped => {}
            FlightPhase::Arming => self.tick_arming(inp, fresh),
            FlightPhase::HopStarting => self.tick_hop_starting(inp, fresh),
            FlightPhase::Hopping => self.tick_hopping(inp, fresh),
            FlightPhase::TakingOff => self.tick_taking_off(inp, fresh),
            FlightPhase::Climbing | FlightPhase::Holding => self.tick_flying(inp, fresh),
            FlightPhase::Landing => self.tick_landing(inp, fresh),
            FlightPhase::LinkLost => {
                if inp.link_up && fresh {
                    if inp.armed {
                        self.warning = Some("link back: Land sent".into());
                        self.enter(now, FlightPhase::Landing, Some(FlightSend::Land));
                    } else {
                        self.finish(now);
                    }
                }
            }
            FlightPhase::StoppingMotors => self.tick_stop(inp, fresh),
        }
        self.out.take()
    }

    /// Telemetry or the page lost while the sequence runs (`Some`: why).
    fn lost(inp: &HopInput<'_>, fresh: bool) -> Option<String> {
        if !fresh {
            Some(format!(
                "telemetry lost (nothing from the vehicle for {:.1} s)",
                secs(inp.telemetry_age_us.unwrap_or(0), 0)
            ))
        } else if !inp.ui_alive {
            Some("the OxiDeck page stopped responding".into())
        } else {
            None
        }
    }

    fn tick_arming(&mut self, inp: &HopInput<'_>, fresh: bool) {
        let now = inp.now_us;
        if fresh && inp.armed {
            self.settle();
            self.take_off(now);
            return;
        }
        if let Some(why) = Self::lost(inp, fresh) {
            self.end(now, inp.armed, why);
            return;
        }
        match self.answer(inp) {
            Answer::Waiting => {}
            Answer::Accepted => {
                // The board's ACK says the vehicle is armed now.
                self.settle();
                self.take_off(now);
            }
            Answer::Refused(t) | Answer::Unanswered(t) => {
                self.reason = Some(t);
                self.enter(now, FlightPhase::Aborted, None);
            }
        }
    }

    fn take_off(&mut self, now: u64) {
        let s = self.settings;
        match s.method {
            HopMethod::Height => {
                self.enter(
                    now,
                    FlightPhase::TakingOff,
                    Some(FlightSend::Takeoff(s.height_m)),
                );
            }
            HopMethod::Thrust => {
                let send = FlightSend::ThrustHop {
                    ceiling: s.thrust_pct / 100.0,
                    ramp_s: s.ramp_s,
                    hold_s: s.thrust_hold_s,
                };
                self.enter(now, FlightPhase::HopStarting, Some(send));
            }
        }
    }

    /// When the thrust-hop command first went out (the vehicle's lines
    /// from then on belong to this hop).
    fn hop_start_us(&self) -> u64 {
        self.pending.map_or(self.since_us, |p| p.first_us)
    }

    /// The thrust hop sent: its answer (or its `thrust hop: to` line).
    fn tick_hop_starting(&mut self, inp: &HopInput<'_>, fresh: bool) {
        let now = inp.now_us;
        if self.disarmed_since(inp, fresh) {
            self.reason = Some(
                "the vehicle disarmed by itself before the hop (it disarms 5 s after arming without one)"
                    .into(),
            );
            self.enter(now, FlightPhase::Aborted, None);
            return;
        }
        let started = self
            .vehicle_note
            .as_deref()
            .is_some_and(|t| t.starts_with("thrust hop: to"));
        if started {
            self.settle();
            self.hop(now);
            return;
        }
        if let Some(why) = Self::lost(inp, fresh) {
            self.end(now, true, why);
            return;
        }
        match self.answer(inp) {
            Answer::Waiting => {}
            Answer::Accepted => {
                self.settle();
                self.hop(now);
            }
            // A repeat of an accepted hop whose ACK was lost.
            Answer::Refused(t) if t.contains("already") => {
                self.settle();
                self.hop(now);
            }
            Answer::Refused(t) | Answer::Unanswered(t) => self.end(now, true, t),
        }
    }

    fn hop(&mut self, now: u64) {
        self.took_off = true;
        self.enter(now, FlightPhase::Hopping, None);
    }

    /// The vehicle runs its hop; OxiDeck watches the armed flag, the mode,
    /// the tilt and the vehicle's lines. No height is read.
    fn tick_hopping(&mut self, inp: &HopInput<'_>, fresh: bool) {
        let now = inp.now_us;
        if let Some(why) = Self::lost(inp, fresh) {
            self.end(now, true, why);
            return;
        }
        if self.disarmed_since(inp, fresh) {
            // The planned end and Land say so calmly; anything else is the
            // reason it ended (link lost, battery, tilt cut-off, ...).
            let calm = |t: &str| {
                t.starts_with("thrust hop: hold done")
                    || t.starts_with("thrust hop: Land")
                    || t.starts_with("thrust hop: to")
            };
            self.reason = self.vehicle_note.clone().filter(|t| !calm(t));
            self.finish(now);
            return;
        }
        if let Some(m) = inp
            .mode
            .filter(|m| fresh && *m != FlightMode::Stabilize && *m != FlightMode::Disarmed)
        {
            self.end(
                now,
                true,
                format!("the vehicle left Stabilize ({}) in the hop", m.label()),
            );
            return;
        }
        if let Some(t) = inp.tilt_rad.filter(|t| *t > TILT_LIMIT_RAD) {
            self.end(
                now,
                true,
                format!(
                    "tilt {:.0} deg over the {:.0} deg limit",
                    t.to_degrees(),
                    TILT_LIMIT_RAD.to_degrees()
                ),
            );
            return;
        }
        if now.saturating_sub(self.since_us) > self.settings.hop_length_us() + HOP_OVERRUN_US {
            self.warning = Some(format!(
                "still armed {} s after the hop's planned end: press Land, or Stop motors if it is on the ground",
                HOP_OVERRUN_US / 1_000_000
            ));
        }
    }

    /// The heartbeat showed armed earlier in this flight and now says
    /// disarmed. Before it showed armed once, a disarmed heartbeat is the
    /// one from before the arm (it comes at 1 Hz; the ACK is quicker).
    fn disarmed_since(&self, inp: &HopInput<'_>, fresh: bool) -> bool {
        fresh && self.seen_armed && !inp.armed
    }

    fn tick_taking_off(&mut self, inp: &HopInput<'_>, fresh: bool) {
        let now = inp.now_us;
        if self.disarmed_since(inp, fresh) {
            self.reason = Some(
                "the vehicle disarmed by itself before the take-off (it disarms 5 s after arming without one)"
                    .into(),
            );
            self.enter(now, FlightPhase::Aborted, None);
            return;
        }
        if fresh && inp.mode == Some(FlightMode::AltHold) {
            self.settle();
            self.climb(now);
            return;
        }
        if let Some(why) = Self::lost(inp, fresh) {
            self.end(now, true, why);
            return;
        }
        match self.answer(inp) {
            Answer::Waiting => {}
            Answer::Accepted => {
                self.settle();
                self.climb(now);
            }
            // A repeat of an accepted take-off whose ACK was lost.
            Answer::Refused(t) if t.contains("already") => {
                self.settle();
                self.climb(now);
            }
            Answer::Refused(t) => self.end(now, true, t),
            Answer::Unanswered(t) => self.end(now, true, t),
        }
    }

    fn climb(&mut self, now: u64) {
        self.took_off = true;
        self.enter(now, FlightPhase::Climbing, None);
    }

    /// Climbing or holding: the vehicle flies itself; OxiDeck watches.
    fn tick_flying(&mut self, inp: &HopInput<'_>, fresh: bool) {
        let now = inp.now_us;
        if let Some(why) = Self::lost(inp, fresh) {
            self.end(now, true, why);
            return;
        }
        if self.disarmed_since(inp, fresh) {
            self.reason = Some("the vehicle disarmed by itself in the air".into());
            self.finish(now);
            return;
        }
        if inp.mode == Some(FlightMode::Land) {
            self.reason = Some("the vehicle switched to Land by itself".into());
            self.enter(now, FlightPhase::Landing, None);
            return;
        }
        if self.seen_althold
            && let Some(m) = inp.mode.filter(|m| *m != FlightMode::AltHold)
        {
            self.end(
                now,
                true,
                format!("the vehicle left AltHold ({})", m.label()),
            );
            return;
        }
        if let Some(t) = inp.tilt_rad.filter(|t| *t > TILT_LIMIT_RAD) {
            self.end(
                now,
                true,
                format!(
                    "tilt {:.0} deg over the {:.0} deg limit",
                    t.to_degrees(),
                    TILT_LIMIT_RAD.to_degrees()
                ),
            );
            return;
        }
        let h = inp
            .height
            .filter(|h| h.age_us <= HEIGHT_STALE_US && h.height_m.is_finite());
        if h.is_some() {
            self.height_ok_us = now;
        } else if now.saturating_sub(self.height_ok_us) > HEIGHT_STALE_US {
            self.end(now, true, "height report stale".into());
            return;
        }
        if let Some(h) = h
            && h.height_m > self.target_m + OVERSHOOT_M
        {
            self.end(
                now,
                true,
                format!(
                    "height {:.2} m over the target {:.2} m + {OVERSHOOT_M} m",
                    h.height_m, self.target_m
                ),
            );
            return;
        }
        match self.phase {
            FlightPhase::Climbing => {
                if h.is_some_and(|h| h.height_m >= REACHED_FRACTION * self.target_m) {
                    self.enter(now, FlightPhase::Holding, None);
                } else if now.saturating_sub(self.since_us) > CLIMB_TIMEOUT_US {
                    self.warning = Some(format!(
                        "the reported height did not reach {:.2} m within {} s: holding anyway",
                        REACHED_FRACTION * self.target_m,
                        CLIMB_TIMEOUT_US / 1_000_000
                    ));
                    self.enter(now, FlightPhase::Holding, None);
                }
            }
            _ => {
                if secs(now, self.since_us) >= self.settings.hold_s {
                    self.enter(now, FlightPhase::Landing, Some(FlightSend::Land));
                }
            }
        }
    }

    fn finish(&mut self, now: u64) {
        let phase = if self.took_off {
            FlightPhase::Landed
        } else {
            FlightPhase::Aborted
        };
        self.enter(now, phase, None);
    }

    fn tick_landing(&mut self, inp: &HopInput<'_>, fresh: bool) {
        let now = inp.now_us;
        // Disarmed: done. A disarmed heartbeat before one showed armed may
        // be older than the arm; after [`DISARM_SEEN_US`] it is believed.
        if fresh
            && !inp.armed
            && (self.seen_armed || now.saturating_sub(self.since_us) > DISARM_SEEN_US)
        {
            self.finish(now);
            return;
        }
        if fresh && inp.mode == Some(FlightMode::Land) && self.pending.is_some() {
            self.settle();
        }
        match self.answer(inp) {
            Answer::Waiting => {}
            Answer::Accepted => self.settle(),
            Answer::Refused(t) => {
                self.settle();
                self.warning = Some(format!(
                    "Land refused: {t}; on the ground the vehicle disarms itself within 5 s, else press Stop motors"
                ));
            }
            Answer::Unanswered(t) => {
                self.settle();
                self.warning = Some(format!(
                    "{t}; press Land again, or Stop motors if it is on the ground"
                ));
            }
        }
        if !fresh {
            self.warning = Some(
                "no telemetry: the landing cannot be seen (Land keeps being repeated until answered)"
                    .into(),
            );
        }
        if now.saturating_sub(self.since_us) > LAND_DISARM_TIMEOUT_US {
            self.warning = Some(format!(
                "still armed {} s after Land: press Stop motors if it is on the ground",
                LAND_DISARM_TIMEOUT_US / 1_000_000
            ));
        }
    }

    fn tick_stop(&mut self, inp: &HopInput<'_>, fresh: bool) {
        let now = inp.now_us;
        let acked = self
            .stop_ticket
            .and_then(|t| find(inp.results, t))
            .is_some_and(|r| r.outcome == AckOutcome::Accepted);
        if self.stop_sent_us.is_some() && (acked || (fresh && !inp.armed)) {
            self.enter(now, FlightPhase::MotorsStopped, None);
            return;
        }
        if now.saturating_sub(self.since_us) > STOP_WINDOW_US {
            if inp.armed || !fresh {
                self.reason = Some(format!(
                    "Stop motors not confirmed within {} s: check the vehicle",
                    STOP_WINDOW_US / 1_000_000
                ));
            }
            self.enter(now, FlightPhase::MotorsStopped, None);
            return;
        }
        if self
            .stop_sent_us
            .is_none_or(|t| now.saturating_sub(t) >= STOP_REPEAT_US)
        {
            self.stop_sent_us = Some(now);
            self.out = Some(FlightSend::StopMotors);
        }
    }

    /// Whether the forced disarm handed out now is the first of this stop
    /// (it goes through the ticketed path; the repeats go out quietly).
    pub fn first_stop(&self) -> bool {
        self.stop_ticket.is_none()
    }

    /// Status at `now_us`.
    pub fn status(&self, now_us: u64) -> FlightStatus {
        let s = self.settings;
        let step = match self.phase {
            FlightPhase::Idle => "ready for a fresh Take off press".to_string(),
            FlightPhase::Arming => "arming".into(),
            FlightPhase::HopStarting => format!(
                "thrust hop to {:.0} % sent (ramp {:.1} s, hold {:.1} s)",
                s.thrust_pct, s.ramp_s, s.thrust_hold_s
            ),
            FlightPhase::Hopping => match &self.vehicle_note {
                Some(t) if t.contains("ramping down") => {
                    format!(
                        "hop ramping down ({})",
                        t.trim_start_matches("thrust hop: ")
                    )
                }
                Some(t) if t.starts_with("thrust hop: to") => {
                    format!("hopping: {}", t.trim_start_matches("thrust hop: "))
                }
                _ => format!("hopping to {:.0} %", s.thrust_pct),
            },
            FlightPhase::TakingOff => format!("take-off to {:.2} m sent", s.height_m),
            FlightPhase::Climbing => format!("climbing to {:.2} m", self.target_m),
            FlightPhase::Holding => format!("holding {:.0} s at {:.2} m", s.hold_s, self.target_m),
            FlightPhase::Landing if self.pending.is_none() && self.out.is_none() => {
                "landing, waiting for the vehicle to disarm".into()
            }
            FlightPhase::Landing => "Land sent".into(),
            FlightPhase::LinkLost => "link lost: the vehicle lands by itself".into(),
            FlightPhase::StoppingMotors => "stopping the motors (forced disarm repeating)".into(),
            FlightPhase::Landed => "landed and disarmed".into(),
            FlightPhase::Aborted => "ended before take-off".into(),
            FlightPhase::MotorsStopped => "motors stopped".into(),
        };
        FlightStatus {
            phase: self.phase,
            active: self.phase.active(),
            step,
            reason: self.reason.clone(),
            warning: self.warning.clone(),
            phase_s: secs(now_us, self.since_us),
            settings: s,
            target_m: self.target_m,
            took_off: self.took_off,
            tries: self.pending.map_or(0, |p| p.tries),
        }
    }
}

fn find(results: &[CommandResult], ticket: u32) -> Option<&CommandResult> {
    results.iter().find(|r| r.id == ticket)
}

/// Seconds from `then_us` to `now_us`.
#[allow(clippy::cast_precision_loss, reason = "seconds of a short flight")]
fn secs(now_us: u64, then_us: u64) -> f32 {
    now_us.saturating_sub(then_us) as f32 * 1e-6
}

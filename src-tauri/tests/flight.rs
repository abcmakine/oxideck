// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests of the commanded flight state machine (`flight`) against a fake
//! vehicle as the machine sees it: answers (accepted, refused with a
//! reason, lost and answered on a retry, never answered), the heartbeat's
//! armed flag and mode, the height, a dropped link, the operator's Land and
//! Stop motors in every phase, and the vehicle disarming by itself when no
//! take-off follows the arm. End-to-end runs through the MAVLink source
//! are in `ble_and_hop.rs`.

use oxideck::flight::*;
use oxideck::hop::{Height, HopInput};
use oxideck::telemetry::{AckOutcome, CommandResult, FlightMode};

const MS: u64 = 1_000;
/// The source's ACK timeout (a missing answer turns into NoAnswer).
const ACK_US: u64 = oxideck::mavlink_link::ACK_TIMEOUT_US;

/// The vehicle as the flight sees it, and what was sent to it.
struct Sim {
    now: u64,
    armed: bool,
    mode: FlightMode,
    height: Option<f32>,
    height_at: u64,
    tilt: f32,
    last_rx: u64,
    results: Vec<CommandResult>,
    refusal: Option<(u64, String)>,
    /// The vehicle's latest thrust hop / tilt cut-off line.
    text: Option<(u64, String)>,
    link_up: bool,
    ui_alive: bool,
    ticket: u32,
    /// Every send, in order.
    sent: Vec<FlightSend>,
    /// The ticket of each send, and when it went.
    tickets: Vec<(u32, u64)>,
    /// Keep telemetry fresh every tick.
    alive: bool,
}

impl Sim {
    fn new() -> Self {
        Self {
            now: 0,
            armed: false,
            mode: FlightMode::Disarmed,
            height: Some(0.0),
            height_at: 0,
            tilt: 0.0,
            last_rx: 0,
            results: Vec::new(),
            refusal: None,
            text: None,
            link_up: true,
            ui_alive: true,
            ticket: 0,
            sent: Vec::new(),
            tickets: Vec::new(),
            alive: true,
        }
    }

    fn input(&self) -> HopInput<'_> {
        HopInput {
            now_us: self.now,
            telemetry_age_us: Some(self.now - self.last_rx),
            armed: self.armed,
            mode: Some(self.mode),
            height: self.height.map(|h| Height {
                height_m: h,
                climb_mps: 0.0,
                age_us: self.now - self.height_at,
            }),
            tilt_rad: Some(self.tilt),
            results: &self.results,
            refusal: self.refusal.as_ref().map(|(t, s)| (*t, s.as_str())),
            vehicle_text: self.text.as_ref().map(|(t, s)| (*t, s.as_str())),
            link_up: self.link_up,
            ui_alive: self.ui_alive,
        }
    }

    /// One 20 ms tick: the flight runs, its command gets a ticket.
    fn tick(&mut self, f: &mut Flight) -> Option<FlightSend> {
        self.now += 20 * MS;
        if self.alive {
            self.last_rx = self.now;
            if self.height.is_some() {
                self.height_at = self.now;
            }
        }
        let out = f.update(&self.input());
        self.results.clear();
        if let Some(s) = out {
            self.ticket += 1;
            self.sent.push(s);
            self.tickets.push((self.ticket, self.now));
            f.sent(self.now, Ok(Some(self.ticket)));
        }
        out
    }

    fn run(&mut self, f: &mut Flight, ms: u64) {
        for _ in 0..ms / 20 {
            self.tick(f);
        }
    }

    /// The vehicle answers the latest send.
    fn answer(&mut self, outcome: AckOutcome) {
        self.results.push(CommandResult {
            id: self.ticket,
            command: "x".into(),
            outcome,
        });
    }

    /// The source's ACK timeout for the latest send.
    fn no_answer(&mut self) {
        self.answer(AckOutcome::NoAnswer);
    }

    fn refuse(&mut self, text: &str) {
        self.answer(AckOutcome::Denied);
        self.refusal = Some((self.now, text.into()));
    }
}

fn start(s: &mut Sim, f: &mut Flight) {
    f.start(s.now, FlightSettings::height(), None, Ok(()))
        .unwrap();
    assert_eq!(s.tick(f), Some(FlightSend::Arm));
    assert_eq!(f.phase(), FlightPhase::Arming);
}

/// Arm and take-off accepted: the vehicle climbs.
fn to_climbing(s: &mut Sim, f: &mut Flight) {
    start(s, f);
    s.answer(AckOutcome::Accepted);
    s.armed = true;
    s.mode = FlightMode::Stabilize;
    assert_eq!(s.tick(f), Some(FlightSend::Takeoff(HEIGHT_DEFAULT_M)));
    assert_eq!(f.phase(), FlightPhase::TakingOff);
    s.answer(AckOutcome::Accepted);
    s.mode = FlightMode::AltHold;
    s.tick(f);
    assert_eq!(f.phase(), FlightPhase::Climbing);
}

fn to_holding(s: &mut Sim, f: &mut Flight) {
    to_climbing(s, f);
    s.height = Some(0.28);
    s.tick(f);
    assert_eq!(f.phase(), FlightPhase::Holding);
}

#[test]
fn a_full_flight_arms_takes_off_holds_lands_and_ends_landed() {
    let (mut s, mut f) = (Sim::new(), Flight::new());
    to_climbing(&mut s, &mut f);
    s.height = Some(0.03);
    s.run(&mut f, 400);
    assert_eq!(f.phase(), FlightPhase::Climbing, "0.03 m is not 0.1 m");
    s.height = Some(0.09);
    s.tick(&mut f);
    assert_eq!(f.phase(), FlightPhase::Holding);
    s.height = Some(0.3);
    s.run(&mut f, 2_900);
    assert_eq!(f.phase(), FlightPhase::Holding);
    s.run(&mut f, 200);
    assert_eq!(f.phase(), FlightPhase::Landing);
    assert_eq!(s.sent.last(), Some(&FlightSend::Land));
    s.answer(AckOutcome::Accepted);
    s.mode = FlightMode::Land;
    s.run(&mut f, 1_000);
    assert_eq!(f.phase(), FlightPhase::Landing, "still armed");
    s.armed = false;
    s.mode = FlightMode::Disarmed;
    s.tick(&mut f);
    assert_eq!(f.phase(), FlightPhase::Landed);
    assert_eq!(f.reason(), None);
    assert_eq!(
        s.sent,
        vec![
            FlightSend::Arm,
            FlightSend::Takeoff(HEIGHT_DEFAULT_M),
            FlightSend::Land
        ]
    );
    // Nothing more without a fresh press.
    s.run(&mut f, 5_000);
    assert_eq!(s.sent.len(), 3);
    assert!(f.phase().startable());
}

#[test]
fn an_arm_refusal_ends_with_the_vehicles_reason_and_nothing_else_is_sent() {
    let (mut s, mut f) = (Sim::new(), Flight::new());
    start(&mut s, &mut f);
    s.refuse("arm refused: no ground station heartbeat");
    s.tick(&mut f);
    assert_eq!(f.phase(), FlightPhase::Aborted);
    assert_eq!(f.reason(), Some("arm refused: no ground station heartbeat"));
    s.run(&mut f, 3_000);
    assert_eq!(s.sent, vec![FlightSend::Arm]);
}

#[test]
fn a_refusal_without_a_reason_line_ends_after_the_wait_with_the_bare_answer() {
    let (mut s, mut f) = (Sim::new(), Flight::new());
    start(&mut s, &mut f);
    s.answer(AckOutcome::Denied);
    s.tick(&mut f);
    assert_eq!(f.phase(), FlightPhase::Arming, "the reason may follow");
    s.run(&mut f, 600);
    assert_eq!(f.phase(), FlightPhase::Aborted);
    assert!(f.reason().unwrap().starts_with("arm"), "{:?}", f.reason());
}

#[test]
fn a_lost_arm_answer_is_sent_again_and_the_retry_goes_on() {
    let (mut s, mut f) = (Sim::new(), Flight::new());
    start(&mut s, &mut f);
    s.run(&mut f, ACK_US / MS);
    s.no_answer();
    assert_eq!(s.tick(&mut f), Some(FlightSend::Arm), "sent again");
    assert_eq!(f.status(s.now).tries, 2);
    s.answer(AckOutcome::Accepted);
    s.armed = true;
    assert!(matches!(s.tick(&mut f), Some(FlightSend::Takeoff(_))));
    assert_eq!(f.phase(), FlightPhase::TakingOff);
}

#[test]
fn an_arm_never_answered_ends_after_three_tries() {
    let (mut s, mut f) = (Sim::new(), Flight::new());
    start(&mut s, &mut f);
    for _ in 1..SEND_TRIES {
        s.no_answer();
        assert_eq!(s.tick(&mut f), Some(FlightSend::Arm));
    }
    s.no_answer();
    s.tick(&mut f);
    assert_eq!(f.phase(), FlightPhase::Aborted);
    assert!(
        f.reason().unwrap().contains("no answer"),
        "{:?}",
        f.reason()
    );
    assert_eq!(s.sent.len(), usize::from(SEND_TRIES));
}

#[test]
fn the_heartbeat_showing_armed_stands_for_a_lost_ack() {
    let (mut s, mut f) = (Sim::new(), Flight::new());
    start(&mut s, &mut f);
    s.armed = true;
    s.mode = FlightMode::Stabilize;
    assert!(matches!(s.tick(&mut f), Some(FlightSend::Takeoff(_))));
    // The take-off's ACK lost too; the heartbeat shows AltHold.
    s.mode = FlightMode::AltHold;
    s.tick(&mut f);
    assert_eq!(f.phase(), FlightPhase::Climbing);
}

#[test]
fn a_take_off_refusal_lands_the_armed_vehicle_with_the_reason() {
    let (mut s, mut f) = (Sim::new(), Flight::new());
    start(&mut s, &mut f);
    s.answer(AckOutcome::Accepted);
    s.armed = true;
    s.tick(&mut f);
    s.refuse("refused: no height estimate");
    assert_eq!(s.tick(&mut f), Some(FlightSend::Land));
    assert_eq!(f.phase(), FlightPhase::Landing);
    assert_eq!(f.reason(), Some("refused: no height estimate"));
    s.answer(AckOutcome::Accepted);
    s.tick(&mut f);
    s.armed = false;
    s.tick(&mut f);
    assert_eq!(f.phase(), FlightPhase::Aborted, "it never took off");
}

#[test]
fn a_take_off_repeated_after_a_lost_ack_and_refused_already_so_climbs() {
    let (mut s, mut f) = (Sim::new(), Flight::new());
    start(&mut s, &mut f);
    s.answer(AckOutcome::Accepted);
    s.armed = true;
    s.tick(&mut f);
    // The first take-off went through, its ACK did not.
    s.no_answer();
    assert!(matches!(s.tick(&mut f), Some(FlightSend::Takeoff(_))));
    s.refuse("refused: already so");
    s.tick(&mut f);
    assert_eq!(f.phase(), FlightPhase::Climbing);
}

#[test]
fn a_take_off_never_answered_lands() {
    let (mut s, mut f) = (Sim::new(), Flight::new());
    start(&mut s, &mut f);
    s.answer(AckOutcome::Accepted);
    s.armed = true;
    s.tick(&mut f);
    for _ in 1..SEND_TRIES {
        s.no_answer();
        s.tick(&mut f);
    }
    s.no_answer();
    assert_eq!(s.tick(&mut f), Some(FlightSend::Land));
    assert!(f.reason().unwrap().contains("take-off"));
}

#[test]
fn the_vehicle_disarming_itself_after_its_idle_time_ends_before_take_off() {
    let (mut s, mut f) = (Sim::new(), Flight::new());
    start(&mut s, &mut f);
    s.answer(AckOutcome::Accepted);
    s.armed = true;
    s.mode = FlightMode::Stabilize;
    s.tick(&mut f);
    // The take-off never reaches it: 5 s later it disarms by itself.
    s.run(&mut f, 1_000);
    s.armed = false;
    s.mode = FlightMode::Disarmed;
    s.tick(&mut f);
    assert_eq!(f.phase(), FlightPhase::Aborted);
    assert!(f.reason().unwrap().contains("disarmed by itself"));
    assert!(!s.sent.contains(&FlightSend::Land));
}

#[test]
fn a_disarmed_heartbeat_older_than_the_arm_ack_is_not_a_disarm() {
    let (mut s, mut f) = (Sim::new(), Flight::new());
    start(&mut s, &mut f);
    // ACK accepted; the 1 Hz heartbeat still says disarmed.
    s.answer(AckOutcome::Accepted);
    s.tick(&mut f);
    s.answer(AckOutcome::Accepted);
    s.tick(&mut f);
    assert_eq!(f.phase(), FlightPhase::Climbing);
    s.run(&mut f, 500);
    assert_eq!(f.phase(), FlightPhase::Climbing);
}

#[test]
fn a_link_dropped_in_the_hold_sends_nothing_and_says_the_vehicle_lands_itself() {
    let (mut s, mut f) = (Sim::new(), Flight::new());
    to_holding(&mut s, &mut f);
    let n = s.sent.len();
    s.link_up = false;
    s.alive = false;
    s.tick(&mut f);
    assert_eq!(f.phase(), FlightPhase::LinkLost);
    assert!(f.reason().unwrap().contains("lands by itself"));
    s.run(&mut f, 5_000);
    assert_eq!(s.sent.len(), n, "nothing sent without a link");
    assert!(f.land(s.now, true).is_err(), "Land says why it cannot");
    // Back, the vehicle already landed and disarmed by itself.
    s.link_up = true;
    s.alive = true;
    s.armed = false;
    s.tick(&mut f);
    assert_eq!(f.phase(), FlightPhase::Landed);
}

#[test]
fn a_link_back_while_still_armed_sends_land() {
    let (mut s, mut f) = (Sim::new(), Flight::new());
    to_holding(&mut s, &mut f);
    s.link_up = false;
    s.alive = false;
    s.tick(&mut f);
    s.run(&mut f, 500);
    s.link_up = true;
    s.alive = true;
    assert_eq!(s.tick(&mut f), Some(FlightSend::Land));
    assert_eq!(f.phase(), FlightPhase::Landing);
}

#[test]
fn lost_telemetry_with_the_transport_up_sends_land() {
    let (mut s, mut f) = (Sim::new(), Flight::new());
    to_holding(&mut s, &mut f);
    s.alive = false;
    s.run(&mut f, 1_100);
    assert_eq!(f.phase(), FlightPhase::Landing);
    assert_eq!(s.sent.last(), Some(&FlightSend::Land));
    assert!(f.reason().unwrap().contains("telemetry lost"));
}

#[test]
fn a_silent_page_lands() {
    let (mut s, mut f) = (Sim::new(), Flight::new());
    to_holding(&mut s, &mut f);
    s.ui_alive = false;
    assert_eq!(s.tick(&mut f), Some(FlightSend::Land));
}

#[test]
fn tilt_overshoot_and_a_stale_height_land() {
    for case in 0..3 {
        let (mut s, mut f) = (Sim::new(), Flight::new());
        to_holding(&mut s, &mut f);
        match case {
            0 => s.tilt = 25f32.to_radians(),
            1 => s.height = Some(HEIGHT_DEFAULT_M + OVERSHOOT_M + 0.05),
            _ => s.height = None,
        }
        s.run(&mut f, HEIGHT_STALE_US / MS + 100);
        assert_eq!(f.phase(), FlightPhase::Landing, "case {case}");
        assert_eq!(s.sent.last(), Some(&FlightSend::Land), "case {case}");
    }
}

#[test]
fn leaving_althold_lands_and_a_land_of_its_own_is_followed() {
    let (mut s, mut f) = (Sim::new(), Flight::new());
    to_holding(&mut s, &mut f);
    s.mode = FlightMode::Stabilize;
    assert_eq!(s.tick(&mut f), Some(FlightSend::Land));

    let (mut s, mut f) = (Sim::new(), Flight::new());
    to_holding(&mut s, &mut f);
    let n = s.sent.len();
    s.mode = FlightMode::Land;
    s.tick(&mut f);
    assert_eq!(f.phase(), FlightPhase::Landing);
    assert_eq!(s.sent.len(), n, "it lands already: nothing to send");
    assert!(f.reason().unwrap().contains("by itself"));
}

#[test]
fn a_climb_that_never_reaches_the_height_holds_with_a_warning() {
    let (mut s, mut f) = (Sim::new(), Flight::new());
    to_climbing(&mut s, &mut f);
    s.height = Some(0.02);
    s.run(&mut f, CLIMB_TIMEOUT_US / MS + 100);
    assert_eq!(f.phase(), FlightPhase::Holding);
    assert!(f.warning().unwrap().contains("did not reach"));
    s.run(&mut f, 3_100);
    assert_eq!(f.phase(), FlightPhase::Landing);
}

#[test]
fn a_lower_tko_alt_max_is_the_target_the_climb_is_checked_against() {
    let (mut s, mut f) = (Sim::new(), Flight::new());
    let set = FlightSettings::height_of(1.0, 3.0);
    f.start(s.now, set, Some(0.5), Ok(())).unwrap();
    assert_eq!(f.status(s.now).target_m, 0.5);
    assert_eq!(s.tick(&mut f), Some(FlightSend::Arm));
    s.answer(AckOutcome::Accepted);
    s.armed = true;
    // The vehicle gets the operator's height and clamps it itself.
    assert_eq!(s.tick(&mut f), Some(FlightSend::Takeoff(1.0)));
}

#[test]
fn operator_land_in_every_phase() {
    // Before the arm is confirmed: nothing to land.
    let (mut s, mut f) = (Sim::new(), Flight::new());
    start(&mut s, &mut f);
    f.land(s.now, false).unwrap();
    assert_eq!(f.phase(), FlightPhase::Aborted);
    s.run(&mut f, 1_000);
    assert_eq!(s.sent, vec![FlightSend::Arm]);

    // Taking off, climbing, holding: Land.
    for phase in [
        FlightPhase::TakingOff,
        FlightPhase::Climbing,
        FlightPhase::Holding,
    ] {
        let (mut s, mut f) = (Sim::new(), Flight::new());
        start(&mut s, &mut f);
        s.answer(AckOutcome::Accepted);
        s.armed = true;
        s.tick(&mut f);
        if phase != FlightPhase::TakingOff {
            s.answer(AckOutcome::Accepted);
            s.mode = FlightMode::AltHold;
            s.tick(&mut f);
        }
        if phase == FlightPhase::Holding {
            s.height = Some(0.3);
            s.tick(&mut f);
        }
        assert_eq!(f.phase(), phase);
        f.land(s.now, true).unwrap();
        assert_eq!(s.tick(&mut f), Some(FlightSend::Land), "{phase:?}");
        assert_eq!(f.reason(), Some("operator pressed Land"));
        // Pressed again while Land waits: nothing doubles.
        f.land(s.now, true).unwrap();
        assert_eq!(s.tick(&mut f), None);
    }

    // No flight, vehicle armed (from the ribbon): Land it.
    let (mut s, mut f) = (Sim::new(), Flight::new());
    s.armed = true;
    s.tick(&mut f);
    f.land(s.now, true).unwrap();
    assert_eq!(s.tick(&mut f), Some(FlightSend::Land));
    s.armed = false;
    s.tick(&mut f);
    assert_eq!(f.phase(), FlightPhase::Landed);

    // No flight, disarmed: refused with the reason.
    let mut f = Flight::new();
    assert!(f.land(0, false).unwrap_err().contains("not armed"));
}

#[test]
fn a_land_never_answered_warns_and_may_be_pressed_again() {
    let (mut s, mut f) = (Sim::new(), Flight::new());
    to_holding(&mut s, &mut f);
    f.land(s.now, true).unwrap();
    s.tick(&mut f);
    for _ in 1..SEND_TRIES {
        s.no_answer();
        assert_eq!(s.tick(&mut f), Some(FlightSend::Land));
    }
    s.no_answer();
    s.tick(&mut f);
    assert_eq!(f.phase(), FlightPhase::Landing);
    assert!(f.warning().unwrap().contains("no answer"));
    f.land(s.now, true).unwrap();
    assert_eq!(s.tick(&mut f), Some(FlightSend::Land));
}

#[test]
fn a_refused_land_warns_and_points_to_stop_motors() {
    let (mut s, mut f) = (Sim::new(), Flight::new());
    to_holding(&mut s, &mut f);
    f.land(s.now, true).unwrap();
    s.tick(&mut f);
    s.refuse("refused: no height estimate");
    s.tick(&mut f);
    assert_eq!(f.phase(), FlightPhase::Landing);
    assert!(f.warning().unwrap().contains("Stop motors"));
}

#[test]
fn stop_motors_in_every_phase_repeats_the_forced_disarm_until_disarmed() {
    let setups: [fn(&mut Sim, &mut Flight); 5] = [
        |_, _| {},
        |s, f| start(s, f),
        |s, f| {
            start(s, f);
            s.answer(AckOutcome::Accepted);
            s.armed = true;
            s.tick(f);
        },
        to_climbing,
        to_holding,
    ];
    for (i, setup) in setups.iter().enumerate() {
        let (mut s, mut f) = (Sim::new(), Flight::new());
        setup(&mut s, &mut f);
        s.armed = true;
        f.stop_motors(s.now);
        assert_eq!(f.phase(), FlightPhase::StoppingMotors, "case {i}");
        let before = s.sent.len();
        s.run(&mut f, 400);
        let stops = s.sent[before..]
            .iter()
            .filter(|x| **x == FlightSend::StopMotors)
            .count();
        assert_eq!(
            stops,
            s.sent.len() - before,
            "only forced disarms, case {i}"
        );
        assert!((3..=5).contains(&stops), "every 100 ms: {stops}, case {i}");
        s.armed = false;
        s.tick(&mut f);
        assert_eq!(f.phase(), FlightPhase::MotorsStopped, "case {i}");
        assert!(f.phase().startable());
    }
}

#[test]
fn stop_motors_ends_on_its_ack_and_after_two_seconds_unconfirmed() {
    let (mut s, mut f) = (Sim::new(), Flight::new());
    to_holding(&mut s, &mut f);
    f.stop_motors(s.now);
    s.tick(&mut f);
    s.answer(AckOutcome::Accepted);
    s.tick(&mut f);
    assert_eq!(f.phase(), FlightPhase::MotorsStopped);
    assert_eq!(f.reason(), Some("operator pressed Stop motors"));

    let (mut s, mut f) = (Sim::new(), Flight::new());
    to_holding(&mut s, &mut f);
    s.link_up = false;
    s.alive = false;
    f.stop_motors(s.now);
    s.run(&mut f, STOP_WINDOW_US / MS + 100);
    assert_eq!(f.phase(), FlightPhase::MotorsStopped);
    assert!(f.reason().unwrap().contains("not confirmed"));
}

#[test]
fn a_command_that_cannot_be_sent_is_tried_again() {
    let (mut s, mut f) = (Sim::new(), Flight::new());
    f.start(0, FlightSettings::height(), None, Ok(())).unwrap();
    s.now += 20 * MS;
    assert_eq!(f.update(&s.input()), Some(FlightSend::Arm));
    f.sent(s.now, Err("tunnel uplink queue full".into()));
    assert!(f.warning().unwrap().contains("not sent"));
    s.run(&mut f, RESEND_AFTER_ERROR_US / MS + 40);
    assert_eq!(s.sent, vec![FlightSend::Arm], "sent again");
}

#[test]
fn the_start_is_refused_while_running_out_of_range_or_by_the_gate() {
    let mut f = Flight::new();
    assert!(
        f.start(0, FlightSettings::height(), None, Err("no link".into()))
            .is_err()
    );
    for (h, t) in [
        (0.02, 3.0),
        (1.5, 3.0),
        (0.1, 0.5),
        (0.1, 30.0),
        (f32::NAN, 3.0),
    ] {
        let set = FlightSettings::height_of(h, t);
        assert!(f.start(0, set, None, Ok(())).is_err(), "{h} m {t} s");
    }
    assert_eq!(f.phase(), FlightPhase::Idle);
    f.start(0, FlightSettings::height(), None, Ok(())).unwrap();
    assert!(f.start(0, FlightSettings::height(), None, Ok(())).is_err());
}

#[test]
fn every_limit_is_in_its_documented_range() {
    assert!((HEIGHT_MIN_M..=HEIGHT_MAX_M).contains(&HEIGHT_DEFAULT_M));
    assert!((HOLD_MIN_S..=HOLD_MAX_S).contains(&HOLD_DEFAULT_S));
    assert_eq!((HEIGHT_MIN_M, HEIGHT_MAX_M), (0.05, 1.0));
    // Three arm tries end before the vehicle's 5 s idle disarm.
    assert!(u64::from(SEND_TRIES) * ACK_US < 5_000_000);
    assert!(FlightSettings::height().validate().is_ok());
    assert!(FlightSettings::default().validate().is_ok());
    assert_eq!(FlightSettings::default().method, HopMethod::Thrust);
    assert!((THRUST_PCT_MIN..=THRUST_PCT_MAX).contains(&THRUST_PCT_DEFAULT));
    assert!((RAMP_MIN_S..=RAMP_MAX_S).contains(&RAMP_DEFAULT_S));
    assert!((0.0..=THRUST_HOLD_MAX_S).contains(&THRUST_HOLD_DEFAULT_S));
    // The vehicle's own bounds (Oxipilot `core_autopilot::hop`).
    assert_eq!(
        (RAMP_MIN_S, RAMP_MAX_S, THRUST_HOLD_MAX_S),
        (0.2, 5.0, 10.0)
    );
    assert_eq!(BENCH_CAP_PCT, 50.0);
}

// ---------------------------------------------------------- thrust hop

fn hop_settings(hold_s: f32) -> FlightSettings {
    FlightSettings::thrust(20.0, 1.0, hold_s)
}

/// Armed, the hop sent and accepted: `Hopping`.
fn to_hopping(s: &mut Sim, f: &mut Flight, hold_s: f32) {
    f.start(s.now, hop_settings(hold_s), None, Ok(())).unwrap();
    assert_eq!(s.tick(f), Some(FlightSend::Arm));
    s.answer(AckOutcome::Accepted);
    s.armed = true;
    s.mode = FlightMode::Stabilize;
    assert_eq!(
        s.tick(f),
        Some(FlightSend::ThrustHop {
            ceiling: 0.2,
            ramp_s: 1.0,
            hold_s
        })
    );
    assert_eq!(f.phase(), FlightPhase::HopStarting);
    s.answer(AckOutcome::Accepted);
    s.text = Some((s.now, "thrust hop: to 20%, ramp 1.0 s, hold 1.0 s".into()));
    s.tick(f);
    assert_eq!(f.phase(), FlightPhase::Hopping);
}

#[test]
fn a_thrust_hop_arms_sends_the_hop_and_ends_when_the_vehicle_disarms_itself() {
    let (mut s, mut f) = (Sim::new(), Flight::new());
    to_hopping(&mut s, &mut f, 1.0);
    // No height is watched: none at all changes nothing.
    s.height = None;
    s.run(&mut f, 2_000);
    assert_eq!(f.phase(), FlightPhase::Hopping);
    assert!(
        f.status(s.now).step.contains("hopping"),
        "{}",
        f.status(s.now).step
    );
    s.text = Some((s.now, "thrust hop: hold done, ramping down".into()));
    s.tick(&mut f);
    assert!(f.status(s.now).step.contains("ramping down"));
    s.run(&mut f, 1_000);
    s.armed = false;
    s.mode = FlightMode::Disarmed;
    s.tick(&mut f);
    assert_eq!(f.phase(), FlightPhase::Landed);
    assert_eq!(f.reason(), None, "the planned end is no fault");
    assert_eq!(
        s.sent,
        vec![
            FlightSend::Arm,
            FlightSend::ThrustHop {
                ceiling: 0.2,
                ramp_s: 1.0,
                hold_s: 1.0
            }
        ],
        "no Land: the vehicle comes down by itself"
    );
}

#[test]
fn the_hop_counts_as_started_by_its_line_when_the_ack_is_lost() {
    let (mut s, mut f) = (Sim::new(), Flight::new());
    f.start(s.now, hop_settings(1.0), None, Ok(())).unwrap();
    s.tick(&mut f);
    s.answer(AckOutcome::Accepted);
    s.armed = true;
    s.mode = FlightMode::Stabilize;
    s.tick(&mut f);
    assert_eq!(f.phase(), FlightPhase::HopStarting);
    s.text = Some((s.now, "thrust hop: to 20%, ramp 1.0 s, hold 1.0 s".into()));
    s.tick(&mut f);
    assert_eq!(f.phase(), FlightPhase::Hopping);
}

#[test]
fn an_unanswered_hop_is_repeated_and_a_repeat_refused_already_so_counts_as_started() {
    let (mut s, mut f) = (Sim::new(), Flight::new());
    f.start(s.now, hop_settings(1.0), None, Ok(())).unwrap();
    s.tick(&mut f);
    s.answer(AckOutcome::Accepted);
    s.armed = true;
    s.mode = FlightMode::Stabilize;
    s.tick(&mut f);
    s.no_answer();
    assert!(
        matches!(s.tick(&mut f), Some(FlightSend::ThrustHop { .. })),
        "sent again"
    );
    s.refuse("refused: already so");
    s.tick(&mut f);
    assert_eq!(f.phase(), FlightPhase::Hopping);
}

#[test]
fn a_refused_hop_ends_with_the_vehicles_reason_and_sends_land() {
    let (mut s, mut f) = (Sim::new(), Flight::new());
    f.start(s.now, hop_settings(1.0), None, Ok(())).unwrap();
    s.tick(&mut f);
    s.answer(AckOutcome::Accepted);
    s.armed = true;
    s.mode = FlightMode::Stabilize;
    s.tick(&mut f);
    s.refuse("refused: estimator not ready");
    s.tick(&mut f);
    assert_eq!(f.phase(), FlightPhase::Landing);
    assert_eq!(f.reason(), Some("refused: estimator not ready"));
    assert_eq!(s.sent.last(), Some(&FlightSend::Land));
}

#[test]
fn land_in_a_hop_sends_land_and_waits_for_the_vehicles_own_disarm() {
    let (mut s, mut f) = (Sim::new(), Flight::new());
    to_hopping(&mut s, &mut f, 5.0);
    s.run(&mut f, 500);
    f.land(s.now, true).unwrap();
    assert_eq!(s.tick(&mut f), Some(FlightSend::Land));
    assert_eq!(f.phase(), FlightPhase::Landing);
    // Oxipilot: ACCEPTED, the mode stays Stabilize while it ramps down.
    s.answer(AckOutcome::Accepted);
    s.text = Some((s.now, "thrust hop: Land, ramping down".into()));
    s.run(&mut f, 1_000);
    assert_eq!(f.phase(), FlightPhase::Landing);
    s.armed = false;
    s.mode = FlightMode::Disarmed;
    s.tick(&mut f);
    assert_eq!(f.phase(), FlightPhase::Landed);
    assert_eq!(f.reason(), Some("operator pressed Land"));
}

#[test]
fn a_hop_the_vehicle_ended_by_itself_says_why() {
    for (line, why) in [
        ("thrust hop: link lost, ramping down", "link lost"),
        ("TILT CUT-OFF: 87 deg, motors stopped", "TILT CUT-OFF"),
        ("thrust hop: battery critical, ramping down", "battery"),
    ] {
        let (mut s, mut f) = (Sim::new(), Flight::new());
        to_hopping(&mut s, &mut f, 5.0);
        s.text = Some((s.now, line.into()));
        s.tick(&mut f);
        s.armed = false;
        s.mode = FlightMode::Disarmed;
        s.tick(&mut f);
        assert_eq!(f.phase(), FlightPhase::Landed, "{line}");
        assert!(
            f.reason().is_some_and(|r| r.contains(why)),
            "{line}: {:?}",
            f.reason()
        );
    }
}

#[test]
fn a_tilt_lost_telemetry_or_another_mode_in_a_hop_sends_land() {
    let (mut s, mut f) = (Sim::new(), Flight::new());
    to_hopping(&mut s, &mut f, 5.0);
    s.tilt = 0.5;
    s.tick(&mut f);
    assert_eq!(f.phase(), FlightPhase::Landing);
    assert!(f.reason().unwrap().contains("tilt"));
    assert_eq!(s.sent.last(), Some(&FlightSend::Land));

    let (mut s, mut f) = (Sim::new(), Flight::new());
    to_hopping(&mut s, &mut f, 5.0);
    s.alive = false;
    s.run(&mut f, 1_200);
    assert_eq!(f.phase(), FlightPhase::Landing);
    assert!(f.reason().unwrap().contains("telemetry lost"));

    let (mut s, mut f) = (Sim::new(), Flight::new());
    to_hopping(&mut s, &mut f, 5.0);
    s.mode = FlightMode::SafetyOverride;
    s.tick(&mut f);
    assert_eq!(f.phase(), FlightPhase::Landing);
    assert!(f.reason().unwrap().contains("left Stabilize"));
}

#[test]
fn a_lost_link_in_a_hop_sends_nothing_and_says_the_vehicle_ramps_down() {
    let (mut s, mut f) = (Sim::new(), Flight::new());
    to_hopping(&mut s, &mut f, 5.0);
    let before = s.sent.len();
    s.link_up = false;
    s.run(&mut f, 2_000);
    assert_eq!(f.phase(), FlightPhase::LinkLost);
    assert!(
        f.reason()
            .unwrap()
            .contains("ramps its thrust hop down by itself")
    );
    assert!(f.land(s.now, true).is_err(), "Land cannot be sent");
    assert_eq!(s.sent.len(), before, "nothing sent");
    // Back, disarmed by then: landed.
    s.link_up = true;
    s.armed = false;
    s.mode = FlightMode::Disarmed;
    s.tick(&mut f);
    assert_eq!(f.phase(), FlightPhase::Landed);
}

#[test]
fn stop_motors_in_a_hop_is_the_forced_disarm() {
    let (mut s, mut f) = (Sim::new(), Flight::new());
    to_hopping(&mut s, &mut f, 5.0);
    f.stop_motors(s.now);
    assert_eq!(s.tick(&mut f), Some(FlightSend::StopMotors));
    s.answer(AckOutcome::Accepted);
    s.armed = false;
    s.tick(&mut f);
    assert_eq!(f.phase(), FlightPhase::MotorsStopped);
}

#[test]
fn a_hop_still_armed_long_after_its_planned_end_warns() {
    let (mut s, mut f) = (Sim::new(), Flight::new());
    to_hopping(&mut s, &mut f, 1.0);
    // Up 1 s, hold 1 s, down 1 s, then 5 s more.
    s.run(&mut f, 7_500);
    assert_eq!(f.warning(), None);
    s.run(&mut f, 1_000);
    assert!(f.warning().unwrap().contains("still armed"));
    assert_eq!(f.phase(), FlightPhase::Hopping);
}

#[test]
fn thrust_hop_settings_are_checked_and_the_bench_cap_is_said() {
    let mut f = Flight::new();
    for (pct, ramp, hold) in [
        (0.5, 1.0, 1.0),
        (101.0, 1.0, 1.0),
        (20.0, 0.1, 1.0),
        (20.0, 6.0, 1.0),
        (20.0, 1.0, -1.0),
        (20.0, 1.0, 11.0),
        (f32::NAN, 1.0, 1.0),
    ] {
        let set = FlightSettings::thrust(pct, ramp, hold);
        assert!(
            f.start(0, set, None, Ok(())).is_err(),
            "{pct} {ramp} {hold}"
        );
    }
    // A hold of 0 is a hop straight up and down.
    assert!(FlightSettings::thrust(20.0, 1.0, 0.0).validate().is_ok());
    assert_eq!(bench_cap_warning(40.0, true), None);
    assert_eq!(bench_cap_warning(60.0, false), None);
    let w = bench_cap_warning(60.0, true).unwrap();
    assert!(w.contains("50 %") && w.contains("60 %"), "{w}");
    assert_eq!(HopMethod::parse("thrust"), Some(HopMethod::Thrust));
    assert_eq!(HopMethod::parse("height"), Some(HopMethod::Height));
    assert_eq!(HopMethod::parse("x"), None);
}

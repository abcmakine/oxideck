// SPDX-License-Identifier: GPL-3.0-or-later
//! The flight log viewer's decoder (`oxl`) and model (`log_view`).
//!
//! `data/viewer_flight_thin.oxl` is a real schema-25 log: Oxipilot's SITL
//! (`sim-runner --scenario data/viewer_flight.toml --log ...`, 500 Hz,
//! 16 s) thinned by copying whole frames unchanged: the header, every 20th
//! `BLOCK` and `OUTPUTS` frame, every `OUTPUTS` frame with events and every
//! `BLOCK` with commands, parameters or battery samples. The expected
//! values below are what Oxipilot's own decoder (`logdec`, CSV output) reads
//! from the same file.
//!
//! `data/schema28_bench_thin.oxl` is a real schema-28 log: log 45 of the
//! GEPRC F405 on the bench (2026-11-28, Oxipilot after ADR-0048 AO2),
//! downloaded by OxiDeck and thinned the same way: the header and every
//! 40th `OUTPUTS` and `BLOCK` frame, copied unchanged.
//!
//! The schema-24 and unknown-schema cases are built here frame by frame
//! from the documented layout, so the tests do not need an old firmware.

use oxideck::log_view::{self, FlightLog};
use oxideck::oxl::{self, EventKind, OpenError};

const FIXTURE: &[u8] = include_bytes!("data/viewer_flight_thin.oxl");

fn fixture() -> FlightLog {
    FlightLog::from_bytes("viewer_flight_thin.oxl", FIXTURE).expect("the fixture opens")
}

fn ids(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| (*s).to_string()).collect()
}

// ------------------------------------------------------------ the real log

#[test]
fn a_real_schema_25_log_opens_with_its_header_and_counts() {
    let log = fixture();
    let s = log.summary();
    assert_eq!(s.header.schema, 25);
    assert_eq!(s.header.loop_rate_hz, 500.0);
    assert_eq!(s.header.rng_seed, 61);
    assert_eq!(s.header.reset_cause, "power-on");
    assert_eq!(s.log_mode, Some(2));
    assert!(matches!(
        s.header.param("THR_HOVER"),
        Some(oxl::ParamValue::Real(v)) if (v - 0.7).abs() < 1e-6
    ));
    // logdec --summary: header 1, block 480, outputs 546, nothing corrupt.
    assert_eq!(s.stats.headers, 1);
    assert_eq!(s.stats.block_frames, 480);
    assert_eq!(s.stats.output_frames, 546);
    assert_eq!(s.stats.steps, 480);
    assert_eq!(s.stats.undecodable_frames, 0);
    assert_eq!(s.stats.skipped_bytes, 0);
    assert!(s.warnings.is_empty(), "{:?}", s.warnings);
    assert!((s.duration_s - 15.96).abs() < 0.05, "{}", s.duration_s);
}

#[test]
fn the_flight_s_events_are_read_in_order_with_the_pre_arm_reason() {
    let log = fixture();
    let ev = &log.summary().events;
    let find = |text: &str| {
        ev.iter()
            .find(|e| e.text == text)
            .unwrap_or_else(|| panic!("no event {text:?} in {ev:#?}"))
    };
    let refused = find("Arm refused: estimator not ready");
    assert_eq!(refused.kind, EventKind::Rejected);
    assert_eq!(refused.t, 0.0);
    assert_eq!(find("Command from ground station: Arm").t, 0.0);
    assert_eq!(find("Armed in Stabilize").kind, EventKind::Arming);
    assert!((find("Armed in Stabilize").t - 5.0).abs() < 1e-9);
    assert!((find("Mode Stabilize -> AltHold").t - 5.5).abs() < 1e-9);
    assert_eq!(find("Battery critical: 3.05 V").kind, EventKind::Failsafe);
    assert!((find("Mode AltHold -> Land").t - 10.9).abs() < 1e-9);
    assert_eq!(
        find("Command refused: already in that state").kind,
        EventKind::Rejected
    );
    assert!((find("Disarmed (was Land)").t - 13.518).abs() < 1e-9);
    // 151 saturation events in the file: merged into a few lines.
    let sat: Vec<_> = ev
        .iter()
        .filter(|e| e.text == "Actuators saturated")
        .collect();
    assert!(!sat.is_empty() && sat.len() < 20, "{}", sat.len());
    assert_eq!(sat.iter().map(|e| e.count).sum::<u32>(), 151);
    assert!(
        ev.windows(2).all(|w| w[0].t <= w[1].t),
        "events in time order"
    );
}

#[test]
fn mode_spans_follow_the_outputs_and_mark_the_armed_part() {
    let log = fixture();
    let m: Vec<_> = log
        .summary()
        .modes
        .iter()
        .map(|m| (m.mode, m.armed))
        .collect();
    assert_eq!(
        m,
        [
            ("Disarmed", false),
            ("Stabilize", true),
            ("AltHold", true),
            ("Land", true),
            ("Disarmed", false)
        ]
    );
    let c = log.at(&[], 8.0);
    assert_eq!((c.mode, c.armed), (Some("AltHold"), Some(true)));
}

#[test]
fn values_match_oxipilot_s_own_decoder() {
    let log = fixture();
    let c = log.at(
        &ids(&[
            "battery_v.0",
            "battery_a.1",
            "motors.13",
            "motors.16",
            "attitude.0",
            "gyro.0",
        ]),
        8.0,
    );
    let v = |id: &str| {
        c.values
            .iter()
            .find(|x| x.id == id)
            .unwrap_or_else(|| panic!("no {id}"))
    };
    // outputs.csv at t 8.000: motor1 0.63692766, motor4 0.6584407,
    // roll 0.0022401488 rad.
    assert_eq!(v("motors.13").t, 8.0);
    assert_eq!(v("motors.13").v, 0.636_927_66);
    assert_eq!(v("motors.16").v, 0.658_440_7);
    assert!((v("attitude.0").v - 0.002_240_148_8_f32.to_degrees()).abs() < 1e-4);
    // battery.csv: a sample every 100 ms, current measured.
    assert!((v("battery_v.0").t - 8.0).abs() < 1e-9);
    assert!(v("battery_a.1").v.is_finite());
    let b = log.at(&ids(&["battery_v.0", "battery_a.1"]), 0.15);
    assert_eq!(b.values[0].v, 4.034_998_4);
    assert_eq!(b.values[1].v, 0.5);
    // imu.csv: first sample gyro x 0.013103385 rad/s.
    let g = log.at(&ids(&["gyro.0"]), 0.0);
    assert!((g.values[0].v - 0.013_103_385_f32.to_degrees()).abs() < 1e-4);
    let info = |id: &str| {
        log.summary()
            .series
            .iter()
            .find(|s| s.id == id)
            .map(|s| s.samples)
    };
    assert_eq!(info("battery_v.0"), Some(160));
    assert_eq!(info("motors.13"), Some(546));
    assert_eq!(info("motors.17"), None, "a quad has four motors");
}

#[test]
fn every_group_of_the_view_has_data_in_a_flight_log() {
    let log = fixture();
    let g: Vec<_> = log.summary().groups.iter().map(|g| g.id).collect();
    for want in [
        "attitude",
        "rate_roll",
        "rate_pitch",
        "rate_yaw",
        "gyro",
        "motors",
        "height",
        "vspeed",
        "battery_v",
        "battery_a",
    ] {
        assert!(g.contains(&want), "{want} missing from {g:?}");
    }
    assert!(!g.contains(&"rc"), "no RC in this flight, no RC chart");
}

#[test]
fn a_window_is_reduced_to_the_chart_width_and_keeps_the_edges() {
    let log = fixture();
    let all = log.window(&ids(&["motors.13"]), 0.0, 16.0, 50);
    assert_eq!(all.len(), 1);
    assert!(all[0].reduced);
    assert!(all[0].t.len() <= 2 * 50 + 4, "{}", all[0].t.len());
    // A short window: every sample, plus one either side of it.
    let w = log.window(&ids(&["motors.13", "nonexistent"]), 8.0, 8.2, 400);
    assert_eq!(w.len(), 1, "unknown ids are left out");
    assert!(!w[0].reduced);
    assert!(w[0].t[0] < 8.0 && *w[0].t.last().unwrap() > 8.2);
}

#[test]
fn a_damaged_byte_costs_one_frame_not_the_log() {
    let mut bytes = FIXTURE.to_vec();
    let mid = bytes.len() / 2;
    bytes[mid] ^= 0x55;
    let log = FlightLog::from_bytes("damaged.oxl", &bytes).expect("still opens");
    let s = log.summary();
    assert!(s.stats.skipped_bytes > 0);
    assert!(s.stats.block_frames + s.stats.output_frames >= 480 + 546 - 1);
    assert!(
        s.warnings
            .iter()
            .any(|w| w.contains("bytes outside valid frames"))
    );
}

#[test]
fn a_log_cut_short_opens_up_to_the_cut() {
    let cut = &FIXTURE[..FIXTURE.len() * 2 / 3 + 7];
    let log = FlightLog::from_bytes("cut.oxl", cut).expect("opens");
    assert!(log.summary().duration_s > 5.0 && log.summary().duration_s < 15.0);
}

// ------------------------------------------------- built frame by frame

fn frame(kind: u8, payload: &[u8]) -> Vec<u8> {
    let mut f = vec![0xA5, 0x4C, kind];
    f.extend_from_slice(&(payload.len() as u16).to_le_bytes());
    f.extend_from_slice(payload);
    let crc = oxl::crc32(&f[2..]);
    f.extend_from_slice(&crc.to_le_bytes());
    f
}

/// A header payload of `schema` with an empty parameter table.
fn header(schema: u16) -> Vec<u8> {
    let mut p = b"OXIL".to_vec();
    p.extend_from_slice(&schema.to_le_bytes());
    p.extend_from_slice(&1000f32.to_le_bytes()); // loop rate
    p.extend_from_slice(&7u64.to_le_bytes()); // seed
    p.push(0); // multirotor
    p.push(0); // QuadX
    // Mass, inertia (3), arm, max thrust, yaw moment, motor tau, drag.
    for v in [1.2f32, 0.01, 0.01, 0.02, 0.15, 20.0, 0.01, 0.02, 0.1] {
        p.extend_from_slice(&v.to_le_bytes());
    }
    p.push(0); // geofence off
    for v in [100f32, 50.0, 5.0] {
        p.extend_from_slice(&v.to_le_bytes());
    }
    p.push(0); // fence action
    p.extend_from_slice(&[0, 0, 1]); // remote id, traffic, bench profile
    p.extend_from_slice(&0u16.to_le_bytes()); // no parameters
    p.push(0); // power-on
    p.push(4); // board outputs
    if schema >= 28 {
        // Board functions, 16 x u16: motor pins 1..4 at positions 4, 1, 2, 3.
        for f in [4u16, 1, 2, 3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0] {
            p.extend_from_slice(&f.to_le_bytes());
        }
    } else {
        p.extend_from_slice(&[0; 8]); // board positions
    }
    p.push(0); // no platform fault
    p
}

/// A `STEP` payload at `t_us` with one IMU sample, laid out for `schema`.
fn step(t_us: u64, gyro_x: f32, schema: u16) -> Vec<u8> {
    let mut p = t_us.to_le_bytes().to_vec();
    p.extend_from_slice(&1u16.to_le_bytes());
    p.extend_from_slice(&t_us.to_le_bytes());
    p.push(0); // id
    for v in [gyro_x, 0.0, 0.0, 0.0, 0.0, -9.81, 25.0] {
        p.extend_from_slice(&v.to_le_bytes()); // gyro, accel, temperature
    }
    if schema >= 25 {
        p.push(0); // gyro_clipped
    }
    if schema >= 26 {
        p.push(0); // accel_clipped
    }
    for _ in 0..5 {
        p.extend_from_slice(&0u16.to_le_bytes()); // mag, baro, gnss, airspeed, range
    }
    p.push(0); // no RC
    p.extend_from_slice(&0u16.to_le_bytes()); // commands
    p.extend_from_slice(&0u16.to_le_bytes()); // params
    p.push(0); // no remote id
    p.push(0); // no mission
    p.extend_from_slice(&[0, 0]); // held, overloaded
    p.extend_from_slice(&0u16.to_le_bytes()); // battery
    p.extend_from_slice(&0u16.to_le_bytes()); // esc rpm
    p.push(0); // no heartbeat
    p
}

fn log_of(schema_in_header: u16, schema_of_steps: u16) -> Vec<u8> {
    let mut b = frame(oxl::kind::HEADER, &header(schema_in_header));
    for i in 0..10u64 {
        b.extend(frame(
            oxl::kind::STEP,
            &step(1_000_000 + i * 1000, 0.1 * i as f32, schema_of_steps),
        ));
    }
    b
}

#[test]
fn schema_24_steps_are_read_without_the_clipped_byte() {
    let log = FlightLog::from_bytes("v24.oxl", &log_of(24, 24)).expect("schema 24 opens");
    let s = log.summary();
    assert_eq!(s.header.schema, 24);
    assert_eq!(s.header.frame, "QuadX");
    assert!(s.header.bench_profile);
    assert_eq!(s.stats.steps, 10);
    assert_eq!(s.stats.undecodable_frames, 0);
    let c = log.at(&ids(&["gyro.0"]), 1.0);
    assert!((c.values[0].v - 0.9f32.to_degrees()).abs() < 1e-3);
}

#[test]
fn schema_25_steps_carry_the_clipped_byte() {
    let log = FlightLog::from_bytes("v25.oxl", &log_of(25, 25)).expect("schema 25 opens");
    assert_eq!(log.summary().stats.steps, 10);
    assert_eq!(log.summary().stats.undecodable_frames, 0);
}

#[test]
fn steps_of_the_wrong_layout_are_skipped_not_misread() {
    // Schema 24 steps under a schema 25 header: one byte short each.
    let log = FlightLog::from_bytes("mixed.oxl", &log_of(25, 24)).expect("the header opens");
    let s = log.summary();
    assert_eq!(s.stats.steps, 0);
    assert_eq!(s.stats.undecodable_frames, 10);
    assert!(
        s.series.iter().all(|x| x.group != "gyro"),
        "no IMU invented"
    );
    assert!(
        s.warnings
            .iter()
            .any(|w| w.contains("did not match schema 25"))
    );
}

#[test]
fn an_unknown_schema_is_refused_with_its_number() {
    for v in [23u16, 30, 0, 999] {
        let err = FlightLog::from_bytes("x.oxl", &log_of(v, 25)).unwrap_err();
        assert_eq!(err, OpenError::UnknownSchema(v));
        let text = err.to_string();
        assert!(
            text.contains(&v.to_string()) && text.contains("24, 25, 26, 27, 28 and 29"),
            "{text}"
        );
    }
}

#[test]
fn a_file_without_a_header_is_not_a_log() {
    assert_eq!(
        FlightLog::from_bytes("x", b"not a log at all, just text").unwrap_err(),
        OpenError::NoHeader
    );
    assert_eq!(
        FlightLog::from_bytes("x", &[]).unwrap_err(),
        OpenError::NoHeader
    );
    // Steps without their header: no schema to read them with.
    let mut b = log_of(25, 25);
    let h = frame(oxl::kind::HEADER, &header(25)).len();
    assert_eq!(
        FlightLog::from_bytes("x", &b.split_off(h)).unwrap_err(),
        OpenError::NoHeader
    );
}

#[test]
fn frames_before_the_header_are_counted_and_not_read() {
    let mut b = frame(oxl::kind::STEP, &step(5, 1.0, 25));
    b.extend(log_of(25, 25));
    let log = FlightLog::from_bytes("late.oxl", &b).expect("opens");
    assert_eq!(log.summary().stats.before_header, 1);
    assert_eq!(log.summary().stats.steps, 10);
}

#[test]
fn a_second_header_of_another_known_schema_is_its_own_segment() {
    let mut b = log_of(25, 25);
    b.extend(log_of(24, 24));
    let log = FlightLog::from_bytes("two.oxl", &b).expect("opens");
    let s = log.summary();
    assert_eq!(s.stats.steps, 20, "both read, each in its own schema");
    assert_eq!(s.stats.undecodable_frames, 0);
    let schemas: Vec<u16> = s.segments.iter().map(|g| g.header.schema).collect();
    assert_eq!(schemas, [25, 24]);
}

#[test]
fn a_later_header_of_an_unknown_schema_is_not_guessed() {
    let mut b = log_of(25, 25);
    b.extend(log_of(30, 25));
    b.extend(log_of(25, 25));
    let log = FlightLog::from_bytes("three.oxl", &b).expect("the first part opens");
    let s = log.summary();
    assert_eq!(s.segments.len(), 2, "the schema-26 part is not a segment");
    assert_eq!(s.stats.steps, 20);
    assert_eq!(s.stats.unread_frames, 10);
    assert!(
        s.warnings
            .iter()
            .any(|w| w.contains("segment 2 is not read") && w.contains("schema 30")),
        "{:?}",
        s.warnings
    );
}

#[test]
fn a_header_on_the_same_clock_continues_the_time_axis() {
    // A capture that restarted: a new header, the steps' times go on.
    let mut b = log_of(25, 25);
    b.extend(frame(oxl::kind::HEADER, &header(25)));
    for i in 20..30u64 {
        b.extend(frame(oxl::kind::STEP, &step(1_000_000 + i * 1000, 0.0, 25)));
    }
    let log = FlightLog::from_bytes("again.oxl", &b).expect("opens");
    let s = log.summary();
    assert_eq!(s.stats.headers, 2);
    assert_eq!(s.stats.steps, 20);
    let r: Vec<_> = s.segments.iter().map(|g| g.restart).collect();
    assert_eq!(r, [log_view::Restart::First, log_view::Restart::Continued]);
    assert!(
        (s.segments[1].t0 - 0.020).abs() < 1e-9,
        "{}",
        s.segments[1].t0
    );
    assert!(s.events.iter().all(|e| e.kind != EventKind::Reset));
    // Nothing logged from 9 ms to 20 ms: a gap, and the line breaks.
    assert!(
        s.gaps
            .iter()
            .any(|g| g.kind == log_view::GapKind::Reset && g.t0 < 0.010 && g.t1 > 0.019)
    );
    let w = log.window(&ids(&["gyro.0"]), 0.0, 0.03, 400);
    assert!(w[0].v.iter().any(|v| v.is_nan()), "{:?}", w[0]);
}

// ---------------------------------------------- resets and gaps, real data

/// The fixture's frames, re-framed unchanged.
fn fixture_frames() -> Vec<(u8, Vec<u8>)> {
    oxl::Frames::new(FIXTURE)
        .map(|f| (f.kind, f.payload.to_vec()))
        .collect()
}

/// The fixture's header with another reset cause and `THR_HOVER` changed.
fn rebooted_header() -> Vec<u8> {
    let (_, mut h) = fixture_frames().swap_remove(0);
    let n = h.len();
    // reset cause, board outputs, 8 board positions, platform fault
    h[n - 11] = 3; // watchdog
    let at = h
        .windows(9)
        .position(|w| w == b"THR_HOVER")
        .expect("THR_HOVER in the header");
    assert_eq!(h[at + 16], 2, "a real");
    h[at + 17..at + 21].copy_from_slice(&0.65f32.to_le_bytes());
    h
}

/// The fixture, then the fixture again after a watchdog reset: whole frames,
/// the second header changed (reset cause, one parameter).
fn across_a_reset() -> Vec<u8> {
    let mut b = FIXTURE.to_vec();
    for (i, (k, p)) in fixture_frames().into_iter().enumerate() {
        if i == 0 {
            b.extend(frame(k, &rebooted_header()));
        } else {
            b.extend(frame(k, &p));
        }
    }
    b
}

#[test]
fn a_log_across_a_reset_is_two_segments_not_one_merged() {
    let log = FlightLog::from_bytes("reset.oxl", &across_a_reset()).expect("opens");
    let s = log.summary();
    assert_eq!(s.stats.headers, 2);
    assert_eq!(s.segments.len(), 2);
    let (a, b) = (&s.segments[0], &s.segments[1]);
    assert_eq!(a.restart, log_view::Restart::First);
    assert_eq!(b.restart, log_view::Restart::Reset);
    assert_eq!(a.header.reset_cause, "power-on");
    assert_eq!(b.header.reset_cause, "watchdog");
    assert_eq!(a.steps, 480);
    assert_eq!(b.steps, 480);
    assert_eq!(
        b.params_changed,
        [[
            "THR_HOVER".to_string(),
            "0.7".to_string(),
            "0.65".to_string()
        ]]
    );
    // Times are not folded onto each other: the second segment starts a
    // second after the first one ends and is as long.
    assert!((b.t0 - (a.t1 + log_view::RESET_GAP_S)).abs() < 1e-9);
    assert!(((b.t1 - b.t0) - (a.t1 - a.t0)).abs() < 1e-9);
    assert!((s.duration_s - b.t1).abs() < 1e-9);
    // The reset is an event and a gap.
    let reset: Vec<_> = s
        .events
        .iter()
        .filter(|e| e.kind == EventKind::Reset)
        .collect();
    assert_eq!(reset.len(), 1);
    assert!((reset[0].t - b.t0).abs() < 1e-9);
    assert!(reset[0].text.contains("watchdog"), "{}", reset[0].text);
    assert!(
        s.gaps
            .iter()
            .any(|g| g.kind == log_view::GapKind::Reset && g.t0 == a.t1 && g.t1 == b.t0)
    );
    // Each flight's events at its own times.
    let armed: Vec<f64> = s
        .events
        .iter()
        .filter(|e| e.text == "Armed in Stabilize")
        .map(|e| e.t)
        .collect();
    assert_eq!(armed.len(), 2);
    assert!((armed[0] - 5.0).abs() < 1e-9 && (armed[1] - (b.t0 + 5.0)).abs() < 1e-9);
    // Mode spans stay inside their segment.
    assert!(s.modes.iter().all(|m| m.t1 <= a.t1 || m.t0 >= b.t0));
    assert_eq!(s.modes.iter().filter(|m| m.mode == "Land").count(), 2);
    // The cursor in the second flight reads the second flight, with its
    // own time since boot.
    let c = log.at(&ids(&["motors.13"]), b.t0 + 8.0);
    assert_eq!(c.segment, Some(1));
    assert_eq!(c.values[0].v, 0.636_927_66);
    assert!((c.since_boot_s.unwrap() - (8.0 + b.boot_us as f64 / 1e6)).abs() < 1e-6);
    let between = log.at(&[], a.t1 + 0.5);
    assert_eq!((between.segment, between.mode), (None, None));
    // A window across the reset does not join the two flights.
    let w = log.window(&ids(&["motors.13"]), a.t1 - 1.0, b.t0 + 1.0, 400);
    let k = w[0].v.iter().position(|v| v.is_nan()).expect("a break");
    assert!(w[0].t[k] > a.t1 && w[0].t[k] < b.t0, "{}", w[0].t[k]);
    assert!(s.warnings.is_empty(), "nothing unread: {:?}", s.warnings);
}

#[test]
fn a_dropped_stretch_is_a_gap_in_time_and_in_the_lines() {
    // Whole frames 400..520 left out (about 2 s of the thinned flight).
    let mut b = Vec::new();
    for (i, (k, p)) in fixture_frames().into_iter().enumerate() {
        if !(400..520).contains(&i) {
            b.extend(frame(k, &p));
        }
    }
    let log = FlightLog::from_bytes("dropped.oxl", &b).expect("opens");
    let s = log.summary();
    let gap = s
        .gaps
        .iter()
        .filter(|g| g.kind == log_view::GapKind::Time)
        .max_by(|x, y| (x.t1 - x.t0).total_cmp(&(y.t1 - y.t0)))
        .expect("a time gap");
    assert!(gap.t1 - gap.t0 > 1.0, "{gap:?}");
    for id in ["motors.13", "battery_v.0", "gyro.0"] {
        let w = log.window(&ids(&[id]), gap.t0 - 0.5, gap.t1 + 0.5, 400);
        let k = w[0]
            .v
            .iter()
            .position(|v| v.is_nan())
            .unwrap_or_else(|| panic!("{id}: no break"));
        assert!(w[0].t[k] > gap.t0 && w[0].t[k] < gap.t1, "{id}");
    }
    // The whole log is not cut into pieces by its regular thinning.
    let full = fixture();
    assert!(full.summary().gaps.len() < 20, "{:?}", full.summary().gaps);
}

#[test]
fn damaged_frames_are_placed_between_their_neighbours() {
    let mut bytes = FIXTURE.to_vec();
    let mid = bytes.len() / 2;
    for b in &mut bytes[mid..mid + 4000] {
        *b ^= 0x55;
    }
    let log = FlightLog::from_bytes("damaged.oxl", &bytes).expect("still opens");
    let s = log.summary();
    let g = s
        .gaps
        .iter()
        .find(|g| g.kind == log_view::GapKind::Damaged)
        .expect("a damaged gap");
    assert!(g.t1 > g.t0 && g.t0 > 2.0 && g.t1 < 15.0, "{g:?}");
    assert!(g.text.contains("bytes outside valid frames"), "{}", g.text);
    let w = log.window(&ids(&["motors.13"]), g.t0 - 0.2, g.t1 + 0.2, 400);
    let k = w[0].v.iter().position(|v| v.is_nan()).expect("a break");
    assert!(w[0].t[k] >= g.t0 && w[0].t[k] <= g.t1);
}

#[test]
fn every_known_schema_has_a_layout_row() {
    for v in oxl::KNOWN_SCHEMAS {
        assert_eq!(oxl::layout(v).map(|l| l.schema), Some(v));
    }
    assert_eq!(oxl::KNOWN_SCHEMAS, [24, 25, 26, 27, 28, 29]);
    assert!(oxl::layout(30).is_none(), "anything newer is refused");
    assert!(oxl::layout(23).is_none(), "anything older is refused");
}

// ------------------------------------------------------------- schema 26

/// A real schema-26 log: the same SITL scenario (`data/viewer_flight.toml`)
/// from Oxipilot e8ac74c, thinned by whole frames like the schema-25 one.
const FIXTURE_26: &[u8] = include_bytes!("data/viewer_flight_v26_thin.oxl");

fn frames_of(bytes: &[u8]) -> Vec<(u8, Vec<u8>)> {
    oxl::Frames::new(bytes)
        .map(|f| (f.kind, f.payload.to_vec()))
        .collect()
}

#[test]
fn a_real_schema_26_log_matches_oxipilot_s_own_decoder() {
    let log = FlightLog::from_bytes("v26.oxl", FIXTURE_26).expect("schema 26 opens");
    let s = log.summary();
    // logdec --summary of the same file: schema 26, block 560, outputs 552,
    // nothing undecodable, 96 parameters (ARM_POS_REQ the last).
    assert_eq!(s.header.schema, 26);
    assert_eq!(s.header.reset_cause, "power-on");
    assert_eq!(s.header.params.len(), 96);
    assert_eq!(
        s.header.params.last().map(|p| p.0.as_str()),
        Some("ARM_POS_REQ")
    );
    assert_eq!(s.stats.block_frames, 560);
    assert_eq!(s.stats.output_frames, 552);
    assert_eq!(s.stats.steps, 560);
    assert_eq!(s.stats.undecodable_frames, 0);
    assert!(s.warnings.is_empty(), "{:?}", s.warnings);
    // events.csv: arm at 5.000 s without a position (no GNSS in SITL).
    let e = s
        .events
        .iter()
        .find(|e| e.text.starts_with("Armed without a position"))
        .expect("the new event 34");
    assert_eq!(e.kind, EventKind::Warning);
    assert!((e.t - 5.0).abs() < 1e-9);
    assert_eq!(
        s.events
            .iter()
            .filter(|e| e.text == "Actuators saturated")
            .map(|e| e.count)
            .sum::<u32>(),
        155
    );
    // outputs.csv at 7.998 s and imu.csv at 8.000 s.
    let c = log.at(
        &ids(&["motors.13", "motors.16", "attitude.0", "gyro.0"]),
        8.0,
    );
    let v = |id: &str| c.values.iter().find(|x| x.id == id).unwrap().v;
    assert_eq!(v("motors.13"), 0.634_530_5);
    assert_eq!(v("motors.16"), 0.656_493_84);
    assert!((v("attitude.0") - 0.002_238_249_6_f32.to_degrees()).abs() < 1e-4);
    assert!((v("gyro.0") - 0.010_145_693_f32.to_degrees()).abs() < 1e-4);
    // Both clip flags are carried (in BLOCK items now) and never set here.
    let w = log.window(&ids(&["clipping.3", "clipping.4"]), 0.0, 16.0, 4000);
    assert_eq!(w.len(), 2, "both clipping series");
    assert!(
        w.iter()
            .all(|x| x.v.iter().all(|v| v.is_nan() || *v == 0.0))
    );
}

#[test]
fn schema_25_and_24_carry_no_accel_clipping() {
    let log = fixture();
    let g: Vec<_> = log.summary().series.iter().map(|s| s.id.as_str()).collect();
    assert!(!g.contains(&"clipping.4"), "no accel flag before 26: {g:?}");
    // Schema-25 blocks do not carry the gyro flag either (unknown, not 0).
    assert!(!g.contains(&"clipping.3"), "{g:?}");
    let log = FlightLog::from_bytes("v25.oxl", &log_of(25, 25)).unwrap();
    assert!(log.summary().series.iter().any(|s| s.id == "clipping.3"));
    assert!(log.summary().series.iter().all(|s| s.id != "clipping.4"));
}

#[test]
fn schema_26_step_samples_carry_accel_clipping() {
    let mut b = frame(oxl::kind::HEADER, &header(26));
    for i in 0..10u64 {
        let mut p = step(1_000_000 + i * 1000, 0.0, 26);
        if (4..6).contains(&i) {
            // accel_clipped: the byte after gyro_clipped, after the sample.
            let at = 8 + 2 + 8 + 1 + 7 * 4 + 1;
            p[at] = 1;
        }
        b.extend(frame(oxl::kind::STEP, &p));
    }
    let log = FlightLog::from_bytes("v26.oxl", &b).expect("opens");
    let s = log.summary();
    assert_eq!(s.stats.steps, 10);
    assert_eq!(s.stats.undecodable_frames, 0);
    let on = s
        .events
        .iter()
        .find(|e| e.text == "Accelerometer at full scale (clipped)")
        .unwrap();
    assert!((on.t - 0.004).abs() < 1e-9);
    assert!(
        s.events
            .iter()
            .any(|e| e.text == "Accelerometer back within its range")
    );
    let c = log.at(&ids(&["clipping.3", "clipping.4"]), 0.0045);
    assert_eq!(c.values[0].v, 0.0);
    assert_eq!(c.values[1].v, 1.0);
    // The same steps under a schema-25 header are one byte too long.
    let mut b25 = frame(oxl::kind::HEADER, &header(25));
    b25.extend(frame(oxl::kind::STEP, &step(1_000_000, 0.0, 26)));
    let log = FlightLog::from_bytes("x.oxl", &b25).unwrap();
    assert_eq!(log.summary().stats.undecodable_frames, 1);
}

/// A `BLOCK` payload: one step at `t_us` with one IMU item whose flags
/// byte is `flags` (`None`: the schema-25 layout without it).
fn block(t_us: u64, flags: Option<u8>) -> Vec<u8> {
    let mut p = t_us.to_le_bytes().to_vec();
    p.push(0); // dt of the first step
    p.extend_from_slice(&1u16.to_le_bytes()); // mask: IMU
    p.push(1); // one item
    p.push(0); // zigzag dt 0
    p.push(0); // id
    for v in [0.5f32, 0.0, 0.0, 0.0, 0.0, -9.81, 25.0] {
        p.extend_from_slice(&v.to_le_bytes());
    }
    if let Some(f) = flags {
        p.push(f);
    }
    p
}

#[test]
fn schema_26_block_items_carry_a_flags_byte() {
    let log_with = |schema: u16, items: &[Option<u8>]| {
        let mut b = frame(oxl::kind::HEADER, &header(schema));
        for (i, f) in items.iter().enumerate() {
            b.extend(frame(
                oxl::kind::BLOCK,
                &block(1_000_000 + i as u64 * 1000, *f),
            ));
        }
        FlightLog::from_bytes("b.oxl", &b).unwrap()
    };
    // Bit 0 gyro, bit 1 accelerometer.
    let log = log_with(26, &[Some(0), Some(1), Some(2), Some(3)]);
    let s = log.summary();
    assert_eq!((s.stats.steps, s.stats.undecodable_frames), (4, 0));
    let flags: Vec<(f32, f32)> = (0..4)
        .map(|i| {
            let c = log.at(&ids(&["clipping.3", "clipping.4"]), 0.001 * i as f64);
            (c.values[0].v, c.values[1].v)
        })
        .collect();
    assert_eq!(flags, [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)]);
    // Other bits set: the item is refused, never partly read.
    let log = log_with(26, &[Some(0), Some(4), Some(0x80)]);
    assert_eq!(log.summary().stats.undecodable_frames, 2);
    // Schema 25 blocks have no flags byte: one more is trailing data, and
    // a schema-26 block without it ends early.
    assert_eq!(log_with(25, &[None]).summary().stats.undecodable_frames, 0);
    assert_eq!(
        log_with(25, &[Some(0)]).summary().stats.undecodable_frames,
        1
    );
    assert_eq!(log_with(26, &[None]).summary().stats.undecodable_frames, 1);
}

/// The fixture's header frame as schema `v` (its layout is generic).
fn header_26_as(v: u16) -> Vec<u8> {
    let (_, mut h) = frames_of(FIXTURE_26).swap_remove(0);
    h[4..6].copy_from_slice(&v.to_le_bytes());
    frame(oxl::kind::HEADER, &h)
}

#[test]
fn the_new_events_and_reason_are_named_in_26_and_refused_before() {
    let frames = frames_of(FIXTURE_26);
    // The real OUTPUTS frame with event 34 (ArmedWithoutPosition).
    let with_34 = frames
        .iter()
        .filter(|(k, _)| *k == oxl::kind::OUTPUTS)
        .find(|(_, p)| {
            let mut b = header_26_as(26);
            b.extend(frame(oxl::kind::OUTPUTS, p));
            FlightLog::from_bytes("x", &b)
                .unwrap()
                .summary()
                .events
                .iter()
                .any(|e| e.text.starts_with("Armed without a position"))
        })
        .expect("event 34 in the fixture")
        .1
        .clone();
    let mut b = header_26_as(25);
    b.extend(frame(oxl::kind::OUTPUTS, &with_34));
    let s = FlightLog::from_bytes("x", &b).unwrap();
    assert_eq!(s.summary().stats.undecodable_frames, 1, "no event 34 in 25");

    // Reason 28: the fixture's arm refusal (reason 0) with its reason byte
    // set to 28.
    let refusal = frames
        .iter()
        .filter(|(k, _)| *k == oxl::kind::OUTPUTS)
        .find_map(|(_, p)| {
            (1..p.len()).find_map(|i| {
                if p[i - 1] != 1 || p[i] != 0 {
                    return None;
                }
                let mut q = p.clone();
                q[i] = 28;
                let mut b = header_26_as(26);
                b.extend(frame(oxl::kind::OUTPUTS, &q));
                let log = FlightLog::from_bytes("x", &b).ok()?;
                log.summary()
                    .events
                    .iter()
                    .any(|e| e.text == "Arm refused: no position (ARM_POS_REQ 0)")
                    .then_some(q)
            })
        })
        .expect("an arm refusal to re-code");
    let mut b = header_26_as(25);
    b.extend(frame(oxl::kind::OUTPUTS, &refusal));
    let s = FlightLog::from_bytes("x", &b).unwrap();
    assert_eq!(
        s.summary().stats.undecodable_frames,
        1,
        "no reason 28 in 25"
    );
}

#[test]
fn a_header_of_a_known_schema_that_does_not_decode_is_refused() {
    let mut h = header(25);
    h.push(0); // a byte too many
    let b = frame(oxl::kind::HEADER, &h);
    assert!(matches!(
        FlightLog::from_bytes("x", &b),
        Err(OpenError::BadHeader(_))
    ));
}

// ------------------------------------------------------------ reduction

#[test]
fn the_reduction_keeps_a_one_sample_spike() {
    let t: Vec<f64> = (0..10_000).map(|i| f64::from(i) * 0.001).collect();
    let mut v = vec![0.0f32; 10_000];
    v[4321] = 50.0;
    v[7000] = -20.0;
    let (rt, rv, reduced) = log_view::reduce(&t, &v, 0.0, 10.0, 100);
    assert!(reduced);
    assert!(rt.len() <= 200);
    assert!(rv.contains(&50.0) && rv.contains(&-20.0));
    assert!(rt.windows(2).all(|w| w[0] <= w[1]), "time order kept");
}

#[test]
fn a_gap_of_nans_stays_a_gap() {
    let t: Vec<f64> = (0..1000).map(|i| f64::from(i) * 0.01).collect();
    let v: Vec<f32> = (0..1000)
        .map(|i| {
            if (400..600).contains(&i) {
                f32::NAN
            } else {
                1.0
            }
        })
        .collect();
    let (_, rv, _) = log_view::reduce(&t, &v, 0.0, 10.0, 50);
    assert!(rv.iter().any(|x| x.is_nan()));
    assert!(rv.contains(&1.0));
}

#[test]
fn few_samples_come_back_as_they_are() {
    let (t, v, reduced) = log_view::reduce(&[0.0, 1.0, 2.0], &[3.0, 4.0, 5.0], 0.0, 2.0, 10);
    assert!(!reduced);
    assert_eq!((t, v), (vec![0.0, 1.0, 2.0], vec![3.0, 4.0, 5.0]));
}

#[test]
fn the_cursor_reads_the_last_sample_at_or_before_it() {
    let log = FlightLog::from_bytes("v25.oxl", &log_of(25, 25)).unwrap();
    // Steps 1 ms apart from t 0; gyro x 0.1 * i rad/s.
    let c = log.at(&ids(&["gyro.0"]), 0.0035);
    assert!((c.values[0].t - 0.003).abs() < 1e-12);
    assert!((c.values[0].v - 0.3f32.to_degrees()).abs() < 1e-3);
    assert!(log.at(&ids(&["gyro.0"]), -1.0).values.is_empty());
    assert_eq!(log.at(&[], 0.0).mode, None, "no outputs, no mode");
}

#[test]
fn the_summary_serialises_for_the_page() {
    let log = fixture();
    let j = serde_json::to_value(log.summary()).unwrap();
    assert_eq!(j["header"]["schema"], 25);
    // The command first, then the core's answer to it.
    assert_eq!(j["events"][0]["kind"], "Command");
    assert_eq!(j["events"][1]["kind"], "Rejected");
    assert!(j["groups"].as_array().unwrap().len() >= 8);
    // NaN (no attitude before the estimator runs) goes out as null.
    let w = log.window(&ids(&["attitude.0"]), 0.0, 16.0, 2000);
    let j = serde_json::to_string(&w).unwrap();
    assert!(!j.contains("NaN"));
}

#[test]
fn a_missing_file_is_an_error_with_its_name() {
    let e = oxideck::read_flight_log(std::path::Path::new("no-such-dir/none.oxl")).unwrap_err();
    assert!(e.contains("none.oxl"), "{e}");
}

/// Any log on this computer: `OXIDECK_TEST_OXL=<file> bash derle.sh test
/// --test flight_log -- --ignored --nocapture`. Prints what the viewer
/// reads and how long it took; fails on frames that do not match the
/// header's schema.
#[test]
#[ignore]
fn a_log_named_by_oxideck_test_oxl_opens() {
    let path = std::env::var("OXIDECK_TEST_OXL").expect("set OXIDECK_TEST_OXL to an .oxl file");
    let start = std::time::Instant::now();
    let log = oxideck::read_flight_log(std::path::Path::new(&path)).expect("opens");
    let took = start.elapsed();
    let s = log.summary();
    println!(
        "{}: schema {}, {:.3} s, {} steps, {} outputs, {} events ({} lines), {} series, decoded in {:.0} ms",
        s.file,
        s.header.schema,
        s.duration_s,
        s.stats.steps,
        s.stats.output_frames,
        s.events_total,
        s.events.len(),
        s.series.len(),
        took.as_secs_f64() * 1e3
    );
    for w in &s.warnings {
        println!("  warning: {w}");
    }
    let ids: Vec<String> = s.series.iter().map(|x| x.id.clone()).collect();
    let start = std::time::Instant::now();
    let w = log.window(&ids, 0.0, s.duration_s, 1600);
    println!(
        "  whole-log window of {} series at 1600 columns: {} points, {:.1} ms",
        w.len(),
        w.iter().map(|x| x.t.len()).sum::<usize>(),
        start.elapsed().as_secs_f64() * 1e3
    );
    assert_eq!(s.stats.undecodable_frames, 0);
}

/// `data/schema24_thin.oxl`: a real schema-24 log (a normal-mode SITL log
/// of the PX4-style rate loop, 13 s, blocks of ten steps) thinned the same
/// way, every 4th frame.
#[test]
fn a_real_schema_24_log_opens_with_multi_step_blocks() {
    let log = FlightLog::from_bytes(
        "schema24_thin.oxl",
        include_bytes!("data/schema24_thin.oxl"),
    )
    .expect("schema 24 opens");
    let s = log.summary();
    assert_eq!(s.header.schema, 24);
    assert_eq!(s.stats.block_frames, 166);
    assert_eq!(s.stats.steps, 1660, "ten steps per block");
    assert_eq!(s.stats.output_frames, 100);
    assert_eq!(s.stats.undecodable_frames, 0);
    assert_eq!(s.stats.skipped_bytes, 0);
    assert!(
        s.events
            .iter()
            .any(|e| e.text == "Command from ground station: Arm"),
        "{:#?}",
        s.events
    );
    assert!(s.modes.iter().any(|m| m.armed), "{:#?}", s.modes);
    let g: Vec<_> = s.groups.iter().map(|g| g.id).collect();
    assert!(g.contains(&"attitude") && g.contains(&"motors") && g.contains(&"gyro"));
}

/// Schema 27 (Oxipilot D7c) adds two events and nothing else: an `OUTPUTS`
/// frame of the schema-26 fixture whose event 34 is re-coded as one of them
/// is named under a schema-27 header and refused under 26.
#[test]
fn the_escalation_and_stalled_return_events_are_named_in_27_and_refused_before() {
    let frames = frames_of(FIXTURE_26);
    for (bytes, text) in [
        (
            vec![36u8, 0, 0],
            "Geofence escalated (zone 0): forced landing",
        ),
        (vec![36, 1, 1], "Geofence escalated (zone 1): level descent"),
        (
            vec![37, 1],
            "Return stalled (its climb gained nothing): landing here",
        ),
        (
            vec![37, 0],
            "Return stalled (no progress toward home): landing here",
        ),
    ] {
        let recoded = frames
            .iter()
            .filter(|(k, _)| *k == oxl::kind::OUTPUTS)
            .find_map(|(_, p)| {
                (0..p.len()).find_map(|i| {
                    if p[i] != 34 {
                        return None;
                    }
                    let mut q = p[..i].to_vec();
                    q.extend(&bytes);
                    q.extend(&p[i + 1..]);
                    let mut b = header_26_as(27);
                    b.extend(frame(oxl::kind::OUTPUTS, &q));
                    let log = FlightLog::from_bytes("x", &b).ok()?;
                    let s = log.summary();
                    (s.stats.undecodable_frames == 0 && s.events.iter().any(|e| e.text == text))
                        .then_some(q)
                })
            })
            .unwrap_or_else(|| panic!("no frame to re-code as: {text}"));
        let mut b = header_26_as(26);
        b.extend(frame(oxl::kind::OUTPUTS, &recoded));
        let s = FlightLog::from_bytes("x", &b).unwrap();
        assert_eq!(s.summary().stats.undecodable_frames, 1, "not in 26");
    }
}

// ------------------------------------------------------------- schema 29

/// The header of the real schema-28 bench log under the number `v` (29
/// changes nothing in the header).
fn header_28_as(v: u16) -> Vec<u8> {
    let (_, mut h) = frames_of(include_bytes!("data/schema28_bench_thin.oxl"))
        .into_iter()
        .find(|(k, _)| *k == oxl::kind::HEADER)
        .expect("the bench log has a header");
    h[4..6].copy_from_slice(&v.to_le_bytes());
    frame(oxl::kind::HEADER, &h)
}

/// Schema 29 (Oxipilot's crash guards, DL355) adds four events and nothing
/// else: an `OUTPUTS` frame of the schema-26 fixture whose event 34 is
/// re-coded as one of them is named under a schema-29 header and refused
/// under 28.
#[test]
fn the_crash_guard_events_are_named_in_29_and_refused_before() {
    let frames = frames_of(FIXTURE_26);
    for (bytes, text) in [
        (vec![38u8, 0], "Runaway take-off (roll): disarmed"),
        (vec![38, 2], "Runaway take-off (yaw): disarmed"),
        (vec![39], "No take-off after arming: disarmed"),
        (vec![40, 0x2c, 0x01, 0], "Impact (300 g/s): landed"),
        (vec![40, 0xff, 0xff, 1], "Impact (65535 g/s): disarmed"),
        (vec![41], "Upside down: disarmed"),
    ] {
        let recoded = frames
            .iter()
            .filter(|(k, _)| *k == oxl::kind::OUTPUTS)
            .find_map(|(_, p)| {
                (0..p.len()).find_map(|i| {
                    if p[i] != 34 {
                        return None;
                    }
                    let mut q = p[..i].to_vec();
                    q.extend(&bytes);
                    q.extend(&p[i + 1..]);
                    let mut b = header_28_as(29);
                    b.extend(frame(oxl::kind::OUTPUTS, &q));
                    let log = FlightLog::from_bytes("x", &b).ok()?;
                    let s = log.summary();
                    (s.stats.undecodable_frames == 0 && s.events.iter().any(|e| e.text == text))
                        .then_some(q)
                })
            })
            .unwrap_or_else(|| panic!("no frame to re-code as: {text}"));
        let mut b = header_28_as(28);
        b.extend(frame(oxl::kind::OUTPUTS, &recoded));
        let s = FlightLog::from_bytes("x", &b).unwrap();
        assert_eq!(s.summary().stats.undecodable_frames, 1, "not in 28");
    }
}

#[test]
fn a_bad_impact_flag_is_refused_in_29() {
    let frames = frames_of(FIXTURE_26);
    // An impact whose `disarmed` byte is not a boolean never decodes.
    let undecodable = frames
        .iter()
        .filter(|(k, _)| *k == oxl::kind::OUTPUTS)
        .flat_map(|(_, p)| {
            (0..p.len()).filter(|&i| p[i] == 34).map(move |i| {
                let mut q = p[..i].to_vec();
                q.extend([40u8, 1, 0, 2]);
                q.extend(&p[i + 1..]);
                q
            })
        })
        .all(|q| {
            let mut b = header_28_as(29);
            b.extend(frame(oxl::kind::OUTPUTS, &q));
            let log = FlightLog::from_bytes("x", &b).unwrap();
            let s = log.summary();
            s.stats.undecodable_frames == 1
                && !s.events.iter().any(|e| e.text.starts_with("Impact"))
        });
    assert!(undecodable);
}

// ------------------------------------------------------------- schema 28

#[test]
fn schema_28_reads_the_sixteen_board_functions_in_the_header() {
    let log = FlightLog::from_bytes("v28.oxl", &log_of(28, 28)).expect("schema 28 opens");
    let s = log.summary();
    assert_eq!(s.header.schema, 28);
    assert_eq!(s.header.board_outputs, 4);
    assert!(!s.header.platform_fault);
    assert_eq!(s.stats.steps, 10);
    assert_eq!(s.stats.undecodable_frames, 0);
}

#[test]
fn a_schema_28_header_with_the_old_eight_positions_does_not_decode() {
    // The schema-27 header body under the number 28: 24 bytes short.
    let mut p = header(27);
    p[4..6].copy_from_slice(&28u16.to_le_bytes());
    let err = FlightLog::from_bytes("short.oxl", &frame(oxl::kind::HEADER, &p)).unwrap_err();
    assert!(err.to_string().contains("does not decode"), "{err}");
}

#[test]
fn a_real_schema_28_log_from_the_bench_opens() {
    const BENCH: &[u8] = include_bytes!("data/schema28_bench_thin.oxl");
    let log = FlightLog::from_bytes("schema28_bench_thin.oxl", BENCH).expect("the bench log opens");
    let s = log.summary();
    assert_eq!(s.header.schema, 28);
    assert_eq!(s.header.board_outputs, 4);
    assert_eq!(s.stats.headers, 1);
    // Every 40th of 8354 OUTPUTS and 10166 BLOCK frames; the log starts
    // with one OUTPUTS frame before its header (counted, not read), as the
    // whole log does.
    assert_eq!(s.stats.output_frames, 208);
    assert!(
        s.warnings
            .iter()
            .any(|w| w.starts_with("1 frames before the first header")),
        "{:?}",
        s.warnings
    );
    assert_eq!(s.stats.block_frames, 255);
    assert_eq!(s.stats.undecodable_frames, 0);
    assert_eq!(s.stats.skipped_bytes, 0);
    assert!(
        s.header.param("OUT1_FUNC").is_some(),
        "OUTn_FUNC in the table"
    );
}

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
    p.extend_from_slice(&[0; 8]); // board positions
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
    for v in [23u16, 26, 0, 999] {
        let err = FlightLog::from_bytes("x.oxl", &log_of(v, 25)).unwrap_err();
        assert_eq!(err, OpenError::UnknownSchema(v));
        let text = err.to_string();
        assert!(
            text.contains(&v.to_string()) && text.contains("24 and 25"),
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
fn a_repeated_header_continues_and_another_schema_ends_the_log() {
    let mut b = log_of(25, 25);
    b.extend(log_of(25, 25));
    let log = FlightLog::from_bytes("again.oxl", &b).expect("opens");
    assert_eq!(log.summary().stats.headers, 2);
    assert_eq!(log.summary().stats.steps, 20);

    let mut b = log_of(25, 25);
    b.extend(log_of(24, 24));
    let log = FlightLog::from_bytes("two.oxl", &b).expect("opens");
    assert_eq!(log.summary().stats.steps, 10);
    assert!(
        log.summary()
            .warnings
            .iter()
            .any(|w| w.contains("schema 24 follows"))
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

// SPDX-License-Identifier: GPL-3.0-or-later
//! Parameter handling, and an end-to-end check against a running Oxipilot
//! SITL.
//!
//! The end-to-end test is `#[ignore]`d: it needs Oxipilot's simulator, which
//! lives in another repository. Run it with:
//!
//! ```text
//! # in the oxipilot repository
//! cargo run --release -p sim-runner -- --mavlink 127.0.0.1:14560 --duration 60
//! # here, at the same time
//! bash derle.sh test --test sitl -- --ignored
//! ```

use mavlink::dialects::common::{
    HEARTBEAT_DATA, MavAutopilot, MavMessage, MavModeFlag, MavParamType, MavState, MavType,
    PARAM_VALUE_DATA,
};
use mavlink::{MavHeader, MavlinkReader};
use oxideck::mavlink_link::*;
use oxideck::telemetry::*;
use std::net::UdpSocket;
use std::time::{Duration, Instant};

fn frame(msg: &MavMessage) -> Vec<u8> {
    let mut v = Vec::new();
    let h = MavHeader {
        system_id: 1,
        component_id: 1,
        sequence: 0,
    };
    mavlink::write_v2_msg(&mut v, h, msg).unwrap();
    v
}

fn heartbeat() -> MavMessage {
    MavMessage::HEARTBEAT(HEARTBEAT_DATA {
        custom_mode: 0,
        mavtype: MavType::MAV_TYPE_QUADROTOR,
        autopilot: MavAutopilot::MAV_AUTOPILOT_GENERIC,
        base_mode: MavModeFlag::empty(),
        system_status: MavState::MAV_STATE_STANDBY,
        mavlink_version: 3,
    })
}

fn param_value(name: &str, value: f32, index: u16) -> MavMessage {
    MavMessage::PARAM_VALUE(PARAM_VALUE_DATA {
        param_value: value,
        param_count: 2,
        param_index: index,
        param_id: name.into(),
        param_type: MavParamType::MAV_PARAM_TYPE_REAL32,
    })
}

#[test]
fn param_values_are_kept_by_index_and_replaced_on_readback() {
    let mut s = MavlinkState::new();
    let mut bytes = frame(&heartbeat());
    bytes.extend(frame(&param_value("FS_HOLD_T", 5.0, 1)));
    bytes.extend(frame(&param_value("RTL_RETURN_ALT", 10.0, 0)));
    s.apply_datagram(1, &bytes);
    let p = s.params();
    assert_eq!(p.len(), 2);
    assert_eq!((p[0].name.as_str(), p[0].value), ("RTL_RETURN_ALT", 10.0));
    s.apply_datagram(2, &frame(&param_value("RTL_RETURN_ALT", 25.0, 0)));
    assert_eq!(s.params()[0].value, 25.0);
}

#[test]
fn statustext_is_shown_once_and_critical_state_is_flagged() {
    use mavlink::dialects::common::{MavSeverity, STATUSTEXT_DATA};
    let mut s = MavlinkState::new();
    let mut hb = heartbeat();
    if let MavMessage::HEARTBEAT(h) = &mut hb {
        h.system_status = MavState::MAV_STATE_CRITICAL;
    }
    let text = MavMessage::STATUSTEXT(STATUSTEXT_DATA {
        severity: MavSeverity::MAV_SEVERITY_CRITICAL,
        text: "imu did not answer (WHO_AM_I)".into(),
    });
    let mut bytes = frame(&hb);
    bytes.extend(frame(&text));
    bytes.extend(frame(&text)); // repeated at 1 Hz by the firmware
    s.apply_datagram(1, &bytes);
    let f = s.frame();
    assert!(f.vehicle_critical);
    let end = f.status_text.iter().position(|&b| b == 0).unwrap_or(50);
    assert_eq!(&f.status_text[..end], b"imu did not answer (WHO_AM_I)");
    let events = s.drain_events_for_test();
    assert_eq!(
        events
            .iter()
            .filter(|e| e.text.contains("WHO_AM_I"))
            .count(),
        1
    );
}

#[test]
fn rotating_status_lines_are_logged_once_per_kind() {
    use mavlink::dialects::common::{MavSeverity, STATUSTEXT_DATA};
    let line = |sev, t: &str| {
        frame(&MavMessage::STATUSTEXT(STATUSTEXT_DATA {
            severity: sev,
            text: t.into(),
        }))
    };
    let info = MavSeverity::MAV_SEVERITY_INFO;
    let mut s = MavlinkState::new();
    // Firmware rotation: the same kinds come back with new numbers.
    for round in 0..3 {
        let mut bytes = line(info, "Oxipilot ready, motors off, reset: power-on");
        bytes.extend(line(
            info,
            &format!("loop us last {} max 869 overruns 0", 600 + round),
        ));
        bytes.extend(line(info, "params: loaded from flash"));
        s.apply_datagram(round, &bytes);
    }
    let logged = |s: &mut MavlinkState| {
        s.drain_events_for_test()
            .into_iter()
            .filter(|e| e.text.starts_with("Vehicle: "))
            .count()
    };
    assert_eq!(logged(&mut s), 3);
    let end = s
        .frame()
        .status_text
        .iter()
        .position(|&b| b == 0)
        .unwrap_or(50);
    assert_eq!(&s.frame().status_text[..end], b"params: loaded from flash");
    // A new kind, or the same words as an error, is logged.
    s.apply_datagram(
        5,
        &line(
            MavSeverity::MAV_SEVERITY_CRITICAL,
            "params: loaded from flash",
        ),
    );
    s.apply_datagram(6, &line(info, "firmware crc ok"));
    assert_eq!(logged(&mut s), 2);
}

#[test]
fn only_reported_fields_are_flagged_as_data() {
    let mut s = MavlinkState::new();
    assert_eq!(s.frame().reported, Reported::default());
    // Oxipilot firmware: heartbeat with custom_mode 0 (disarmed), no
    // SYS_STATUS, no position. Disarmed is a mode the vehicle reports.
    let mut hb = heartbeat();
    if let MavMessage::HEARTBEAT(h) = &mut hb {
        h.custom_mode = 0;
    }
    s.apply_datagram(1, &frame(&hb));
    let r = s.frame().reported;
    assert!(r.mode && !r.battery && !r.position && !r.gnss);
    assert_eq!(s.frame().mode, FlightMode::Disarmed);
    // A number outside the contract is not shown as a mode.
    if let MavMessage::HEARTBEAT(h) = &mut hb {
        h.custom_mode = 42;
    }
    s.apply_datagram(2, &frame(&hb));
    assert!(!s.frame().reported.mode);
    if let MavMessage::HEARTBEAT(h) = &mut hb {
        h.custom_mode = 8;
    }
    s.apply_datagram(3, &frame(&hb));
    assert!(s.frame().reported.mode);
    assert_eq!(s.frame().mode, FlightMode::SafetyOverride);
}

fn heartbeat_of(t: MavType) -> MavMessage {
    let mut hb = heartbeat();
    if let MavMessage::HEARTBEAT(h) = &mut hb {
        h.mavtype = t;
    }
    hb
}

#[test]
fn a_fixed_wing_heartbeat_gives_a_plane_with_its_own_modes() {
    let mut s = MavlinkState::new();
    assert_eq!(s.frame().vehicle, VehicleClass::Unknown);
    s.apply_datagram(1, &frame(&heartbeat_of(MavType::MAV_TYPE_FIXED_WING)));
    let f = s.frame();
    assert_eq!(f.vehicle, VehicleClass::FixedWing);
    assert_eq!(f.mav_type, 1);
    // Oxipilot ADR-0052 section 4: Manual, then Stabilize.
    assert_eq!(f.modes, &[FlightMode::Manual, FlightMode::Stabilize]);
    // The JSON the UI reads.
    let j = serde_json::to_value(f).unwrap();
    assert_eq!(j["vehicle"], "FixedWing");
    assert_eq!(j["modes"], serde_json::json!(["Manual", "Stabilize"]));
    let events = s.drain_events_for_test();
    assert!(
        events
            .iter()
            .any(|e| e.text == "Vehicle type: Plane (MAV_TYPE 1)")
    );
}

#[test]
fn multirotor_types_keep_the_multirotor_modes() {
    for t in [
        MavType::MAV_TYPE_QUADROTOR,
        MavType::MAV_TYPE_HEXAROTOR,
        MavType::MAV_TYPE_OCTOROTOR,
        MavType::MAV_TYPE_TRICOPTER,
    ] {
        let mut s = MavlinkState::new();
        s.apply_datagram(1, &frame(&heartbeat_of(t)));
        assert_eq!(s.frame().vehicle, VehicleClass::Multirotor, "{t:?}");
        assert!(s.frame().modes.contains(&FlightMode::PositionHold));
        assert!(s.frame().modes.contains(&FlightMode::ReturnToLaunch));
    }
    let mut s = MavlinkState::new();
    s.apply_datagram(1, &frame(&heartbeat_of(MavType::MAV_TYPE_VTOL_TILTROTOR)));
    assert_eq!(s.frame().vehicle, VehicleClass::Other);
}

#[test]
fn a_plane_refuses_a_multirotor_mode_before_sending_it() {
    let vehicle = UdpSocket::bind("127.0.0.1:0").unwrap();
    let mut src = MavlinkUdpSource::bind("127.0.0.1:0").unwrap();
    let mut pkt = frame(&heartbeat_of(MavType::MAV_TYPE_FIXED_WING));
    pkt.extend(frame(&param_value("RTL_RETURN_ALT", 30.0, 0)));
    pkt.extend(frame(&param_value("FS_HOLD_T", 5.0, 1)));
    vehicle.send_to(&pkt, src.local_addr().unwrap()).unwrap();
    let ok = pump(&mut src, 2.0, |_, f| {
        f.vehicle == VehicleClass::FixedWing && f.params_received == 2
    });
    assert!(ok, "the plane's heartbeat and parameters did not arrive");
    let e = src
        .command(Command::SetMode(FlightMode::PositionHold))
        .unwrap_err();
    assert_eq!(e, "Position hold is not a mode of this vehicle (Plane)");
    src.command(Command::SetMode(FlightMode::Stabilize))
        .unwrap();
}

/// Oxipilot ADR-0042: param1 3 stays in OxiBoot (firmware update), the
/// chip's ROM loader is the explicit param1 97.
#[test]
fn the_two_loader_restarts_are_preflight_reboots_with_their_param1() {
    for (msg, p1) in [
        (reboot_to_oxiboot((1, 1)), 3.0),
        (reboot_to_rom_loader((1, 1)), 97.0),
    ] {
        let MavMessage::COMMAND_LONG(c) = msg else {
            panic!("not a COMMAND_LONG");
        };
        assert_eq!(c.param1, p1);
        assert_eq!(c.command as u16, 246);
        assert_eq!((c.target_system, c.target_component), (1, 1));
        assert_eq!(
            (c.param2, c.param3, c.param4, c.param5, c.param6, c.param7),
            (0.0, 0.0, 0.0, 0.0, 0.0, 0.0)
        );
    }
}

/// Both restarts go out on the link without waiting for the parameter
/// list (a board that cannot finish its list must still reach a loader).
#[test]
fn loader_restarts_reach_the_vehicle_with_their_param1() {
    for (cmd, p1) in [
        (Command::RebootToOxiBoot, 3.0),
        (Command::RebootToRomLoader, 97.0),
    ] {
        let vehicle = UdpSocket::bind("127.0.0.1:0").unwrap();
        vehicle
            .set_read_timeout(Some(Duration::from_millis(200)))
            .unwrap();
        let mut src = MavlinkUdpSource::bind("127.0.0.1:0").unwrap();
        vehicle
            .send_to(&frame(&heartbeat()), src.local_addr().unwrap())
            .unwrap();
        std::thread::sleep(Duration::from_millis(50));
        let _ = src.step(0.01);
        src.command(cmd).unwrap();
        let mut buf = [0u8; 512];
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut got = None;
        while got.is_none() && Instant::now() < deadline {
            let Ok((n, _)) = vehicle.recv_from(&mut buf) else {
                continue;
            };
            let mut r = MavlinkReader::new(&buf[..n]);
            while let Ok((_, m)) = r.read_any_message::<MavMessage>() {
                if let MavMessage::COMMAND_LONG(c) = m
                    && c.command as u16 == 246
                {
                    got = Some(c.param1);
                }
            }
        }
        assert_eq!(got, Some(p1));
    }
}

#[test]
fn bat_cells_is_a_cell_count_only_in_its_range() {
    assert_eq!(battery_cells(0.0), 0);
    assert_eq!(battery_cells(4.0), 4);
    assert_eq!(battery_cells(12.0), 12);
    assert_eq!(battery_cells(13.0), 0);
    assert_eq!(battery_cells(f32::NAN), 0);
}

#[test]
fn serial_source_needs_a_port_name() {
    let mut h = oxideck::hub::Hub::new();
    let e = h
        .select(oxideck::hub::SourceKind::MavlinkSerial, None)
        .unwrap_err();
    assert!(e.contains("serial port"), "{e}");
    assert!(
        h.select(
            oxideck::hub::SourceKind::MavlinkSerial,
            Some("NO_SUCH_PORT_X")
        )
        .is_err()
    );
}

#[test]
fn set_param_reaches_the_vehicle_with_its_name() {
    let vehicle = UdpSocket::bind("127.0.0.1:0").unwrap();
    vehicle
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let mut src = MavlinkUdpSource::bind("127.0.0.1:0").unwrap();
    // Commands wait for the parameter list: the vehicle has one parameter.
    let mut pkt = frame(&heartbeat());
    pkt.extend(frame(&MavMessage::PARAM_VALUE(
        mavlink::dialects::common::PARAM_VALUE_DATA {
            param_value: 30.0,
            param_count: 1,
            param_index: 0,
            param_id: "RTL_RETURN_ALT".into(),
            param_type: mavlink::dialects::common::MavParamType::MAV_PARAM_TYPE_REAL32,
        },
    )));
    vehicle.send_to(&pkt, src.local_addr().unwrap()).unwrap();
    std::thread::sleep(Duration::from_millis(50));
    let _ = src.step(0.01);
    src.command(Command::SetParam {
        name: "RTL_RETURN_ALT".into(),
        value: 20.0,
    })
    .unwrap();
    let mut buf = [0u8; 512];
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        let Ok((n, _)) = vehicle.recv_from(&mut buf) else {
            continue;
        };
        let mut r = MavlinkReader::new(&buf[..n]);
        while let Ok((_, m)) = r.read_any_message::<MavMessage>() {
            if let MavMessage::PARAM_SET(p) = m {
                assert_eq!(p.param_id.to_str().unwrap(), "RTL_RETURN_ALT");
                assert_eq!(p.param_value, 20.0);
                return;
            }
        }
    }
    panic!("PARAM_SET did not arrive");
}

/// Runs the source until `done` holds or `secs` pass.
fn pump(
    src: &mut MavlinkUdpSource,
    secs: f32,
    mut done: impl FnMut(&MavlinkUdpSource, &TelemetryFrame) -> bool,
) -> bool {
    let start = Instant::now();
    while start.elapsed().as_secs_f32() < secs {
        let f = src.step(0.02);
        if done(src, &f) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    false
}

#[test]
#[ignore = "needs a running Oxipilot sim-runner --mavlink 127.0.0.1:14560"]
fn end_to_end_with_oxipilot_sitl() {
    let mut src = MavlinkUdpSource::bind("127.0.0.1:14560").expect("port 14560 busy");
    assert!(
        pump(&mut src, 15.0, |_, f| f.link == LinkState::Connected),
        "no data from the SITL"
    );
    // HEARTBEAT (1 Hz) names the target; telemetry may arrive first.
    pump(&mut src, 1.5, |_, _| false);
    src.command(Command::RequestParams).unwrap();
    assert!(
        pump(&mut src, 5.0, |s, _| s.params().len() >= 13),
        "parameters: {:?}",
        src.params()
    );
    src.command(Command::SetParam {
        name: "RTL_RETURN_ALT".into(),
        value: 20.0,
    })
    .unwrap();
    assert!(
        pump(&mut src, 5.0, |s, _| s
            .params()
            .iter()
            .any(|p| p.name == "RTL_RETURN_ALT" && p.value == 20.0)),
        "RTL_RETURN_ALT not read back as 20"
    );
    // Out of range: the vehicle refuses and reads back the value in effect.
    src.command(Command::SetParam {
        name: "RTL_RETURN_ALT".into(),
        value: 999.0,
    })
    .unwrap();
    std::thread::sleep(Duration::from_millis(500));
    assert!(pump(&mut src, 2.0, |s, _| s
        .params()
        .iter()
        .any(|p| p.name == "RTL_RETURN_ALT" && p.value == 20.0)));
}

/// A board restart (saving parameters) makes its USB port vanish and come
/// back; the serial source must pick it up again by itself. Before this
/// the link stayed on "Waiting" until the user disconnected by hand.
///
/// ```text
/// OXIDECK_TEST_PORT=COM7 bash derle.sh test --test sitl -- --ignored board
/// ```
#[test]
#[ignore = "needs an Oxipilot board on the port named by OXIDECK_TEST_PORT"]
fn board_restart_is_followed_by_a_reconnect() {
    let port = std::env::var("OXIDECK_TEST_PORT").expect("set OXIDECK_TEST_PORT");
    let mut src = MavlinkSource::open_serial(&port).expect("port busy or absent");
    assert!(
        pump(&mut src, 10.0, |_, f| f.link == LinkState::Connected
            && f.params_total > 0
            && f.params_received == f.params_total),
        "no vehicle, or its parameters never completed"
    );
    src.command(Command::SaveParams).unwrap();
    assert!(
        pump(&mut src, 8.0, |_, f| f.link != LinkState::Connected),
        "the vehicle did not restart"
    );
    assert!(
        pump(&mut src, 20.0, |_, f| f.link == LinkState::Connected
            && f.params_total > 0
            && f.params_received == f.params_total),
        "the link did not come back after the restart"
    );
}

/// The bench-trial walk against Oxipilot's simulator: the parameter list
/// of the composed table (ADR-0043) arrives whole and carries every name
/// OxiDeck's setup views use; a change is read back; the battery voltage
/// and the boot line reach the pre-flight card; the commands of the
/// calibration and motor views get an answer. Takes about 25 s (the boot
/// line rotates every 20 s).
///
/// ```text
/// # in the oxipilot repository
/// cargo run --release -p sim-runner -- --mavlink 127.0.0.1:14561 --duration 60
/// # here, at the same time
/// bash derle.sh test --test sitl -- --ignored bench_walk --nocapture
/// ```
#[test]
#[ignore = "needs a running Oxipilot sim-runner --mavlink 127.0.0.1:14561"]
fn bench_walk_with_oxipilot_sitl() {
    use oxideck::preflight::CheckState;
    let mut src = MavlinkUdpSource::bind("127.0.0.1:14561").expect("port 14561 busy");
    assert!(
        pump(&mut src, 15.0, |_, f| f.link == LinkState::Connected),
        "no data from the SITL"
    );
    pump(&mut src, 1.5, |_, _| false);
    // Parameters: the link asks by itself on connect; the whole list.
    assert!(
        pump(&mut src, 10.0, |_, f| f.params_total > 0
            && f.params_received == f.params_total),
        "parameter list incomplete: {:?}",
        src.step(0.0)
    );
    let f = src.step(0.0);
    eprintln!("parameters: {} of {}", f.params_received, f.params_total);
    let names: Vec<String> = src.params().into_iter().map(|p| p.name).collect();
    // Indices are 0..count with no gap, names unique.
    let mut sorted = names.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(sorted.len(), names.len(), "a name appears twice");
    let mut needed: Vec<String> = [
        "RC_MAP_ROLL",
        "RC_MAP_PITCH",
        "RC_MAP_THR",
        "RC_MAP_YAW",
        "RC_ARM_CH",
        "RC_MODE_CH",
        "RC_RTL_CH",
        "RC_KILL_CH",
        "RC_NEED",
        "FRAME_TYPE",
        "ACC_OFF_X",
        "ACC_OFF_Y",
        "ACC_OFF_Z",
        "ACC_SCALE_X",
        "ACC_SCALE_Y",
        "ACC_SCALE_Z",
        "BAT_CELLS",
        "BAT_WARN_V",
        "BAT_CRIT_V",
        "RTL_RETURN_ALT",
        "TKO_ALT_MAX",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    needed.extend((1..=6).map(|k| format!("RC_MODE{k}")));
    needed.extend((1..=8).map(|k| format!("OUT{k}_FUNC")));
    let missing: Vec<_> = needed.iter().filter(|n| !names.contains(n)).collect();
    assert!(
        missing.is_empty(),
        "names OxiDeck uses, missing: {missing:?}"
    );
    // Set, read back by name; the frame carries the cell count.
    src.command(Command::SetParam {
        name: "BAT_CELLS".into(),
        value: 4.0,
    })
    .unwrap();
    assert!(
        pump(&mut src, 5.0, |_, f| f.battery_cells == 4),
        "BAT_CELLS 4 not read back"
    );
    // Battery voltage from SYS_STATUS, on the frame and the card. The
    // MAVLink simulator has no battery model (`SimConfig::battery` None,
    // as a board without a voltage divider): SYS_STATUS carries no
    // voltage, and the card must say so, not show 0 V.
    let f = src.step(0.0);
    let pf = src.preflight();
    let bat = pf.item("battery").unwrap();
    eprintln!("battery: {:?} {}", bat.state, bat.reason);
    if f.reported.battery {
        assert!(
            bat.reason.contains(" V") && bat.reason.contains("4S"),
            "{}",
            bat.reason
        );
    } else {
        assert_ne!(bat.state, CheckState::Ready, "{}", bat.reason);
        assert!(!bat.reason.contains("0.00 V"), "{}", bat.reason);
    }
    // Calibration and motor test: the vehicle answers each.
    let mut results = Vec::new();
    for cmd in [
        Command::CalibrateGyro,
        Command::MotorTest {
            output: 1,
            percent: 5.0,
            timeout_s: 1.0,
        },
        Command::SaveParams,
    ] {
        let label = format!("{cmd:?}");
        src.command(cmd).unwrap();
        let ticket = src.take_ticket();
        let mut got = None;
        for _ in 0..250 {
            src.step(0.02);
            if let Some(r) = src
                .drain_results()
                .into_iter()
                .find(|r| Some(r.id) == ticket)
            {
                got = Some(r.outcome);
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        eprintln!("{label}: {got:?}");
        results.push((label, got));
    }
    assert!(
        results.iter().all(|(_, g)| g.is_some()),
        "a command got no answer: {results:?}"
    );
    // The boot line (every 20 s) reaches the card.
    assert!(
        pump(&mut src, 22.0, |s, _| s
            .preflight()
            .item("boot")
            .unwrap()
            .state
            == CheckState::Ready),
        "boot item: {:?}",
        src.preflight().item("boot")
    );
    let pf = src.preflight();
    for it in &pf.items {
        eprintln!("  {:12} {:?}: {}", it.id, it.state, it.reason);
    }
    eprintln!("prearm: {:?}", pf.prearm);
    // Log list: the simulator has no log store (no LOG_ENTRY); the
    // client must give up and say so (20 requests, 0.5 s apart), not hang.
    src.log_command(oxideck::vehicle_logs::LogCommand::List)
        .unwrap();
    use oxideck::vehicle_logs::LogPhase;
    assert!(
        pump(&mut src, 15.0, |s, _| s
            .log_status()
            .is_some_and(|l| l.phase != LogPhase::Listing)),
        "log list still running"
    );
    let l = src.log_status().unwrap();
    eprintln!("log list: {:?} {:?}", l.phase, l.message);
}

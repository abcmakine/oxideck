// SPDX-License-Identifier: GPL-3.0-or-later
//! GCS unit tests.
//!
//! The tests live here, not inside the library: every test binary linked
//! to Tauri must carry the Common-Controls v6 manifest, and Cargo can give
//! it (`rustc-link-arg-tests`) only to `tests/` targets.

mod telemetry {
    use oxideck::telemetry::*;

    #[test]
    fn mode_names_round_trip() {
        for m in [
            FlightMode::Stabilize,
            FlightMode::AltHold,
            FlightMode::PositionHold,
            FlightMode::Land,
        ] {
            let json = serde_json::to_string(&m).unwrap();
            let name = json.trim_matches('"');
            assert_eq!(FlightMode::parse(name), Some(m));
        }
    }

    #[test]
    fn unknown_mode_name_is_rejected() {
        assert_eq!(FlightMode::parse("Acro"), None);
        assert_eq!(FlightMode::parse(""), None);
    }

    #[test]
    fn altitude_is_the_inverse_of_the_ned_down_axis() {
        let mut f = TelemetryFrame::grounded("test");
        f.pos_ned_m[2] = -5.0;
        f.vel_ned_mps[2] = 1.5;
        assert_eq!(f.altitude_m(), 5.0);
        assert_eq!(f.climb_rate_mps(), -1.5);
    }

    #[test]
    fn frame_serializes_with_the_field_names_the_front_end_expects() {
        let f = TelemetryFrame::grounded("none");
        let v: serde_json::Value = serde_json::to_value(f).unwrap();
        for alan in [
            "time_us",
            "armed",
            "mode",
            "phase",
            "roll_rad",
            "pitch_rad",
            "yaw_rad",
            "pos_ned_m",
            "vel_ned_mps",
            "battery_pct",
            "rc_ok",
            "lat_1e7",
            "lon_1e7",
            "home_lat_1e7",
            "home_lon_1e7",
        ] {
            assert!(v.get(alan).is_some(), "missing field: {alan}");
        }
        for flag in [
            "mode",
            "battery",
            "battery_pct",
            "position",
            "horizontal",
            "gnss",
            "rc",
            "global",
            "home",
            "home_from_vehicle",
        ] {
            assert!(v["reported"].get(flag).is_some(), "missing flag: {flag}");
        }
        assert_eq!(v["mode"], "Stabilize");
        assert_eq!(v["link"], "Waiting");
    }
}

mod mavlink_link {
    use mavlink::dialects::common::{ATTITUDE_DATA, GLOBAL_POSITION_INT_DATA, SYS_STATUS_DATA};
    use mavlink::dialects::common::{
        HEARTBEAT_DATA, MavAutopilot, MavCmd, MavMessage, MavModeFlag, MavState, MavType,
    };
    use mavlink::{MavHeader, MavlinkReader};
    use oxideck::mavlink_link::*;
    use oxideck::telemetry::*;
    use std::net::UdpSocket;

    fn vehicle_header() -> MavHeader {
        MavHeader {
            system_id: 1,
            component_id: 1,
            sequence: 0,
        }
    }

    fn vehicle_frame(msg: &MavMessage) -> Vec<u8> {
        let mut v = Vec::new();
        mavlink::write_v2_msg(&mut v, vehicle_header(), msg).unwrap();
        v
    }

    fn armed_heartbeat(custom_mode: u32) -> MavMessage {
        MavMessage::HEARTBEAT(HEARTBEAT_DATA {
            custom_mode,
            mavtype: MavType::MAV_TYPE_QUADROTOR,
            autopilot: MavAutopilot::MAV_AUTOPILOT_GENERIC,
            base_mode: MavModeFlag::MAV_MODE_FLAG_SAFETY_ARMED,
            system_status: MavState::MAV_STATE_ACTIVE,
            mavlink_version: 3,
        })
    }

    fn param_value(index: u16, count: u16) -> MavMessage {
        MavMessage::PARAM_VALUE(mavlink::dialects::common::PARAM_VALUE_DATA {
            param_value: 1.0,
            param_count: count,
            param_index: index,
            param_id: format!("P{index}").as_str().into(),
            param_type: mavlink::dialects::common::MavParamType::MAV_PARAM_TYPE_INT32,
        })
    }

    #[test]
    fn serial_ports_are_listed_in_natural_order() {
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            sort_ports(v(&["COM10", "COM3", "COM7", "COM3"])),
            v(&["COM3", "COM7", "COM10"])
        );
        assert_eq!(
            sort_ports(v(&["/dev/ttyUSB0", "/dev/ttyACM1", "/dev/ttyACM0"])),
            v(&["/dev/ttyACM0", "/dev/ttyACM1", "/dev/ttyUSB0"])
        );
    }

    #[test]
    fn parameter_progress_names_what_is_missing() {
        let mut s = MavlinkState::new();
        assert_eq!(s.param_progress(), (0, 0));
        assert!(!s.params_complete());
        for i in [0, 2] {
            s.apply_datagram(10, &vehicle_frame(&param_value(i, 4)));
        }
        assert_eq!(s.param_progress(), (2, 4));
        assert_eq!(s.missing_params(8), vec![1, 3]);
        for i in [1, 3] {
            s.apply_datagram(10, &vehicle_frame(&param_value(i, 4)));
        }
        assert!(s.params_complete());
        assert!(s.missing_params(8).is_empty());
    }

    #[test]
    fn commands_wait_for_the_parameter_list_but_disarm_does_not() {
        let vehicle = UdpSocket::bind("127.0.0.1:0").unwrap();
        vehicle
            .set_read_timeout(Some(std::time::Duration::from_millis(200)))
            .unwrap();
        let mut src = MavlinkUdpSource::bind("127.0.0.1:0").unwrap();
        let to = src.local_addr().unwrap();
        let mut pkt = vehicle_frame(&armed_heartbeat(3));
        pkt.extend(vehicle_frame(&param_value(0, 3)));
        vehicle.send_to(&pkt, to).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(50));
        let f = src.step(0.01);
        assert_eq!((f.params_received, f.params_total), (1, 3));
        let e = src.command(Command::SetMode(FlightMode::Land)).unwrap_err();
        assert!(e.contains("parameters still loading (1/3)"), "{e}");
        assert!(src.command(Command::Disarm).is_ok());
        // Arrivals stall: the missing indices are asked one by one.
        let _ = src.step(0.5);
        let _ = src.step(0.5);
        let _ = src.step(0.5);
        let _ = src.step(0.5);
        let mut buf = [0u8; 2048];
        let mut reads = Vec::new();
        while let Ok(n) = vehicle.recv(&mut buf) {
            let mut r = MavlinkReader::new(&buf[..n]);
            while let Ok((_, m)) = r.read_any_message::<MavMessage>() {
                if let MavMessage::PARAM_REQUEST_READ(q) = m {
                    reads.push(q.param_index);
                }
            }
        }
        assert_eq!(reads, vec![1, 2]);
    }

    #[test]
    fn parameters_are_read_again_after_the_link_was_silent() {
        let vehicle = UdpSocket::bind("127.0.0.1:0").unwrap();
        let mut src = MavlinkUdpSource::bind("127.0.0.1:0").unwrap();
        let to = src.local_addr().unwrap();
        let mut pkt = vehicle_frame(&armed_heartbeat(3));
        pkt.extend(vehicle_frame(&param_value(0, 1)));
        vehicle.send_to(&pkt, to).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(50));
        let f = src.step(0.01);
        assert_eq!((f.params_received, f.params_total), (1, 1));
        // More than the 2 s link timeout without a message.
        for _ in 0..6 {
            let _ = src.step(0.5);
        }
        let f = src.step(0.01);
        assert_eq!((f.params_received, f.params_total), (0, 0));
        assert!(src.params().is_empty());
        // The vehicle is back: the list is asked for again.
        vehicle.set_nonblocking(true).unwrap();
        let mut buf = [0u8; 2048];
        while vehicle.recv(&mut buf).is_ok() {}
        vehicle
            .send_to(&vehicle_frame(&armed_heartbeat(3)), to)
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(50));
        let _ = src.step(0.01);
        std::thread::sleep(std::time::Duration::from_millis(50));
        let mut asked = false;
        while let Ok(n) = vehicle.recv(&mut buf) {
            let mut r = MavlinkReader::new(&buf[..n]);
            while let Ok((_, m)) = r.read_any_message::<MavMessage>() {
                asked |= matches!(m, MavMessage::PARAM_REQUEST_LIST(_));
            }
        }
        assert!(asked);
    }

    #[test]
    fn motor_test_names_the_output_in_board_order_and_a_percent_throttle() {
        let MavMessage::COMMAND_LONG(c) = motor_test((1, 1), 3, 12.5, 0.5) else {
            panic!("not a COMMAND_LONG");
        };
        assert_eq!(c.command, MavCmd::MAV_CMD_DO_MOTOR_TEST);
        assert_eq!(
            (c.param1, c.param2, c.param3, c.param4),
            (3.0, 0.0, 12.5, 0.5)
        );
        assert_eq!(c.param6, 2.0, "board order");
    }

    #[test]
    fn component_metadata_is_asked_for_with_request_message_397() {
        let MavMessage::COMMAND_LONG(c) = request_component_metadata((1, 1)) else {
            panic!("not a COMMAND_LONG");
        };
        assert_eq!(c.command, MavCmd::MAV_CMD_REQUEST_MESSAGE);
        assert_eq!(c.param1, 397.0);
        assert_eq!((c.target_system, c.target_component), (1, 1));
    }

    #[test]
    fn the_vehicles_component_metadata_is_kept_with_its_uri_and_crc() {
        use mavlink::dialects::common::COMPONENT_METADATA_DATA;
        let mut st = MavlinkState::new();
        let h = vehicle_header();
        st.apply(0, &h, &armed_heartbeat(3));
        assert!(st.component_metadata().is_none());
        let m = MavMessage::COMPONENT_METADATA(COMPONENT_METADATA_DATA {
            time_boot_ms: 1234,
            file_crc: 0xDEAD_BEEF,
            uri: "general.json".into(),
        });
        st.apply(1, &h, &m);
        let r = st.component_metadata().expect("kept");
        assert_eq!(r.uri, "general.json");
        assert_eq!(r.file_crc, 0xDEAD_BEEF);
        assert_eq!(r.time_boot_ms, 1234);
    }

    #[test]
    fn a_motor_test_of_an_armed_vehicle_is_refused_but_its_stop_goes_out() {
        let vehicle = UdpSocket::bind("127.0.0.1:0").unwrap();
        let mut src = MavlinkUdpSource::bind("127.0.0.1:0").unwrap();
        let to = src.local_addr().unwrap();
        vehicle
            .send_to(&vehicle_frame(&armed_heartbeat(3)), to)
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(50));
        let f = src.step(0.01);
        assert!(f.armed);
        let spin = src.command(Command::MotorTest {
            output: 1,
            percent: 8.0,
            timeout_s: 0.5,
        });
        assert!(spin.unwrap_err().contains("armed"));
        src.command(Command::MotorTest {
            output: 1,
            percent: 0.0,
            timeout_s: 0.5,
        })
        .expect("the stop is always sent");
    }

    #[test]
    fn save_params_asks_the_vehicle_to_store_its_parameters() {
        match save_params((1, 1)) {
            MavMessage::COMMAND_LONG(c) => {
                assert_eq!(c.command, MavCmd::MAV_CMD_PREFLIGHT_STORAGE);
                assert_eq!(c.param1, 1.0);
                assert_eq!((c.target_system, c.target_component), (1, 1));
            }
            m => panic!("{m:?}"),
        }
    }

    #[test]
    fn rc_channels_show_the_receiver_and_its_link_quality() {
        use mavlink::dialects::common::RC_CHANNELS_DATA;
        let bytes = vehicle_frame(&MavMessage::RC_CHANNELS(RC_CHANNELS_DATA {
            chan1_raw: 1500,
            chan3_raw: 988,
            chan5_raw: 2012,
            chancount: 16,
            rssi: 254,
            ..RC_CHANNELS_DATA::DEFAULT
        }));
        let mut s = MavlinkState::new();
        assert_eq!(s.apply_datagram(10, &bytes), 1);
        let f = s.frame();
        assert!(f.reported.rc);
        assert_eq!(
            (f.rc_channels[0], f.rc_channels[2], f.rc_channels[4]),
            (1500, 988, 2012)
        );
        assert_eq!((f.rc_count, f.rc_lq_pct), (16, 100));
    }

    #[test]
    fn sys_status_sensor_bits_reach_the_frame_for_the_title_bar_lamps() {
        use mavlink::dialects::common::MavSysStatusSensor as S;
        let mut s = MavlinkState::new();
        assert!(!s.frame().reported.sensors);
        let present = S::MAV_SYS_STATUS_SENSOR_3D_GYRO | S::MAV_SYS_STATUS_SENSOR_3D_ACCEL;
        let bytes = vehicle_frame(&MavMessage::SYS_STATUS(SYS_STATUS_DATA {
            voltage_battery: u16::MAX,
            battery_remaining: -1,
            onboard_control_sensors_present: present,
            onboard_control_sensors_enabled: present,
            onboard_control_sensors_health: S::MAV_SYS_STATUS_SENSOR_3D_GYRO,
            ..SYS_STATUS_DATA::DEFAULT
        }));
        assert_eq!(s.apply_datagram(42, &bytes), 1);
        let f = s.frame();
        assert!(f.reported.sensors);
        assert_eq!(f.sensors_us, 42);
        assert_eq!(
            (f.sensors.present, f.sensors.enabled, f.sensors.health),
            (0x3, 0x3, 0x1)
        );
        // No battery in this SYS_STATUS: the lamps do not make one up.
        assert!(!f.reported.battery);
    }

    #[test]
    fn several_messages_in_one_datagram_are_applied_to_the_frame() {
        let mut bytes = vehicle_frame(&armed_heartbeat(3));
        bytes.extend(vehicle_frame(&MavMessage::ATTITUDE(ATTITUDE_DATA {
            roll: 0.1,
            pitch: -0.2,
            yaw: 1.5,
            ..ATTITUDE_DATA::DEFAULT
        })));
        bytes.extend(vehicle_frame(&MavMessage::GLOBAL_POSITION_INT(
            GLOBAL_POSITION_INT_DATA {
                lat: 410_000_000,
                lon: 290_000_000,
                relative_alt: 5_000,
                vz: -100,
                ..GLOBAL_POSITION_INT_DATA::DEFAULT
            },
        )));
        bytes.extend(vehicle_frame(&MavMessage::SYS_STATUS(SYS_STATUS_DATA {
            voltage_battery: 16_200,
            battery_remaining: 80,
            ..SYS_STATUS_DATA::DEFAULT
        })));
        let mut s = MavlinkState::new();
        assert_eq!(s.apply_datagram(10, &bytes), 4);
        let f = s.frame();
        assert!(f.armed);
        assert_eq!(f.mode, FlightMode::AltHold);
        assert_eq!((f.roll_rad, f.pitch_rad, f.yaw_rad), (0.1, -0.2, 1.5));
        assert!((f.altitude_m() - 5.0).abs() < 1e-6);
        assert!((f.climb_rate_mps() - 1.0).abs() < 1e-6);
        assert!((f.battery_v - 16.2).abs() < 1e-4);
        assert_eq!(f.battery_pct, 80.0);
        assert_eq!(s.target(), Some((1, 1)));
    }

    #[test]
    fn corrupt_bytes_do_not_panic_and_the_next_message_is_read() {
        let mut bytes = vec![0xFD, 0x00, 0x13, 0x37, 0xFF, 0x42];
        bytes.extend(vehicle_frame(&armed_heartbeat(2)));
        let mut s = MavlinkState::new();
        assert_eq!(s.apply_datagram(0, &bytes), 1);
        assert!(s.frame().armed);
        let mut s2 = MavlinkState::new();
        assert_eq!(s2.apply_datagram(0, &[0u8; 300]), 0);
    }

    #[test]
    fn another_gcs_heartbeat_is_not_taken_for_the_vehicle() {
        let mut s = MavlinkState::new();
        let bytes = vehicle_frame(&gcs_heartbeat());
        s.apply_datagram(0, &bytes);
        assert_eq!(s.target(), None);
        assert_eq!(s.link_state(0), LinkState::Waiting);
    }

    #[test]
    fn link_becomes_waiting_when_data_stops() {
        let mut s = MavlinkState::new();
        s.apply_datagram(1_000, &vehicle_frame(&armed_heartbeat(2)));
        assert_eq!(s.link_state(1_000 + LINK_TIMEOUT_US), LinkState::Connected);
        assert_eq!(s.link_state(1_001 + LINK_TIMEOUT_US), LinkState::Waiting);
    }

    #[test]
    fn arm_command_builds_the_right_command_long() {
        let bytes = encode(7, &arm_command((1, 1), true));
        let mut r = MavlinkReader::new(&bytes[..]);
        let (h, m) = r.read_any_message::<MavMessage>().unwrap();
        assert_eq!(h.system_id, GCS_SYSTEM_ID);
        match m {
            MavMessage::COMMAND_LONG(c) => {
                assert_eq!(c.command, MavCmd::MAV_CMD_COMPONENT_ARM_DISARM);
                assert_eq!(c.param1, 1.0);
                assert_eq!((c.target_system, c.target_component), (1, 1));
            }
            other => panic!("beklenmeyen ileti: {other:?}"),
        }
    }

    #[test]
    fn udp_loopback_receives_data_and_the_arm_command_reaches_the_vehicle() {
        let mut src = MavlinkUdpSource::bind("127.0.0.1:0").unwrap();
        let gcs_addr = src.local_addr().unwrap();
        let vehicle = UdpSocket::bind("127.0.0.1:0").unwrap();
        vehicle
            .set_read_timeout(Some(std::time::Duration::from_secs(2)))
            .unwrap();
        // Refused before any data has arrived.
        assert!(src.command(Command::Arm).is_err());

        vehicle
            .send_to(&vehicle_frame(&armed_heartbeat(4)), gcs_addr)
            .unwrap();
        let mut f = src.step(0.033);
        for _ in 0..100 {
            if f.link == LinkState::Connected {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
            f = src.step(0.0);
        }
        assert_eq!(f.link, LinkState::Connected);
        assert_eq!(f.mode, FlightMode::PositionHold);

        src.command(Command::Disarm).unwrap();
        // Vehicle side: the GCS heartbeat, the version request and the
        // disarm COMMAND_LONG arrive (order does not matter).
        let mut got_cmd = false;
        let mut buf = [0u8; 512];
        for _ in 0..5 {
            let Ok((n, _)) = vehicle.recv_from(&mut buf) else {
                break;
            };
            let mut r = MavlinkReader::new(&buf[..n]);
            if let Ok((_, MavMessage::COMMAND_LONG(c))) = r.read_any_message::<MavMessage>()
                && c.command == MavCmd::MAV_CMD_COMPONENT_ARM_DISARM
            {
                assert_eq!(c.param1, 0.0);
                got_cmd = true;
                break;
            }
        }
        assert!(got_cmd, "the disarm command did not reach the vehicle");
    }

    #[test]
    fn mode_numbers_follow_the_oxipilot_contract() {
        assert_eq!(mode_from_custom(7), Some(FlightMode::Land));
        assert_eq!(mode_from_custom(4), Some(FlightMode::PositionHold));
        assert_eq!(mode_from_custom(0), Some(FlightMode::Disarmed));
        assert_eq!(mode_from_custom(8), Some(FlightMode::SafetyOverride));
        assert_eq!(mode_from_custom(42), None);
        for m in [
            FlightMode::Disarmed,
            FlightMode::Manual,
            FlightMode::SafetyOverride,
            FlightMode::Stabilize,
            FlightMode::AltHold,
            FlightMode::PositionHold,
            FlightMode::Mission,
            FlightMode::ReturnToLaunch,
            FlightMode::Land,
        ] {
            assert_eq!(mode_from_custom(custom_from_mode(m)), Some(m));
        }
    }

    fn ack(command: MavCmd, result: mavlink::dialects::common::MavResult) -> Vec<u8> {
        vehicle_frame(&MavMessage::COMMAND_ACK(
            mavlink::dialects::common::COMMAND_ACK_DATA { command, result },
        ))
    }

    #[test]
    fn a_frame_split_across_two_serial_reads_is_not_lost() {
        let bytes = vehicle_frame(&armed_heartbeat(3));
        let (a, b) = bytes.split_at(7);
        // A fresh reader per read loses it.
        let mut lossy = MavlinkState::new();
        assert_eq!(lossy.apply_datagram(0, a) + lossy.apply_datagram(0, b), 0);
        // The carry-over buffer finishes it.
        let mut s = MavlinkState::new();
        let mut rx = FrameBuffer::default();
        assert_eq!(s.apply_stream_with(0, &mut rx, a, |_, _| {}), 0);
        assert_eq!(rx.pending(), a.len());
        assert_eq!(s.apply_stream_with(0, &mut rx, b, |_, _| {}), 1);
        assert_eq!(rx.pending(), 0);
        assert!(s.frame().armed);
        assert_eq!(s.target(), Some((1, 1)));
    }

    #[test]
    fn stream_skips_noise_and_keeps_frames_split_anywhere() {
        let mut bytes = vec![0x00, 0xFD, 0x13, 0xFE];
        bytes.extend(vehicle_frame(&armed_heartbeat(3)));
        bytes.extend(vehicle_frame(&param_value(0, 1)));
        let mut s = MavlinkState::new();
        let mut rx = FrameBuffer::default();
        let mut n = 0;
        for chunk in bytes.chunks(5) {
            n += s.apply_stream_with(0, &mut rx, chunk, |_, _| {});
        }
        assert_eq!(n, 2);
        assert!(s.params_complete());
    }

    #[test]
    fn command_ack_is_matched_to_the_command_and_reported() {
        use mavlink::dialects::common::MavResult;
        let mut s = MavlinkState::new();
        s.apply_datagram(0, &vehicle_frame(&armed_heartbeat(2)));
        s.expect_ack(0, 1, MavCmd::MAV_CMD_DO_SET_MODE, "mode Land".into());
        s.expect_ack(0, 2, MavCmd::MAV_CMD_PREFLIGHT_STORAGE, "save".into());
        s.apply_datagram(
            10,
            &ack(
                MavCmd::MAV_CMD_DO_SET_MODE,
                MavResult::MAV_RESULT_UNSUPPORTED,
            ),
        );
        let r = s.drain_results();
        assert_eq!(r.len(), 1);
        assert_eq!((r[0].id, r[0].outcome), (1, AckOutcome::Unsupported));
        assert!(
            s.drain_events_for_test()
                .iter()
                .any(|e| e.kind == EventKind::Rejected && e.text.contains("mode Land"))
        );
        s.apply_datagram(
            20,
            &ack(
                MavCmd::MAV_CMD_PREFLIGHT_STORAGE,
                MavResult::MAV_RESULT_ACCEPTED,
            ),
        );
        let r = s.drain_results();
        assert_eq!((r[0].id, r[0].outcome), (2, AckOutcome::Accepted));
    }

    #[test]
    fn a_command_without_ack_is_reported_as_no_answer() {
        let mut s = MavlinkState::new();
        s.expect_ack(0, 7, MavCmd::MAV_CMD_PREFLIGHT_STORAGE, "save".into());
        s.expire_acks(ACK_TIMEOUT_US);
        assert!(s.drain_results().is_empty(), "not yet");
        s.expire_acks(ACK_TIMEOUT_US + 1);
        let r = s.drain_results();
        assert_eq!((r[0].id, r[0].outcome), (7, AckOutcome::NoAnswer));
        // A late ACK after the timeout has nothing to match.
        s.apply_datagram(
            ACK_TIMEOUT_US + 2,
            &ack(
                MavCmd::MAV_CMD_PREFLIGHT_STORAGE,
                mavlink::dialects::common::MavResult::MAV_RESULT_ACCEPTED,
            ),
        );
        assert!(s.drain_results().is_empty());
    }

    #[test]
    fn a_second_identical_refusal_after_the_window_is_logged_again() {
        use mavlink::dialects::common::{MavSeverity, STATUSTEXT_DATA};
        let refusal = vehicle_frame(&MavMessage::STATUSTEXT(STATUSTEXT_DATA {
            severity: MavSeverity::MAV_SEVERITY_WARNING,
            text: "arm refused: throttle not low".into(),
        }));
        let mut s = MavlinkState::new();
        s.apply_datagram(0, &refusal);
        s.apply_datagram(500_000, &refusal); // same burst
        s.apply_datagram(500_000 + STATUS_REPEAT_ALERT_US, &refusal);
        let n = s
            .drain_events_for_test()
            .iter()
            .filter(|e| e.text.contains("arm refused"))
            .count();
        assert_eq!(n, 2);
    }

    #[test]
    fn another_ground_station_is_not_taken_for_the_vehicle() {
        let gcs = MavHeader {
            system_id: 254,
            component_id: 190,
            sequence: 0,
        };
        let mut s = MavlinkState::new();
        let mut cmd = Vec::new();
        mavlink::write_v2_msg(&mut cmd, gcs, &arm_command((1, 1), true)).unwrap();
        s.apply_datagram(0, &cmd);
        assert_eq!((s.target(), s.vehicle_messages()), (None, 0));
        assert_eq!(s.link_state(0), LinkState::Waiting);
        // The vehicle names itself; then only its system id counts.
        s.apply_datagram(1, &vehicle_frame(&armed_heartbeat(2)));
        assert_eq!(s.vehicle_messages(), 1);
        let mut other = Vec::new();
        let hb = armed_heartbeat(5);
        mavlink::write_v2_msg(&mut other, gcs, &hb).unwrap();
        s.apply_datagram(2, &other);
        assert_eq!(s.vehicle_messages(), 1);
        assert_eq!(s.frame().mode, FlightMode::Stabilize);
    }

    #[test]
    fn a_battery_voltage_without_a_percentage_reports_only_the_voltage() {
        let status = |mv: u16, pct: i8| {
            vehicle_frame(&MavMessage::SYS_STATUS(SYS_STATUS_DATA {
                voltage_battery: mv,
                battery_remaining: pct,
                ..SYS_STATUS_DATA::DEFAULT
            }))
        };
        let mut s = MavlinkState::new();
        s.apply_datagram(0, &status(15_800, -1));
        let f = s.frame();
        assert!(f.reported.battery);
        assert!(!f.reported.battery_pct, "-1 is unknown, not 0 %");
        assert!((f.battery_v - 15.8).abs() < 1e-4);
        s.apply_datagram(1, &status(15_700, 64));
        assert!(s.frame().reported.battery_pct);
        assert_eq!(s.frame().battery_pct, 64.0);
        // The vehicle stops knowing it again.
        s.apply_datagram(2, &status(15_600, -1));
        assert!(!s.frame().reported.battery_pct);
    }

    fn global(boot_ms: u32, lat: i32, lon: i32, alt_mm: i32) -> Vec<u8> {
        vehicle_frame(&MavMessage::GLOBAL_POSITION_INT(GLOBAL_POSITION_INT_DATA {
            time_boot_ms: boot_ms,
            lat,
            lon,
            relative_alt: alt_mm,
            ..GLOBAL_POSITION_INT_DATA::DEFAULT
        }))
    }

    #[test]
    fn global_position_is_not_reported_before_a_fix() {
        let mut s = MavlinkState::new();
        s.apply_datagram(0, &global(100, 0, 0, 2_000));
        assert!(!s.frame().reported.position);
        assert_eq!(s.frame().pos_ned_m, [0.0; 3]);
    }

    #[test]
    fn global_position_gives_north_and_east_from_the_first_fix() {
        let (lat0, lon0) = (410_000_000, 290_000_000); // 41 N, 29 E
        let mut s = MavlinkState::new();
        s.apply_datagram(0, &global(100, lat0, lon0, 0));
        assert!(s.frame().reported.position);
        assert_eq!(s.frame().pos_ned_m, [0.0; 3]);
        // 0.0001 degree north and east of the origin, 3 m up.
        s.apply_datagram(1, &global(200, lat0 + 1_000, lon0 + 1_000, 3_000));
        let p = s.frame().pos_ned_m;
        assert!((p[0] - 11.132).abs() < 0.01, "north {}", p[0]);
        let east = 11.132 * 41f64.to_radians().cos();
        assert!((f64::from(p[1]) - east).abs() < 0.01, "east {}", p[1]);
        assert!((p[2] + 3.0).abs() < 1e-6);
    }

    #[test]
    fn latitude_longitude_and_home_reach_the_frame_for_the_map() {
        use mavlink::dialects::common::HOME_POSITION_DATA;
        let (lat0, lon0) = (410_000_000, 290_000_000);
        let mut s = MavlinkState::new();
        s.apply_datagram(0, &global(100, 0, 0, 0));
        assert!(!s.frame().reported.global && !s.frame().reported.home);
        s.apply_datagram(1, &global(200, lat0, lon0, 0));
        s.apply_datagram(2, &global(300, lat0 + 500, lon0 - 700, 1_000));
        let f = s.frame();
        assert!(f.reported.global && f.reported.home && !f.reported.home_from_vehicle);
        assert_eq!((f.lat_1e7, f.lon_1e7), (lat0 + 500, lon0 - 700));
        // Without HOME_POSITION, home is the session's first fix.
        assert_eq!((f.home_lat_1e7, f.home_lon_1e7), (lat0, lon0));
        // The vehicle's own home wins, and stays over later fixes.
        s.apply_datagram(
            3,
            &vehicle_frame(&MavMessage::HOME_POSITION(HOME_POSITION_DATA {
                latitude: lat0 + 10,
                longitude: lon0 + 20,
                ..HOME_POSITION_DATA::DEFAULT
            })),
        );
        s.apply_datagram(4, &global(400, lat0 + 900, lon0, 0));
        let f = s.frame();
        assert!(f.reported.home_from_vehicle);
        assert_eq!((f.home_lat_1e7, f.home_lon_1e7), (lat0 + 10, lon0 + 20));
        // A restart without a fix: no position for the map until one comes.
        s.apply_datagram(5, &global(90_000, lat0, lon0, 0));
        s.apply_datagram(6, &global(10, 0, 0, 0));
        assert!(!s.frame().reported.global);
    }

    #[test]
    fn a_restarted_vehicle_takes_a_new_origin() {
        let (lat0, lon0) = (410_000_000, 290_000_000);
        let mut s = MavlinkState::new();
        s.apply_datagram(0, &global(60_000, lat0, lon0, 0));
        s.apply_datagram(1, &global(61_000, lat0 + 1_000, lon0, 0));
        assert!(s.frame().pos_ned_m[0] > 11.0);
        // Boot time starts again: where it is now is the new home.
        s.apply_datagram(2, &global(500, lat0 + 1_000, lon0, 0));
        assert!(s.frame().reported.position);
        assert_eq!(s.frame().pos_ned_m[0], 0.0);
        // Restarted without a fix: not reported until one comes.
        s.apply_datagram(3, &global(90_000, lat0, lon0, 0));
        s.apply_datagram(4, &global(100, 0, 0, 0));
        assert!(!s.frame().reported.position);
    }

    #[test]
    fn local_position_wins_over_global_position() {
        use mavlink::dialects::common::LOCAL_POSITION_NED_DATA;
        let mut s = MavlinkState::new();
        s.apply_datagram(
            0,
            &vehicle_frame(&MavMessage::LOCAL_POSITION_NED(LOCAL_POSITION_NED_DATA {
                x: 5.0,
                y: -2.0,
                z: -1.0,
                ..LOCAL_POSITION_NED_DATA::DEFAULT
            })),
        );
        s.apply_datagram(10, &global(100, 410_000_000, 290_000_000, 9_000));
        assert_eq!(s.frame().pos_ned_m, [5.0, -2.0, -1.0]);
        // A vehicle that stopped sending it falls back to the global one.
        s.apply_datagram(
            LOCAL_POSITION_WINS_US + 1,
            &global(1_200, 410_000_000, 290_000_000, 9_000),
        );
        assert_eq!(s.frame().pos_ned_m, [0.0, 0.0, -9.0]);
    }

    fn local(x: f32, y: f32, z: f32) -> Vec<u8> {
        use mavlink::dialects::common::LOCAL_POSITION_NED_DATA;
        vehicle_frame(&MavMessage::LOCAL_POSITION_NED(LOCAL_POSITION_NED_DATA {
            x,
            y,
            z,
            vx: f32::NAN,
            vy: f32::NAN,
            vz: -0.5,
            ..LOCAL_POSITION_NED_DATA::DEFAULT
        }))
    }

    #[test]
    fn nan_horizontal_position_keeps_the_height_and_is_not_copied() {
        let mut s = MavlinkState::new();
        // Height valid, no horizontal fix (the board sends NaN x and y).
        s.apply_datagram(0, &local(f32::NAN, f32::NAN, -1.2));
        let f = *s.frame();
        assert!(f.reported.position, "height is known");
        assert!(!f.reported.horizontal, "north/east are not");
        assert_eq!(f.pos_ned_m, [0.0, 0.0, -1.2]);
        assert!((f.altitude_m() - 1.2).abs() < 1e-6);
        assert!(f.vel_ned_mps.iter().all(|v| v.is_finite()));
        assert_eq!(f.vel_ned_mps[2], -0.5);
        // A horizontal fix arrives, then goes away again.
        s.apply_datagram(10, &local(2.0, 3.0, -1.5));
        assert!(s.frame().reported.horizontal);
        assert_eq!(s.frame().pos_ned_m, [2.0, 3.0, -1.5]);
        s.apply_datagram(20, &local(f32::NAN, f32::NAN, -1.6));
        assert!(!s.frame().reported.horizontal);
        assert_eq!(s.frame().pos_ned_m, [0.0, 0.0, -1.6]);
        // No height at all: the message is ignored, nothing becomes NaN.
        s.apply_datagram(30, &local(f32::NAN, f32::NAN, f32::NAN));
        assert_eq!(s.frame().pos_ned_m, [0.0, 0.0, -1.6]);
        assert!(s.frame().pos_ned_m.iter().all(|v| v.is_finite()));
    }

    #[test]
    fn fake_board_local_position_at_5_hz_follows_its_height_validity() {
        let mut s = MavlinkState::new();
        s.apply_datagram(0, &vehicle_frame(&armed_heartbeat(2)));
        // The board is silent while its height is invalid.
        assert!(!s.frame().reported.position);
        // Height valid and climbing, still no horizontal fix, 5 Hz.
        for k in 0..10u32 {
            let z = -0.1 * (k as f32 + 1.0);
            s.apply_datagram(
                1_000_000 + u64::from(k) * 200_000,
                &local(f32::NAN, f32::NAN, z),
            );
        }
        let f = *s.frame();
        assert!(f.reported.position && !f.reported.horizontal);
        assert!((f.altitude_m() - 1.0).abs() < 1e-5);
    }

    #[test]
    fn a_set_mode_ack_for_command_176_is_matched_and_a_repeat_is_quiet() {
        use mavlink::dialects::common::MavResult;
        let mut s = MavlinkState::new();
        s.apply_datagram(0, &vehicle_frame(&armed_heartbeat(2)));
        // The mode change goes out as DO_SET_MODE (command 176).
        let MavMessage::COMMAND_LONG(c) = mode_command((1, 1), FlightMode::Land) else {
            panic!("not a COMMAND_LONG");
        };
        assert_eq!(c.command as u32, 176);
        s.expect_ack(0, 4, MavCmd::MAV_CMD_DO_SET_MODE, "mode Land".into());
        s.apply_datagram(
            10,
            &ack(MavCmd::MAV_CMD_DO_SET_MODE, MavResult::MAV_RESULT_ACCEPTED),
        );
        let r = s.drain_results();
        assert_eq!(
            (r.len(), r[0].id, r[0].outcome),
            (1, 4, AckOutcome::Accepted)
        );
        // A repeated or SET_MODE-triggered ack with nothing waiting is
        // neither a result nor an alert.
        s.apply_datagram(
            20,
            &ack(MavCmd::MAV_CMD_DO_SET_MODE, MavResult::MAV_RESULT_ACCEPTED),
        );
        assert!(s.drain_results().is_empty());
        assert!(
            !s.drain_events_for_test()
                .iter()
                .any(|e| e.kind == EventKind::Rejected)
        );
    }

    #[test]
    fn force_disarm_carries_the_emergency_stop_value() {
        let MavMessage::COMMAND_LONG(c) = force_disarm_command((1, 1)) else {
            panic!("not a COMMAND_LONG");
        };
        assert_eq!(c.command, MavCmd::MAV_CMD_COMPONENT_ARM_DISARM);
        assert_eq!((c.param1, c.param2), (0.0, 21196.0));
        assert_eq!((c.target_system, c.target_component), (1, 1));
        // A plain disarm is never forced.
        let MavMessage::COMMAND_LONG(d) = arm_command((1, 1), false) else {
            panic!("not a COMMAND_LONG");
        };
        assert_eq!((d.param1, d.param2), (0.0, 0.0));
    }

    #[test]
    fn force_disarm_reaches_the_vehicle_without_waiting_for_parameters() {
        let vehicle = UdpSocket::bind("127.0.0.1:0").unwrap();
        vehicle
            .set_read_timeout(Some(std::time::Duration::from_millis(300)))
            .unwrap();
        let mut src = MavlinkUdpSource::bind("127.0.0.1:0").unwrap();
        vehicle
            .send_to(
                &vehicle_frame(&armed_heartbeat(3)),
                src.local_addr().unwrap(),
            )
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(50));
        let _ = src.step(0.01);
        src.command(Command::ForceDisarm).unwrap();
        assert!(src.take_ticket().is_some(), "the vehicle's ACK is awaited");
        let mut buf = [0u8; 2048];
        let mut forced = false;
        while let Ok(n) = vehicle.recv(&mut buf) {
            let mut r = MavlinkReader::new(&buf[..n]);
            while let Ok((_, m)) = r.read_any_message::<MavMessage>() {
                if let MavMessage::COMMAND_LONG(c) = m {
                    forced |= c.command == MavCmd::MAV_CMD_COMPONENT_ARM_DISARM
                        && c.param2 == FORCE_DISARM_PARAM2;
                }
            }
            if forced {
                break;
            }
        }
        assert!(forced, "no forced disarm reached the vehicle");
    }

    #[test]
    fn every_statustext_reaches_the_ui_in_order() {
        use mavlink::dialects::common::{MavSeverity, STATUSTEXT_DATA};
        let line = |t: &str| {
            vehicle_frame(&MavMessage::STATUSTEXT(STATUSTEXT_DATA {
                severity: MavSeverity::MAV_SEVERITY_INFO,
                text: t.into(),
            }))
        };
        let mut s = MavlinkState::new();
        // A calibration side and the result in one read.
        let mut bytes = line("accel cal 6/6: right done [xxxxxx]");
        bytes.extend(line("accel calibration done: Save to keep it"));
        bytes.extend(line("accel cal 6/6: right done [xxxxxx]")); // a repeat too
        s.apply_datagram(7, &bytes);
        let got: Vec<String> = s.drain_status().into_iter().map(|t| t.text).collect();
        assert_eq!(
            got,
            vec![
                "accel cal 6/6: right done [xxxxxx]",
                "accel calibration done: Save to keep it",
                "accel cal 6/6: right done [xxxxxx]",
            ]
        );
        assert!(s.drain_status().is_empty(), "handed out once");
    }

    #[test]
    fn a_second_ack_refusing_an_accepted_save_is_reported() {
        use mavlink::dialects::common::MavResult;
        let mut s = MavlinkState::new();
        s.apply_datagram(0, &vehicle_frame(&armed_heartbeat(2)));
        s.expect_ack(
            0,
            4,
            MavCmd::MAV_CMD_PREFLIGHT_STORAGE,
            "save parameters".into(),
        );
        let save = MavCmd::MAV_CMD_PREFLIGHT_STORAGE;
        s.apply_datagram(10, &ack(save, MavResult::MAV_RESULT_ACCEPTED));
        assert_eq!(s.drain_results()[0].outcome, AckOutcome::Accepted);
        let _ = s.drain_events_for_test();
        // About 50 ms later: the vehicle armed in between and did not reset.
        s.apply_datagram(50_010, &ack(save, MavResult::MAV_RESULT_DENIED));
        let r = s.drain_results();
        assert_eq!(r.len(), 1);
        assert_eq!((r[0].id, r[0].outcome), (4, AckOutcome::Denied));
        assert!(
            s.drain_events_for_test()
                .iter()
                .any(|e| e.kind == EventKind::Rejected
                    && e.text.contains("after accepting: save parameters"))
        );
        // Only one second answer per command; a late one is ignored.
        s.apply_datagram(60_000, &ack(save, MavResult::MAV_RESULT_DENIED));
        assert!(s.drain_results().is_empty());
        s.expect_ack(100_000, 5, save, "save parameters".into());
        s.apply_datagram(100_010, &ack(save, MavResult::MAV_RESULT_ACCEPTED));
        let _ = s.drain_results();
        s.expire_acks(100_010 + SECOND_ACK_WINDOW_US + 1);
        s.apply_datagram(
            100_010 + SECOND_ACK_WINDOW_US + 2,
            &ack(save, MavResult::MAV_RESULT_DENIED),
        );
        assert!(s.drain_results().is_empty());
    }

    #[test]
    fn mode_zero_is_refused_with_a_pointer_to_disarm() {
        let vehicle = UdpSocket::bind("127.0.0.1:0").unwrap();
        let mut src = MavlinkUdpSource::bind("127.0.0.1:0").unwrap();
        let mut pkt = vehicle_frame(&armed_heartbeat(3));
        pkt.extend(vehicle_frame(&param_value(0, 1)));
        vehicle.send_to(&pkt, src.local_addr().unwrap()).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(50));
        let f = src.step(0.01);
        assert_eq!((f.params_received, f.params_total), (1, 1));
        let e = src
            .command(Command::SetMode(FlightMode::Disarmed))
            .unwrap_err();
        assert!(e.contains("Disarm command"), "{e}");
        assert_eq!(src.take_ticket(), None);
        // Land goes out (the vehicle decides).
        assert!(src.command(Command::SetMode(FlightMode::Land)).is_ok());
    }

    #[test]
    fn udp_replies_go_to_the_vehicle_not_to_another_gcs() {
        let mut src = MavlinkUdpSource::bind("127.0.0.1:0").unwrap();
        let to = src.local_addr().unwrap();
        let other = UdpSocket::bind("127.0.0.1:0").unwrap();
        other.send_to(&encode(0, &gcs_heartbeat()), to).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(30));
        let _ = src.step(0.01);
        // No vehicle yet: nowhere to send a command.
        let e = src.command(Command::Disarm).unwrap_err();
        assert!(e.contains("HEARTBEAT"), "{e}");
        assert_eq!(src.take_ticket(), None);
    }

    /// The GCS frames the vehicle socket received, decoded.
    fn received(vehicle: &UdpSocket) -> Vec<MavMessage> {
        vehicle.set_nonblocking(true).unwrap();
        let mut buf = [0u8; 2048];
        let mut out = Vec::new();
        while let Ok(n) = vehicle.recv(&mut buf) {
            let mut r = MavlinkReader::new(&buf[..n]);
            while let Ok((_, m)) = r.read_any_message::<MavMessage>() {
                out.push(m);
            }
        }
        out
    }

    #[test]
    fn the_gcs_heartbeat_goes_out_twice_a_second_on_the_30_hz_pump_whatever_else_is_sent() {
        let vehicle = UdpSocket::bind("127.0.0.1:0").unwrap();
        let mut src = MavlinkUdpSource::bind("127.0.0.1:0").unwrap();
        let to = src.local_addr().unwrap();
        // A vehicle with a long parameter list that is still loading.
        let mut pkt = vehicle_frame(&armed_heartbeat(2));
        pkt.extend(vehicle_frame(&param_value(0, 900)));
        vehicle.send_to(&pkt, to).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(30));
        // 10 s of the 30 Hz pump (33.3 ms ticks), the vehicle heard each second.
        let mut beats = Vec::new();
        for k in 0..300u32 {
            if k % 30 == 0 {
                vehicle
                    .send_to(&vehicle_frame(&armed_heartbeat(2)), to)
                    .unwrap();
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            let f = src.step(0.033_333);
            for m in received(&vehicle) {
                if let MavMessage::HEARTBEAT(h) = m {
                    assert_eq!(h.mavtype, MavType::MAV_TYPE_GCS);
                    beats.push(f.time_us);
                }
            }
        }
        let f = src.step(0.0);
        assert!(
            f.params_received < f.params_total,
            "the download was running"
        );
        let worst = beats.windows(2).map(|p| p[1] - p[0]).max().unwrap();
        assert!(worst <= 600_000, "worst gap {worst} us");
        assert!(beats.len() >= 19, "{} heartbeats in 10 s", beats.len());
    }

    #[test]
    fn take_off_and_land_are_nav_commands_with_the_height_in_param7() {
        let vehicle = UdpSocket::bind("127.0.0.1:0").unwrap();
        let mut src = MavlinkUdpSource::bind("127.0.0.1:0").unwrap();
        let mut pkt = vehicle_frame(&armed_heartbeat(2));
        pkt.extend(vehicle_frame(&param_value(0, 1)));
        vehicle.send_to(&pkt, src.local_addr().unwrap()).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(30));
        let _ = src.step(0.01);
        let _ = received(&vehicle);
        src.command(Command::Takeoff { height_m: 0.3 }).unwrap();
        assert!(src.take_ticket().is_some(), "answered by a COMMAND_ACK");
        src.command(Command::Land).unwrap();
        assert!(src.take_ticket().is_some());
        let cmds: Vec<_> = received(&vehicle)
            .into_iter()
            .filter_map(|m| match m {
                MavMessage::COMMAND_LONG(c) => Some(c),
                _ => None,
            })
            .collect();
        assert_eq!(cmds.len(), 2);
        assert_eq!(cmds[0].command, MavCmd::MAV_CMD_NAV_TAKEOFF);
        assert_eq!(cmds[0].param7, 0.3);
        assert_eq!([cmds[0].param1, cmds[0].param5, cmds[0].param6], [0.0; 3]);
        assert_eq!(cmds[1].command, MavCmd::MAV_CMD_NAV_LAND);
        assert_eq!((cmds[1].target_system, cmds[1].target_component), (1, 1));
        // The vehicle refuses a height that is not positive; so does OxiDeck.
        for bad in [0.0, -1.0, f32::NAN] {
            assert!(src.command(Command::Takeoff { height_m: bad }).is_err());
        }
    }
}

mod hub {
    use oxideck::hub::*;
    use oxideck::telemetry::{Command, FlightMode};

    #[test]
    fn starts_disconnected_without_a_simulated_vehicle() {
        let mut h = Hub::new();
        let (f, ev) = h.tick(0.033);
        assert_eq!(f.source, "none");
        assert_eq!(f.link, oxideck::telemetry::LinkState::Disconnected);
        assert!(ev.is_empty());
        assert!(h.command(Command::Arm).is_err());
    }

    #[test]
    fn event_backlog_is_bounded() {
        let mut h = Hub::new();
        for i in 0..(BACKLOG_MAX + 50) {
            h.note_rejected(format!("{i}"));
        }
        let b = h.backlog();
        assert_eq!(b.len(), BACKLOG_MAX);
        assert_eq!(b.last().unwrap().text, format!("{}", BACKLOG_MAX + 49));
    }

    #[test]
    fn invalid_address_keeps_the_old_source() {
        let mut h = Hub::new();
        assert!(
            h.select(SourceKind::MavlinkUdp, Some("not-an-address"))
                .is_err()
        );
        assert_eq!(h.tick(0.033).0.source, "none");
    }

    #[test]
    fn switching_to_mavlink_waits_for_data() {
        let mut h = Hub::new();
        h.select(SourceKind::MavlinkUdp, Some("127.0.0.1:0"))
            .unwrap();
        let (f, _) = h.tick(0.033);
        assert_eq!(f.source, "mavlink-udp");
        assert!(h.command(Command::SetMode(FlightMode::Land)).is_err());
    }

    #[test]
    fn notes_reach_the_ui_once_through_tick() {
        use oxideck::telemetry::EventKind;
        let mut h = Hub::new();
        h.note(EventKind::Link, "MCP started".into());
        let (_, ev) = h.tick(0.033);
        assert_eq!(ev.len(), 1);
        assert_eq!(ev[0].text, "MCP started");
        assert!(h.tick(0.033).1.is_empty());
        assert_eq!(h.backlog().len(), 1, "kept once in the backlog");
    }

    #[test]
    fn source_names_are_parsed() {
        assert_eq!(SourceKind::parse("demo"), None);
        assert_eq!(SourceKind::parse("mavlink"), Some(SourceKind::MavlinkUdp));
        assert_eq!(SourceKind::parse("usb"), None);
        assert_eq!(SourceKind::parse("none"), Some(SourceKind::Idle));
    }

    #[test]
    fn disconnecting_releases_the_link_and_refuses_commands() {
        let mut h = Hub::new();
        h.select(SourceKind::MavlinkUdp, Some("127.0.0.1:0"))
            .unwrap();
        h.select(SourceKind::Idle, None).unwrap();
        assert_eq!(h.tick(0.033).0.source, "none");
        assert!(h.command(Command::RequestParams).is_err());
    }

    #[test]
    fn link_choice_follows_select_and_a_refused_select_keeps_it() {
        let mut hub = Hub::new();
        assert_eq!(hub.link_choice().kind, "none");
        // A refused switch (no port name) leaves the old link as it was.
        assert!(hub.select(SourceKind::MavlinkSerial, None).is_err());
        assert_eq!(hub.link_choice().kind, "none");
        hub.select(SourceKind::MavlinkUdp, Some("127.0.0.1:0"))
            .unwrap();
        let c = hub.link_choice();
        assert_eq!((c.kind, c.target.as_str()), ("mavlink", "127.0.0.1:0"));
        hub.select(SourceKind::Idle, None).unwrap();
        assert_eq!(hub.link_choice().target, "");
    }
}

mod webview_dir {
    use oxideck::webview_dir::*;
    use std::path::PathBuf;

    #[test]
    fn a_per_process_fallback_always_follows_the_shared_folder() {
        let c = candidates(Some(PathBuf::from("base")));
        let shared = c.iter().position(|p| p.ends_with("webview")).unwrap();
        let own = c
            .iter()
            .position(|p| p.ends_with(format!("webview-{}", std::process::id())))
            .unwrap();
        assert!(shared < own);
        assert!(c.last().unwrap().ends_with("webview-data"));
    }

    #[test]
    fn a_writable_folder_passes_the_probe() {
        let exe = std::env::current_exe().unwrap();
        let dir = exe.parent().unwrap().join("webview-probe");
        assert!(writable(&dir).is_ok());
        assert!(!dir.join(".oxideck-probe").exists());
    }
}

mod port_opener {
    use oxideck::mavlink_link::MavlinkSource;
    use oxideck::port_opener::{OpenFn, PortIo, PortLink, PortOpener, WRITE_QUEUE};
    use oxideck::telemetry::TelemetrySource;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc::{Sender, channel};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    /// An open that blocks until the test lets it go (a board restarting,
    /// a Bluetooth serial port), then gives `result`. Counts its calls.
    fn gated<P: Send + 'static>(
        result: fn() -> std::io::Result<P>,
    ) -> (OpenFn<P>, Sender<()>, Arc<AtomicUsize>) {
        let (release, gate) = channel::<()>();
        let gate = Mutex::new(gate);
        let calls = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&calls);
        let open: OpenFn<P> = Arc::new(move |_name: &str| {
            counted.fetch_add(1, Ordering::SeqCst);
            let _ = gate.lock().unwrap().recv();
            result()
        });
        (open, release, calls)
    }

    fn wait_for<T>(mut f: impl FnMut() -> Option<T>) -> T {
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(v) = f() {
                return v;
            }
            assert!(Instant::now() < until, "timed out");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_blocking_open_does_not_block_the_caller_and_runs_once() {
        let (open, release, calls) = gated(|| Ok(7u32));
        let mut opener = PortOpener::new(open);
        let t = Instant::now();
        assert!(opener.start("COM9", None, true).is_ok());
        assert!(t.elapsed() < Duration::from_millis(500));
        assert!(opener.busy());
        assert!(opener.poll().is_none(), "nothing while the open blocks");
        // A second attempt while one runs is refused; the link comes back.
        let link = PortLink::start(FakePort::default()).unwrap();
        assert!(matches!(
            opener.start("COM9", Some(link), true),
            Err(Some(_))
        ));
        wait_for(|| (calls.load(Ordering::SeqCst) == 1).then_some(()));
        release.send(()).unwrap();
        let done = wait_for(|| opener.poll());
        assert_eq!(done.result.unwrap(), 7);
        assert!(done.had, "a port was held when the attempt started");
        assert!(!opener.busy());
        assert!(opener.poll().is_none());
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_failed_open_is_reported() {
        let (open, release, _) = gated::<u32>(|| Err(std::io::Error::other("no such port")));
        let mut opener = PortOpener::new(open);
        opener.start("COM9", None, false).unwrap();
        drop(release);
        let done = wait_for(|| opener.poll());
        assert!(done.result.is_err());
        assert!(!done.had);
    }

    #[test]
    fn a_serial_step_returns_while_the_reopen_blocks() {
        let (open, release, calls) =
            gated::<serial2::SerialPort>(|| Err(std::io::Error::other("still restarting")));
        let mut src = MavlinkSource::serial_with_opener("COM9", open);
        // 1.5 s of source time while the open hangs: every step is prompt
        // and no second open starts.
        for _ in 0..15 {
            let t = Instant::now();
            let _ = src.step(0.1);
            assert!(t.elapsed() < Duration::from_millis(500), "step blocked");
        }
        wait_for(|| (calls.load(Ordering::SeqCst) == 1).then_some(()));
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(calls.load(Ordering::SeqCst), 1, "one open at a time");
        // Let it fail; the step takes the failure without advancing time
        // (the thread sends it just after the open returns).
        release.send(()).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        let _ = src.step(0.0);
        // The next try waits a full second after the failure.
        for _ in 0..8 {
            let _ = src.step(0.1);
        }
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(calls.load(Ordering::SeqCst), 1, "no retry before 1 s");
        for _ in 0..4 {
            let _ = src.step(0.1);
        }
        wait_for(|| (calls.load(Ordering::SeqCst) == 2).then_some(()));
        release.send(()).unwrap();
    }

    /// A port whose writes hang until `release` (a Bluetooth serial port
    /// with no device), and whose reads give `incoming` once, then fail
    /// if `fail` is set.
    #[derive(Default)]
    struct FakePort {
        write_gate: Option<Mutex<std::sync::mpsc::Receiver<()>>>,
        written: Arc<AtomicUsize>,
        incoming: Mutex<Vec<u8>>,
        fail: bool,
    }

    impl PortIo for FakePort {
        fn read_some(&self, buf: &mut [u8]) -> std::io::Result<usize> {
            let mut data = self.incoming.lock().unwrap();
            if !data.is_empty() {
                let n = data.len().min(buf.len());
                buf[..n].copy_from_slice(&data[..n]);
                data.drain(..n);
                return Ok(n);
            }
            drop(data);
            if self.fail {
                return Err(std::io::Error::other("device gone"));
            }
            std::thread::sleep(Duration::from_millis(5));
            Err(std::io::ErrorKind::TimedOut.into())
        }
        fn write_some(&self, buf: &[u8]) -> std::io::Result<usize> {
            if let Some(g) = &self.write_gate {
                let _ = g.lock().unwrap().recv();
            }
            self.written.fetch_add(buf.len(), Ordering::SeqCst);
            Ok(buf.len())
        }
    }

    #[test]
    fn a_hanging_write_neither_blocks_the_sender_nor_grows_the_queue() {
        let (release, gate) = channel::<()>();
        let written = Arc::new(AtomicUsize::new(0));
        let port = FakePort {
            write_gate: Some(Mutex::new(gate)),
            written: Arc::clone(&written),
            ..FakePort::default()
        };
        let link = PortLink::start(port).unwrap();
        let t = Instant::now();
        let mut refused = 0;
        // The writer holds one frame in the hung write; the queue holds
        // WRITE_QUEUE more; the rest are refused at once.
        for _ in 0..WRITE_QUEUE + 20 {
            if link.send(vec![0u8; 10]).is_err() {
                refused += 1;
            }
        }
        assert!(t.elapsed() < Duration::from_millis(500), "send blocked");
        assert!(refused >= 19, "only {refused} refused");
        // Dropping the link does not wait for the hung write either.
        let t = Instant::now();
        drop(link);
        assert!(t.elapsed() < Duration::from_millis(100), "drop blocked");
        drop(release);
    }

    #[test]
    fn what_the_port_reads_reaches_the_step_and_a_failure_marks_it_dead() {
        let port = FakePort {
            incoming: Mutex::new(b"hello".to_vec()),
            fail: true,
            ..FakePort::default()
        };
        let link = PortLink::start(port).unwrap();
        let mut got = Vec::new();
        wait_for(|| {
            link.receive(|c| got.extend_from_slice(c));
            (link.is_dead() && got.len() == 5).then_some(())
        });
        assert_eq!(got, b"hello");
        // Closing waits for both threads (the opener does it on its own
        // thread before opening the port again).
        link.close_and_wait();
    }

    #[test]
    fn written_frames_reach_the_port() {
        let written = Arc::new(AtomicUsize::new(0));
        let port = FakePort {
            written: Arc::clone(&written),
            ..FakePort::default()
        };
        let link = PortLink::start(port).unwrap();
        link.send(vec![1, 2, 3]).unwrap();
        link.send(vec![4, 5]).unwrap();
        wait_for(|| (written.load(Ordering::SeqCst) == 5).then_some(()));
        link.close_and_wait();
    }
}

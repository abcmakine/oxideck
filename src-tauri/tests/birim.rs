// SPDX-License-Identifier: GPL-3.0-or-later
//! GCS birim testleri.
//!
//! Testler kütüphane içinde değil burada durur: Tauri'ye bağlanan her test
//! ikilisi Common-Controls v6 manifestini taşımalıdır ve Cargo bunu
//! (`rustc-link-arg-tests`) yalnızca `tests/` hedeflerine verebilir.

mod telemetry {
    use oxideck::telemetry::*;

    #[test]
    fn mod_adlari_gidis_donus_tutarli() {
        for m in [
            FlightMode::Stabilize,
            FlightMode::AltHold,
            FlightMode::PositionHold,
            FlightMode::Land,
        ] {
            let json = serde_json::to_string(&m).unwrap();
            let ad = json.trim_matches('"');
            assert_eq!(FlightMode::parse(ad), Some(m));
        }
    }

    #[test]
    fn bilinmeyen_mod_adi_kabul_edilmez() {
        assert_eq!(FlightMode::parse("Acro"), None);
        assert_eq!(FlightMode::parse(""), None);
    }

    #[test]
    fn irtifa_ned_asagi_ekseninin_tersidir() {
        let mut f = TelemetryFrame::grounded("test");
        f.pos_ned_m[2] = -5.0;
        f.vel_ned_mps[2] = 1.5;
        assert_eq!(f.altitude_m(), 5.0);
        assert_eq!(f.climb_rate_mps(), -1.5);
    }

    #[test]
    fn kare_on_yuzun_bekledigi_alan_adlariyla_serilesir() {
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
        ] {
            assert!(v.get(alan).is_some(), "eksik alan: {alan}");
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
    fn datagramdaki_birden_fazla_ileti_kareye_islenir() {
        let mut bytes = vehicle_frame(&armed_heartbeat(3));
        bytes.extend(vehicle_frame(&MavMessage::ATTITUDE(ATTITUDE_DATA {
            roll: 0.1,
            pitch: -0.2,
            yaw: 1.5,
            ..ATTITUDE_DATA::DEFAULT
        })));
        bytes.extend(vehicle_frame(&MavMessage::GLOBAL_POSITION_INT(
            GLOBAL_POSITION_INT_DATA {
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
    fn bozuk_bayt_paniklemez_ve_sonraki_ileti_okunur() {
        let mut bytes = vec![0xFD, 0x00, 0x13, 0x37, 0xFF, 0x42];
        bytes.extend(vehicle_frame(&armed_heartbeat(2)));
        let mut s = MavlinkState::new();
        assert_eq!(s.apply_datagram(0, &bytes), 1);
        assert!(s.frame().armed);
        let mut s2 = MavlinkState::new();
        assert_eq!(s2.apply_datagram(0, &[0u8; 300]), 0);
    }

    #[test]
    fn baska_gcs_heartbeati_arac_sanilmaz() {
        let mut s = MavlinkState::new();
        let bytes = vehicle_frame(&gcs_heartbeat());
        s.apply_datagram(0, &bytes);
        assert_eq!(s.target(), None);
        assert_eq!(s.link_state(0), LinkState::Waiting);
    }

    #[test]
    fn veri_kesilince_baglanti_bekleniyor_olur() {
        let mut s = MavlinkState::new();
        s.apply_datagram(1_000, &vehicle_frame(&armed_heartbeat(2)));
        assert_eq!(s.link_state(1_000 + LINK_TIMEOUT_US), LinkState::Connected);
        assert_eq!(s.link_state(1_001 + LINK_TIMEOUT_US), LinkState::Waiting);
    }

    #[test]
    fn arm_komutu_dogru_command_long_uretir() {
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
    fn udp_geri_dongude_veri_alinir_ve_arm_komutu_araca_gider() {
        let mut src = MavlinkUdpSource::bind("127.0.0.1:0").unwrap();
        let gcs_addr = src.local_addr().unwrap();
        let vehicle = UdpSocket::bind("127.0.0.1:0").unwrap();
        vehicle
            .set_read_timeout(Some(std::time::Duration::from_secs(2)))
            .unwrap();
        // Komut verisi gelmeden reddedilir.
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
        // Araç tarafı: GCS heartbeat'i ve COMMAND_LONG gelir (sıra önemsiz).
        let mut got_cmd = false;
        let mut buf = [0u8; 512];
        for _ in 0..3 {
            let Ok((n, _)) = vehicle.recv_from(&mut buf) else {
                break;
            };
            let mut r = MavlinkReader::new(&buf[..n]);
            if let Ok((_, MavMessage::COMMAND_LONG(c))) = r.read_any_message::<MavMessage>() {
                assert_eq!(c.param1, 0.0);
                got_cmd = true;
                break;
            }
        }
        assert!(got_cmd, "disarm komutu araca ulaşmadı");
    }

    #[test]
    fn mode_numbers_follow_the_oxipilot_contract() {
        assert_eq!(mode_from_custom(7), Some(FlightMode::Land));
        assert_eq!(mode_from_custom(4), Some(FlightMode::PositionHold));
        assert_eq!(mode_from_custom(0), None);
        assert_eq!(mode_from_custom(42), None);
        for m in [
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
    fn olay_gecmisi_sinirlidir() {
        let mut h = Hub::new();
        for i in 0..(BACKLOG_MAX + 50) {
            h.note_rejected(format!("{i}"));
        }
        let b = h.backlog();
        assert_eq!(b.len(), BACKLOG_MAX);
        assert_eq!(b.last().unwrap().text, format!("{}", BACKLOG_MAX + 49));
    }

    #[test]
    fn gecersiz_adres_eski_kaynagi_korur() {
        let mut h = Hub::new();
        assert!(
            h.select(SourceKind::MavlinkUdp, Some("bu-bir-adres-degil"))
                .is_err()
        );
        assert_eq!(h.tick(0.033).0.source, "none");
    }

    #[test]
    fn mavlink_kaynagina_gecilir_ve_veri_bekler() {
        let mut h = Hub::new();
        h.select(SourceKind::MavlinkUdp, Some("127.0.0.1:0"))
            .unwrap();
        let (f, _) = h.tick(0.033);
        assert_eq!(f.source, "mavlink-udp");
        assert!(h.command(Command::SetMode(FlightMode::Land)).is_err());
    }

    #[test]
    fn kaynak_adlari_cozulur() {
        assert_eq!(SourceKind::parse("demo"), None);
        assert_eq!(SourceKind::parse("mavlink"), Some(SourceKind::MavlinkUdp));
        assert_eq!(SourceKind::parse("seri"), None);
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
}

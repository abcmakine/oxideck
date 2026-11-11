// SPDX-License-Identifier: Apache-2.0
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
        let f = TelemetryFrame::grounded("demo");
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

mod demo {
    use oxideck::demo::*;
    use oxideck::telemetry::*;

    const DT: f32 = 1.0 / 30.0;

    fn run(src: &mut DemoSource, seconds: f32) -> Vec<TelemetryFrame> {
        let n = (seconds / DT) as usize;
        (0..n).map(|_| src.step(DT)).collect()
    }

    fn no_rc_loss() -> DemoConfig {
        DemoConfig {
            auto_cycle: true,
            simulate_rc_loss: false,
        }
    }

    #[test]
    fn otomatik_dongu_kalkar_5_m_tutar_ve_iner() {
        let mut s = DemoSource::new(no_rc_loss());
        let frames = run(&mut s, 40.0);
        let max_alt = frames
            .iter()
            .map(|f| f.altitude_m())
            .fold(0.0_f32, f32::max);
        assert!((max_alt - HOLD_ALT_M).abs() < 0.2, "tepe irtifa {max_alt}");
        assert!(frames.iter().any(|f| f.phase == FlightPhase::Hold));
        // Döngü sonunda yere inip disarm olur.
        assert!(frames.iter().any(|f| f.phase == FlightPhase::Landed));
        let landed_idle = frames
            .iter()
            .skip_while(|f| f.phase != FlightPhase::Landed)
            .any(|f| !f.armed && f.phase == FlightPhase::Idle);
        assert!(landed_idle, "iniş sonrası otomatik disarm olmadı");
    }

    #[test]
    fn irtifa_hicbir_zaman_yerin_altina_inmez_ve_sonludur() {
        let mut s = DemoSource::new(DemoConfig::default());
        for f in run(&mut s, 120.0) {
            assert!(f.altitude_m() >= 0.0);
            assert!(f.roll_rad.is_finite() && f.pitch_rad.is_finite());
            assert!(f.roll_rad.abs() < 0.5 && f.pitch_rad.abs() < 0.5);
        }
    }

    #[test]
    fn rc_kaybi_failsafe_inisi_tetikler_ve_olay_yazar() {
        let mut s = DemoSource::new(DemoConfig::default());
        let mut saw_land = false;
        let mut events = Vec::new();
        for _ in 0..(30.0 / DT) as usize {
            let f = s.step(DT);
            events.extend(s.drain_events());
            if !f.rc_ok {
                saw_land |= f.mode == FlightMode::Land;
            }
        }
        assert!(saw_land, "RC kaybında mod iniş olmadı");
        assert!(events.iter().any(|e| e.kind == EventKind::Failsafe));
        assert!(
            events
                .iter()
                .any(|e| e.kind == EventKind::Rc && e.text.contains("geri"))
        );
    }

    #[test]
    fn havada_disarm_reddedilir() {
        let mut s = DemoSource::new(no_rc_loss());
        run(&mut s, AUTO_REARM_S + SPOOL_S + 4.0);
        assert!(s.step(DT).altitude_m() > 1.0);
        assert!(s.command(Command::Disarm).is_err());
        assert!(s.step(DT).armed);
        assert!(
            s.drain_events()
                .iter()
                .any(|e| e.kind == EventKind::Rejected)
        );
    }

    #[test]
    fn land_komutu_tutmayi_keser_ve_arac_iner() {
        let mut s = DemoSource::new(no_rc_loss());
        run(&mut s, AUTO_REARM_S + SPOOL_S + 7.0);
        assert_eq!(s.phase(), FlightPhase::Hold);
        s.command(Command::SetMode(FlightMode::Land)).unwrap();
        let frames = run(&mut s, 15.0);
        assert!(frames.iter().any(|f| f.phase == FlightPhase::Landed));
    }

    #[test]
    fn yerde_disarm_otomatik_donguyu_durdurur() {
        let mut s = DemoSource::new(no_rc_loss());
        run(&mut s, AUTO_REARM_S + 0.2);
        assert!(s.step(DT).armed);
        s.command(Command::Disarm).unwrap();
        let frames = run(&mut s, 20.0);
        assert!(frames.iter().all(|f| !f.armed));
        // Elle arm yeniden başlatır.
        s.command(Command::Arm).unwrap();
        assert!(s.step(DT).armed);
    }

    #[test]
    fn nan_veya_negatif_adim_zamani_ilerletmez() {
        let mut s = DemoSource::new(no_rc_loss());
        let a = s.step(DT).time_us;
        assert_eq!(s.step(f32::NAN).time_us, a);
        assert_eq!(s.step(-1.0).time_us, a);
    }

    #[test]
    fn ayni_girdi_ayni_ciktiyi_uretir() {
        let mut a = DemoSource::new(DemoConfig::default());
        let mut b = DemoSource::new(DemoConfig::default());
        assert_eq!(run(&mut a, 25.0), run(&mut b, 25.0));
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
    fn demo_ile_baslar_ve_olay_gecmisi_tutar() {
        let mut h = Hub::new();
        let (f, ev) = h.tick(0.033);
        assert_eq!(f.source, "demo");
        assert!(!ev.is_empty());
        assert_eq!(h.backlog().len(), ev.len());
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
        assert_eq!(h.tick(0.033).0.source, "demo");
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
        assert_eq!(SourceKind::parse("demo"), Some(SourceKind::Demo));
        assert_eq!(SourceKind::parse("mavlink"), Some(SourceKind::MavlinkUdp));
        assert_eq!(SourceKind::parse("seri"), None);
    }
}

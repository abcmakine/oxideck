// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests of the pre-flight checklist (`preflight`) and of the vehicle log
//! download (`vehicle_logs`), the latter against a fake vehicle that drops
//! and reorders what it sends.

mod preflight {
    use oxideck::preflight::*;
    use std::collections::BTreeMap;

    const S: u64 = 1_000_000;

    /// Parameters of a vehicle set up well: AETR sticks, arm on 5, mode on
    /// 6, no return or kill switch, quad X with the board's outputs, a
    /// calibrated accelerometer.
    fn good_params() -> BTreeMap<String, f32> {
        let mut p = BTreeMap::new();
        for (n, v) in [
            ("RC_MAP_ROLL", 1.0),
            ("RC_MAP_PITCH", 2.0),
            ("RC_MAP_THR", 3.0),
            ("RC_MAP_YAW", 4.0),
            ("RC_ARM_CH", 5.0),
            ("RC_MODE_CH", 6.0),
            ("RC_RTL_CH", 0.0),
            ("RC_KILL_CH", 0.0),
            ("FRAME_TYPE", 0.0),
            ("ACC_OFF_X", 0.02),
            ("ACC_OFF_Y", -0.01),
            ("ACC_OFF_Z", 0.05),
            ("ACC_SCALE_X", 1.001),
            ("ACC_SCALE_Y", 0.998),
            ("ACC_SCALE_Z", 1.002),
        ] {
            p.insert(n.to_string(), v);
        }
        for k in 1..=8 {
            p.insert(format!("OUT{k}_FUNC"), -1.0);
        }
        p
    }

    /// Sticks centred, throttle at the bottom, switches low.
    fn rc_low() -> [u16; 16] {
        let mut c = [1500u16; 16];
        c[2] = 1000; // throttle
        c[4] = 1000; // arm switch
        c[5] = 1000; // mode switch
        c
    }

    /// The rotating lines and streams of the board firmware over USB, all
    /// good, at time `t` (before and after B7a alike).
    fn feed_board(pf: &mut Preflight, t: u64) {
        pf.status(t, "Oxipilot ready, reset: power-on");
        pf.status(t, "firmware crc ok");
        pf.status(t, "params: loaded from flash");
        pf.status(t, "load 1s avg 20% max 23%, arm limit 80%");
        pf.rc(t, rc_low(), 16, 254);
        pf.attitude(t, 0.01, -0.02);
    }

    /// The SYS_STATUS of the board firmware (B7a) on a vehicle that would
    /// arm: IMU, RC, attitude estimate, battery and pre-arm bits present,
    /// enabled and healthy.
    fn feed_sys_status(pf: &mut Preflight, t: u64) {
        let bits = B7A_BITS;
        pf.sys_status(t, bits, bits, bits, 16_200, -1);
    }

    /// The bits the firmware sets on a board with an IMU, a receiver (or
    /// ground-station sticks) and a battery reading.
    const B7A_BITS: u32 = SENSOR_GYRO
        | SENSOR_ACCEL
        | SENSOR_RC_RECEIVER
        | SENSOR_AHRS
        | SENSOR_BATTERY
        | SENSOR_PREARM;

    fn view(now_us: u64, params: Option<&BTreeMap<String, f32>>) -> VehicleView<'_> {
        VehicleView {
            now_us,
            linked: true,
            gcs_log: true,
            critical: false,
            params,
            params_progress: params.map_or((0, 0), |p| {
                let n = u16::try_from(p.len()).unwrap();
                (n, n)
            }),
        }
    }

    fn state(c: &Checklist, id: &str) -> CheckState {
        c.item(id).unwrap_or_else(|| panic!("no item {id}")).state
    }

    fn reason<'a>(c: &'a Checklist, id: &str) -> &'a str {
        &c.item(id).unwrap().reason
    }

    #[test]
    fn without_a_source_nothing_is_ready_and_vehicle_items_are_unknown() {
        let c = Checklist::disconnected();
        assert!(!c.ready);
        assert_eq!(c.state, CheckState::NotReady);
        assert_eq!(state(&c, "link"), CheckState::NotReady);
        for i in &c.items {
            if i.id != "link" && i.id != "gcs_log" {
                assert_eq!(i.state, CheckState::Unknown, "{}", i.id);
                assert_eq!(i.reason, "no link");
            }
        }
        // The ids the card and the docs name, in display order.
        let ids: Vec<&str> = c.items.iter().map(|i| i.id).collect();
        assert_eq!(
            ids,
            [
                "link",
                "gcs_log",
                "params",
                "boot",
                "firmware",
                "param_store",
                "load",
                "calibration",
                "rc",
                "switches",
                "throttle",
                "level",
                "outputs",
                "estimator",
                "compliance",
                "battery",
                "vehicle"
            ]
        );
    }

    #[test]
    fn a_vehicle_that_reports_only_heartbeat_and_parameters_is_never_ready() {
        // What the Oxipilot SITL sends: no STATUSTEXT, no RC_CHANNELS, no
        // SYS_STATUS.
        let p = good_params();
        let pf = Preflight::new();
        let c = pf.evaluate(&view(5 * S, Some(&p)));
        assert!(!c.ready);
        assert_eq!(c.state, CheckState::Unknown);
        assert_eq!(state(&c, "link"), CheckState::Ready);
        assert_eq!(state(&c, "params"), CheckState::Ready);
        assert_eq!(state(&c, "calibration"), CheckState::Ready);
        assert_eq!(state(&c, "outputs"), CheckState::Ready);
        for id in [
            "boot",
            "firmware",
            "param_store",
            "load",
            "rc",
            "switches",
            "throttle",
            "level",
            "estimator",
            "compliance",
            "battery",
            "vehicle",
        ] {
            assert_eq!(state(&c, id), CheckState::Unknown, "{id}");
        }
    }

    #[test]
    fn firmware_without_sys_status_all_good_is_still_not_confirmed() {
        // Everything the GEPRC firmware sent before B7a, all good: the
        // estimator, compliance, battery and the vehicle's own summary are
        // not reported, so the card cannot go green.
        let p = good_params();
        let mut pf = Preflight::new();
        feed_board(&mut pf, 10 * S);
        let c = pf.evaluate(&view(10 * S, Some(&p)));
        for id in [
            "link",
            "gcs_log",
            "params",
            "boot",
            "firmware",
            "param_store",
            "load",
            "calibration",
            "rc",
            "switches",
            "throttle",
            "level",
            "outputs",
        ] {
            assert_eq!(state(&c, id), CheckState::Ready, "{id}: {}", reason(&c, id));
        }
        for id in ["estimator", "compliance", "battery", "vehicle"] {
            assert_eq!(state(&c, id), CheckState::Unknown, "{id}");
        }
        assert!(!c.ready);
        assert_eq!(c.state, CheckState::Unknown);
    }

    #[test]
    fn with_the_firmwares_sys_status_bits_a_good_vehicle_goes_green() {
        let p = good_params();
        let mut pf = Preflight::new();
        feed_board(&mut pf, 10 * S);
        feed_sys_status(&mut pf, 10 * S);
        let c = pf.evaluate(&view(10 * S, Some(&p)));
        let bad: Vec<_> = c
            .items
            .iter()
            .filter(|i| i.state != CheckState::Ready)
            .map(|i| (i.id, i.reason.clone()))
            .collect();
        assert!(bad.is_empty(), "{bad:?}");
        assert!(c.ready);
        assert_eq!(c.state, CheckState::Ready);
    }

    #[test]
    fn stale_status_lines_are_unknown_not_ready() {
        let p = good_params();
        let mut pf = Preflight::new();
        feed_board(&mut pf, 10 * S);
        feed_sys_status(&mut pf, 10 * S);
        // Lines are fresh within the 45 s window...
        let t = 10 * S + STATUS_LINE_FRESH_US;
        pf.rc(t, rc_low(), 16, 254);
        pf.attitude(t, 0.0, 0.0);
        feed_sys_status(&mut pf, t);
        let c = pf.evaluate(&view(t, Some(&p)));
        assert_eq!(state(&c, "boot"), CheckState::Ready);
        // ...and unknown after it, while RC and SYS_STATUS keep coming.
        let t = t + S;
        pf.rc(t, rc_low(), 16, 254);
        pf.attitude(t, 0.0, 0.0);
        feed_sys_status(&mut pf, t);
        let c = pf.evaluate(&view(t, Some(&p)));
        for id in ["boot", "firmware", "param_store", "load"] {
            assert_eq!(state(&c, id), CheckState::Unknown, "{id}");
            assert!(reason(&c, id).contains("not seen for"), "{id}");
        }
        assert!(!c.ready);
    }

    #[test]
    fn stale_rc_attitude_and_sys_status_are_unknown() {
        let p = good_params();
        let mut pf = Preflight::new();
        feed_board(&mut pf, 10 * S);
        let c = pf.evaluate(&view(10 * S + STREAM_FRESH_US + 1, Some(&p)));
        for id in ["rc", "switches", "throttle", "level"] {
            assert_eq!(state(&c, id), CheckState::Unknown, "{id}");
        }
        // With a fresh SYS_STATUS the RC items fall back on the vehicle's
        // own bits; the attitude has no such fallback.
        feed_sys_status(&mut pf, 10 * S);
        let c = pf.evaluate(&view(10 * S + STREAM_FRESH_US + 1, Some(&p)));
        for id in ["rc", "switches", "throttle"] {
            assert_eq!(state(&c, id), CheckState::Ready, "{id}");
        }
        assert_eq!(state(&c, "level"), CheckState::Unknown);
        assert_eq!(state(&c, "battery"), CheckState::Ready);
        let c = pf.evaluate(&view(10 * S + SYS_STATUS_FRESH_US + 1, Some(&p)));
        for id in ["battery", "vehicle", "estimator", "compliance"] {
            assert_eq!(state(&c, id), CheckState::Unknown, "{id}");
        }
        assert!(!c.ready);
    }

    #[test]
    fn link_loss_makes_every_vehicle_item_unknown_and_clear_forgets() {
        let p = good_params();
        let mut pf = Preflight::new();
        feed_board(&mut pf, 10 * S);
        feed_sys_status(&mut pf, 10 * S);
        let mut v = view(10 * S, Some(&p));
        v.linked = false;
        let c = pf.evaluate(&v);
        assert_eq!(state(&c, "link"), CheckState::NotReady);
        assert_eq!(state(&c, "battery"), CheckState::Unknown);
        assert!(!c.ready);
        // The source clears the tracker on link loss: back with a link but
        // nothing new, nothing is known.
        pf.clear();
        let c = pf.evaluate(&view(10 * S, Some(&p)));
        assert_eq!(state(&c, "boot"), CheckState::Unknown);
        assert_eq!(state(&c, "rc"), CheckState::Unknown);
    }

    #[test]
    fn parameters_still_loading_hold_the_parameter_items() {
        let mut pf = Preflight::new();
        feed_board(&mut pf, S);
        let mut v = view(S, None);
        v.params_progress = (12, 64);
        let c = pf.evaluate(&v);
        assert_eq!(state(&c, "params"), CheckState::NotReady);
        assert!(reason(&c, "params").contains("12/64"));
        for id in ["calibration", "switches", "throttle", "outputs"] {
            assert_eq!(state(&c, id), CheckState::Unknown, "{id}");
        }
    }

    #[test]
    fn an_unexpected_reset_or_a_critical_heartbeat_is_not_ready() {
        let p = good_params();
        let mut pf = Preflight::new();
        feed_board(&mut pf, S);
        pf.status(S, "Oxipilot ready, reset: WATCHDOG");
        let c = pf.evaluate(&view(S, Some(&p)));
        assert_eq!(state(&c, "boot"), CheckState::NotReady);
        assert!(reason(&c, "boot").contains("WATCHDOG"));

        pf.status(S, "Oxipilot ready, reset: power-on");
        let mut v = view(S, Some(&p));
        v.critical = true;
        assert_eq!(state(&pf.evaluate(&v), "boot"), CheckState::NotReady);

        pf.status(S, "imu did not answer (WHO_AM_I)");
        assert_eq!(
            state(&pf.evaluate(&view(S, Some(&p))), "boot"),
            CheckState::NotReady
        );
        // No crystal: a warning, but this boot line has no reset cause.
        pf.status(S, "board image has no crystal; USB clock inexact");
        assert_eq!(
            state(&pf.evaluate(&view(S, Some(&p))), "boot"),
            CheckState::Unknown
        );
    }

    #[test]
    fn firmware_and_parameter_store_faults_are_not_ready() {
        let p = good_params();
        let mut pf = Preflight::new();
        feed_board(&mut pf, S);
        pf.status(S, "FIRMWARE CRC MISMATCH: reflash");
        pf.status(S, "params: stored table corrupt, defaults");
        let c = pf.evaluate(&view(S, Some(&p)));
        assert_eq!(state(&c, "firmware"), CheckState::NotReady);
        assert_eq!(state(&c, "param_store"), CheckState::NotReady);
        pf.status(S, "firmware not stamped (dev build)");
        pf.status(S, "params: defaults (nothing stored)");
        let c = pf.evaluate(&view(S, Some(&p)));
        assert_eq!(state(&c, "firmware"), CheckState::Ready);
        assert_eq!(state(&c, "param_store"), CheckState::Ready);
    }

    #[test]
    fn the_load_rule_follows_the_vehicles_own_limit() {
        let p = good_params();
        let mut pf = Preflight::new();
        feed_board(&mut pf, S);
        pf.status(S, "load 1s avg 80% max 85%, arm limit 80%");
        assert_eq!(
            state(&pf.evaluate(&view(S, Some(&p))), "load"),
            CheckState::NotReady
        );
        pf.status(S, "load 1s avg -, arm limit 80%");
        assert_eq!(
            state(&pf.evaluate(&view(S, Some(&p))), "load"),
            CheckState::Unknown
        );
    }

    #[test]
    fn an_uncalibrated_accelerometer_is_not_ready() {
        let mut p = good_params();
        for (n, v) in [
            ("ACC_OFF_X", 0.0),
            ("ACC_OFF_Y", 0.0),
            ("ACC_OFF_Z", 0.0),
            ("ACC_SCALE_X", 1.0),
            ("ACC_SCALE_Y", 1.0),
            ("ACC_SCALE_Z", 1.0),
        ] {
            p.insert(n.into(), v);
        }
        let c = Preflight::new().evaluate(&view(S, Some(&p)));
        assert_eq!(state(&c, "calibration"), CheckState::NotReady);
        p.remove("ACC_SCALE_Z");
        let c = Preflight::new().evaluate(&view(S, Some(&p)));
        assert_eq!(state(&c, "calibration"), CheckState::Unknown);
    }

    #[test]
    fn rc_without_receiver_frames_is_not_ready() {
        let p = good_params();
        let mut pf = Preflight::new();
        feed_board(&mut pf, S);
        pf.rc(S, [u16::MAX; 16], 0, 255);
        let c = pf.evaluate(&view(S, Some(&p)));
        assert_eq!(state(&c, "rc"), CheckState::NotReady);
        // Switch positions and the throttle cannot be known without RC.
        assert_eq!(state(&c, "switches"), CheckState::Unknown);
        assert_eq!(state(&c, "throttle"), CheckState::Unknown);
    }

    #[test]
    fn no_rc_is_ready_when_the_vehicle_does_not_need_it() {
        let mut p = good_params();
        p.insert("RC_NEED".into(), 0.0);
        let mut pf = Preflight::new();
        pf.status(S, "Oxipilot ready, reset: power-on");
        pf.attitude(S, 0.0, 0.01);
        // Over the radio: no RC_CHANNELS, the SYS_STATUS RC bit unhealthy.
        let no_rc = B7A_BITS & !SENSOR_RC_RECEIVER;
        pf.sys_status(S, B7A_BITS, B7A_BITS, no_rc, 16_200, -1);
        let c = pf.evaluate(&view(S, Some(&p)));
        assert_eq!(state(&c, "rc"), CheckState::Ready);
        assert!(
            reason(&c, "rc").contains("RC_NEED 0"),
            "{}",
            reason(&c, "rc")
        );
        // RC_NEED 1 (or missing): the same report is not ready.
        p.insert("RC_NEED".into(), 1.0);
        let c = pf.evaluate(&view(S, Some(&p)));
        assert_eq!(state(&c, "rc"), CheckState::NotReady);
    }

    #[test]
    fn switch_problems_are_not_ready() {
        let mut p = good_params();
        let mut pf = Preflight::new();
        feed_board(&mut pf, S);
        // Two functions on one channel.
        p.insert("RC_KILL_CH".into(), 5.0);
        let c = pf.evaluate(&view(S, Some(&p)));
        assert_eq!(state(&c, "switches"), CheckState::NotReady);
        assert!(reason(&c, "switches").contains("share channel 5"));
        // Kill switch on its own channel, high.
        p.insert("RC_KILL_CH".into(), 8.0);
        let mut ch = rc_low();
        ch[7] = 2000;
        pf.rc(S, ch, 16, 254);
        let c = pf.evaluate(&view(S, Some(&p)));
        assert_eq!(state(&c, "switches"), CheckState::NotReady);
        assert!(reason(&c, "switches").contains("kill switch is on"));
        // Kill low, arm switch high.
        ch[7] = 1000;
        ch[4] = 2000;
        pf.rc(S, ch, 16, 254);
        let c = pf.evaluate(&view(S, Some(&p)));
        assert_eq!(state(&c, "switches"), CheckState::NotReady);
        assert!(reason(&c, "switches").contains("arm switch is high"));
        // A switch channel the receiver does not deliver is not "off".
        ch[4] = 1000;
        pf.rc(S, ch, 6, 254);
        let c = pf.evaluate(&view(S, Some(&p)));
        assert_eq!(state(&c, "switches"), CheckState::Unknown);
    }

    #[test]
    fn throttle_must_be_under_the_cores_idle_limit() {
        let p = good_params();
        let mut pf = Preflight::new();
        feed_board(&mut pf, S);
        let mut ch = rc_low();
        ch[2] = 1049;
        pf.rc(S, ch, 16, 254);
        assert_eq!(
            state(&pf.evaluate(&view(S, Some(&p))), "throttle"),
            CheckState::Ready
        );
        ch[2] = 1050;
        pf.rc(S, ch, 16, 254);
        assert_eq!(
            state(&pf.evaluate(&view(S, Some(&p))), "throttle"),
            CheckState::NotReady
        );
    }

    #[test]
    fn a_tilted_vehicle_is_not_ready_and_nan_attitude_is_unknown() {
        let p = good_params();
        let mut pf = Preflight::new();
        feed_board(&mut pf, S);
        pf.attitude(S, 0.6, 0.0); // 34 deg
        assert_eq!(
            state(&pf.evaluate(&view(S, Some(&p))), "level"),
            CheckState::NotReady
        );
        pf.attitude(S, f32::NAN, 0.0);
        assert_eq!(
            state(&pf.evaluate(&view(S, Some(&p))), "level"),
            CheckState::Unknown
        );
    }

    #[test]
    fn motor_outputs_need_exactly_one_output_per_motor() {
        let mut p = good_params();
        // OUT1 takes motor 1, which OUT2 already drives by default (quad X
        // default: output 2 -> motor 1); motor 4 is left without one.
        p.insert("OUT1_FUNC".into(), 1.0);
        let c = Preflight::new().evaluate(&view(S, Some(&p)));
        assert_eq!(state(&c, "outputs"), CheckState::NotReady);
        assert!(reason(&c, "outputs").contains("front right"));
        p.insert("OUT1_FUNC".into(), 9.0);
        let c = Preflight::new().evaluate(&view(S, Some(&p)));
        assert_eq!(state(&c, "outputs"), CheckState::NotReady);
        p.insert("OUT1_FUNC".into(), -1.0);
        p.remove("OUT8_FUNC");
        let c = Preflight::new().evaluate(&view(S, Some(&p)));
        assert_eq!(state(&c, "outputs"), CheckState::Unknown);
        // A hexa with outputs 1..6 by default is fine.
        let mut p = good_params();
        p.insert("FRAME_TYPE".into(), 2.0);
        let c = Preflight::new().evaluate(&view(S, Some(&p)));
        assert_eq!(state(&c, "outputs"), CheckState::Ready);
    }

    #[test]
    fn battery_voltage_alone_is_never_ready() {
        let p = good_params();
        let mut pf = Preflight::new();
        feed_board(&mut pf, S);
        // Voltage, but no battery bit: no judgement from the vehicle.
        pf.sys_status(S, 0, 0, 0, 16_100, -1);
        let c = pf.evaluate(&view(S, Some(&p)));
        assert_eq!(state(&c, "battery"), CheckState::Unknown);
        assert!(reason(&c, "battery").contains("16.10 V"));
        // Present and unhealthy.
        pf.sys_status(S, SENSOR_BATTERY, SENSOR_BATTERY, 0, 13_900, 5);
        let c = pf.evaluate(&view(S, Some(&p)));
        assert_eq!(state(&c, "battery"), CheckState::NotReady);
        // Present, healthy.
        pf.sys_status(
            S,
            SENSOR_BATTERY,
            SENSOR_BATTERY,
            SENSOR_BATTERY,
            16_100,
            -1,
        );
        let c = pf.evaluate(&view(S, Some(&p)));
        assert_eq!(state(&c, "battery"), CheckState::Ready);
    }

    #[test]
    fn the_ahrs_bit_decides_the_estimator_before_the_pre_arm_bit() {
        let p = good_params();
        let mut pf = Preflight::new();
        let all = SENSOR_AHRS | SENSOR_PREARM;
        pf.sys_status(S, all, all, SENSOR_PREARM, u16::MAX, -1);
        let c = pf.evaluate(&view(S, Some(&p)));
        assert_eq!(state(&c, "estimator"), CheckState::NotReady);
        pf.sys_status(S, SENSOR_PREARM, SENSOR_PREARM, 0, u16::MAX, -1);
        let c = pf.evaluate(&view(S, Some(&p)));
        assert_eq!(state(&c, "vehicle"), CheckState::NotReady);
        assert_eq!(state(&c, "estimator"), CheckState::Unknown);
    }

    #[test]
    fn an_arm_refusal_marks_its_item_for_a_while() {
        let p = good_params();
        let mut pf = Preflight::new();
        feed_board(&mut pf, S);
        feed_sys_status(&mut pf, S);
        pf.status(S, "arm refused: estimator not ready");
        let c = pf.evaluate(&view(S + 2 * S, Some(&p)));
        assert_eq!(state(&c, "estimator"), CheckState::NotReady);
        assert!(reason(&c, "estimator").contains("estimator not ready"));
        assert_eq!(state(&c, "vehicle"), CheckState::NotReady);
        assert!(!c.ready);
        // After the hold the live data decides again.
        let t = S + REFUSAL_HOLD_US + 1;
        feed_board(&mut pf, t);
        feed_sys_status(&mut pf, t);
        let c = pf.evaluate(&view(t, Some(&p)));
        assert_eq!(state(&c, "estimator"), CheckState::Ready);
        assert!(c.ready);
        // A refusal the card has no item for marks the vehicle's checks.
        pf.status(t, "arm refused: clock fault");
        let c = pf.evaluate(&view(t, Some(&p)));
        assert_eq!(state(&c, "vehicle"), CheckState::NotReady);
        // A refused command is not an arming refusal.
        let mut pf = Preflight::new();
        pf.status(t, "refused: not armed");
        let c = pf.evaluate(&view(t, Some(&p)));
        assert_eq!(state(&c, "vehicle"), CheckState::Unknown);
    }

    /// The SYS_STATUS of a vehicle that would refuse to arm: every bit as
    /// in [`B7A_BITS`] but the pre-arm bit unhealthy.
    fn feed_sys_status_refusing(pf: &mut Preflight, t: u64) {
        pf.sys_status(t, B7A_BITS, B7A_BITS, B7A_BITS & !SENSOR_PREARM, 16_200, -1);
    }

    #[test]
    fn a_prearm_line_marks_its_item_and_is_shown_on_the_card() {
        let p = good_params();
        let mut pf = Preflight::new();
        feed_board(&mut pf, 10 * S);
        feed_sys_status_refusing(&mut pf, 10 * S);
        pf.status(10 * S, "prearm: throttle not low");
        let c = pf.evaluate(&view(10 * S, Some(&p)));
        assert_eq!(c.prearm.as_deref(), Some("throttle not low"));
        // The reason is the vehicle's word: it marks the item even though
        // the RC frames OxiDeck sees say the throttle is low.
        assert_eq!(state(&c, "throttle"), CheckState::NotReady);
        assert!(reason(&c, "throttle").contains("would refuse to arm: throttle not low"));
        assert_eq!(state(&c, "vehicle"), CheckState::NotReady);
        assert!(!c.ready);
        // Repeated every 2 s, it stays.
        let t = 12 * S;
        feed_board(&mut pf, t);
        feed_sys_status_refusing(&mut pf, t);
        pf.status(t, "prearm: throttle not low");
        let c = pf.evaluate(&view(t + PREARM_FRESH_US, Some(&p)));
        assert_eq!(c.prearm.as_deref(), Some("throttle not low"));
        // No line for longer than the timeout: forgotten; the unhealthy bit
        // still keeps the vehicle's checks not ready, the throttle item
        // follows the live RC again.
        let t = t + PREARM_FRESH_US + 1;
        feed_board(&mut pf, t);
        feed_sys_status_refusing(&mut pf, t);
        let c = pf.evaluate(&view(t, Some(&p)));
        assert_eq!(c.prearm, None);
        assert_eq!(state(&c, "throttle"), CheckState::Ready);
        assert_eq!(state(&c, "vehicle"), CheckState::NotReady);
    }

    #[test]
    fn a_healthy_prearm_bit_clears_the_reason_at_once() {
        let p = good_params();
        let mut pf = Preflight::new();
        feed_board(&mut pf, 10 * S);
        feed_sys_status_refusing(&mut pf, 10 * S);
        pf.status(10 * S, "prearm: estimator not ready");
        assert_eq!(
            state(&pf.evaluate(&view(10 * S, Some(&p))), "estimator"),
            CheckState::NotReady
        );
        // Half a second later the vehicle would arm: SYS_STATUS says so
        // before the line's timeout runs out.
        let t = 10 * S + S / 2;
        feed_sys_status(&mut pf, t);
        let c = pf.evaluate(&view(t, Some(&p)));
        assert_eq!(c.prearm, None);
        assert_eq!(state(&c, "estimator"), CheckState::Ready);
        assert!(c.ready, "{:?}", c.items);
        // A new refusal after that shows again.
        pf.status(t, "prearm: charging or on USB power: unplug");
        let c = pf.evaluate(&view(t, Some(&p)));
        assert_eq!(state(&c, "battery"), CheckState::NotReady);
        assert!(reason(&c, "battery").contains("charging"));
    }

    #[test]
    fn prearm_reasons_reach_the_items_the_firmware_names() {
        let p = good_params();
        for (text, id) in [
            ("prearm: no RC", "rc"),
            ("prearm: throttle not low", "throttle"),
            ("prearm: estimator not ready", "estimator"),
            ("prearm: compliance (Remote ID/fence)", "compliance"),
            ("prearm: kill switch is on", "switches"),
            ("prearm: unexpected reset, reboot", "boot"),
            ("prearm: battery low (BAT_WARN_V)", "battery"),
            ("prearm: board setup fault (boot message)", "boot"),
            ("prearm: charging or on USB power: unplug", "battery"),
            ("prearm: not level (or IMU rotation wrong)", "level"),
            ("prearm: system overloaded", "load"),
            ("prearm: firmware CRC mismatch: reflash", "firmware"),
            ("prearm: clock fault", "vehicle"),
        ] {
            let mut pf = Preflight::new();
            feed_board(&mut pf, S);
            feed_sys_status_refusing(&mut pf, S);
            pf.status(S, text);
            let c = pf.evaluate(&view(S, Some(&p)));
            assert_eq!(state(&c, id), CheckState::NotReady, "{text}");
            assert_eq!(state(&c, "vehicle"), CheckState::NotReady, "{text}");
            assert_eq!(c.prearm.as_deref(), text.strip_prefix("prearm: "));
        }
    }

    #[test]
    fn every_boot_line_carries_the_reset_cause() {
        let p = good_params();
        let boot = |pf: &Preflight| {
            let c = pf.evaluate(&view(S, Some(&p)));
            (state(&c, "boot"), reason(&c, "boot").to_string())
        };
        let mut pf = Preflight::new();
        feed_board(&mut pf, S);
        // The firmware's boot problems (B7a), each with its cause.
        for problem in [
            "no board image in flash sector 11",
            "board image has no imu sensor",
            "imu bus could not be configured",
            "imu driver not in this firmware",
            "imu did not answer (WHO_AM_I)",
            "board image app_offset mismatch",
            "board image loop_hz unsupported",
        ] {
            pf.status(S, &format!("{problem}; reset: power-on"));
            let (s, r) = boot(&pf);
            assert_eq!(s, CheckState::NotReady, "{problem}");
            assert!(r.contains(problem) && r.contains("reset: power-on"), "{r}");
        }
        // No crystal is a warning: the vehicle arms, the cause is known.
        pf.status(S, "board image has no crystal; reset: pin");
        let (s, r) = boot(&pf);
        assert_eq!(s, CheckState::Ready);
        assert!(r.contains("no crystal") && r.contains("reset: pin"), "{r}");
        // An unexpected reset in a problem line is still an unexpected reset.
        pf.status(S, "board image has no crystal; reset: WATCHDOG");
        let (s, r) = boot(&pf);
        assert_eq!(s, CheckState::NotReady);
        assert!(r.contains("WATCHDOG"));
        // The old form is still read.
        pf.status(S, "Oxipilot ready, reset: software");
        assert_eq!(
            boot(&pf),
            (CheckState::Ready, "booted, reset: software".into())
        );
    }

    /// The firmware line names where the firmware runs (Oxipilot ADR-0042
    /// OB3); the card keeps it, and the integrity verdict is unchanged.
    #[test]
    fn the_firmware_line_names_the_slot() {
        let p = good_params();
        let mut pf = Preflight::new();
        feed_board(&mut pf, S);
        let fw = |pf: &Preflight| {
            let c = pf.evaluate(&view(S, Some(&p)));
            (state(&c, "firmware"), reason(&c, "firmware").to_string())
        };
        assert_eq!(fw(&pf), (CheckState::Ready, "CRC ok".into()));
        pf.status(S, "firmware crc ok; L1 slot A");
        assert_eq!(fw(&pf), (CheckState::Ready, "CRC ok, L1 slot A".into()));
        pf.status(S, "firmware crc ok; slot A, interim");
        assert_eq!(
            fw(&pf),
            (CheckState::Ready, "CRC ok, slot A, interim".into())
        );
        pf.status(S, "firmware not stamped (dev build); at 0x08000000");
        assert_eq!(
            fw(&pf),
            (
                CheckState::Ready,
                "not stamped (dev build), at 0x08000000".into()
            )
        );
        pf.status(S, "FIRMWARE CRC MISMATCH: reflash");
        assert_eq!(fw(&pf).0, CheckState::NotReady);
    }

    /// The composed parameter table (Oxipilot ADR-0043): a store of newer
    /// firmware is not loaded and arming is refused; values the store had
    /// that this firmware does not take are a second, alternating line.
    #[test]
    fn parameter_store_lines_of_the_composed_table() {
        let p = good_params();
        let mut pf = Preflight::new();
        feed_board(&mut pf, S);
        let store = |pf: &Preflight| {
            let c = pf.evaluate(&view(S, Some(&p)));
            (
                state(&c, "param_store"),
                reason(&c, "param_store").to_string(),
            )
        };
        pf.status(S, "params: loaded (saved by older firmware)");
        assert_eq!(
            store(&pf),
            (CheckState::Ready, "loaded (saved by older firmware)".into())
        );
        // The second line does not replace the outcome; both are shown.
        pf.status(S, "params: 2 stored values not applied");
        let (s, r) = store(&pf);
        assert_eq!(s, CheckState::Ready);
        assert!(
            r.contains("saved by older firmware") && r.contains("2 stored values not applied"),
            "{r}"
        );
        pf.status(S, "params: newer format in flash, not loaded");
        assert_eq!(store(&pf).0, CheckState::NotReady);
        // The arm refusal for it lands on the same item.
        pf.status(S, "params: loaded from flash");
        pf.status(S, "arm refused: params of newer firmware: check, Save");
        let c = pf.evaluate(&view(S, Some(&p)));
        assert_eq!(state(&c, "param_store"), CheckState::NotReady);
    }

    #[test]
    fn new_arm_refusals_land_on_their_items() {
        let p = good_params();
        for (reason_text, id) in [
            ("no ESC rpm reply (MOT_BIDIR 1)", "outputs"),
            ("no ground station heartbeat", "link"),
        ] {
            let mut pf = Preflight::new();
            feed_board(&mut pf, S);
            pf.status(S, &format!("arm refused: {reason_text}"));
            let c = pf.evaluate(&view(S, Some(&p)));
            assert_eq!(state(&c, id), CheckState::NotReady, "{reason_text}");
        }
    }

    /// The battery item shows the SYS_STATUS voltage, per cell when
    /// `BAT_CELLS` sets the count.
    #[test]
    fn battery_voltage_is_shown_per_cell_when_the_count_is_set() {
        assert_eq!(battery_text(16.2, 0), "16.20 V");
        assert_eq!(battery_text(16.2, 4), "16.20 V (4S, 4.05 V/cell)");
        let mut p = good_params();
        let mut pf = Preflight::new();
        feed_board(&mut pf, S);
        feed_sys_status(&mut pf, S);
        let c = pf.evaluate(&view(S, Some(&p)));
        assert_eq!(reason(&c, "battery"), "16.20 V");
        p.insert("BAT_CELLS".into(), 4.0);
        let c = pf.evaluate(&view(S, Some(&p)));
        assert_eq!(state(&c, "battery"), CheckState::Ready);
        assert_eq!(reason(&c, "battery"), "16.20 V (4S, 4.05 V/cell)");
    }

    #[test]
    fn over_the_radio_the_sys_status_bits_stand_in_for_rc_channels() {
        // The radio tunnel sends HEARTBEAT, ATTITUDE, SYS_STATUS and the
        // STATUSTEXT lines, no RC_CHANNELS; a ground station's sticks are the RC.
        let p = good_params();
        let mut pf = Preflight::new();
        pf.status(S, "Oxipilot ready, reset: power-on");
        pf.status(S, "firmware crc ok");
        pf.status(S, "params: loaded from flash");
        pf.status(S, "load 1s avg 31% max 35%, arm limit 80%");
        pf.attitude(S, 0.0, 0.01);
        feed_sys_status(&mut pf, S);
        let c = pf.evaluate(&view(S, Some(&p)));
        let bad: Vec<_> = c
            .items
            .iter()
            .filter(|i| i.state != CheckState::Ready)
            .map(|i| (i.id, i.reason.clone()))
            .collect();
        assert!(bad.is_empty(), "{bad:?}");
        assert!(c.ready);
        // The sticks stop: the RC bit goes unhealthy, the vehicle refuses.
        let lost = B7A_BITS & !(SENSOR_RC_RECEIVER | SENSOR_PREARM);
        pf.sys_status(2 * S, B7A_BITS, B7A_BITS, lost, 16_200, -1);
        pf.status(2 * S, "prearm: no RC");
        pf.attitude(2 * S, 0.0, 0.01);
        let c = pf.evaluate(&view(2 * S, Some(&p)));
        assert_eq!(state(&c, "rc"), CheckState::NotReady);
        // Without the pre-arm bit nothing implies the sticks' positions.
        assert_eq!(state(&c, "throttle"), CheckState::Unknown);
        assert!(!c.ready);
    }

    #[test]
    fn an_imu_fault_bit_makes_the_estimator_not_ready() {
        let p = good_params();
        let mut pf = Preflight::new();
        let healthy = B7A_BITS & !SENSOR_GYRO;
        pf.sys_status(S, B7A_BITS, B7A_BITS, healthy, u16::MAX, -1);
        let c = pf.evaluate(&view(S, Some(&p)));
        assert_eq!(state(&c, "estimator"), CheckState::NotReady);
        assert!(reason(&c, "estimator").contains("IMU"));
        // No IMU in the board image: the bits are absent, not unhealthy.
        let no_imu = B7A_BITS & !(SENSOR_GYRO | SENSOR_ACCEL);
        pf.sys_status(S, no_imu, no_imu, no_imu, u16::MAX, -1);
        let c = pf.evaluate(&view(S, Some(&p)));
        assert_eq!(state(&c, "estimator"), CheckState::Ready);
    }

    #[test]
    fn the_checklist_serializes_with_the_names_the_card_reads() {
        let v = serde_json::to_value(Checklist::disconnected()).unwrap();
        assert_eq!(v["ready"], false);
        assert_eq!(v["state"], "NotReady");
        assert!(v["prearm"].is_null());
        let it = &v["items"][0];
        for k in ["id", "label", "state", "reason", "source"] {
            assert!(it.get(k).is_some(), "missing {k}");
        }
    }

    mod through_the_mavlink_state {
        use mavlink::MavHeader;
        use mavlink::dialects::common::*;
        use oxideck::mavlink_link::MavlinkState;
        use oxideck::preflight::{CheckState, VehicleView};

        fn vehicle_frame(msg: &MavMessage) -> Vec<u8> {
            let mut out = Vec::new();
            let h = MavHeader {
                system_id: 1,
                component_id: 1,
                sequence: 0,
            };
            mavlink::write_v2_msg(&mut out, h, msg).unwrap();
            out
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

        fn eval(s: &MavlinkState, now: u64) -> oxideck::preflight::Checklist {
            s.preflight_tracker().evaluate(&VehicleView {
                now_us: now,
                linked: true,
                gcs_log: true,
                critical: s.frame().vehicle_critical,
                params: None,
                params_progress: (0, 0),
            })
        }

        #[test]
        fn statustext_rc_and_sys_status_reach_the_checklist() {
            let mut s = MavlinkState::new();
            s.apply_datagram(0, &vehicle_frame(&heartbeat()));
            let st = MavMessage::STATUSTEXT(STATUSTEXT_DATA {
                severity: MavSeverity::MAV_SEVERITY_INFO,
                text: "Oxipilot ready, reset: pin".into(),
            });
            s.apply_datagram(1_000, &vehicle_frame(&st));
            let rc = MavMessage::RC_CHANNELS(RC_CHANNELS_DATA {
                chancount: 0,
                rssi: 255,
                ..RC_CHANNELS_DATA::DEFAULT
            });
            s.apply_datagram(2_000, &vehicle_frame(&rc));
            let bits = MavSysStatusSensor::from_bits_truncate(0x0200_0000);
            let sys = MavMessage::SYS_STATUS(SYS_STATUS_DATA {
                onboard_control_sensors_present: bits,
                onboard_control_sensors_enabled: bits,
                onboard_control_sensors_health: MavSysStatusSensor::empty(),
                voltage_battery: 13_500,
                battery_remaining: -1,
                ..SYS_STATUS_DATA::DEFAULT
            });
            s.apply_datagram(3_000, &vehicle_frame(&sys));
            let c = eval(&s, 3_000);
            assert_eq!(c.item("boot").unwrap().state, CheckState::Ready);
            assert_eq!(c.item("rc").unwrap().state, CheckState::NotReady);
            assert_eq!(c.item("battery").unwrap().state, CheckState::NotReady);
            // The link drops: what was known is forgotten.
            s.link_lost();
            let c = eval(&s, 3_000);
            assert_eq!(c.item("boot").unwrap().state, CheckState::Unknown);
            assert_eq!(c.item("battery").unwrap().state, CheckState::Unknown);
        }

        /// The board firmware's pre-arm report (Oxipilot B7a) as it goes
        /// over the radio tunnel: HEARTBEAT and SYS_STATUS at 1 Hz with the
        /// sensor bits, one rotating status line per second (here only the
        /// boot line, slot 0), and `prearm: <reason>` every 2 s while an
        /// arm would be refused.
        struct FakeBoard {
            /// Why an arm would be refused now (`None`: it would be accepted).
            refusal: Option<&'static str>,
            /// The boot line, as the firmware writes it.
            boot: &'static str,
        }

        impl FakeBoard {
            /// The bits the firmware sets with an IMU, sticks arriving, a
            /// valid attitude and a battery reading.
            const BITS: u32 = 0x1 | 0x2 | 0x0001_0000 | 0x0020_0000 | 0x0200_0000 | 0x1000_0000;

            /// What the board sends in second `k`.
            fn second(&self, k: u64) -> Vec<MavMessage> {
                let mut out = vec![heartbeat()];
                let health = match self.refusal {
                    Some(_) => Self::BITS & !0x1000_0000,
                    None => Self::BITS,
                };
                let bits = MavSysStatusSensor::from_bits_retain(Self::BITS);
                out.push(MavMessage::SYS_STATUS(SYS_STATUS_DATA {
                    onboard_control_sensors_present: bits,
                    onboard_control_sensors_enabled: bits,
                    onboard_control_sensors_health: MavSysStatusSensor::from_bits_retain(health),
                    voltage_battery: 4_050,
                    battery_remaining: -1,
                    current_battery: -1,
                    ..SYS_STATUS_DATA::DEFAULT
                }));
                out.push(MavMessage::STATUSTEXT(STATUSTEXT_DATA {
                    severity: MavSeverity::MAV_SEVERITY_INFO,
                    text: self.boot.into(),
                }));
                if let Some(r) = self.refusal
                    && k.is_multiple_of(2)
                {
                    out.push(MavMessage::STATUSTEXT(STATUSTEXT_DATA {
                        severity: MavSeverity::MAV_SEVERITY_NOTICE,
                        text: format!("prearm: {r}").as_str().into(),
                    }));
                }
                out
            }

            /// Runs seconds `from..to` into the state; returns the time of
            /// the last message, us.
            fn run(&self, s: &mut MavlinkState, from: u64, to: u64) -> u64 {
                let mut t = 0;
                for k in from..to {
                    for (i, m) in self.second(k).iter().enumerate() {
                        t = k * 1_000_000 + 10_000 * i as u64;
                        s.apply_datagram(t, &vehicle_frame(m));
                    }
                }
                t
            }
        }

        #[test]
        fn the_fake_boards_prearm_report_reaches_the_card_and_clears() {
            let mut s = MavlinkState::new();
            let mut board = FakeBoard {
                refusal: Some("no RC"),
                boot: "board image has no crystal; reset: pin",
            };
            let t = board.run(&mut s, 0, 5);
            let c = eval(&s, t);
            assert_eq!(c.prearm.as_deref(), Some("no RC"));
            assert_eq!(c.item("rc").unwrap().state, CheckState::NotReady);
            assert_eq!(c.item("vehicle").unwrap().state, CheckState::NotReady);
            // The no-crystal boot line now carries its cause: confirmed.
            let boot = c.item("boot").unwrap();
            assert_eq!(boot.state, CheckState::Ready, "{}", boot.reason);
            assert!(boot.reason.contains("reset: pin"));
            // The sticks arrive: the lines stop, the bit turns healthy.
            board.refusal = None;
            let t = board.run(&mut s, 5, 6);
            let c = eval(&s, t);
            assert_eq!(c.prearm, None);
            for id in ["rc", "estimator", "compliance", "battery", "vehicle"] {
                let it = c.item(id).unwrap();
                assert_eq!(it.state, CheckState::Ready, "{id}: {}", it.reason);
            }
        }
    }
}

mod vehicle_logs {
    use mavlink::dialects::common::{LOG_DATA_DATA, LOG_ENTRY_DATA, MavMessage};
    use oxideck::vehicle_logs::*;
    use std::path::PathBuf;

    const TICK: u64 = 20_000;

    /// A small deterministic random source (xorshift).
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn chance(&mut self, pct: u64) -> bool {
            self.next() % 100 < pct
        }
    }

    /// The vehicle side of the log protocol as Oxipilot describes it, with
    /// a lossy, reordering link.
    struct FakeVehicle {
        logs: Vec<Vec<u8>>,
        armed: bool,
        /// Sizes frozen at the start of a session.
        session: Option<Vec<usize>>,
        sessions_ended: u32,
        drop_pct: u64,
        /// Replies are shuffled within windows of this many messages.
        reorder: usize,
        rng: Rng,
        /// Replies not delivered yet (the link is slower than the ground's
        /// tick): a few go out per tick.
        queue: Vec<MavMessage>,
        per_tick: usize,
        /// Bytes the running boot's log gains per tick outside a session.
        grow: usize,
        mute: bool,
    }

    impl FakeVehicle {
        fn new(logs: Vec<Vec<u8>>) -> Self {
            Self {
                logs,
                armed: false,
                session: None,
                sessions_ended: 0,
                drop_pct: 0,
                reorder: 1,
                rng: Rng(0x9E37_79B9_7F4A_7C15),
                queue: Vec::new(),
                per_tick: 40,
                grow: 0,
                mute: false,
            }
        }

        fn sizes(&mut self) -> Vec<usize> {
            let now: Vec<usize> = self.logs.iter().map(Vec::len).collect();
            self.session.get_or_insert(now).clone()
        }

        fn handle(&mut self, m: &MavMessage) -> Vec<MavMessage> {
            let mut out = Vec::new();
            match m {
                MavMessage::LOG_REQUEST_LIST(r) => {
                    if self.armed {
                        let st = mavlink::dialects::common::STATUSTEXT_DATA {
                            severity: mavlink::dialects::common::MavSeverity::MAV_SEVERITY_WARNING,
                            text: ARMED_REFUSAL.into(),
                        };
                        out.push(MavMessage::STATUSTEXT(st));
                        return out;
                    }
                    let sizes = self.sizes();
                    let n = u16::try_from(sizes.len()).unwrap();
                    if n == 0 {
                        out.push(MavMessage::LOG_ENTRY(LOG_ENTRY_DATA {
                            id: 0,
                            num_logs: 0,
                            last_log_num: 0,
                            time_utc: 0,
                            size: 0,
                        }));
                    }
                    for id in r.start..=r.end.min(n.saturating_sub(1)) {
                        if n == 0 {
                            break;
                        }
                        out.push(MavMessage::LOG_ENTRY(LOG_ENTRY_DATA {
                            id,
                            num_logs: n,
                            last_log_num: n - 1,
                            time_utc: 0,
                            size: u32::try_from(sizes[usize::from(id)]).unwrap(),
                        }));
                    }
                }
                MavMessage::LOG_REQUEST_DATA(r) => {
                    if self.armed {
                        return out;
                    }
                    let sizes = self.sizes();
                    let Some(&size) = sizes.get(usize::from(r.id)) else {
                        return out;
                    };
                    let data = &self.logs[usize::from(r.id)];
                    let end = (r.ofs as usize + r.count as usize).min(size);
                    let mut o = r.ofs as usize;
                    // A new request replaces the one being sent.
                    self.queue.retain(|q| !matches!(q, MavMessage::LOG_DATA(_)));
                    if o >= size {
                        out.push(MavMessage::LOG_DATA(LOG_DATA_DATA {
                            ofs: r.ofs,
                            id: r.id,
                            count: 0,
                            data: [0; 90],
                        }));
                    }
                    while o < end {
                        let n = (end - o).min(LOG_DATA_LEN);
                        let mut d = [0u8; 90];
                        d[..n].copy_from_slice(&data[o..o + n]);
                        out.push(MavMessage::LOG_DATA(LOG_DATA_DATA {
                            ofs: u32::try_from(o).unwrap(),
                            id: r.id,
                            count: u8::try_from(n).unwrap(),
                            data: d,
                        }));
                        o += n;
                    }
                }
                MavMessage::LOG_REQUEST_END(_) => {
                    if self.session.take().is_some() {
                        self.sessions_ended += 1;
                    }
                }
                _ => {}
            }
            out
        }

        /// Takes the ground's messages, queues the replies (lossy,
        /// reordered).
        fn receive(&mut self, msgs: &[MavMessage]) {
            if self.mute {
                return;
            }
            for m in msgs {
                let mut r = self.handle(m);
                r.retain(|_| !self.rng.chance(self.drop_pct));
                for w in r.chunks_mut(self.reorder.max(1)) {
                    for i in (1..w.len()).rev() {
                        let j = usize::try_from(self.rng.next() % (i as u64 + 1)).unwrap();
                        w.swap(i, j);
                    }
                }
                self.queue.extend(r);
            }
        }

        fn tick(&mut self) -> Vec<MavMessage> {
            if self.session.is_none()
                && self.grow > 0
                && let Some(last) = self.logs.last_mut()
            {
                let k = last.len();
                last.extend((0..self.grow).map(|i| ((k + i) % 251) as u8));
            }
            let n = self.per_tick.min(self.queue.len());
            self.queue.drain(..n).collect()
        }
    }

    fn deliver(c: &mut LogClient, now: u64, msgs: Vec<MavMessage>) {
        for m in msgs {
            match &m {
                MavMessage::LOG_ENTRY(e) => c.on_entry(now, e),
                MavMessage::LOG_DATA(d) => c.on_data(now, d),
                MavMessage::STATUSTEXT(s) => {
                    let raw: [u8; 50] = s.text.into();
                    let end = raw.iter().position(|&b| b == 0).unwrap_or(50);
                    c.on_status_text(std::str::from_utf8(&raw[..end]).unwrap());
                }
                _ => {}
            }
        }
    }

    /// Runs the client against the vehicle until it is no longer busy (or
    /// `max_ticks` pass); returns the time reached and all messages sent.
    fn run(c: &mut LogClient, v: &mut FakeVehicle, t: &mut u64, max_ticks: u32) -> Vec<MavMessage> {
        let mut sent = Vec::new();
        for _ in 0..max_ticks {
            let out = c.poll(*t);
            v.receive(&out);
            sent.extend(out);
            let replies = v.tick();
            deliver(c, *t, replies);
            if !c.busy() || c.status().phase == LogPhase::Saving {
                // One more poll sends what the last reply caused (an END).
                let out = c.poll(*t);
                v.receive(&out);
                sent.extend(out);
                break;
            }
            *t += TICK;
        }
        sent
    }

    fn pattern(n: usize, seed: u8) -> Vec<u8> {
        (0..n)
            .map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed))
            .collect()
    }

    fn ends(sent: &[MavMessage]) -> usize {
        sent.iter()
            .filter(|m| matches!(m, MavMessage::LOG_REQUEST_END(_)))
            .count()
    }

    fn listed(c: &mut LogClient, v: &mut FakeVehicle, t: &mut u64) -> Vec<LogEntry> {
        c.start_list(*t, (1, 1), false).unwrap();
        run(c, v, t, 2_000);
        assert_eq!(c.status().phase, LogPhase::Idle, "{}", c.status().message);
        c.status().entries.unwrap()
    }

    #[test]
    fn listing_survives_dropped_and_reordered_entries_and_ends_the_session() {
        let mut v = FakeVehicle::new((0..12).map(|i| pattern(100 + i * 7, 1)).collect());
        v.drop_pct = 40;
        v.reorder = 5;
        let mut c = LogClient::default();
        let mut t = 0;
        c.start_list(t, (1, 1), false).unwrap();
        let sent = run(&mut c, &mut v, &mut t, 5_000);
        let st = c.status();
        assert_eq!(st.phase, LogPhase::Idle, "{}", st.message);
        let list = st.entries.unwrap();
        assert_eq!(list.len(), 12);
        for (i, e) in list.iter().enumerate() {
            assert_eq!(usize::from(e.id), i);
            assert_eq!(e.size as usize, 100 + i * 7);
        }
        assert_eq!(ends(&sent), 1);
        assert_eq!(v.sessions_ended, 1);
    }

    #[test]
    fn a_vehicle_without_logs_lists_none() {
        let mut v = FakeVehicle::new(Vec::new());
        let mut c = LogClient::default();
        let mut t = 0;
        assert!(listed(&mut c, &mut v, &mut t).is_empty());
        assert_eq!(c.status().message, "the vehicle has no logs");
    }

    #[test]
    fn a_download_with_lost_and_reordered_chunks_is_complete_and_exact() {
        let data = pattern(50_000 + 37, 9); // not a multiple of 90
        let mut v = FakeVehicle::new(vec![pattern(900, 2), data.clone()]);
        v.drop_pct = 20;
        v.reorder = 7;
        let mut c = LogClient::default();
        let mut t = 0;
        let list = listed(&mut c, &mut v, &mut t);
        let path = PathBuf::from("x.oxl");
        c.start_download(t, (1, 1), false, list[1], path.clone())
            .unwrap();
        let sent = run(&mut c, &mut v, &mut t, 20_000);
        let st = c.status();
        assert_eq!(st.phase, LogPhase::Saving, "{}", st.message);
        let (p, bytes) = c.take_finished().unwrap();
        assert_eq!(p, path);
        assert_eq!(bytes, data);
        assert_eq!(st.received, data.len() as u64);
        assert!(st.re_requests > 0, "drops must have caused re-requests");
        assert!(st.bytes_per_s > 0.0);
        // Listed again in the same session, then the data, then the end.
        assert!(matches!(sent[0], MavMessage::LOG_REQUEST_LIST(_)));
        assert_eq!(ends(&sent), 1);
        assert!(matches!(sent.last(), Some(MavMessage::LOG_REQUEST_END(_))));
        c.saved(&p, Ok(()));
        assert_eq!(c.status().phase, LogPhase::Done);
        assert_eq!(c.status().path.as_deref(), Some("x.oxl"));
        assert!(!c.busy());
    }

    #[test]
    fn repeated_and_foreign_chunks_are_ignored() {
        let data = pattern(5_000, 3);
        let mut v = FakeVehicle::new(vec![data.clone()]);
        v.per_tick = 5;
        let mut c = LogClient::default();
        let mut t = 0;
        let list = listed(&mut c, &mut v, &mut t);
        c.start_download(t, (1, 1), false, list[0], PathBuf::from("a.oxl"))
            .unwrap();
        while c.status().received == 0 {
            run(&mut c, &mut v, &mut t, 1);
            t += TICK;
        }
        assert_eq!(c.status().phase, LogPhase::Downloading);
        let before = c.status();
        let d = [7u8; 90];
        // Another log, a misaligned offset, a short piece, a repeat of the
        // first chunk.
        c.on_data(
            t,
            &LOG_DATA_DATA {
                ofs: 0,
                id: 5,
                count: 90,
                data: d,
            },
        );
        c.on_data(
            t,
            &LOG_DATA_DATA {
                ofs: 45,
                id: 0,
                count: 90,
                data: d,
            },
        );
        c.on_data(
            t,
            &LOG_DATA_DATA {
                ofs: 900,
                id: 0,
                count: 10,
                data: d,
            },
        );
        c.on_data(
            t,
            &LOG_DATA_DATA {
                ofs: 0,
                id: 0,
                count: 90,
                data: d,
            },
        );
        let st = c.status();
        assert_eq!(st.ignored, before.ignored + 4);
        assert_eq!(st.received, before.received);
        run(&mut c, &mut v, &mut t, 5_000);
        assert_eq!(
            c.take_finished().unwrap().1,
            data,
            "the repeat did not overwrite"
        );
    }

    #[test]
    fn the_running_boots_log_is_downloaded_at_its_frozen_size() {
        // The last log grows while no session runs: the list the user saw
        // is older than the download. The download lists again in its own
        // session and gets everything up to the frozen end.
        let mut v = FakeVehicle::new(vec![pattern(300, 4), pattern(2_000, 5)]);
        v.grow = 90;
        let mut c = LogClient::default();
        let mut t = 0;
        let list = listed(&mut c, &mut v, &mut t);
        for _ in 0..10 {
            v.tick();
        }
        c.start_download(t, (1, 1), false, list[1], PathBuf::from("b.oxl"))
            .unwrap();
        run(&mut c, &mut v, &mut t, 5_000);
        let (_, bytes) = c.take_finished().unwrap();
        assert!(
            bytes.len() > list[1].size as usize,
            "uses the size the vehicle has now"
        );
        assert_eq!(bytes, v.logs[1][..bytes.len()]);
    }

    #[test]
    fn a_changed_list_is_refused_rather_than_downloading_another_log() {
        let mut v = FakeVehicle::new(vec![pattern(300, 4), pattern(400, 5)]);
        let mut c = LogClient::default();
        let mut t = 0;
        let list = listed(&mut c, &mut v, &mut t);
        // The oldest flight was erased and a new boot appended: ids shift.
        v.logs.remove(0);
        v.logs.push(pattern(50, 6));
        c.start_download(t, (1, 1), false, list[0], PathBuf::from("c.oxl"))
            .unwrap();
        let sent = run(&mut c, &mut v, &mut t, 2_000);
        let st = c.status();
        assert_eq!(st.phase, LogPhase::Failed);
        assert!(st.message.contains("list changed"), "{}", st.message);
        assert!(c.take_finished().is_none());
        assert_eq!(ends(&sent), 1);
    }

    #[test]
    fn an_armed_vehicle_is_refused_with_a_clear_message() {
        let mut c = LogClient::default();
        let e = LogEntry {
            id: 0,
            size: 10,
            time_utc: 0,
        };
        assert_eq!(c.start_list(0, (1, 1), true).unwrap_err(), ARMED_MESSAGE);
        assert_eq!(
            c.start_download(0, (1, 1), true, e, PathBuf::from("d.oxl"))
                .unwrap_err(),
            ARMED_MESSAGE
        );
        // Armed between the heartbeat OxiDeck saw and the request: the
        // vehicle answers with its STATUSTEXT.
        let mut v = FakeVehicle::new(vec![pattern(100, 1)]);
        v.armed = true;
        let mut t = 0;
        c.start_list(t, (1, 1), false).unwrap();
        run(&mut c, &mut v, &mut t, 100);
        let st = c.status();
        assert_eq!(st.phase, LogPhase::Failed);
        assert!(st.armed_refusal);
        assert_eq!(st.message, ARMED_MESSAGE);
    }

    #[test]
    fn arming_during_a_download_stops_it_and_saves_nothing() {
        let mut v = FakeVehicle::new(vec![pattern(90_000, 1)]);
        v.per_tick = 10;
        let mut c = LogClient::default();
        let mut t = 0;
        let list = listed(&mut c, &mut v, &mut t);
        c.start_download(t, (1, 1), false, list[0], PathBuf::from("e.oxl"))
            .unwrap();
        run(&mut c, &mut v, &mut t, 30);
        assert_eq!(c.status().phase, LogPhase::Downloading);
        c.on_armed();
        let st = c.status();
        assert_eq!(st.phase, LogPhase::Failed);
        assert!(st.armed_refusal);
        assert!(st.message.contains("armed"));
        assert!(c.take_finished().is_none());
        assert!(!c.busy());
    }

    #[test]
    fn cancel_ends_the_session_and_saves_nothing() {
        let mut v = FakeVehicle::new(vec![pattern(90_000, 1)]);
        v.per_tick = 10;
        let mut c = LogClient::default();
        let mut t = 0;
        let list = listed(&mut c, &mut v, &mut t);
        c.start_download(t, (1, 1), false, list[0], PathBuf::from("f.oxl"))
            .unwrap();
        run(&mut c, &mut v, &mut t, 30);
        assert!(c.status().received > 0);
        c.cancel();
        let out = c.poll(t);
        assert_eq!(ends(&out), 1);
        assert_eq!(c.status().phase, LogPhase::Cancelled);
        assert!(c.take_finished().is_none());
        assert!(!c.busy());
        // A second start is accepted again.
        assert!(c.start_list(t, (1, 1), false).is_ok());
    }

    #[test]
    fn a_silent_vehicle_fails_after_the_retries() {
        let mut v = FakeVehicle::new(vec![pattern(100, 1)]);
        v.mute = true;
        let set = LogSettings::default();
        let mut c = LogClient::new(set);
        let mut t = 0;
        c.start_list(t, (1, 1), false).unwrap();
        let sent = run(&mut c, &mut v, &mut t, 10_000);
        let st = c.status();
        assert_eq!(st.phase, LogPhase::Failed);
        let lists = sent
            .iter()
            .filter(|m| matches!(m, MavMessage::LOG_REQUEST_LIST(_)))
            .count();
        assert_eq!(lists, set.retries as usize + 1);
        // About (retries + 1) timeouts, measured on the source clock.
        assert!(t >= u64::from(set.retries + 1) * set.timeout_us);
        assert!(t < u64::from(set.retries + 3) * set.timeout_us);
    }

    #[test]
    fn a_second_operation_waits_for_the_first() {
        let mut c = LogClient::default();
        c.start_list(0, (1, 1), false).unwrap();
        assert!(c.start_list(0, (1, 1), false).is_err());
    }

    #[test]
    fn the_link_loss_fails_the_transfer_and_forgets_the_list() {
        let mut v = FakeVehicle::new(vec![pattern(9_000, 1)]);
        v.per_tick = 5;
        let mut c = LogClient::default();
        let mut t = 0;
        let list = listed(&mut c, &mut v, &mut t);
        c.start_download(t, (1, 1), false, list[0], PathBuf::from("g.oxl"))
            .unwrap();
        run(&mut c, &mut v, &mut t, 5);
        c.on_link_lost();
        assert_eq!(c.status().phase, LogPhase::Failed);
        assert!(c.status().entries.is_none());
    }

    #[test]
    fn the_saved_file_gets_the_oxl_extension() {
        use oxideck::with_oxl;
        assert_eq!(with_oxl(PathBuf::from("a/b.oxl")), PathBuf::from("a/b.oxl"));
        assert_eq!(with_oxl(PathBuf::from("a/b.OXL")), PathBuf::from("a/b.OXL"));
        assert_eq!(with_oxl(PathBuf::from("a/b")), PathBuf::from("a/b.oxl"));
        assert_eq!(
            with_oxl(PathBuf::from("a/b.bin")),
            PathBuf::from("a/b.bin.oxl")
        );
        assert_eq!(oxideck::default_log_name(3), "oxipilot-log-3.oxl");
    }

    /// The whole path through the MAVLink source over UDP: a fake vehicle
    /// on a socket that drops and reorders, list, download to a file.
    #[test]
    fn download_over_udp_through_the_mavlink_source() {
        use mavlink::MavHeader;
        use mavlink::dialects::common::*;
        use oxideck::mavlink_link::MavlinkUdpSource;
        use oxideck::telemetry::TelemetrySource;
        use std::net::UdpSocket;
        use std::time::Duration;

        let dir = std::env::temp_dir().join(format!("oxideck-logtest-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // SAFETY: this test binary sets the variable only here, before any
        // source is created.
        unsafe { std::env::set_var("OXIDECK_LOG_DIR", dir.join("gcs")) };

        let mut src = MavlinkUdpSource::bind("127.0.0.1:0").unwrap();
        let gcs = src.local_addr().unwrap();
        let veh = UdpSocket::bind("127.0.0.1:0").unwrap();
        veh.set_read_timeout(Some(Duration::from_millis(2)))
            .unwrap();
        let data = pattern(20_000 + 11, 7);
        let mut fake = FakeVehicle::new(vec![pattern(400, 1), data.clone()]);
        fake.drop_pct = 15;
        fake.reorder = 6;
        fake.per_tick = 60;
        let mut seq = 0u8;
        let mut send = |m: &MavMessage| {
            let mut out = Vec::new();
            let h = MavHeader {
                system_id: 1,
                component_id: 1,
                sequence: seq,
            };
            seq = seq.wrapping_add(1);
            mavlink::write_v2_msg(&mut out, h, m).unwrap();
            veh.send_to(&out, gcs).unwrap();
        };
        let hb = MavMessage::HEARTBEAT(HEARTBEAT_DATA {
            custom_mode: 0,
            mavtype: MavType::MAV_TYPE_QUADROTOR,
            autopilot: MavAutopilot::MAV_AUTOPILOT_GENERIC,
            base_mode: MavModeFlag::empty(),
            system_status: MavState::MAV_STATE_STANDBY,
            mavlink_version: 3,
        });
        let step = |src: &mut MavlinkUdpSource,
                    fake: &mut FakeVehicle,
                    send: &mut dyn FnMut(&MavMessage)| {
            send(&hb);
            for m in fake.tick() {
                send(&m);
            }
            std::thread::sleep(Duration::from_millis(3));
            src.step(0.033);
            // What the source sent the vehicle.
            let mut buf = [0u8; 2048];
            while let Ok((n, _)) = veh.recv_from(&mut buf) {
                let mut r = mavlink::MavlinkReader::new(&buf[..n]);
                while let Ok((_, m)) = r.read_any_message::<MavMessage>() {
                    fake.receive(&[m]);
                }
            }
        };
        for _ in 0..5 {
            step(&mut src, &mut fake, &mut send);
        }
        src.log_command(LogCommand::List).unwrap();
        for _ in 0..300 {
            step(&mut src, &mut fake, &mut send);
            if src.log_status().unwrap().phase == LogPhase::Idle {
                break;
            }
        }
        let st = src.log_status().unwrap();
        let list = st
            .entries
            .clone()
            .unwrap_or_else(|| panic!("{}", st.message));
        assert_eq!(list.len(), 2);
        let file = dir.join("udp.oxl");
        src.log_command(LogCommand::Download {
            entry: list[1],
            path: file.clone(),
        })
        .unwrap();
        for _ in 0..3_000 {
            step(&mut src, &mut fake, &mut send);
            if !matches!(
                src.log_status().unwrap().phase,
                LogPhase::Listing | LogPhase::Downloading | LogPhase::Saving
            ) {
                break;
            }
        }
        let st = src.log_status().unwrap();
        assert_eq!(st.phase, LogPhase::Done, "{}", st.message);
        assert_eq!(std::fs::read(&file).unwrap(), data);
        assert_eq!(
            st.path.as_deref(),
            Some(file.display().to_string().as_str())
        );
        assert!(fake.session.is_none(), "the session was ended");
        let events = src.drain_events();
        assert!(
            events
                .iter()
                .any(|e| e.text.starts_with("Vehicle log saved")),
            "{events:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests of the Bluetooth LE profiles and link and the hop: the profile
//! files and device matching (`ble_profile`), the BLE fragmentation and the
//! CRTP tunnel (`crtp_tunnel`), the virtual sticks timing
//! (`sticks`), every abort path of the hop state machine (`hop`), and an
//! end-to-end run of the MAVLink source through a fake BLE carrier against
//! a fake vehicle that answers like the Oxipilot firmware: one radio packet
//! down per packet up, the pre-arm report, arming and its refusals
//! (charging), modes, the height message, landing, the RC-loss landing and
//! a lost link. Nothing here touches Bluetooth.

mod support {
    //! The bundled profile's framing and timing, as the tests use them.
    use oxideck::ble_profile::{self, BleProfile, CrtpFraming, Framing, Timing};
    use oxideck::crtp_tunnel::{CrtpTunnel, Reassembler};

    pub fn profile() -> &'static BleProfile {
        ble_profile::find("crazyflie-2").expect("bundled profile")
    }
    pub fn framing() -> CrtpFraming {
        let Framing::Crtp(c) = profile().framing;
        c
    }
    pub fn timing() -> Timing {
        profile().timing
    }
    /// The bundled profile with a fast link instead of the device's pace:
    /// for the stick-driven hop, whose 25 Hz stream of two-piece frames
    /// needs about 50 packets a second, more than the device carries (about
    /// 15). Only the pacing differs; framing and the rest are the profile's.
    pub fn fast_profile() -> &'static BleProfile {
        static FAST: std::sync::OnceLock<BleProfile> = std::sync::OnceLock::new();
        FAST.get_or_init(|| {
            let mut p = profile().clone();
            p.timing.poll_period_us = 20_000;
            p.timing.uplink_spacing_us = 10_000;
            p.timing.uplink_burst = 4;
            p
        })
    }
    /// How often the telemetry pump calls the tunnel (the app's tick, us).
    pub fn pump_tick_us() -> u64 {
        u64::try_from(oxideck::TICK.as_micros()).unwrap()
    }
    /// The time between two sends that the pump can really produce for a
    /// profile period: the tunnel is only called once per tick, so the
    /// period is rounded up to a whole number of ticks.
    pub fn on_the_pump(period_us: u64) -> u64 {
        period_us.div_ceil(pump_tick_us()) * pump_tick_us()
    }
    pub fn piece() -> usize {
        framing().piece
    }
    pub fn value_max() -> usize {
        profile().value_max
    }
    pub fn tunnel_header() -> u8 {
        framing().tunnel_header()
    }
    pub fn tunnel() -> CrtpTunnel {
        CrtpTunnel::new(framing(), timing())
    }
    pub fn reasm() -> Reassembler {
        Reassembler::new(framing())
    }
    pub fn fragments(crtp: &[u8], pid: u8) -> Vec<Vec<u8>> {
        framing().fragments(crtp, pid)
    }
    pub fn tunnel_packet(bytes: &[u8]) -> Vec<u8> {
        framing().tunnel_packet(bytes)
    }
    pub fn null_packet() -> Vec<u8> {
        framing().null_packet()
    }
    pub fn tunnel_payload(crtp: &[u8]) -> Option<&[u8]> {
        framing().tunnel_payload(crtp)
    }
}

mod framing {
    use super::support::*;

    #[test]
    fn a_packet_of_up_to_19_bytes_is_one_ble_value() {
        let p = tunnel_packet(&[7u8; 64][..piece()]);
        assert_eq!(p.len(), 19);
        let f = fragments(&p, 1);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].len(), value_max());
        // Start bit, packet id 1, length 19 - 1 (the stated rule).
        assert_eq!(f[0][0], 0x80 | (1 << 5) | 18);
        assert_eq!(f[0][1], tunnel_header());
        assert_eq!(tunnel_header(), 0xAC, "port 10, channel 0, link bits set");
    }

    #[test]
    fn the_null_packet_is_a_two_byte_write() {
        let f = fragments(&null_packet(), 0);
        assert_eq!(f, vec![vec![0x80, framing().null_header]]);
    }

    #[test]
    fn a_longer_packet_takes_two_values_and_comes_back_whole() {
        let mut p = vec![tunnel_header()];
        p.extend(0..30u8);
        let f = fragments(&p, 3);
        assert_eq!(f.len(), 2);
        assert_eq!(f[0].len(), 20);
        assert_eq!(f[1][0], 3 << 5, "continuation: start 0, same id, length 0");
        let mut r = reasm();
        assert_eq!(r.push(&f[0]), None);
        assert_eq!(r.push(&f[1]), Some(p));
        assert_eq!(r.lost(), 0);
    }

    #[test]
    fn a_lost_fragment_costs_only_its_packet() {
        let mut long = vec![tunnel_header()];
        long.extend([9u8; 25]);
        let a = fragments(&long, 0);
        let b = fragments(&tunnel_packet(b"next"), 1);
        let mut r = reasm();
        // The continuation of the long packet is lost.
        assert_eq!(r.push(&a[0]), None);
        assert_eq!(r.push(&b[0]), Some(tunnel_packet(b"next")));
        assert_eq!(r.lost(), 1);
        // A continuation without its start is dropped too.
        assert_eq!(r.push(&a[1]), None);
        assert_eq!(r.lost(), 2);
    }

    #[test]
    fn a_short_packet_is_read_under_either_length_rule() {
        // The page's own example uses length = packet length: a short
        // packet must still come out whole.
        let p = tunnel_packet(b"abc");
        let mut v = vec![0x80 | p.len() as u8];
        v.extend_from_slice(&p);
        let mut r = reasm();
        assert_eq!(r.push(&v), Some(p.clone()));
        // Padding after the packet is cut by the length field.
        let mut padded = fragments(&p, 0).remove(0);
        padded.resize(20, 0);
        assert_eq!(r.push(&padded), Some(p));
    }

    #[test]
    fn only_the_tunnel_port_carries_mavlink() {
        assert_eq!(tunnel_payload(&tunnel_packet(b"xy")), Some(&b"xy"[..]));
        assert_eq!(tunnel_payload(&null_packet()), None);
        assert_eq!(tunnel_payload(&[0x0C, 1, 2]), None, "console port");
        assert_eq!(tunnel_payload(&[0xA1, 1]), None, "port 10 channel 1");
        assert_eq!(tunnel_payload(&[]), None);
    }
}

mod profiles {
    use oxideck::ble_profile::*;

    const U_SERVICE: u128 = 0x0000_0201_1C7F_4F9E_947B_43B7_C00A_9A08;

    fn good() -> String {
        BUNDLED[0].1.to_string()
    }

    #[test]
    fn the_bundled_profile_carries_the_numbers_measured_on_the_device() {
        let all = parse_all(BUNDLED).expect("bundled profiles parse");
        assert_eq!(all.len(), BUNDLED.len());
        let p = all.iter().find(|p| p.id == "crazyflie-2").unwrap();
        assert_eq!(p.display_name, "Crazyflie 2.x");
        assert_eq!(p.name_prefixes, ["Crazyflie", "Bitcraze"]);
        assert_eq!(p.service_uuid, U_SERVICE);
        assert_eq!(p.up_uuid, 0x0000_0203_1C7F_4F9E_947B_43B7_C00A_9A08);
        assert_eq!(p.down_uuid, 0x0000_0204_1C7F_4F9E_947B_43B7_C00A_9A08);
        assert_eq!(p.value_max, 20);
        let Framing::Crtp(f) = p.framing;
        assert_eq!(f.tunnel_port, 10);
        assert_eq!(f.tunnel_channel, 0);
        assert_eq!(f.tunnel_header(), 0xAC);
        assert_eq!(f.piece, 18);
        assert_eq!(f.null_header, 0xF3);
        assert_eq!(f.length_rule, LengthRule::LenMinusOne);
        assert_eq!(f.value_max, 20);
        let t = p.timing;
        // The pace measured on the bench: one value at a time, 45 ms apart.
        assert_eq!(t.poll_period_us, 45_000);
        assert_eq!(t.uplink_spacing_us, 45_000);
        assert_eq!(t.uplink_burst, 1);
        assert_eq!(t.silent_us, 1_000_000);
        assert_eq!(t.reconnect_silence_us, 2_000_000);
        assert_eq!(t.reconnect_period_us, 2_000_000);
        assert_eq!(t.quality_window_us, 1_000_000);
    }

    #[test]
    fn every_file_in_the_profile_directory_is_bundled() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../ble-profiles");
        let mut on_disk: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".toml"))
            .collect();
        on_disk.sort();
        let mut listed: Vec<String> = BUNDLED.iter().map(|(n, _)| (*n).to_string()).collect();
        listed.sort();
        assert_eq!(on_disk, listed, "a profile file is missing from BUNDLED");
        for (name, text) in BUNDLED {
            let disk = std::fs::read_to_string(dir.join(name)).unwrap();
            assert!(
                disk.lines().eq(text.lines()),
                "{name} differs from its bundled copy"
            );
        }
    }

    fn refused(text: &str) -> String {
        BleProfile::parse("broken.toml", text).expect_err("must be refused")
    }

    #[test]
    fn an_invalid_profile_is_refused_with_the_file_named() {
        let bad_uuid = good().replace("00000203-1C7F-4F9E-947B-43B7C00A9A08", "not-a-uuid");
        let e = refused(&bad_uuid);
        assert!(
            e.starts_with("broken.toml:") && e.contains("up_uuid"),
            "{e}"
        );
        let zero_size = good().replace("piece = 18", "piece = 0");
        let e = refused(&zero_size);
        assert!(e.starts_with("broken.toml:") && e.contains("piece"), "{e}");
        let zero_time = good().replace("uplink_spacing_us = 45000", "uplink_spacing_us = 0");
        assert!(refused(&zero_time).contains("uplink_spacing_us"));
        let framing = good().replace("kind = \"crtp\"", "kind = \"morse\"");
        let e = refused(&framing);
        assert!(e.starts_with("broken.toml:") && e.contains("morse"), "{e}");
        let rule = good().replace("len-minus-one", "sideways");
        assert!(refused(&rule).contains("length_rule"));
        let small = good().replace("value_max = 20", "value_max = 4");
        assert!(refused(&small).contains("piece"));
        let port = good().replace("tunnel_port = 10", "tunnel_port = 16");
        assert!(refused(&port).contains("tunnel_port"));
        let extra = format!(
            "{}
surprise = 1
",
            good()
        );
        assert!(refused(&extra).starts_with("broken.toml:"));
        assert!(refused("display_name = \"x\"").starts_with("broken.toml:"));
        assert!(refused("this is not toml").starts_with("broken.toml:"));
    }

    #[test]
    fn two_profiles_with_one_id_are_refused() {
        let g = good();
        let e = parse_all(&[("a.toml", &g), ("a.toml", &g)]).unwrap_err();
        assert!(e.contains("duplicate"), "{e}");
    }

    fn two_profiles() -> Vec<BleProfile> {
        let g = good();
        let other = g
            .replace(
                "display_name = \"Crazyflie 2.x\"",
                "display_name = \"Other\"",
            )
            .replace("[\"Crazyflie\", \"Bitcraze\"]", "[\"Other\"]")
            .replace("00000201-", "0000AAAA-");
        parse_all(&[("first.toml", &g), ("second.toml", &other)]).unwrap()
    }

    #[test]
    fn a_device_is_matched_by_name_prefix_or_by_advertised_service() {
        let ps = two_profiles();
        let by_name = match_device(&ps, Some("Crazyflie-1A2B"), &[]).unwrap();
        assert_eq!(by_name.id, "first");
        assert_eq!(
            match_device(&ps, Some("Bitcraze x"), &[]).unwrap().id,
            "first"
        );
        assert_eq!(
            match_device(&ps, Some("Other 7"), &[]).unwrap().id,
            "second"
        );
        // No name at all, but the service is advertised.
        let svc = ps[1].service_uuid;
        assert_eq!(match_device(&ps, None, &[1, svc]).unwrap().id, "second");
        // The service wins over a name that points to the other profile.
        assert_eq!(
            match_device(&ps, Some("Crazyflie"), &[svc]).unwrap().id,
            "second"
        );
    }

    #[test]
    fn an_unknown_device_is_not_listed() {
        let ps = two_profiles();
        assert!(match_device(&ps, Some("Headphones"), &[]).is_none());
        assert!(match_device(&ps, None, &[]).is_none());
        assert!(match_device(&ps, Some(""), &[0x180F]).is_none());
        assert!(match_device(&[], Some("Crazyflie"), &[U_SERVICE]).is_none());
    }

    #[test]
    fn a_choice_carries_the_profile_and_the_device() {
        let c = choice("crazyflie-2", "hci0/dev_AA_BB");
        assert_eq!(split_choice(&c), Some(("crazyflie-2", "hci0/dev_AA_BB")));
        assert_eq!(split_choice("no-separator"), None);
        assert_eq!(split_choice("|dev"), None);
        assert_eq!(split_choice("profile|"), None);
        assert!(find("crazyflie-2").is_some());
        assert!(find("nothing").is_none());
    }
}

mod tunnel {
    use super::support::*;
    use oxideck::crtp_tunnel::*;

    /// Everything the tunnel sends until its queue is empty, calling it
    /// once per profile spacing (what the uplink budget allows per call).
    fn drain(t: &mut CrtpTunnel) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        let mut now = 0;
        loop {
            out.extend(t.take_uplink(now));
            if t.queued() == 0 {
                return out;
            }
            now += timing().uplink_spacing_us;
        }
    }

    #[test]
    fn frames_go_up_in_pieces_of_at_most_18_bytes_in_order() {
        let mut t = tunnel();
        let frame: Vec<u8> = (0..45).collect();
        assert!(t.queue(&frame, false));
        let up = drain(&mut t);
        assert_eq!(up.len(), 3);
        let mut joined: Vec<u8> = Vec::new();
        for p in &up {
            assert!(p.len() - 1 <= piece());
            joined.extend(tunnel_payload(p).unwrap());
        }
        assert_eq!(joined, frame);
    }

    #[test]
    fn with_nothing_to_send_a_null_packet_polls_at_the_profiles_period() {
        let mut t = tunnel();
        let mut nulls = 0;
        // The telemetry pump's tick for 10 s.
        let mut now = 0;
        while now < 10_000_000 {
            for p in t.take_uplink(now) {
                assert_eq!(p, null_packet());
                nulls += 1;
            }
            now += pump_tick_us();
        }
        let expected = 10_000_000 / on_the_pump(timing().poll_period_us);
        assert!(
            nulls >= expected - 5 && nulls <= expected + 5,
            "{nulls} nulls in 10 s"
        );
    }

    #[test]
    fn pieces_replace_null_packets_and_the_burst_is_capped() {
        let mut t = tunnel();
        let _ = t.take_uplink(0);
        assert!(t.queue(&[1u8; 200], false));
        // Long after: at most the profile's burst of packets, all pieces.
        let up = t.take_uplink(4 * timing().uplink_burst * timing().uplink_spacing_us);
        assert_eq!(up.len() as u64, timing().uplink_burst);
        assert!(up.iter().all(|p| p[0] == tunnel_header()));
    }

    #[test]
    fn urgent_frames_overtake_waiting_ones_but_never_cut_a_frame() {
        let mut t = tunnel();
        let a: Vec<u8> = vec![0xA0; 30];
        let b: Vec<u8> = vec![0xB0; 30];
        let stick: Vec<u8> = vec![0x5C; 23];
        // Spend the whole burst budget on null packets.
        let _ = t.take_uplink(0);
        assert_eq!(t.take_uplink(1_000_000).len() as u64, timing().uplink_burst);
        assert!(t.queue(&a, false));
        assert!(t.queue(&b, false));
        // One packet's budget: the first piece of `a` goes up, then the
        // sticks are queued.
        let up = t.take_uplink(1_000_000 + timing().uplink_spacing_us);
        assert_eq!(up.len(), 1);
        assert!(t.queue(&stick, true));
        let mut stream = tunnel_payload(&up[0]).unwrap().to_vec();
        let mut now = 1_000_000 + timing().uplink_spacing_us;
        while t.queued() > 0 {
            now += 20_000;
            for p in t.take_uplink(now) {
                stream.extend(tunnel_payload(&p).unwrap_or(&[]));
            }
        }
        let mut want = a.clone();
        want.extend(&stick);
        want.extend(&b);
        assert_eq!(stream, want, "a finished, then the sticks, then b");
    }

    #[test]
    fn a_frame_that_does_not_fit_is_refused_whole() {
        let mut t = tunnel();
        assert!(t.queue(&vec![0u8; UPLINK_QUEUE_MAX - 10], false));
        assert!(!t.queue(&[0u8; 20], false));
        assert_eq!(t.queued(), UPLINK_QUEUE_MAX - 10);
        assert_eq!(t.stats(0).refused_frames, 1);
    }

    #[test]
    fn an_urgent_frame_makes_room_by_dropping_the_oldest_waiting_ordinary_ones() {
        let mut t = tunnel();
        // A full queue of parameter requests.
        for _ in 0..UPLINK_QUEUE_MAX / 32 {
            assert!(t.queue(&[0x11u8; 32], false));
        }
        assert!(!t.queue(&[0x11u8; 32], false));
        // The heartbeat still goes in, and goes up first.
        let heartbeat = [0x48u8; 21];
        assert!(t.queue(&heartbeat, true));
        assert!(t.queued() <= UPLINK_QUEUE_MAX);
        assert_eq!(t.stats(0).refused_frames, 2, "one refused, one dropped");
        let up = drain(&mut t);
        let mut stream: Vec<u8> = Vec::new();
        for p in &up {
            stream.extend(tunnel_payload(p).unwrap_or(&[]));
        }
        assert_eq!(&stream[..21], &heartbeat);
    }

    /// A carrier that only counts writes and reports a settable backlog.
    struct Backlogged {
        writes: std::sync::Arc<std::sync::atomic::AtomicUsize>,
        backlog: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    }

    impl GattCarrier for Backlogged {
        fn write(&mut self, _value: &[u8]) -> Result<(), String> {
            self.writes
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Ok(())
        }
        fn notifications(&mut self) -> Vec<Vec<u8>> {
            Vec::new()
        }
        fn connected(&self) -> bool {
            true
        }
        fn backlog(&self) -> usize {
            self.backlog.load(std::sync::atomic::Ordering::Relaxed)
        }
    }

    #[test]
    fn the_tunnel_makes_no_new_packets_while_the_carrier_has_a_backlog() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};
        let writes = Arc::new(AtomicUsize::new(0));
        let backlog = Arc::new(AtomicUsize::new(0));
        let mut link = CarrierLink::new(
            Box::new(Backlogged {
                writes: writes.clone(),
                backlog: backlog.clone(),
            }),
            profile(),
        );
        // The device cannot keep up: values wait in the carrier.
        backlog.store(5, Ordering::Relaxed);
        let mut now = 0;
        for _ in 0..100 {
            link.flush(now);
            now += pump_tick_us();
        }
        assert_eq!(writes.load(Ordering::Relaxed), 0, "nothing while it waits");
        // It caught up: the pace is the profile's again.
        backlog.store(0, Ordering::Relaxed);
        let before = now;
        while now < before + 10_000_000 {
            link.flush(now);
            now += pump_tick_us();
        }
        let sent = writes.load(Ordering::Relaxed) as u64;
        let expected = 10_000_000 / on_the_pump(timing().poll_period_us);
        assert!(
            sent + 5 >= expected && sent <= expected + 5,
            "{sent} writes in 10 s, expected about {expected}"
        );
    }

    #[test]
    fn downlink_pieces_are_handed_on_and_nulls_only_count() {
        let mut t = tunnel();
        assert_eq!(t.on_downlink(5, &null_packet()), None);
        assert_eq!(t.on_downlink(6, &tunnel_packet(b"hi")), Some(&b"hi"[..]));
        let s = t.stats(10);
        assert_eq!(s.down_per_s, 2);
        assert_eq!(s.pieces_down, 1);
        assert_eq!(s.silent_us, Some(4));
    }

    #[test]
    fn quality_is_answers_per_packet_sent_and_silence_is_measured() {
        let mut t = tunnel();
        let mut now = 0;
        for k in 0..50 {
            let n = t.take_uplink(now).len();
            // Half of the answers are lost.
            for _ in 0..n {
                if k % 2 == 0 {
                    let _ = t.on_downlink(now, &null_packet());
                }
            }
            now += 20_000;
        }
        let q = t.stats(now).quality_pct.unwrap();
        assert!((40..=60).contains(&q), "quality {q} %");
        // Nothing comes down for 1.5 s.
        let s = t.stats(now + 1_500_000);
        assert!(s.silent_us.unwrap() > timing().silent_us);
    }

    #[test]
    fn reset_drops_what_waited_for_a_lost_link() {
        let mut t = tunnel();
        assert!(t.queue(&[1u8; 40], false));
        t.reset();
        assert_eq!(t.queued(), 0);
        assert!(t.take_uplink(1_000).iter().all(|p| p == &null_packet()));
    }
}

mod sticks {
    use oxideck::sticks::*;

    fn run(tick_us: u64, seconds: u64) -> (u32, u64) {
        let mut c = StickClock::default();
        let (mut n, mut last, mut gap) = (0u32, None::<u64>, 0u64);
        let mut now = 0;
        while now < seconds * 1_000_000 {
            if c.due(now) {
                n += 1;
                if let Some(l) = last {
                    gap = gap.max(now - l);
                }
                last = Some(now);
            }
            now += tick_us;
        }
        (n, gap)
    }

    #[test]
    fn sticks_go_out_at_25_hz_on_a_fine_tick() {
        let (n, gap) = run(10_000, 10);
        assert_eq!(n, 250);
        assert_eq!(gap, STICK_PERIOD_US);
    }

    #[test]
    fn on_the_30_hz_pump_they_average_25_hz_and_never_gap_near_the_rc_timeout() {
        let (n, gap) = run(33_333, 10);
        assert!((248..=252).contains(&n), "{n} frames in 10 s");
        // Far under the vehicle's 0.5 s RC timeout.
        assert!(gap <= 2 * 33_334, "worst gap {gap} us");
    }

    #[test]
    fn a_stopped_stream_starts_again_at_once_and_reports_its_rate() {
        let mut c = StickClock::default();
        for k in 0..25u64 {
            assert!(c.due(k * STICK_PERIOD_US));
        }
        assert!(c.running(24 * STICK_PERIOD_US));
        assert_eq!(c.rate_hz(24 * STICK_PERIOD_US + 1), 25);
        c.stop();
        assert!(!c.running(24 * STICK_PERIOD_US + 1));
        assert!(c.due(24 * STICK_PERIOD_US + 2));
    }

    #[test]
    fn a_caller_that_fell_behind_does_not_burst() {
        let mut c = StickClock::default();
        assert!(c.due(0));
        assert!(c.due(1_000_000));
        assert!(!c.due(1_000_001));
        assert!(c.due(1_000_000 + STICK_PERIOD_US));
    }
}

mod hop {
    use oxideck::hop::*;
    use oxideck::sticks::{THROTTLE_CLIMB, THROTTLE_DOWN, THROTTLE_HOLD};
    use oxideck::telemetry::{AckOutcome, CommandResult, FlightMode};

    const MS: u64 = 1_000;

    /// A vehicle as the hop sees it.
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
        link_up: bool,
        ui_alive: bool,
        ticket: u32,
    }

    impl Sim {
        fn new() -> Self {
            Self {
                now: 0,
                armed: false,
                mode: FlightMode::Disarmed,
                height: None,
                height_at: 0,
                tilt: 0.0,
                last_rx: 0,
                results: Vec::new(),
                refusal: None,
                link_up: true,
                ui_alive: true,
                ticket: 0,
            }
        }

        fn input(&self) -> HopInput<'_> {
            HopInput {
                vehicle_text: None,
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
                link_up: self.link_up,
                ui_alive: self.ui_alive,
            }
        }

        /// One 20 ms tick: the hop runs, its command gets a ticket.
        fn tick(&mut self, hop: &mut Hop) -> HopOutput {
            self.now += 20 * MS;
            let out = hop.update(&self.input());
            self.results.clear();
            if out.send.is_some() {
                self.ticket += 1;
                hop.sent(self.now, self.armed, Ok(Some(self.ticket)));
            }
            out
        }

        fn answer(&mut self, outcome: AckOutcome) {
            self.results.push(CommandResult {
                id: self.ticket,
                command: "x".into(),
                outcome,
            });
        }

        /// Fresh telemetry this tick.
        fn alive(&mut self) {
            self.last_rx = self.now;
        }
    }

    /// Runs the hop to the climb: arm and AltHold accepted and confirmed.
    fn to_climb(s: &mut Sim, hop: &mut Hop) {
        hop.start(s.now, HopSettings::default(), Ok(())).unwrap();
        let out = s.tick(hop);
        assert_eq!(out.send, Some(HopSend::Arm));
        assert_eq!(out.throttle, Some(THROTTLE_DOWN));
        s.answer(AckOutcome::Accepted);
        s.armed = true;
        s.mode = FlightMode::Stabilize;
        s.alive();
        let out = s.tick(hop);
        assert_eq!(out.send, Some(HopSend::AltHold));
        assert_eq!(hop.phase(), HopPhase::AltHold);
        s.answer(AckOutcome::Accepted);
        s.mode = FlightMode::AltHold;
        s.alive();
        let _ = s.tick(hop);
        assert_eq!(hop.phase(), HopPhase::Climb);
    }

    #[test]
    fn a_full_hop_climbs_on_the_height_hovers_lands_and_ends_done() {
        let (mut s, mut hop) = (Sim::new(), Hop::new());
        s.height = Some(0.0);
        s.height_at = 0;
        to_climb(&mut s, &mut hop);
        let mut out = s.tick(&mut hop);
        assert_eq!(out.throttle, Some(THROTTLE_CLIMB));
        // Height reports arrive; 0.3 m reached.
        for h in [0.1, 0.2, 0.31] {
            s.height = Some(h);
            s.height_at = s.now;
            s.alive();
            out = s.tick(&mut hop);
        }
        assert_eq!(hop.phase(), HopPhase::Hover);
        assert_eq!(out.throttle, Some(THROTTLE_HOLD));
        // 3 s of hover.
        let t0 = s.now;
        while hop.phase() == HopPhase::Hover {
            s.height_at = s.now;
            s.alive();
            out = s.tick(&mut hop);
        }
        let hover = s.now - t0;
        assert!(
            (3_000 * MS..3_100 * MS).contains(&hover),
            "hover {hover} us"
        );
        assert_eq!(hop.phase(), HopPhase::Land);
        assert_eq!(out.send, Some(HopSend::Land));
        assert_eq!(out.throttle, Some(THROTTLE_HOLD));
        s.answer(AckOutcome::Accepted);
        s.mode = FlightMode::Land;
        s.alive();
        let _ = s.tick(&mut hop);
        s.armed = false;
        s.alive();
        let out = s.tick(&mut hop);
        assert_eq!(hop.phase(), HopPhase::Done);
        assert_eq!(hop.reason(), None);
        assert_eq!(out.throttle, None, "the operator's neutral sticks again");
        assert_eq!(out.send, None);
    }

    #[test]
    fn without_a_height_the_climb_is_timed() {
        let (mut s, mut hop) = (Sim::new(), Hop::new());
        to_climb(&mut s, &mut hop);
        let t0 = s.now;
        while hop.phase() == HopPhase::Climb {
            s.alive();
            let _ = s.tick(&mut hop);
            assert!(s.now - t0 < 2_000 * MS);
        }
        let took = s.now - t0;
        let want = (CLIMB_DEFAULT_S * 1e6) as u64;
        assert!(took >= want && took <= want + 40 * MS, "climb {took} us");
        assert_eq!(hop.phase(), HopPhase::Hover);
        assert!(!hop.status(s.now).height_closed);
    }

    #[test]
    fn the_hop_starts_only_on_a_fresh_press_and_never_twice() {
        let (mut s, mut hop) = (Sim::new(), Hop::new());
        for _ in 0..50 {
            assert_eq!(s.tick(&mut hop).send, None, "idle sends nothing");
        }
        assert!(
            hop.start(s.now, HopSettings::default(), Err("card not green".into()))
                .is_err()
        );
        assert_eq!(hop.phase(), HopPhase::Idle);
        let bad = HopSettings {
            height_m: 2.0,
            ..HopSettings::default()
        };
        assert!(
            hop.start(s.now, bad, Ok(()))
                .unwrap_err()
                .contains("target height")
        );
        hop.start(s.now, HopSettings::default(), Ok(())).unwrap();
        assert!(hop.start(s.now, HopSettings::default(), Ok(())).is_err());
    }

    #[test]
    fn an_arm_refusal_aborts_with_the_vehicles_reason_and_is_not_retried() {
        let (mut s, mut hop) = (Sim::new(), Hop::new());
        hop.start(s.now, HopSettings::default(), Ok(())).unwrap();
        let _ = s.tick(&mut hop);
        s.answer(AckOutcome::Denied);
        s.refusal = Some((
            s.now,
            "arm refused: charging or on USB power: unplug".into(),
        ));
        s.alive();
        let _ = s.tick(&mut hop);
        assert_eq!(hop.phase(), HopPhase::Aborted);
        assert!(hop.reason().unwrap().contains("charging"));
        for _ in 0..200 {
            s.alive();
            assert_eq!(s.tick(&mut hop).send, None, "no retry");
        }
    }

    #[test]
    fn a_refusal_reason_that_follows_the_ack_is_the_one_shown() {
        let (mut s, mut hop) = (Sim::new(), Hop::new());
        hop.start(s.now, HopSettings::default(), Ok(())).unwrap();
        let _ = s.tick(&mut hop);
        s.answer(AckOutcome::Denied);
        s.alive();
        let _ = s.tick(&mut hop);
        assert_eq!(hop.phase(), HopPhase::Arming, "waits for the reason");
        s.refusal = Some((s.now, "arm refused: no RC".into()));
        s.alive();
        let _ = s.tick(&mut hop);
        assert_eq!(hop.phase(), HopPhase::Aborted);
        assert_eq!(hop.reason(), Some("arm refused: no RC"));
    }

    #[test]
    fn no_arm_answer_aborts() {
        let (mut s, mut hop) = (Sim::new(), Hop::new());
        hop.start(s.now, HopSettings::default(), Ok(())).unwrap();
        let _ = s.tick(&mut hop);
        s.answer(AckOutcome::NoAnswer);
        while hop.phase() == HopPhase::Arming {
            s.alive();
            let _ = s.tick(&mut hop);
            assert!(s.now < 2_000 * MS);
        }
        assert_eq!(hop.phase(), HopPhase::Aborted);
        assert!(hop.reason().unwrap().contains("no answer"));
    }

    #[test]
    fn an_arm_the_heartbeat_never_confirms_times_out() {
        let (mut s, mut hop) = (Sim::new(), Hop::new());
        hop.start(s.now, HopSettings::default(), Ok(())).unwrap();
        let _ = s.tick(&mut hop);
        s.answer(AckOutcome::Accepted);
        for _ in 0..100 {
            s.alive();
            let _ = s.tick(&mut hop);
        }
        assert_eq!(hop.phase(), HopPhase::Aborted);
        assert!(hop.reason().unwrap().contains("heartbeat did not confirm"));
    }

    #[test]
    fn an_althold_refusal_lands_the_armed_vehicle() {
        let (mut s, mut hop) = (Sim::new(), Hop::new());
        hop.start(s.now, HopSettings::default(), Ok(())).unwrap();
        let _ = s.tick(&mut hop);
        s.answer(AckOutcome::Accepted);
        s.armed = true;
        s.alive();
        let _ = s.tick(&mut hop);
        s.answer(AckOutcome::Denied);
        let mut out = s.tick(&mut hop);
        while hop.phase() == HopPhase::AltHold {
            s.alive();
            out = s.tick(&mut hop);
            assert!(s.now < 2_000 * MS);
        }
        assert_eq!(hop.phase(), HopPhase::Land);
        assert_eq!(out.send, Some(HopSend::Land));
        assert!(hop.reason().unwrap().contains("AltHold denied"));
    }

    #[test]
    fn tilt_over_the_limit_in_the_climb_lands() {
        let (mut s, mut hop) = (Sim::new(), Hop::new());
        to_climb(&mut s, &mut hop);
        s.tilt = TILT_LIMIT_RAD + 0.05;
        s.alive();
        let out = s.tick(&mut hop);
        assert_eq!(hop.phase(), HopPhase::Land);
        assert_eq!(out.send, Some(HopSend::Land));
        assert!(hop.reason().unwrap().contains("tilt"));
    }

    #[test]
    fn a_stale_height_once_used_lands() {
        let (mut s, mut hop) = (Sim::new(), Hop::new());
        s.height = Some(0.0);
        to_climb(&mut s, &mut hop);
        s.height_at = s.now;
        s.alive();
        let _ = s.tick(&mut hop);
        assert!(hop.status(s.now).height_closed);
        // Reports stop; everything else stays fresh.
        while hop.phase() == HopPhase::Climb {
            s.alive();
            let _ = s.tick(&mut hop);
        }
        // The climb cap (0.3 s) comes before 0.6 s of staleness: hover,
        // then the stale height lands it.
        while hop.phase() == HopPhase::Hover {
            s.alive();
            let _ = s.tick(&mut hop);
            assert!(s.now < 5_000 * MS);
        }
        assert_eq!(hop.phase(), HopPhase::Land);
        assert!(hop.reason().unwrap().contains("height report stale"));
    }

    #[test]
    fn lost_telemetry_in_the_hover_lands_and_stops_the_sticks() {
        let (mut s, mut hop) = (Sim::new(), Hop::new());
        to_climb(&mut s, &mut hop);
        while hop.phase() == HopPhase::Climb {
            s.alive();
            let _ = s.tick(&mut hop);
        }
        // Nothing more from the vehicle.
        let mut out = s.tick(&mut hop);
        while hop.phase() == HopPhase::Hover {
            out = s.tick(&mut hop);
        }
        assert_eq!(hop.phase(), HopPhase::Land);
        assert!(hop.reason().unwrap().contains("telemetry lost"));
        assert!(out.stop_sticks, "the vehicle's RC-loss landing takes over");
        assert_eq!(out.throttle, None);
    }

    #[test]
    fn a_dropped_link_or_a_silent_page_lands() {
        for what in ["link", "page"] {
            let (mut s, mut hop) = (Sim::new(), Hop::new());
            to_climb(&mut s, &mut hop);
            if what == "link" {
                s.link_up = false;
            } else {
                s.ui_alive = false;
            }
            s.alive();
            let out = s.tick(&mut hop);
            assert_eq!(hop.phase(), HopPhase::Land, "{what}");
            if what == "link" {
                assert!(hop.reason().unwrap().contains("link lost"));
                assert!(out.stop_sticks);
            } else {
                assert!(hop.reason().unwrap().contains("page"));
            }
        }
    }

    #[test]
    fn the_vehicle_leaving_althold_lands() {
        let (mut s, mut hop) = (Sim::new(), Hop::new());
        to_climb(&mut s, &mut hop);
        s.mode = FlightMode::Land;
        s.alive();
        let _ = s.tick(&mut hop);
        assert_eq!(hop.phase(), HopPhase::Land);
        assert!(hop.reason().unwrap().contains("left AltHold"));
    }

    #[test]
    fn a_land_the_vehicle_does_not_confirm_stops_the_sticks_and_warns_after_20_s() {
        let (mut s, mut hop) = (Sim::new(), Hop::new());
        to_climb(&mut s, &mut hop);
        hop.land(s.now).unwrap();
        let _ = s.tick(&mut hop);
        s.answer(AckOutcome::NoAnswer);
        s.alive();
        let out = s.tick(&mut hop);
        assert!(out.stop_sticks);
        assert!(
            hop.status(s.now)
                .warning
                .unwrap()
                .contains("RC-loss landing")
        );
        for _ in 0..1100 {
            s.alive();
            let _ = s.tick(&mut hop);
        }
        assert_eq!(hop.phase(), HopPhase::Land, "no automatic kill");
        assert!(hop.status(s.now).warning.unwrap().contains("press KILL"));
    }

    #[test]
    fn kill_is_honoured_in_every_phase_and_repeats_until_disarmed() {
        for at in [
            HopPhase::Idle,
            HopPhase::Arming,
            HopPhase::Climb,
            HopPhase::Hover,
            HopPhase::Land,
        ] {
            let (mut s, mut hop) = (Sim::new(), Hop::new());
            match at {
                HopPhase::Idle => {}
                HopPhase::Arming => {
                    hop.start(s.now, HopSettings::default(), Ok(())).unwrap();
                    let _ = s.tick(&mut hop);
                    // The vehicle armed; the heartbeat has not said so yet.
                    s.armed = true;
                }
                _ => {
                    to_climb(&mut s, &mut hop);
                    if at == HopPhase::Land {
                        hop.land(s.now).unwrap();
                    }
                    while hop.phase() != at {
                        s.alive();
                        let _ = s.tick(&mut hop);
                        assert!(s.now < 10_000 * MS, "{at:?} not reached");
                    }
                }
            }
            assert_eq!(hop.phase(), at);
            hop.kill(s.now);
            let mut kills = 0;
            for _ in 0..10 {
                s.alive();
                let out = s.tick(&mut hop);
                if out.send == Some(HopSend::Kill) {
                    kills += 1;
                }
                if hop.phase() == HopPhase::Kill {
                    assert_eq!(out.throttle, Some(THROTTLE_DOWN), "{at:?}");
                }
                if !s.armed {
                    break;
                }
            }
            if s.armed {
                assert_eq!(hop.phase(), HopPhase::Kill, "{at:?}");
                assert!(kills >= 2, "{at:?}: repeated every 100 ms, got {kills}");
                s.armed = false;
                s.alive();
                let _ = s.tick(&mut hop);
            } else {
                // Disarmed already: one forced disarm, confirmed at once.
                assert_eq!(kills, 1, "{at:?}");
                let _ = s.tick(&mut hop);
            }
            let out = s.tick(&mut hop);
            assert_eq!(hop.phase(), HopPhase::Killed, "{at:?}");
            assert_eq!(out.send, None);
        }
    }

    #[test]
    fn a_kill_the_heartbeat_never_confirms_ends_after_2_s_with_a_warning() {
        let (mut s, mut hop) = (Sim::new(), Hop::new());
        to_climb(&mut s, &mut hop);
        hop.kill(s.now);
        let mut kills = 0;
        while hop.phase() == HopPhase::Kill {
            s.alive();
            if s.tick(&mut hop).send == Some(HopSend::Kill) {
                kills += 1;
            }
        }
        assert_eq!(hop.phase(), HopPhase::Killed);
        assert!((19..=22).contains(&kills), "{kills} forced disarms in 2 s");
        assert!(hop.reason().unwrap().contains("not confirmed"));
    }

    #[test]
    fn every_limit_is_in_its_documented_range() {
        assert!((TARGET_HEIGHT_MIN_M..=TARGET_HEIGHT_MAX_M).contains(&TARGET_HEIGHT_DEFAULT_M));
        assert!((HOVER_MIN_S..=HOVER_MAX_S).contains(&HOVER_DEFAULT_S));
        assert!((CLIMB_MIN_S..=CLIMB_MAX_S).contains(&CLIMB_DEFAULT_S));
        assert!((TILT_LIMIT_RAD.to_degrees() - 20.0).abs() < 1e-3);
        assert_eq!(KILL_REPEAT_US, 100_000);
        assert!(HopSettings::default().validate().is_ok());
        assert_eq!(tilt_rad(0.0, 0.0), Some(0.0));
        assert!(tilt_rad(f32::NAN, 0.0).is_none());
    }
}

/// The MAVLink source through a fake BLE carrier against a fake vehicle.
mod end_to_end {
    use super::support::*;
    use mavlink::dialects::common::*;
    use mavlink::{MavHeader, MavlinkReader};
    use oxideck::ble_profile::BleProfile;
    use oxideck::crtp_tunnel::{GattCarrier, Reassembler};
    use oxideck::flight::{FlightPhase, FlightSettings};
    use oxideck::hop::{HopPhase, HopSettings};
    use oxideck::mavlink_link::{FrameBuffer, MavlinkSource};
    use oxideck::telemetry::{HopCommand, TelemetrySource};
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex, Once};

    const TICK_US: u64 = 33_333;

    fn log_dir_once() {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            let dir = std::env::temp_dir().join("oxideck-test-ble-logs");
            let _ = std::fs::create_dir_all(&dir);
            // Before any source of this test binary reads it.
            unsafe { std::env::set_var("OXIDECK_LOG_DIR", &dir) };
        });
    }

    /// Parameters of a vehicle set up for a hop (the checklist's needs and
    /// the nano values).
    fn params() -> Vec<(String, f32)> {
        let mut p: Vec<(String, f32)> = [
            ("RC_MAP_ROLL", 1.0),
            ("RC_MAP_PITCH", 2.0),
            ("RC_MAP_THR", 3.0),
            ("RC_MAP_YAW", 4.0),
            ("RC_ARM_CH", 0.0),
            ("RC_MODE_CH", 0.0),
            ("RC_RTL_CH", 0.0),
            ("RC_KILL_CH", 0.0),
            ("FRAME_TYPE", 0.0),
            ("ACC_OFF_X", 0.02),
            ("ACC_OFF_Y", -0.01),
            ("ACC_OFF_Z", 0.05),
            ("ACC_SCALE_X", 1.001),
            ("ACC_SCALE_Y", 0.998),
            ("ACC_SCALE_Z", 1.002),
            ("FS_HOLD_T", 0.0),
            ("RC_NEED", 1.0),
            ("TKO_ALT_MAX", 2.0),
        ]
        .iter()
        .map(|(n, v)| (n.to_string(), *v))
        .collect();
        for k in 1..=8 {
            p.push((format!("OUT{k}_FUNC"), -1.0));
        }
        p
    }

    /// Answers like the Oxipilot firmware on the radio (Oxipilot book,
    /// `reference/mavlink.md`, "Radio transport"; `modes-and-failsafe.md`).
    struct Vehicle {
        rx: FrameBuffer,
        /// Downlink queue (the firmware's 512-byte radio queue: a frame
        /// with no room is dropped whole).
        tx: VecDeque<u8>,
        seq: u8,
        armed: bool,
        mode: u32,
        height: f32,
        vz: f32,
        throttle: i16,
        last_stick_us: Option<u64>,
        stick_times: Vec<u64>,
        charging: bool,
        height_valid: bool,
        rc_lost: bool,
        params: Vec<(String, f32)>,
        arms: u32,
        kills: u32,
        modes: Vec<u32>,
        next: [u64; 6],
        rot: usize,
        /// `RC_NEED` (also in `params`): 1 arming needs RC frames, 0 a
        /// ground-station heartbeat within 3 s.
        rc_need: f32,
        /// When each ground-station HEARTBEAT arrived.
        gcs_hb: Vec<u64>,
        /// The ground-station loss failsafe ran (3 s without a heartbeat).
        gcs_lost: bool,
        armed_at: u64,
        /// The commanded take-off's set point, m.
        target_m: f32,
        takeoffs: u32,
        lands: u32,
        /// The next this many COMMAND_ACKs are lost.
        drop_acks: u32,
        /// Take-off commands are lost before they arrive.
        ignore_takeoff: bool,
        /// A thrust hop: (planned end of the hold, ramp s), and when its
        /// ramp down started.
        hop: Option<(u64, f32)>,
        hop_down_at: Option<u64>,
        hops: u32,
        /// Telemetry periods, us. The radio carries one packet down per
        /// packet up, so at the device's pace the vehicle's radio stream
        /// is thin: the autopilot guarantees attitude 2.5 Hz and height
        /// 1.25 Hz there (the fast link of the stick tests gets more).
        attitude_period_us: u64,
        height_period_us: u64,
    }

    impl Vehicle {
        fn new() -> Self {
            Self {
                rx: FrameBuffer::default(),
                tx: VecDeque::new(),
                seq: 0,
                armed: false,
                mode: 0,
                height: 0.0,
                vz: 0.0,
                throttle: 0,
                last_stick_us: None,
                stick_times: Vec::new(),
                charging: false,
                height_valid: true,
                rc_lost: false,
                params: params(),
                arms: 0,
                kills: 0,
                modes: Vec::new(),
                next: [0; 6],
                rot: 0,
                rc_need: 1.0,
                gcs_hb: Vec::new(),
                gcs_lost: false,
                armed_at: 0,
                target_m: 0.0,
                takeoffs: 0,
                lands: 0,
                drop_acks: 0,
                ignore_takeoff: false,
                hop: None,
                hop_down_at: None,
                hops: 0,
                attitude_period_us: 400_000,
                height_period_us: 800_000,
            }
        }

        /// Starts the thrust hop's ramp down now, saying why (once).
        fn hop_end(&mut self, now: u64, why: &str) {
            if self.hop.is_some() && self.hop_down_at.is_none() {
                self.hop_down_at = Some(now);
                self.text(
                    MavSeverity::MAV_SEVERITY_INFO,
                    &format!("thrust hop: {why}, ramping down"),
                );
            }
        }

        /// A vehicle that needs no RC (`RC_NEED` 0), with `extra`
        /// parameters more (a longer download).
        fn commanded(extra: usize) -> Self {
            let mut v = Self::new();
            v.rc_need = 0.0;
            for p in &mut v.params {
                if p.0 == "RC_NEED" {
                    p.1 = 0.0;
                }
            }
            for i in 0..extra {
                v.params.push((format!("X_{i}"), 0.0));
            }
            v
        }

        fn gcs_fresh(&self, now: u64) -> bool {
            self.gcs_hb.last().is_some_and(|t| now - t <= 3_000_000)
        }

        fn queue(&mut self, m: &MavMessage) {
            let mut v = Vec::new();
            let h = MavHeader {
                system_id: 1,
                component_id: 1,
                sequence: self.seq,
            };
            self.seq = self.seq.wrapping_add(1);
            mavlink::write_v2_msg(&mut v, h, m).unwrap();
            if self.tx.len() + v.len() <= 512 {
                self.tx.extend(v);
            }
        }

        fn text(&mut self, sev: MavSeverity, t: &str) {
            self.queue(&MavMessage::STATUSTEXT(STATUSTEXT_DATA {
                severity: sev,
                text: t.into(),
            }));
        }

        fn sticks_fresh(&self, now: u64) -> bool {
            self.last_stick_us.is_some_and(|t| now - t <= 500_000)
        }

        /// Why an arm would be refused now (the core's rules, the subset
        /// this test needs).
        fn refusal(&self, now: u64) -> Option<&'static str> {
            if self.charging {
                Some("charging or on USB power: unplug")
            } else if self.rc_need == 0.0 && !self.gcs_fresh(now) {
                Some("no ground station heartbeat")
            } else if self.rc_need != 0.0 && !self.sticks_fresh(now) {
                Some("no RC")
            } else if self.sticks_fresh(now) && self.throttle > 50 {
                Some("throttle not low")
            } else {
                None
            }
        }

        fn ack(&mut self, command: MavCmd, ok: bool) {
            if self.drop_acks > 0 {
                self.drop_acks -= 1;
                return;
            }
            self.queue(&MavMessage::COMMAND_ACK(COMMAND_ACK_DATA {
                command,
                result: if ok {
                    MavResult::MAV_RESULT_ACCEPTED
                } else {
                    MavResult::MAV_RESULT_DENIED
                },
            }));
        }

        fn param(&mut self, i: usize) {
            let n = self.params.len() as u16;
            if let Some((name, v)) = self.params.get(i).cloned() {
                self.queue(&MavMessage::PARAM_VALUE(PARAM_VALUE_DATA {
                    param_value: v,
                    param_count: n,
                    param_index: i as u16,
                    param_id: name.as_str().into(),
                    param_type: MavParamType::MAV_PARAM_TYPE_REAL32,
                }));
            }
        }

        fn handle(&mut self, now: u64, m: &MavMessage) {
            match m {
                MavMessage::HEARTBEAT(h) if h.mavtype == MavType::MAV_TYPE_GCS => {
                    self.gcs_hb.push(now);
                }
                MavMessage::MANUAL_CONTROL(c) => {
                    self.last_stick_us = Some(now);
                    self.stick_times.push(now);
                    self.throttle = c.z;
                }
                MavMessage::PARAM_REQUEST_LIST(_) => {
                    for i in 0..self.params.len() {
                        self.param(i);
                    }
                }
                MavMessage::PARAM_REQUEST_READ(r) => self.param(r.param_index as usize),
                MavMessage::COMMAND_LONG(c) => match c.command {
                    MavCmd::MAV_CMD_COMPONENT_ARM_DISARM if c.param1 == 1.0 => {
                        match self.refusal(now) {
                            Some(r) => {
                                self.ack(c.command, false);
                                self.text(
                                    MavSeverity::MAV_SEVERITY_WARNING,
                                    &format!("arm refused: {r}"),
                                );
                            }
                            None => {
                                if !self.armed {
                                    self.armed_at = now;
                                    self.arms += 1;
                                }
                                self.armed = true;
                                self.mode = 2;
                                self.gcs_lost = false;
                                self.rc_lost = false;
                                self.ack(c.command, true);
                            }
                        }
                    }
                    MavCmd::MAV_CMD_COMPONENT_ARM_DISARM => {
                        if c.param2 == 21196.0 {
                            self.kills += 1;
                            self.disarm();
                            self.height = 0.0;
                            self.ack(c.command, true);
                        } else if self.height > 0.05 {
                            self.ack(c.command, false);
                        } else {
                            self.disarm();
                            self.ack(c.command, true);
                        }
                    }
                    MavCmd::MAV_CMD_DO_SET_MODE => {
                        let m = c.param2 as u32;
                        self.mode = m;
                        self.modes.push(m);
                        self.ack(c.command, true);
                    }
                    MavCmd::MAV_CMD_NAV_TAKEOFF if self.ignore_takeoff => {}
                    MavCmd::MAV_CMD_NAV_TAKEOFF => {
                        self.takeoffs += 1;
                        let why = if !self.armed {
                            Some("refused: not armed")
                        } else if self.mode == 3 || self.height > 0.05 {
                            Some("refused: already so")
                        } else {
                            None
                        };
                        match why {
                            Some(t) => {
                                self.ack(c.command, false);
                                self.text(MavSeverity::MAV_SEVERITY_WARNING, t);
                            }
                            None => {
                                // TKO_ALT_MAX 2 m.
                                self.target_m = c.param7.min(2.0);
                                self.mode = 3;
                                self.ack(c.command, true);
                            }
                        }
                    }
                    MavCmd::MAV_CMD_USER_3 => {
                        self.hops += 1;
                        let why = if !self.armed {
                            Some("refused: not armed")
                        } else if self.hop.is_some() || self.height > 0.05 {
                            Some("refused: already so")
                        } else {
                            None
                        };
                        match why {
                            Some(t) => {
                                self.ack(c.command, false);
                                self.text(MavSeverity::MAV_SEVERITY_WARNING, t);
                            }
                            None => {
                                let hold_us = (c.param2 + c.param3) * 1e6;
                                self.hop = Some((now + hold_us as u64, c.param2));
                                self.hop_down_at = None;
                                self.ack(c.command, true);
                                self.text(
                                    MavSeverity::MAV_SEVERITY_INFO,
                                    &format!(
                                        "thrust hop: to {:.0}%, ramp {:.1} s, hold {:.1} s",
                                        c.param1 * 100.0,
                                        c.param2,
                                        c.param3
                                    ),
                                );
                            }
                        }
                    }
                    MavCmd::MAV_CMD_NAV_LAND if self.hop.is_some() => {
                        self.lands += 1;
                        self.hop_end(now, "Land");
                        self.ack(c.command, true);
                    }
                    MavCmd::MAV_CMD_NAV_LAND => {
                        self.lands += 1;
                        if self.armed {
                            self.mode = 7;
                            self.ack(c.command, true);
                        } else {
                            self.ack(c.command, false);
                            self.text(MavSeverity::MAV_SEVERITY_WARNING, "refused: not armed");
                        }
                    }
                    _ => self.ack(c.command, false),
                },
                _ => {}
            }
        }

        fn disarm(&mut self) {
            self.armed = false;
            self.mode = 0;
            self.vz = 0.0;
            self.hop = None;
            self.hop_down_at = None;
        }

        /// Takes the MAVLink bytes of a received tunnel piece.
        fn receive(&mut self, now: u64, bytes: &[u8]) {
            let mut msgs = Vec::new();
            self.rx.feed(bytes, |f| {
                match MavlinkReader::new(f).read_any_message::<MavMessage>() {
                    Ok((_, m)) => {
                        msgs.push(m);
                        true
                    }
                    Err(mavlink::error::MessageReadError::Io(_)) => false,
                    Err(_) => true,
                }
            });
            for m in msgs {
                self.handle(now, &m);
            }
        }

        /// One step of physics and telemetry.
        fn step(&mut self, now: u64, dt_s: f32) {
            // RC_NEED 1: RC frames are the supervision; RC_NEED 0: the
            // ground-station heartbeat is (a transmitter, once used, keeps
            // its own loss; not modelled).
            if self.armed && self.rc_need != 0.0 && !self.sticks_fresh(now) && !self.rc_lost {
                // The RC-loss chain: FS_HOLD_T 0, land at once.
                self.rc_lost = true;
                self.mode = 7;
                self.text(
                    MavSeverity::MAV_SEVERITY_CRITICAL,
                    "failsafe: RC lost, landing",
                );
            }
            if self.armed
                && self.rc_need == 0.0
                && !self.gcs_fresh(now)
                && !self.gcs_lost
                && self.hop.is_some()
            {
                // A thrust hop ramps down by itself, in Stabilize.
                self.gcs_lost = true;
                self.hop_end(now, "link lost");
            }
            if self.armed && self.rc_need == 0.0 && !self.gcs_fresh(now) && !self.gcs_lost {
                self.gcs_lost = true;
                self.mode = 7;
                self.text(
                    MavSeverity::MAV_SEVERITY_CRITICAL,
                    "failsafe: ground station lost, landing",
                );
            }
            // Armed in Stabilize on the ground without a take-off: the
            // idle disarm (DISARM_IDLE_T 5 s).
            // The thrust hop: the planned ramp down after the hold, the
            // disarm when it reaches idle (the ramp's time).
            if let Some((hold_end, ramp_s)) = self.hop {
                if now >= hold_end {
                    self.hop_end(now, "hold done");
                }
                if let Some(at) = self.hop_down_at
                    && now - at >= (ramp_s * 1e6) as u64
                {
                    self.disarm();
                }
            }
            if self.armed
                && self.hop.is_none()
                && self.mode == 2
                && self.height == 0.0
                && now - self.armed_at > 5_000_000
            {
                self.disarm();
                self.text(MavSeverity::MAV_SEVERITY_INFO, "disarmed: idle");
            }
            if self.armed {
                self.vz = match self.mode {
                    3 if self.sticks_fresh(now) => (f32::from(self.throttle) - 500.0) / 200.0,
                    // AltHold to the commanded set point (ALT_P 1.5 /s,
                    // at most 1 m/s).
                    3 => (1.5 * (self.target_m - self.height)).clamp(-1.0, 1.0),
                    7 => -0.5,
                    _ => 0.0,
                };
                self.height = (self.height + self.vz * dt_s).max(0.0);
                if self.mode == 7 && self.height == 0.0 {
                    self.disarm();
                }
            }
            let due = |next: &mut u64, period: u64| {
                if now >= *next {
                    *next = now + period;
                    true
                } else {
                    false
                }
            };
            let mut n = self.next;
            if due(&mut n[0], 1_000_000) {
                let mut base = MavModeFlag::MAV_MODE_FLAG_CUSTOM_MODE_ENABLED;
                if self.armed {
                    base |= MavModeFlag::MAV_MODE_FLAG_SAFETY_ARMED;
                }
                self.queue(&MavMessage::HEARTBEAT(HEARTBEAT_DATA {
                    custom_mode: self.mode,
                    mavtype: MavType::MAV_TYPE_QUADROTOR,
                    autopilot: MavAutopilot::MAV_AUTOPILOT_GENERIC,
                    base_mode: base,
                    system_status: if self.armed {
                        MavState::MAV_STATE_ACTIVE
                    } else {
                        MavState::MAV_STATE_STANDBY
                    },
                    mavlink_version: 3,
                }));
            }
            if due(&mut n[1], self.attitude_period_us) {
                self.queue(&MavMessage::ATTITUDE(ATTITUDE_DATA {
                    roll: 0.01,
                    pitch: -0.01,
                    ..ATTITUDE_DATA::DEFAULT
                }));
            }
            if due(&mut n[2], 1_000_000) {
                let bits = 0x1 | 0x2 | 0x0001_0000 | 0x0020_0000 | 0x0200_0000 | 0x1000_0000;
                let mut health = bits;
                if !self.sticks_fresh(now) {
                    health &= !0x0001_0000;
                }
                if !self.armed && self.refusal(now).is_some() {
                    health &= !0x1000_0000;
                }
                let s = MavSysStatusSensor::from_bits_retain(bits);
                self.queue(&MavMessage::SYS_STATUS(SYS_STATUS_DATA {
                    onboard_control_sensors_present: s,
                    onboard_control_sensors_enabled: s,
                    onboard_control_sensors_health: MavSysStatusSensor::from_bits_retain(health),
                    voltage_battery: 3_950,
                    current_battery: -1,
                    battery_remaining: -1,
                    ..SYS_STATUS_DATA::DEFAULT
                }));
            }
            if self.height_valid && due(&mut n[3], self.height_period_us) {
                self.queue(&MavMessage::LOCAL_POSITION_NED(LOCAL_POSITION_NED_DATA {
                    x: f32::NAN,
                    y: f32::NAN,
                    z: -self.height,
                    vx: f32::NAN,
                    vy: f32::NAN,
                    vz: -self.vz,
                    ..LOCAL_POSITION_NED_DATA::DEFAULT
                }));
            }
            if due(&mut n[4], 1_000_000) {
                const LINES: [&str; 4] = [
                    "Oxipilot ready, reset: power-on",
                    "firmware crc ok",
                    "params: loaded from flash",
                    "load 1s avg 31% max 35%, arm limit 80%",
                ];
                let l = LINES[self.rot % LINES.len()];
                self.rot += 1;
                self.text(MavSeverity::MAV_SEVERITY_INFO, l);
            }
            if due(&mut n[5], 2_000_000)
                && !self.armed
                && let Some(r) = self.refusal(now)
            {
                self.text(MavSeverity::MAV_SEVERITY_NOTICE, &format!("prearm: {r}"));
            }
            self.next = n;
        }
    }

    /// The radio side: the nRF51 between BLE and the vehicle, and the
    /// vehicle's one-answer-per-packet session (Oxipilot `crtp::link`).
    struct World {
        now: u64,
        connected: bool,
        /// Notifications reach OxiDeck this much later, us.
        delay_us: u64,
        /// Every n-th notification is lost (0: none).
        drop_every: u64,
        notified: u64,
        reasm: Reassembler,
        pid: u8,
        credits: u8,
        in_flight: VecDeque<(u64, Vec<u8>)>,
        writes: u64,
        vehicle: Vehicle,
    }

    impl World {
        fn new() -> Self {
            Self {
                now: 0,
                connected: true,
                delay_us: 15_000,
                drop_every: 0,
                notified: 0,
                reasm: reasm(),
                pid: 0,
                credits: 0,
                in_flight: VecDeque::new(),
                writes: 0,
                vehicle: Vehicle::new(),
            }
        }

        fn answer(&mut self) {
            while self.credits > 0 {
                self.credits -= 1;
                let n = self.vehicle.tx.len().min(piece());
                let packet = if n == 0 {
                    null_packet()
                } else {
                    let piece: Vec<u8> = self.vehicle.tx.drain(..n).collect();
                    tunnel_packet(&piece)
                };
                let pid = self.pid;
                self.pid = (self.pid + 1) & 3;
                for v in fragments(&packet, pid) {
                    self.notified += 1;
                    if self.drop_every > 0 && self.notified.is_multiple_of(self.drop_every) {
                        continue;
                    }
                    self.in_flight.push_back((self.now + self.delay_us, v));
                }
            }
        }
    }

    struct FakeCarrier(Arc<Mutex<World>>);

    impl GattCarrier for FakeCarrier {
        fn write(&mut self, value: &[u8]) -> Result<(), String> {
            let mut w = self.0.lock().unwrap();
            if !w.connected {
                return Err("not connected".into());
            }
            assert!(value.len() <= value_max(), "BLE value too long");
            w.writes += 1;
            if let Some(packet) = w.reasm.push(value) {
                let now = w.now;
                if let Some(bytes) = tunnel_payload(&packet) {
                    let bytes = bytes.to_vec();
                    w.vehicle.receive(now, &bytes);
                }
                w.credits = (w.credits + 1).min(4);
                w.answer();
            }
            Ok(())
        }

        fn notifications(&mut self) -> Vec<Vec<u8>> {
            let mut w = self.0.lock().unwrap();
            if !w.connected {
                w.in_flight.clear();
                return Vec::new();
            }
            let now = w.now;
            let mut out = Vec::new();
            while w.in_flight.front().is_some_and(|(t, _)| *t <= now) {
                out.push(w.in_flight.pop_front().unwrap().1);
            }
            out
        }

        fn connected(&self) -> bool {
            self.0.lock().unwrap().connected
        }
    }

    struct Bench {
        world: Arc<Mutex<World>>,
        src: MavlinkSource,
        events: Vec<String>,
    }

    impl Bench {
        /// The stick-driven hop's bench: an `RC_NEED` 1 vehicle, Sticks
        /// switched on.
        fn new() -> Self {
            let mut vehicle = Vehicle::new();
            // The fast link carries the radio stream the stick tests were
            // written against.
            vehicle.attitude_period_us = 125_000;
            vehicle.height_period_us = 200_000;
            let mut b = Self::with(vehicle, fast_profile());
            b.src.hop(HopCommand::Sticks(true)).unwrap();
            b
        }

        /// The commanded flight's bench: an `RC_NEED` 0 vehicle with
        /// `extra` parameters more, no sticks.
        fn commanded(extra: usize) -> Self {
            Self::with(Vehicle::commanded(extra), profile())
        }

        fn with(vehicle: Vehicle, profile: &'static BleProfile) -> Self {
            log_dir_once();
            let mut w = World::new();
            w.vehicle = vehicle;
            let world = Arc::new(Mutex::new(w));
            let src = MavlinkSource::open_tunnel(
                Box::new(FakeCarrier(world.clone())),
                profile,
                "test tunnel".into(),
            );
            Self {
                world,
                src,
                events: Vec::new(),
            }
        }

        fn flight_phase(&self) -> FlightPhase {
            self.src.hop_panel().unwrap().flight.phase
        }

        /// Until the panel's Take off is allowed.
        fn flight_ready(&mut self) {
            let ok = self.until(60.0, |b| b.src.hop_panel().unwrap().start_blocked.is_none());
            assert!(
                ok,
                "Take off never allowed: {:?}",
                self.src.hop_panel().unwrap().start_blocked
            );
        }

        /// Runs until the flight is in `phase`, recording the phases seen.
        fn flight_until(&mut self, max_s: f32, phase: FlightPhase) -> Vec<FlightPhase> {
            let mut seen = vec![self.flight_phase()];
            self.until(max_s, |b| {
                let p = b.flight_phase();
                if seen.last() != Some(&p) {
                    seen.push(p);
                }
                p == phase
            });
            seen
        }

        fn tick(&mut self) {
            {
                let mut w = self.world.lock().unwrap();
                w.now += TICK_US;
                let now = w.now;
                w.vehicle.step(now, TICK_US as f32 * 1e-6);
            }
            self.src.ui_ping();
            let _ = self.src.step(TICK_US as f32 * 1e-6);
            for e in self.src.drain_events() {
                self.events.push(e.text);
            }
            let _ = self.src.drain_results();
            let _ = self.src.drain_status();
        }

        fn run(&mut self, seconds: f32) {
            for _ in 0..(seconds * 1e6 / TICK_US as f32) as u32 {
                self.tick();
            }
        }

        fn until(&mut self, max_s: f32, mut done: impl FnMut(&mut Self) -> bool) -> bool {
            for _ in 0..(max_s * 1e6 / TICK_US as f32) as u32 {
                if done(self) {
                    return true;
                }
                self.tick();
            }
            done(self)
        }

        fn phase(&self) -> HopPhase {
            self.src.hop_panel().unwrap().hop.phase
        }

        fn ready(&mut self) {
            let ok = self.until(60.0, |b| {
                b.src.hop_panel().unwrap().stick_hop_blocked.is_none()
            });
            assert!(
                ok,
                "Take off never allowed: {:?}",
                self.src.hop_panel().unwrap().stick_hop_blocked
            );
        }
    }

    #[test]
    fn telemetry_flows_only_because_oxideck_polls_and_parameters_load() {
        let mut b = Bench::new();
        b.run(8.0);
        let w = b.world.lock().unwrap();
        // 50 packets a second at least (null packets, sticks, heartbeat).
        let per_s = w.writes as f32 / 8.0;
        assert!(per_s >= 45.0, "{per_s} writes/s");
        drop(w);
        let f = b.src.step(0.0);
        assert_eq!(f.params_received, f.params_total);
        assert!(f.params_total > 0);
        assert!(f.reported.battery);
        let link = b.src.hop_panel().unwrap().link.unwrap();
        assert!(link.connected);
        assert_eq!(link.quality_pct, Some(100));
        assert!(link.pieces_down > 100);
    }

    #[test]
    fn neutral_sticks_stream_at_25_hz_and_turn_the_card_green() {
        let mut b = Bench::new();
        b.ready();
        b.run(3.0);
        let w = b.world.lock().unwrap();
        let t = &w.vehicle.stick_times;
        // Averaged over the run: queued uplink traffic (parameter
        // requests) can delay single frames, never the rate.
        let span_s = (t[t.len() - 1] - t[0]) as f32 * 1e-6;
        let hz = (t.len() - 1) as f32 / span_s;
        assert!((24.5..=25.5).contains(&hz), "{hz:.2} Hz over {span_s:.1} s");
        let gap = t.windows(2).map(|p| p[1] - p[0]).max().unwrap();
        assert!(gap < 100_000, "worst stick gap {gap} us");
        assert_eq!(w.vehicle.throttle, 0);
    }

    #[test]
    fn a_hop_through_the_tunnel_climbs_hovers_lands_and_disarms() {
        let mut b = Bench::new();
        b.ready();
        let settings = HopSettings::default();
        b.src.hop(HopCommand::Start(settings)).unwrap();
        let mut top = 0.0f32;
        let mut phases = vec![b.phase()];
        let done = b.until(30.0, |b| {
            let w = b.world.lock().unwrap();
            top = top.max(w.vehicle.height);
            drop(w);
            let p = b.phase();
            if phases.last() != Some(&p) {
                phases.push(p);
            }
            p == HopPhase::Done
        });
        assert!(done, "phases {phases:?}, events {:?}", b.events);
        assert_eq!(
            phases,
            vec![
                HopPhase::Arming,
                HopPhase::AltHold,
                HopPhase::Climb,
                HopPhase::Hover,
                HopPhase::Land,
                HopPhase::Done
            ]
        );
        assert!(b.src.hop_panel().unwrap().hop.height_closed);
        assert!(
            (0.2..0.45).contains(&top),
            "top {top:.2} m for a {:.2} m target",
            settings.height_m
        );
        let w = b.world.lock().unwrap();
        assert!(!w.vehicle.armed);
        assert_eq!(w.vehicle.arms, 1, "armed once, on the press");
        assert_eq!(w.vehicle.modes, vec![3, 7]);
        assert!(!w.vehicle.rc_lost, "the sticks never stopped");
        drop(w);
        // Nothing arms again without a fresh press.
        b.run(5.0);
        assert_eq!(b.world.lock().unwrap().vehicle.arms, 1);
    }

    #[test]
    fn the_hop_survives_lost_notifications() {
        let mut b = Bench::new();
        b.world.lock().unwrap().drop_every = 23;
        b.ready();
        b.src
            .hop(HopCommand::Start(HopSettings::default()))
            .unwrap();
        let done = b.until(40.0, |b| {
            b.phase().startable() && b.phase() != HopPhase::Idle
        });
        assert!(done);
        let p = b.src.hop_panel().unwrap();
        assert!(!b.world.lock().unwrap().vehicle.armed);
        let q = p.link.unwrap().quality_pct.unwrap();
        assert!((90..100).contains(&q), "quality {q} %");
        println!("lossy hop ended {:?}: {:?}", p.hop.phase, p.hop.reason);
        // A lost piece may cost a frame (an ACK): then the hop stops early
        // and safely, it never hangs.
        assert!(
            matches!(p.hop.phase, HopPhase::Done | HopPhase::Aborted),
            "{:?} {:?}",
            p.hop.phase,
            p.hop.reason
        );
    }

    #[test]
    fn a_charging_vehicle_keeps_take_off_blocked_with_its_reason() {
        let mut b = Bench::new();
        b.world.lock().unwrap().vehicle.charging = true;
        b.run(10.0);
        let p = b.src.hop_panel().unwrap();
        let why = p.stick_hop_blocked.unwrap();
        assert!(why.contains("charging"), "{why}");
        assert!(
            b.src
                .hop(HopCommand::Start(HopSettings::default()))
                .is_err()
        );
        assert_eq!(b.phase(), HopPhase::Idle);
        assert_eq!(b.world.lock().unwrap().vehicle.arms, 0);
    }

    #[test]
    fn a_charger_plugged_in_after_the_card_went_green_aborts_on_the_arm_refusal() {
        let mut b = Bench::new();
        b.ready();
        b.world.lock().unwrap().vehicle.charging = true;
        b.src
            .hop(HopCommand::Start(HopSettings::default()))
            .unwrap();
        assert!(b.until(5.0, |b| b.phase() == HopPhase::Aborted));
        let p = b.src.hop_panel().unwrap();
        assert!(p.hop.reason.unwrap().contains("charging"));
        assert_eq!(b.world.lock().unwrap().vehicle.arms, 0);
    }

    #[test]
    fn a_link_lost_in_the_hover_stops_the_sticks_and_the_vehicle_lands_itself() {
        let mut b = Bench::new();
        b.ready();
        b.src
            .hop(HopCommand::Start(HopSettings::default()))
            .unwrap();
        assert!(b.until(10.0, |b| b.phase() == HopPhase::Hover));
        let sticks_before = b.world.lock().unwrap().vehicle.stick_times.len();
        b.world.lock().unwrap().connected = false;
        b.tick();
        assert_eq!(b.phase(), HopPhase::Land);
        let p = b.src.hop_panel().unwrap();
        assert!(p.hop.reason.unwrap().contains("link lost"));
        assert!(!p.sticks_streaming);
        assert_eq!(
            b.world.lock().unwrap().vehicle.stick_times.len(),
            sticks_before,
            "no stick frame after the link dropped"
        );
        // The vehicle's RC-loss chain lands and disarms it.
        let landed = b.until(10.0, |b| !b.world.lock().unwrap().vehicle.armed);
        assert!(landed);
        assert!(b.world.lock().unwrap().vehicle.rc_lost);
    }

    #[test]
    fn kill_in_the_hover_disarms_at_once() {
        let mut b = Bench::new();
        b.ready();
        b.src
            .hop(HopCommand::Start(HopSettings::default()))
            .unwrap();
        assert!(b.until(10.0, |b| b.phase() == HopPhase::Hover));
        b.src.hop(HopCommand::Kill).unwrap();
        assert!(b.until(3.0, |b| b.phase() == HopPhase::Killed));
        let w = b.world.lock().unwrap();
        assert!(!w.vehicle.armed);
        assert!(w.vehicle.kills >= 1);
        assert_eq!(w.vehicle.throttle, 0, "sticks down during the kill");
    }

    #[test]
    fn without_a_height_message_the_climb_is_timed() {
        let mut b = Bench::new();
        b.world.lock().unwrap().vehicle.height_valid = false;
        b.ready();
        b.src
            .hop(HopCommand::Start(HopSettings::default()))
            .unwrap();
        assert!(b.until(10.0, |b| b.phase() == HopPhase::Hover));
        assert!(!b.src.hop_panel().unwrap().hop.height_closed);
        assert!(b.until(30.0, |b| b.phase() == HopPhase::Done));
    }

    #[test]
    fn switching_sticks_off_stops_them_and_blocks_take_off() {
        let mut b = Bench::new();
        b.ready();
        b.src.hop(HopCommand::Sticks(false)).unwrap();
        b.run(1.0);
        let p = b.src.hop_panel().unwrap();
        assert!(!p.sticks_streaming);
        assert!(p.stick_hop_blocked.is_some());
        let n = b.world.lock().unwrap().vehicle.stick_times.len();
        b.run(1.0);
        assert_eq!(b.world.lock().unwrap().vehicle.stick_times.len(), n);
    }

    #[test]
    fn a_page_that_stops_pinging_stops_the_sticks() {
        let mut b = Bench::new();
        b.ready();
        let n0 = b.world.lock().unwrap().vehicle.stick_times.len();
        // Steps without a ping.
        for _ in 0..30 {
            b.world.lock().unwrap().now += TICK_US;
            let _ = b.src.step(TICK_US as f32 * 1e-6);
        }
        let n1 = b.world.lock().unwrap().vehicle.stick_times.len();
        // At most the 300 ms of grace.
        assert!(n1 - n0 <= 9, "{} frames without the page", n1 - n0);
    }

    // ---------- the commanded flight (no RC, no sticks) ----------

    /// The largest gap between ground-station heartbeats at the vehicle
    /// (and the first one's arrival), us.
    fn heartbeat_gaps(b: &Bench) -> (u64, u64) {
        let w = b.world.lock().unwrap();
        let t = &w.vehicle.gcs_hb;
        assert!(!t.is_empty(), "no ground-station heartbeat arrived");
        let worst = t.windows(2).map(|p| p[1] - p[0]).max().unwrap_or(0);
        (t[0], worst)
    }

    #[test]
    fn the_gcs_heartbeat_reaches_the_vehicle_at_least_once_a_second_through_a_parameter_download() {
        // 400 parameters: the download takes a while over the tunnel, and a
        // component that never answers keeps its requests coming.
        let mut b = Bench::commanded(400);
        b.run(1.0);
        b.src
            .command(oxideck::telemetry::Command::RequestComponentParams(157))
            .unwrap();
        b.run(4.0);
        let f = b.src.step(0.0);
        assert!(
            f.params_received < f.params_total,
            "still downloading at 5 s ({}/{})",
            f.params_received,
            f.params_total
        );
        b.run(25.0);
        let (first, worst) = heartbeat_gaps(&b);
        assert!(first <= 1_000_000, "first heartbeat at {first} us");
        assert!(worst <= 1_000_000, "worst heartbeat gap {worst} us");
        let link = b.src.hop_panel().unwrap().link.unwrap();
        println!(
            "heartbeat worst gap {worst} us; uplink frames refused or dropped: {}",
            link.refused_frames
        );
    }

    #[test]
    fn a_commanded_flight_through_the_tunnel_takes_off_holds_lands_and_disarms_without_sticks() {
        let mut b = Bench::commanded(0);
        b.flight_ready();
        let p = b.src.hop_panel().unwrap();
        assert_eq!(p.rc_need, Some(0.0));
        assert_eq!(p.tko_alt_max_m, Some(2.0));
        b.src
            .hop(HopCommand::Takeoff(FlightSettings::height()))
            .unwrap();
        let mut top = 0.0f32;
        let mut phases = vec![b.flight_phase()];
        let done = b.until(30.0, |b| {
            top = top.max(b.world.lock().unwrap().vehicle.height);
            let p = b.flight_phase();
            if phases.last() != Some(&p) {
                phases.push(p);
            }
            p == FlightPhase::Landed
        });
        assert!(done, "phases {phases:?}, events {:?}", b.events);
        assert_eq!(
            phases,
            vec![
                FlightPhase::Arming,
                FlightPhase::TakingOff,
                FlightPhase::Climbing,
                FlightPhase::Holding,
                FlightPhase::Landing,
                FlightPhase::Landed
            ]
        );
        // The default target: a low hop (flight::HEIGHT_DEFAULT_M).
        assert!((0.05..0.25).contains(&top), "top {top:.2} m");
        let w = b.world.lock().unwrap();
        assert!(!w.vehicle.armed);
        assert_eq!(
            (w.vehicle.arms, w.vehicle.takeoffs, w.vehicle.lands),
            (1, 1, 1)
        );
        assert!(w.vehicle.stick_times.is_empty(), "no stick frame at all");
        assert!(!w.vehicle.gcs_lost);
        drop(w);
        let (_, worst) = heartbeat_gaps(&b);
        assert!(worst <= 1_000_000, "worst heartbeat gap {worst} us");
        assert!(
            b.events.iter().any(|e| e.contains("take off to 0.10 m")),
            "{:?}",
            b.events
        );
        b.run(8.0);
        assert_eq!(
            b.world.lock().unwrap().vehicle.arms,
            1,
            "never again by itself"
        );
    }

    #[test]
    fn a_lost_take_off_ack_is_sent_again_and_the_flight_goes_on() {
        let mut b = Bench::commanded(0);
        b.flight_ready();
        b.src
            .hop(HopCommand::Takeoff(FlightSettings::height()))
            .unwrap();
        assert_eq!(
            b.flight_until(5.0, FlightPhase::TakingOff).last(),
            Some(&FlightPhase::TakingOff)
        );
        b.world.lock().unwrap().vehicle.drop_acks = 1;
        let seen = b.flight_until(30.0, FlightPhase::Landed);
        assert_eq!(
            seen.last(),
            Some(&FlightPhase::Landed),
            "{seen:?} {:?}",
            b.events
        );
        assert!(!b.world.lock().unwrap().vehicle.armed);
    }

    #[test]
    fn take_off_commands_that_never_arrive_end_on_the_ground_disarmed() {
        let mut b = Bench::commanded(0);
        b.world.lock().unwrap().vehicle.ignore_takeoff = true;
        b.flight_ready();
        b.src
            .hop(HopCommand::Takeoff(FlightSettings::height()))
            .unwrap();
        let seen = b.flight_until(15.0, FlightPhase::Aborted);
        assert_eq!(seen.last(), Some(&FlightPhase::Aborted), "{seen:?}");
        let p = b.src.hop_panel().unwrap();
        println!("ended: {:?}", p.flight.reason);
        assert!(!b.world.lock().unwrap().vehicle.armed);
        assert!(b.world.lock().unwrap().vehicle.height == 0.0);
    }

    #[test]
    fn a_link_lost_in_the_hold_leaves_the_landing_to_the_vehicle() {
        let mut b = Bench::commanded(0);
        b.flight_ready();
        b.src
            .hop(HopCommand::Takeoff(FlightSettings::height_of(0.3, 10.0)))
            .unwrap();
        assert_eq!(
            b.flight_until(10.0, FlightPhase::Holding).last(),
            Some(&FlightPhase::Holding)
        );
        b.world.lock().unwrap().connected = false;
        b.tick();
        assert_eq!(b.flight_phase(), FlightPhase::LinkLost);
        let p = b.src.hop_panel().unwrap();
        assert!(p.flight.reason.unwrap().contains("lands by itself"));
        // Silence: the vehicle's ground-station failsafe lands and disarms.
        let landed = b.until(10.0, |b| !b.world.lock().unwrap().vehicle.armed);
        assert!(landed);
        assert!(b.world.lock().unwrap().vehicle.gcs_lost);
        assert_eq!(b.world.lock().unwrap().vehicle.lands, 0, "nothing was sent");
        b.world.lock().unwrap().connected = true;
        let seen = b.flight_until(10.0, FlightPhase::Landed);
        assert_eq!(seen.last(), Some(&FlightPhase::Landed), "{seen:?}");
    }

    #[test]
    fn stop_motors_in_the_climb_disarms_at_once() {
        let mut b = Bench::commanded(0);
        b.flight_ready();
        b.src
            .hop(HopCommand::Takeoff(FlightSettings::height()))
            .unwrap();
        b.flight_until(10.0, FlightPhase::Climbing);
        b.src.hop(HopCommand::Kill).unwrap();
        let seen = b.flight_until(3.0, FlightPhase::MotorsStopped);
        assert_eq!(seen.last(), Some(&FlightPhase::MotorsStopped), "{seen:?}");
        let w = b.world.lock().unwrap();
        assert!(!w.vehicle.armed);
        assert!(w.vehicle.kills >= 1);
    }

    #[test]
    fn land_in_the_climb_lands_and_ends_landed() {
        let mut b = Bench::commanded(0);
        b.flight_ready();
        b.src
            .hop(HopCommand::Takeoff(FlightSettings::height()))
            .unwrap();
        b.flight_until(10.0, FlightPhase::Climbing);
        b.run(0.3);
        b.src.hop(HopCommand::Land).unwrap();
        let seen = b.flight_until(15.0, FlightPhase::Landed);
        assert_eq!(seen.last(), Some(&FlightPhase::Landed), "{seen:?}");
        let p = b.src.hop_panel().unwrap();
        assert_eq!(p.flight.reason.as_deref(), Some("operator pressed Land"));
    }

    #[test]
    fn rc_need_1_is_reported_and_take_off_stays_blocked_without_rc() {
        let mut b = Bench::with(Vehicle::new(), profile());
        // The parameters take longer at the device's pace.
        assert!(b.until(30.0, |b| b.src.hop_panel().unwrap().rc_need.is_some()));
        b.run(2.0);
        let p = b.src.hop_panel().unwrap();
        assert_eq!(p.rc_need, Some(1.0));
        let why = p.start_blocked.unwrap();
        assert!(why.contains("no RC"), "{why}");
    }

    #[test]
    fn streaming_sticks_block_the_commanded_take_off() {
        let mut b = Bench::commanded(0);
        b.flight_ready();
        b.src.hop(HopCommand::Sticks(true)).unwrap();
        b.run(0.5);
        let why = b.src.hop_panel().unwrap().start_blocked.unwrap();
        assert!(why.contains("virtual sticks"), "{why}");
        b.src.hop(HopCommand::Sticks(false)).unwrap();
        b.run(0.2);
        b.src
            .hop(HopCommand::Takeoff(FlightSettings::height()))
            .unwrap();
        // While it runs, sticks cannot be switched on.
        assert!(b.src.hop(HopCommand::Sticks(true)).is_err());
    }

    #[test]
    fn a_thrust_hop_arms_sends_the_hop_and_ends_when_the_vehicle_disarms() {
        let mut b = Bench::commanded(0);
        b.flight_ready();
        b.src
            .hop(HopCommand::Takeoff(FlightSettings::thrust(20.0, 1.0, 0.5)))
            .unwrap();
        let seen = b.flight_until(15.0, FlightPhase::Landed);
        assert_eq!(seen.last(), Some(&FlightPhase::Landed), "{seen:?}");
        assert!(seen.contains(&FlightPhase::Hopping), "{seen:?}");
        let p = b.src.hop_panel().unwrap();
        assert_eq!(p.flight.reason, None, "the planned end is no fault");
        let w = b.world.lock().unwrap();
        assert_eq!(
            (w.vehicle.hops, w.vehicle.takeoffs, w.vehicle.lands),
            (1, 0, 0)
        );
        assert!(!w.vehicle.armed);
    }

    #[test]
    fn land_in_a_thrust_hop_makes_the_vehicle_ramp_down() {
        let mut b = Bench::commanded(0);
        b.flight_ready();
        b.src
            .hop(HopCommand::Takeoff(FlightSettings::thrust(20.0, 1.0, 5.0)))
            .unwrap();
        b.flight_until(10.0, FlightPhase::Hopping);
        b.run(1.5);
        b.src.hop(HopCommand::Land).unwrap();
        let seen = b.flight_until(10.0, FlightPhase::Landed);
        assert_eq!(seen.last(), Some(&FlightPhase::Landed), "{seen:?}");
        assert_eq!(
            b.src.hop_panel().unwrap().flight.reason.as_deref(),
            Some("operator pressed Land")
        );
        assert_eq!(b.world.lock().unwrap().vehicle.lands, 1);
    }

    #[test]
    fn a_link_lost_in_a_thrust_hop_leaves_the_ramp_down_to_the_vehicle() {
        let mut b = Bench::commanded(0);
        b.flight_ready();
        b.src
            .hop(HopCommand::Takeoff(FlightSettings::thrust(20.0, 1.0, 10.0)))
            .unwrap();
        b.flight_until(10.0, FlightPhase::Hopping);
        b.world.lock().unwrap().connected = false;
        b.run(0.5);
        let p = b.src.hop_panel().unwrap();
        assert_eq!(p.flight.phase, FlightPhase::LinkLost);
        assert!(
            p.flight
                .reason
                .unwrap()
                .contains("ramps its thrust hop down by itself"),
            "the operator is told nothing can be sent"
        );
        let down = b.until(10.0, |b| !b.world.lock().unwrap().vehicle.armed);
        assert!(down);
        assert_eq!(b.world.lock().unwrap().vehicle.lands, 0, "nothing was sent");
        b.world.lock().unwrap().connected = true;
        let seen = b.flight_until(10.0, FlightPhase::Landed);
        assert_eq!(seen.last(), Some(&FlightPhase::Landed), "{seen:?}");
    }

    #[test]
    fn an_uncalibrated_accelerometer_warns_the_thrust_hop_and_blocks_the_height_take_off() {
        let mut v = Vehicle::commanded(0);
        for p in &mut v.params {
            match p.0.as_str() {
                "ACC_OFF_X" | "ACC_OFF_Y" | "ACC_OFF_Z" => p.1 = 0.0,
                "ACC_SCALE_X" | "ACC_SCALE_Y" | "ACC_SCALE_Z" => p.1 = 1.0,
                _ => {}
            }
        }
        let mut b = Bench::with(v, profile());
        b.flight_ready();
        let p = b.src.hop_panel().unwrap();
        let why = p.height_start_blocked.unwrap();
        assert!(why.contains("Accelerometer calibration"), "{why}");
        assert!(
            p.start_warnings
                .iter()
                .any(|w| w.contains("Accelerometer calibration")),
            "{:?}",
            p.start_warnings
        );
        assert!(
            b.src
                .hop(HopCommand::Takeoff(FlightSettings::height()))
                .is_err()
        );
        b.src
            .hop(HopCommand::Takeoff(FlightSettings::thrust(20.0, 1.0, 0.5)))
            .unwrap();
        let w = b.src.hop_panel().unwrap().flight.warning.unwrap();
        assert!(w.contains("Accelerometer calibration"), "{w}");
        let seen = b.flight_until(15.0, FlightPhase::Landed);
        assert_eq!(seen.last(), Some(&FlightPhase::Landed), "{seen:?}");
    }
}

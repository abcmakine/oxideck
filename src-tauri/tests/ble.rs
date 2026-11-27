// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests of the Bluetooth LE profiles and link: the profile files and
//! device matching (`ble_profile`), the BLE fragmentation and the CRTP
//! tunnel (`crtp_tunnel`), and end-to-end runs of the MAVLink source
//! through a fake BLE carrier against a fake vehicle that answers like the
//! Oxipilot firmware: one radio packet down per packet up, the pre-arm
//! report, arming, the vehicle's own take-off and landing, Stop motors and
//! the ground-station heartbeat. Nothing here touches Bluetooth.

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

/// The MAVLink source through a fake BLE carrier against a fake vehicle.
mod end_to_end {
    use super::support::*;
    use mavlink::dialects::common::*;
    use mavlink::{MavHeader, MavlinkReader};
    use oxideck::crtp_tunnel::{GattCarrier, Reassembler};
    use oxideck::mavlink_link::{FrameBuffer, MavlinkSource};
    use oxideck::telemetry::{Command, TelemetrySource};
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

    /// Parameters of a vehicle that flies without RC (`RC_NEED` 0).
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
            ("RC_NEED", 0.0),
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
    /// `reference/mavlink.md`, "Radio transport"; `modes-and-failsafe.md`),
    /// for a vehicle with `RC_NEED` 0: the ground-station heartbeat is its
    /// supervision of the link.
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
        params: Vec<(String, f32)>,
        arms: u32,
        /// Forced disarms acted on.
        kills: u32,
        /// The next this many forced disarms are lost before they arrive.
        lose_kills: u32,
        next: [u64; 6],
        rot: usize,
        /// When each ground-station HEARTBEAT arrived.
        gcs_hb: Vec<u64>,
        /// The ground-station loss failsafe ran (3 s without a heartbeat).
        gcs_lost: bool,
        armed_at: u64,
        /// The commanded take-off's set point, m.
        target_m: f32,
        takeoffs: u32,
        lands: u32,
    }

    impl Vehicle {
        fn new(extra: usize) -> Self {
            let mut params = params();
            for i in 0..extra {
                params.push((format!("X_{i}"), 0.0));
            }
            Self {
                rx: FrameBuffer::default(),
                tx: VecDeque::new(),
                seq: 0,
                armed: false,
                mode: 0,
                height: 0.0,
                vz: 0.0,
                params,
                arms: 0,
                kills: 0,
                lose_kills: 0,
                next: [0; 6],
                rot: 0,
                gcs_hb: Vec::new(),
                gcs_lost: false,
                armed_at: 0,
                target_m: 0.0,
                takeoffs: 0,
                lands: 0,
            }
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

        /// Why an arm would be refused now (the core's rules, the subset
        /// this test needs).
        fn refusal(&self, now: u64) -> Option<&'static str> {
            (!self.gcs_fresh(now)).then_some("no ground station heartbeat")
        }

        fn ack(&mut self, command: MavCmd, ok: bool) {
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
                                self.ack(c.command, true);
                            }
                        }
                    }
                    MavCmd::MAV_CMD_COMPONENT_ARM_DISARM if c.param2 == 21196.0 => {
                        if self.lose_kills > 0 {
                            self.lose_kills -= 1;
                            return;
                        }
                        self.kills += 1;
                        self.disarm();
                        self.height = 0.0;
                        self.ack(c.command, true);
                    }
                    MavCmd::MAV_CMD_COMPONENT_ARM_DISARM => {
                        if self.height > 0.05 {
                            self.ack(c.command, false);
                        } else {
                            self.disarm();
                            self.ack(c.command, true);
                        }
                    }
                    MavCmd::MAV_CMD_DO_SET_MODE => {
                        self.mode = c.param2 as u32;
                        self.ack(c.command, true);
                    }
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
                                self.target_m = c.param7;
                                self.mode = 3;
                                self.ack(c.command, true);
                            }
                        }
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
            if self.armed && !self.gcs_fresh(now) && !self.gcs_lost {
                self.gcs_lost = true;
                self.mode = 7;
                self.text(
                    MavSeverity::MAV_SEVERITY_CRITICAL,
                    "failsafe: ground station lost, landing",
                );
            }
            // Armed in Stabilize on the ground without a take-off: the
            // idle disarm (DISARM_IDLE_T 5 s).
            if self.armed && self.mode == 2 && self.height == 0.0 && now - self.armed_at > 5_000_000
            {
                self.disarm();
                self.text(MavSeverity::MAV_SEVERITY_INFO, "disarmed: idle");
            }
            if self.armed {
                self.vz = match self.mode {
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
            // The radio carries one packet down per packet up, so at the
            // device's pace the stream is thin: attitude 2.5 Hz, height
            // 1.25 Hz.
            if due(&mut n[1], 400_000) {
                self.queue(&MavMessage::ATTITUDE(ATTITUDE_DATA {
                    roll: 0.01,
                    pitch: -0.01,
                    ..ATTITUDE_DATA::DEFAULT
                }));
            }
            if due(&mut n[2], 1_000_000) {
                // No RC receiver: its bit is present but never healthy.
                let bits = 0x1 | 0x2 | 0x0001_0000 | 0x0020_0000 | 0x0200_0000 | 0x1000_0000;
                let mut health = bits & !0x0001_0000;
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
            if due(&mut n[3], 800_000) {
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
                vehicle: Vehicle::new(0),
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
        /// A vehicle with `extra` parameters more (a longer download).
        fn new(extra: usize) -> Self {
            log_dir_once();
            let mut w = World::new();
            w.vehicle = Vehicle::new(extra);
            let world = Arc::new(Mutex::new(w));
            let src = MavlinkSource::open_tunnel(
                Box::new(FakeCarrier(world.clone())),
                profile(),
                "test tunnel".into(),
            );
            Self {
                world,
                src,
                events: Vec::new(),
            }
        }

        fn tick(&mut self) {
            {
                let mut w = self.world.lock().unwrap();
                w.now += TICK_US;
                let now = w.now;
                w.vehicle.step(now, TICK_US as f32 * 1e-6);
            }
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

        fn armed(&self) -> bool {
            self.world.lock().unwrap().vehicle.armed
        }

        /// Until the parameter list is complete, then arms the vehicle.
        fn arm(&mut self) {
            assert!(self.until(60.0, |b| b.src.fly_status().unwrap().params_complete));
            self.src.command(Command::Arm).unwrap();
            assert!(
                self.until(5.0, |b| b.armed()),
                "never armed: {:?}",
                self.events
            );
        }
    }

    #[test]
    fn telemetry_flows_only_because_oxideck_polls_and_parameters_load() {
        let mut b = Bench::new(0);
        b.run(20.0);
        let w = b.world.lock().unwrap();
        // At least one packet per poll period (null packets, pieces).
        let per_s = w.writes as f32 / 20.0;
        let expected = 1e6 / on_the_pump(timing().poll_period_us) as f32;
        assert!(
            per_s >= 0.9 * expected,
            "{per_s} writes/s, {expected} expected"
        );
        drop(w);
        let f = b.src.step(0.0);
        assert_eq!(f.params_received, f.params_total);
        assert!(f.params_total > 0);
        assert!(f.reported.battery);
        let s = b.src.fly_status().unwrap();
        assert_eq!(s.rc_need, Some(0.0));
        assert_eq!(s.tko_alt_max_m, Some(2.0));
        let link = s.link.unwrap();
        assert!(link.connected);
        assert_eq!(link.quality_pct, Some(100));
        assert!(link.pieces_down > 100);
    }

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
        let mut b = Bench::new(400);
        b.run(1.0);
        b.src.command(Command::RequestComponentParams(157)).unwrap();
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
        let link = b.src.fly_status().unwrap().link.unwrap();
        println!(
            "heartbeat worst gap {worst} us; uplink frames refused or dropped: {}",
            link.refused_frames
        );
    }

    #[test]
    fn take_off_to_tko_alt_max_and_land_through_the_tunnel_without_rc() {
        let mut b = Bench::new(0);
        b.arm();
        let h = b.src.fly_status().unwrap().tko_alt_max_m.unwrap();
        b.src.command(Command::Takeoff { height_m: h }).unwrap();
        let mut top = 0.0f32;
        assert!(b.until(10.0, |b| {
            top = top.max(b.world.lock().unwrap().vehicle.height);
            top > 1.8
        }));
        // The fly view reads the climb from LOCAL_POSITION_NED.
        assert!(b.until(3.0, |b| {
            b.src
                .fly_status()
                .unwrap()
                .height_m
                .is_some_and(|m| m > 1.0)
        }));
        b.src.command(Command::Land).unwrap();
        assert!(b.until(15.0, |b| !b.armed()), "events {:?}", b.events);
        let w = b.world.lock().unwrap();
        assert_eq!(
            (w.vehicle.arms, w.vehicle.takeoffs, w.vehicle.lands),
            (1, 1, 1)
        );
        assert!(!w.vehicle.gcs_lost);
        drop(w);
        let (_, worst) = heartbeat_gaps(&b);
        assert!(worst <= 1_000_000, "worst heartbeat gap {worst} us");
        assert!(
            b.events.iter().any(|e| e.contains("take off to 2.00 m")),
            "{:?}",
            b.events
        );
    }

    #[test]
    fn stop_motors_repeats_the_forced_disarm_until_the_vehicle_disarms() {
        let mut b = Bench::new(0);
        b.arm();
        b.src.command(Command::Takeoff { height_m: 2.0 }).unwrap();
        b.run(2.0);
        // The first two forced disarms are lost on the way.
        b.world.lock().unwrap().vehicle.lose_kills = 2;
        b.src.stop_motors().unwrap();
        assert!(b.src.fly_status().unwrap().stopping_motors);
        assert!(b.until(2.0, |b| !b.armed()), "events {:?}", b.events);
        assert_eq!(
            b.world.lock().unwrap().vehicle.lose_kills,
            0,
            "repeated past the lost ones"
        );
        // The vehicle's answer (or its heartbeat) ends the repeats; the few
        // sent while that answer was on its way are taken as well.
        assert!(b.until(1.0, |b| !b.src.fly_status().unwrap().stopping_motors));
        let kills = b.world.lock().unwrap().vehicle.kills;
        assert!((1..=5).contains(&kills), "{kills} forced disarms acted on");
        assert!(
            b.events.iter().any(|e| e == "Stop motors: disarmed"),
            "{:?}",
            b.events
        );
        // Nothing more is sent once it ended: what was already queued on
        // the slow radio link arrives, then nothing.
        b.run(2.0);
        let queued = b.world.lock().unwrap().vehicle.kills;
        assert!(queued - kills <= 5, "{} more after the end", queued - kills);
        b.run(2.0);
        assert_eq!(b.world.lock().unwrap().vehicle.kills, queued);
    }

    #[test]
    fn stop_motors_keeps_repeating_past_two_seconds_while_no_answer_comes() {
        let mut b = Bench::new(0);
        b.arm();
        b.src.command(Command::Takeoff { height_m: 2.0 }).unwrap();
        b.run(2.0);
        // More forced disarms lost than the fast repeat sends in its 2 s:
        // the slow repeat (every 0.5 s) must carry on until one gets through.
        b.world.lock().unwrap().vehicle.lose_kills = 30;
        b.src.stop_motors().unwrap();
        assert!(b.until(12.0, |b| !b.armed()), "events {:?}", b.events);
        assert!(
            b.events
                .iter()
                .any(|e| e.starts_with("Stop motors: the vehicle still reports armed after 2 s")),
            "{:?}",
            b.events
        );
        assert!(b.until(2.0, |b| !b.src.fly_status().unwrap().stopping_motors));
    }

    #[test]
    fn stop_motors_before_the_vehicle_is_known_is_refused() {
        let mut b = Bench::new(0);
        b.world.lock().unwrap().connected = false;
        b.run(0.5);
        assert!(b.src.stop_motors().is_err());
    }
}

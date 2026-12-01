// SPDX-License-Identifier: GPL-3.0-or-later
//! Which board the vehicle is and what it runs: `AUTOPILOT_VERSION` (#148)
//! and Oxipilot's version line.
//!
//! The link tests use a fake vehicle on a loopback UDP socket: no serial
//! port, no hardware.

use mavlink::dialects::common::{
    AUTOPILOT_VERSION_DATA, HEARTBEAT_DATA, MavAutopilot, MavCmd, MavMessage, MavModeFlag,
    MavSeverity, MavState, MavType, STATUSTEXT_DATA,
};
use mavlink::{MavHeader, MavlinkReader};
use oxideck::identity::*;
use oxideck::mavlink_link::*;
use oxideck::telemetry::*;
use std::net::{SocketAddr, UdpSocket};
use std::time::Duration;

fn header(component: u8) -> MavHeader {
    MavHeader {
        system_id: 1,
        component_id: component,
        sequence: 0,
    }
}

fn from(component: u8, msg: &MavMessage) -> Vec<u8> {
    let mut v = Vec::new();
    mavlink::write_v2_msg(&mut v, header(component), msg).unwrap();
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

fn text(t: &str) -> MavMessage {
    MavMessage::STATUSTEXT(STATUSTEXT_DATA {
        severity: MavSeverity::MAV_SEVERITY_INFO,
        text: t.into(),
    })
}

/// Oxipilot 0.1.0, a dev build of commit b844767a.
fn version() -> MavMessage {
    MavMessage::AUTOPILOT_VERSION(AUTOPILOT_VERSION_DATA {
        flight_sw_version: 0x0001_0000,
        flight_custom_version: *b"b844767a",
        uid: 0x0034_0021_3233_5104,
        ..AUTOPILOT_VERSION_DATA::DEFAULT
    })
}

mod parsing {
    use super::*;

    #[test]
    fn the_standard_version_number_reads_as_major_minor_patch_and_kind() {
        assert_eq!(sw_version(0x0001_0000), ("0.1.0".into(), "dev"));
        assert_eq!(sw_version(0x0102_03ff), ("1.2.3".into(), "official"));
        assert_eq!(sw_version(0x0001_01c0), ("0.1.1".into(), "rc"));
        assert_eq!(sw_version(0x0001_0180).1, "beta");
        assert_eq!(sw_version(0x0001_0140).1, "alpha");
    }

    #[test]
    fn the_commit_is_ascii_and_unknown_or_empty_is_none() {
        assert_eq!(custom_version(*b"B844767A").as_deref(), Some("b844767a"));
        assert_eq!(custom_version(*b"unknown\0"), None);
        assert_eq!(custom_version([0; 8]), None);
        // Bytes that are not text (another autopilot's binary hash): hex.
        assert_eq!(
            custom_version([0xde, 0xad, 0xbe, 0xef, 1, 2, 3, 4]).as_deref(),
            Some("deadbeef01020304")
        );
    }

    #[test]
    fn the_version_line_gives_version_commit_and_board() {
        let l = version_line("Oxipilot 0.1.0 (b844767a) geprc-f405-hd").unwrap();
        assert_eq!(l.version, "0.1.0");
        assert_eq!(l.commit.as_deref(), Some("b844767a"));
        assert!(!l.dirty);
        assert_eq!(l.board.as_deref(), Some("geprc-f405-hd"));
        let l = version_line("Oxipilot 0.1.0 (b844767a-dirty) no board image").unwrap();
        assert!(l.dirty);
        assert_eq!(l.board, None);
        let l = version_line("Oxipilot 0.1.0 (unknown) cube-orange").unwrap();
        assert_eq!(l.commit, None);
        assert_eq!(l.board.as_deref(), Some("cube-orange"));
    }

    #[test]
    fn other_oxipilot_lines_are_not_the_version_line() {
        for t in [
            "Oxipilot ready, reset: power-on",
            "Oxipilot 0.1 (b844767a) geprc-f405-hd",
            "Oxipilot 0.1.0 b844767a geprc-f405-hd",
            "firmware crc ok; L1 slot A",
            "",
        ] {
            assert_eq!(version_line(t), None, "{t}");
        }
    }
}

mod state {
    use super::*;

    #[test]
    fn older_firmware_leaves_the_identity_empty() {
        let mut st = MavlinkState::new();
        st.apply(0, &header(1), &heartbeat());
        st.apply(1, &header(1), &text("Oxipilot ready, reset: power-on"));
        assert!(st.board_identity().is_empty());
    }

    #[test]
    fn autopilot_version_and_the_line_fill_it_in() {
        let mut st = MavlinkState::new();
        st.apply(0, &header(1), &heartbeat());
        st.apply(1, &header(1), &version());
        let i = st.board_identity();
        assert!(i.answered);
        assert_eq!(i.version.as_deref(), Some("0.1.0"));
        assert_eq!(i.release.as_deref(), Some("dev"));
        assert_eq!(i.commit.as_deref(), Some("b844767a"));
        assert_eq!(i.uid.as_deref(), Some("0034002132335104"));
        assert_eq!(i.board, None);
        st.apply(
            2,
            &header(1),
            &text("Oxipilot 0.1.0 (b844767a) geprc-f405-hd"),
        );
        let i = st.board_identity();
        assert_eq!(i.board.as_deref(), Some("geprc-f405-hd"));
        assert!(!i.no_board_image);
        // One event for the version, none for the same answer again.
        st.apply(3, &header(1), &version());
        let ev: Vec<_> = st
            .drain_events_for_test()
            .into_iter()
            .filter(|e| e.text.starts_with("Vehicle firmware"))
            .collect();
        assert_eq!(ev.len(), 1);
        assert_eq!(ev[0].text, "Vehicle firmware: Oxipilot 0.1.0 (b844767a)");
    }

    #[test]
    fn another_components_answer_is_not_the_autopilots() {
        let mut st = MavlinkState::new();
        st.apply(0, &header(1), &heartbeat());
        st.apply(1, &header(100), &version());
        assert!(st.board_identity().is_empty());
    }

    #[test]
    fn after_a_lost_link_it_stays_shown_but_is_asked_again() {
        let mut st = MavlinkState::new();
        st.apply(0, &header(1), &heartbeat());
        st.apply(1, &header(1), &version());
        st.link_lost();
        let i = st.board_identity();
        assert!(!i.answered);
        assert_eq!(i.version.as_deref(), Some("0.1.0"));
    }
}

struct Bench {
    vehicle: UdpSocket,
    src: MavlinkUdpSource,
    to: SocketAddr,
}

impl Bench {
    fn new() -> Self {
        let vehicle = UdpSocket::bind("127.0.0.1:0").unwrap();
        vehicle
            .set_read_timeout(Some(Duration::from_millis(30)))
            .unwrap();
        let src = MavlinkUdpSource::bind("127.0.0.1:0").unwrap();
        let to = src.local_addr().unwrap();
        Self { vehicle, src, to }
    }

    fn feed(&mut self, bytes: &[u8], dt_s: f32) {
        self.vehicle.send_to(bytes, self.to).unwrap();
        std::thread::sleep(Duration::from_millis(20));
        let _ = self.src.step(dt_s);
    }

    /// The version requests the source sent since the last call:
    /// (command, param1).
    fn asked(&self) -> Vec<(MavCmd, f32)> {
        let mut buf = [0u8; 4096];
        let mut out = Vec::new();
        while let Ok(n) = self.vehicle.recv(&mut buf) {
            let mut r = MavlinkReader::new(&buf[..n]);
            while let Ok((_, m)) = r.read_any_message::<MavMessage>() {
                #[allow(deprecated)]
                if let MavMessage::COMMAND_LONG(c) = m
                    && matches!(
                        c.command,
                        MavCmd::MAV_CMD_REQUEST_MESSAGE
                            | MavCmd::MAV_CMD_REQUEST_AUTOPILOT_CAPABILITIES
                    )
                    && c.param1 != 397.0
                {
                    out.push((c.command, c.param1));
                }
            }
        }
        out
    }
}

mod link {
    use super::*;

    #[test]
    #[allow(deprecated)]
    fn on_connect_it_asks_until_the_vehicle_answers() {
        let mut b = Bench::new();
        b.feed(&from(1, &heartbeat()), 0.01);
        assert_eq!(b.asked(), vec![(MavCmd::MAV_CMD_REQUEST_MESSAGE, 148.0)]);
        // Not again at once; again (the older command) after the retry time.
        b.feed(&from(1, &heartbeat()), 0.5);
        assert!(b.asked().is_empty());
        b.feed(&from(1, &heartbeat()), 0.5);
        b.feed(&from(1, &heartbeat()), 0.5);
        assert_eq!(
            b.asked(),
            vec![(MavCmd::MAV_CMD_REQUEST_AUTOPILOT_CAPABILITIES, 1.0)]
        );
        // Answered: no more requests.
        b.feed(&from(1, &version()), 0.5);
        let _ = b.asked();
        for _ in 0..4 {
            b.feed(&from(1, &heartbeat()), 0.5);
        }
        assert!(b.asked().is_empty());
        let i = b.src.board_identity().unwrap();
        assert_eq!(i.version.as_deref(), Some("0.1.0"));
    }

    #[test]
    fn older_firmware_is_asked_a_few_times_only() {
        let mut b = Bench::new();
        let mut n = 0;
        for _ in 0..30 {
            b.feed(&from(1, &heartbeat()), 0.5);
            n += b.asked().len();
        }
        assert_eq!(n, usize::from(VERSION_TRIES));
    }
}

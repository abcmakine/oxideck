// SPDX-License-Identifier: Apache-2.0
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
fn set_param_reaches_the_vehicle_with_its_name() {
    let vehicle = UdpSocket::bind("127.0.0.1:0").unwrap();
    vehicle
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let mut src = MavlinkUdpSource::bind("127.0.0.1:0").unwrap();
    vehicle
        .send_to(&frame(&heartbeat()), src.local_addr().unwrap())
        .unwrap();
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

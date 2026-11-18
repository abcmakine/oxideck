// SPDX-License-Identifier: GPL-3.0-or-later
//! The OSD settings (Oxipilot ADR-0027, MAVLink component 157) and the
//! per-component parameter tables they need.
//!
//! The link tests use a fake vehicle on a loopback UDP socket: no serial
//! port, no hardware.

use mavlink::dialects::common::{
    HEARTBEAT_DATA, MavAutopilot, MavMessage, MavModeFlag, MavParamType, MavState, MavType,
    PARAM_VALUE_DATA,
};
use mavlink::{MavHeader, MavlinkReader};
use oxideck::mavlink_link::*;
use oxideck::osd::{self, Anchor, Position};
use oxideck::telemetry::*;
use std::net::{SocketAddr, UdpSocket};
use std::time::Duration;

fn from(component: u8, msg: &MavMessage) -> Vec<u8> {
    let mut v = Vec::new();
    let h = MavHeader {
        system_id: 1,
        component_id: component,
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

fn pv(name: &str, value: f32, index: u16, count: u16, ty: MavParamType) -> MavMessage {
    MavMessage::PARAM_VALUE(PARAM_VALUE_DATA {
        param_value: value,
        param_count: count,
        param_index: index,
        param_id: name.into(),
        param_type: ty,
    })
}

const INT32: MavParamType = MavParamType::MAV_PARAM_TYPE_INT32;

/// The OSD table as the firmware serves it at its defaults (ADR-0027).
const OSD_DEFAULTS: [(&str, i32); 18] = [
    ("OSD_VIDEO", 0),
    ("OSD_FONT", 0),
    ("OSD_NAME_POS", 1024 + 32 + 11),
    ("OSD_BATV_POS", 1024 + 32 + 1),
    ("OSD_CELLV_POS", 1024 + 2 * 32 + 1),
    ("OSD_MODE_POS", 1024 + 10 * 32 + 1),
    ("OSD_ARM_POS", 1024 + 11 * 32 + 1),
    ("OSD_WARN_POS", 1024 + 12 * 32 + 1),
    ("OSD_TIME_POS", 1024 + 32 + 24),
    ("OSD_ALT_POS", 1024 + 10 * 32 + 22),
    ("OSD_VSPD_POS", 1024 + 11 * 32 + 22),
    ("OSD_THR_POS", 1024 + 9 * 32 + 1),
    ("OSD_LINK_POS", 1024 + 2 * 32 + 22),
    ("OSD_GPS_POS", 1024 + 3 * 32 + 1),
    ("OSD_HDG_POS", 1024 + 3 * 32 + 22),
    ("OSD_AHI_POS", 1024 + 6 * 32 + 14),
    ("OSD_CROSS_POS", 1024 + 6 * 32 + 14),
    ("OSD_STATUS", 3),
];

/// The first entries of the OSD list (of 18), sent as component 157.
fn osd_list(table: &[(&str, i32)]) -> Vec<u8> {
    let n = 18;
    let mut out = Vec::new();
    for (i, (name, v)) in table.iter().enumerate() {
        #[allow(clippy::cast_precision_loss)]
        out.extend(from(
            osd::COMPONENT,
            &pv(name, *v as f32, u16::try_from(i).unwrap(), n, INT32),
        ));
    }
    out
}

mod packing {
    use super::*;

    #[test]
    fn a_position_packs_as_shown_row_and_column_and_back() {
        let p = Position {
            shown: true,
            col: 10,
            row: 1,
        };
        assert_eq!(osd::pack(p), Some(1066));
        assert_eq!(osd::unpack(1066.0), Some(p));
        for (shown, col, row) in [(false, 0, 0), (true, 29, 15), (false, 29, 0), (true, 0, 15)] {
            let p = Position { shown, col, row };
            #[allow(clippy::cast_precision_loss)]
            let v = osd::pack(p).unwrap() as f32;
            assert_eq!(osd::unpack(v), Some(p));
        }
        assert_eq!(
            osd::unpack(1535.0 - 2.0),
            Some(Position {
                shown: true,
                col: 29,
                row: 15
            })
        );
    }

    #[test]
    fn values_the_vehicle_would_refuse_do_not_decode() {
        // Column 30 and 31, a fraction, negative, a bit above 10, NaN.
        for v in [
            30.0,
            31.0,
            1534.0,
            1535.0,
            1066.5,
            -1.0,
            2048.0,
            4096.0,
            f32::NAN,
        ] {
            assert_eq!(osd::unpack(v), None, "{v}");
        }
        assert_eq!(
            osd::pack(Position {
                shown: true,
                col: 30,
                row: 0
            }),
            None
        );
        assert_eq!(
            osd::pack(Position {
                shown: true,
                col: 0,
                row: 16
            }),
            None
        );
    }

    #[test]
    fn on_ntsc_a_row_past_12_is_drawn_on_row_12() {
        assert_eq!(osd::drawn_row(15, osd::NTSC_ROWS), 12);
        assert_eq!(osd::drawn_row(12, osd::NTSC_ROWS), 12);
        assert_eq!(osd::drawn_row(11, osd::NTSC_ROWS), 11);
        assert_eq!(osd::drawn_row(15, osd::PAL_ROWS), 15);
    }

    #[test]
    fn ntsc_rows_when_chosen_or_when_auto_sees_an_ntsc_camera() {
        assert_eq!(osd::rows_for(Some(2), Some(3)), 13);
        assert_eq!(osd::rows_for(Some(0), Some(4)), 13);
        assert_eq!(osd::rows_for(Some(0), Some(2)), 16); // no camera: PAL
        assert_eq!(osd::rows_for(Some(1), Some(4)), 16); // PAL forced
        assert_eq!(osd::rows_for(None, None), 16);
    }

    #[test]
    fn a_dragged_element_stays_on_the_screen() {
        let name = osd::info("OSD_NAME_POS").footprint; // 8 wide
        assert_eq!(osd::clamp(&name, 27, 3, 16), (22, 3));
        assert_eq!(osd::clamp(&name, -5, -2, 16), (0, 0));
        assert_eq!(osd::clamp(&name, 3, 20, 16), (3, 15));
        assert_eq!(osd::clamp(&name, 3, 15, 13), (3, 12));
        let ahi = osd::info("OSD_AHI_POS").footprint; // 9 wide, 4 up and down
        assert_eq!(ahi.anchor, Anchor::Centre);
        assert_eq!(osd::clamp(&ahi, 0, 0, 16), (4, 4));
        assert_eq!(osd::clamp(&ahi, 29, 15, 16), (25, 11));
        assert_eq!(osd::clamp(&ahi, 29, 15, 13), (25, 8));
        let cross = osd::info("OSD_CROSS_POS").footprint;
        assert_eq!(osd::clamp(&cross, 0, 15, 16), (1, 15));
        assert_eq!(osd::clamp(&cross, 29, 0, 16), (28, 0));
        let warn = osd::info("OSD_WARN_POS").footprint; // 28 wide
        assert_eq!(osd::clamp(&warn, 10, 12, 16), (2, 12));
    }

    #[test]
    fn an_element_this_oxideck_does_not_know_still_gets_a_footprint() {
        assert!(osd::is_element("OSD_RSSI_POS"));
        assert!(!osd::is_element("OSD_VIDEO"));
        assert!(!osd::is_element("OSD__POS"));
        let i = osd::info("OSD_RSSI_POS");
        assert!(!i.known);
        assert_eq!(i.sample, "RSSI");
        assert_eq!(i.footprint.width, 4);
        assert_eq!(osd::clamp(&i.footprint, 29, 0, 16), (26, 0));
        let long = osd::info("OSD_EXTREMELY_LONG_NAME_POS");
        assert_eq!(long.sample.len(), 10);
        assert!(osd::info("OSD_BATV_POS").known);
    }
}

mod layout {
    use super::*;

    fn table(list: &[(&str, i32)], state: ComponentState) -> ComponentParams {
        ComponentParams {
            system: 1,
            component: osd::COMPONENT,
            state,
            received: u16::try_from(list.len()).unwrap(),
            total: 18,
            params: list
                .iter()
                .enumerate()
                .map(|(i, (n, v))| ParamEntry {
                    name: (*n).to_string(),
                    #[allow(clippy::cast_precision_loss)]
                    value: *v as f32,
                    index: u16::try_from(i).unwrap(),
                    count: 18,
                    updates: 1,
                })
                .collect(),
            unsaved: vec!["OSD_ARM_POS".into()],
        }
    }

    #[test]
    fn the_default_table_decodes_into_fifteen_elements_on_pal() {
        let l = osd::layout(Some(&table(&OSD_DEFAULTS, ComponentState::Complete)));
        assert_eq!(l.elements.len(), 15);
        assert_eq!(
            (l.status, l.video, l.font, l.rows),
            (Some(3), Some(0), Some(0), 16)
        );
        assert_eq!(l.status_text.as_deref(), Some("drawing over a PAL camera"));
        let arm = l.elements.iter().find(|e| e.name == "OSD_ARM_POS").unwrap();
        assert_eq!(
            arm.position,
            Some(Position {
                shown: true,
                col: 1,
                row: 11
            })
        );
        assert!(arm.unsaved);
        assert_eq!(arm.info.sample, "DISARMED");
        assert!(l.mismatch.is_none());
    }

    #[test]
    fn a_low_element_is_drawn_on_row_12_with_an_ntsc_camera() {
        let mut t = OSD_DEFAULTS;
        t[6].1 = 1024 + 15 * 32 + 1; // OSD_ARM_POS at row 15
        t[17].1 = 4; // NTSC camera
        let l = osd::layout(Some(&table(&t, ComponentState::Complete)));
        assert_eq!(l.rows, 13);
        let arm = l.elements.iter().find(|e| e.name == "OSD_ARM_POS").unwrap();
        assert_eq!(arm.position.unwrap().row, 15);
        assert_eq!(arm.drawn_row, Some(12));
        // Placing it again keeps it on the NTSC screen.
        assert_eq!(
            osd::place(&l, "OSD_ARM_POS", 1, 15, true),
            Ok(1024.0 + 12.0 * 32.0 + 1.0)
        );
        t[0].1 = 1; // PAL forced over the NTSC camera
        let l = osd::layout(Some(&table(&t, ComponentState::Complete)));
        assert_eq!(l.rows, 16);
        assert!(l.mismatch.is_some());
    }

    #[test]
    fn placing_needs_the_whole_list_and_a_known_element() {
        let l = osd::layout(Some(&table(&OSD_DEFAULTS[..5], ComponentState::Loading)));
        assert!(osd::place(&l, "OSD_NAME_POS", 3, 3, true).is_err());
        let l = osd::layout(Some(&table(&OSD_DEFAULTS, ComponentState::Complete)));
        assert!(osd::place(&l, "OSD_VIDEO", 3, 3, true).is_err());
        assert!(osd::place(&l, "OSD_NOPE_POS", 3, 3, true).is_err());
        // Hidden: the shown bit is off, the place is kept.
        assert_eq!(
            osd::place(&l, "OSD_NAME_POS", 11, 1, false),
            Ok(32.0 + 11.0)
        );
        // Clamped at the right edge.
        assert_eq!(
            osd::place(&l, "OSD_NAME_POS", 29, 1, true),
            Ok(1024.0 + 32.0 + 22.0)
        );
    }

    #[test]
    fn without_a_source_the_layout_is_empty_and_not_requested() {
        let l = osd::layout(None);
        assert_eq!(l.state, ComponentState::NotRequested);
        assert!(l.elements.is_empty());
        assert_eq!(l.status, None);
    }

    #[test]
    fn a_bench_value_is_packed_from_column_and_row() {
        let a = serde_json::json!({"column": 10, "row": 1});
        assert_eq!(oxideck::mcp_component_value(&a, osd::COMPONENT), Ok(1066.0));
        let a = serde_json::json!({"column": 10, "row": 1, "shown": false});
        assert_eq!(oxideck::mcp_component_value(&a, osd::COMPONENT), Ok(42.0));
        let a = serde_json::json!({"column": 30, "row": 1});
        assert!(oxideck::mcp_component_value(&a, osd::COMPONENT).is_err());
        // A raw value goes as is (the vehicle may refuse it).
        let a = serde_json::json!({"value": 31});
        assert_eq!(oxideck::mcp_component_value(&a, osd::COMPONENT), Ok(31.0));
        assert!(oxideck::mcp_component_value(&serde_json::json!({}), 50).is_err());
    }
}

mod tables {
    use super::*;

    #[test]
    fn osd_parameters_do_not_overwrite_the_autopilots() {
        let mut s = MavlinkState::new();
        let mut b = from(1, &heartbeat());
        for i in 0..5u16 {
            b.extend(from(1, &pv(&format!("AP{i}"), f32::from(i), i, 5, INT32)));
        }
        b.extend(osd_list(&OSD_DEFAULTS));
        s.apply_datagram(1, &b);
        // The autopilot's list is untouched by the OSD's indices 0..17.
        assert_eq!(s.param_progress(), (5, 5));
        let p = s.params();
        assert_eq!(p.len(), 5);
        assert_eq!((p[3].name.as_str(), p[3].value), ("AP3", 3.0));
        assert!(s.params_complete());
        assert!(
            s.params_by_name()
                .unwrap()
                .keys()
                .all(|k| k.starts_with("AP"))
        );
        let o = s.component_table(osd::COMPONENT).unwrap();
        assert_eq!(o.progress(), (18, 18));
        assert!(o.complete());
        assert_eq!(o.entries()[3].name, "OSD_BATV_POS");
        assert!(o.unsaved().is_empty());
    }

    #[test]
    fn an_osd_list_before_the_heartbeat_is_not_the_autopilots() {
        let mut s = MavlinkState::new();
        s.apply_datagram(1, &osd_list(&OSD_DEFAULTS));
        assert_eq!(s.param_progress(), (0, 0));
        assert!(s.params().is_empty());
        assert_eq!(
            s.component_table(osd::COMPONENT).unwrap().progress(),
            (18, 18)
        );
    }

    #[test]
    fn int32_values_are_the_integer_c_cast_into_the_float() {
        let mut s = MavlinkState::new();
        let mut b = from(1, &heartbeat());
        b.extend(from(
            osd::COMPONENT,
            &pv("OSD_NAME_POS", 1066.0, 2, 18, INT32),
        ));
        s.apply_datagram(1, &b);
        let e = &s.component_table(osd::COMPONENT).unwrap().entries()[0];
        assert_eq!(e.value, 1066.0);
        // Not the bytes of the integer reinterpreted as a float.
        assert_ne!(e.value.to_bits(), 1066);
        assert_eq!(
            osd::unpack(e.value),
            Some(Position {
                shown: true,
                col: 10,
                row: 1
            })
        );
    }

    #[test]
    fn a_changed_value_is_unsaved_until_it_goes_back() {
        let mut s = MavlinkState::new();
        let mut b = from(1, &heartbeat());
        b.extend(osd_list(&OSD_DEFAULTS));
        s.apply_datagram(1, &b);
        s.apply_datagram(
            2,
            &from(osd::COMPONENT, &pv("OSD_ARM_POS", 1066.0, 6, 18, INT32)),
        );
        let t = s.component_table(osd::COMPONENT).unwrap();
        assert_eq!(t.unsaved(), vec!["OSD_ARM_POS".to_string()]);
        assert_eq!(t.entries()[6].updates, 2);
        #[allow(clippy::cast_precision_loss)]
        let back = OSD_DEFAULTS[6].1 as f32;
        s.apply_datagram(
            3,
            &from(osd::COMPONENT, &pv("OSD_ARM_POS", back, 6, 18, INT32)),
        );
        assert!(
            s.component_table(osd::COMPONENT)
                .unwrap()
                .unsaved()
                .is_empty()
        );
    }
}

mod mcp_tools {
    use oxideck::mcp::{self, Context};
    use serde_json::{Value, json};

    struct Fake;
    impl Context for Fake {
        fn status(&self) -> Value {
            json!({})
        }
        fn events(&self, _n: usize) -> Value {
            json!([])
        }
        fn params(&self) -> Value {
            json!(["autopilot"])
        }
        fn component_params(&self, component: u8) -> Value {
            json!({"component": component})
        }
        fn logs(&self) -> Value {
            json!({})
        }
        fn log_summary(&self, _name: &str) -> Result<Value, String> {
            Err("none".into())
        }
    }

    fn call(args: Value) -> Value {
        let req = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": "get_parameters", "arguments": args}});
        mcp::handle(&Fake, &req).unwrap()["result"].clone()
    }

    #[test]
    fn get_parameters_reads_another_component_only_when_named() {
        let text = |r: &Value| r["content"][0]["text"].as_str().unwrap().to_string();
        assert!(text(&call(json!({}))).contains("autopilot"));
        assert!(text(&call(json!({"component": 157}))).contains("157"));
        assert_eq!(call(json!({"component": 0}))["isError"], true);
        assert_eq!(call(json!({"component": 300}))["isError"], true);
    }
}

/// A fake vehicle on a loopback socket, and the source talking to it.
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

    /// The vehicle sends `bytes`; the source runs `dt_s`.
    fn feed(&mut self, bytes: &[u8], dt_s: f32) {
        self.vehicle.send_to(bytes, self.to).unwrap();
        std::thread::sleep(Duration::from_millis(20));
        let _ = self.src.step(dt_s);
    }

    /// Everything the source sent since the last call.
    fn sent(&self) -> Vec<MavMessage> {
        let mut buf = [0u8; 4096];
        let mut out = Vec::new();
        while let Ok(n) = self.vehicle.recv(&mut buf) {
            let mut r = MavlinkReader::new(&buf[..n]);
            while let Ok((_, m)) = r.read_any_message::<MavMessage>() {
                out.push(m);
            }
        }
        out
    }

    /// The vehicle with a two-parameter autopilot list.
    fn connected() -> Self {
        let mut b = Self::new();
        let mut pkt = from(1, &heartbeat());
        pkt.extend(from(1, &pv("A", 1.0, 0, 2, INT32)));
        pkt.extend(from(1, &pv("B", 2.0, 1, 2, INT32)));
        b.feed(&pkt, 0.01);
        assert!(b.src.params().len() == 2);
        let _ = b.sent();
        b
    }

    fn osd(&self) -> ComponentParams {
        self.src.component_params(osd::COMPONENT).unwrap()
    }
}

mod link {
    use super::*;

    #[test]
    fn the_osd_list_is_asked_of_component_157_and_kept_apart() {
        let mut b = Bench::connected();
        assert_eq!(b.osd().state, ComponentState::NotRequested);
        b.src
            .command(Command::RequestComponentParams(osd::COMPONENT))
            .unwrap();
        let asked: Vec<_> = b
            .sent()
            .into_iter()
            .filter_map(|m| match m {
                MavMessage::PARAM_REQUEST_LIST(r) => Some((r.target_system, r.target_component)),
                _ => None,
            })
            .collect();
        assert_eq!(asked, vec![(1, osd::COMPONENT)]);
        assert_eq!(b.osd().state, ComponentState::Waiting);
        b.feed(&osd_list(&OSD_DEFAULTS[..10]), 0.01);
        assert_eq!(b.osd().state, ComponentState::Loading);
        b.feed(&osd_list(&OSD_DEFAULTS), 0.01);
        let o = b.osd();
        assert_eq!(
            (o.state, o.received, o.total),
            (ComponentState::Complete, 18, 18)
        );
        // The autopilot's list and the frame's counter are the autopilot's.
        assert_eq!(b.src.params().len(), 2);
        let f = b.src.step(0.01);
        assert_eq!((f.params_received, f.params_total), (2, 2));
    }

    #[test]
    fn missing_osd_indices_are_asked_of_component_157() {
        let mut b = Bench::connected();
        b.src
            .command(Command::RequestComponentParams(osd::COMPONENT))
            .unwrap();
        let mut part = OSD_DEFAULTS.to_vec();
        part.truncate(16);
        // 16 of 18 arrive (the list still says 18).
        let mut pkt = Vec::new();
        for (i, (n, v)) in part.iter().enumerate() {
            #[allow(clippy::cast_precision_loss)]
            pkt.extend(from(
                osd::COMPONENT,
                &pv(n, *v as f32, u16::try_from(i).unwrap(), 18, INT32),
            ));
        }
        b.feed(&pkt, 0.01);
        let _ = b.sent();
        for _ in 0..4 {
            b.feed(&from(1, &heartbeat()), 0.5);
        }
        let reads: Vec<_> = b
            .sent()
            .into_iter()
            .filter_map(|m| match m {
                MavMessage::PARAM_REQUEST_READ(r) => Some((r.target_component, r.param_index)),
                _ => None,
            })
            .collect();
        assert_eq!(reads, vec![(osd::COMPONENT, 16), (osd::COMPONENT, 17)]);
    }

    #[test]
    fn a_vehicle_without_component_157_is_reported_as_not_answering() {
        let mut b = Bench::connected();
        b.src
            .command(Command::RequestComponentParams(osd::COMPONENT))
            .unwrap();
        for _ in 0..14 {
            b.feed(&from(1, &heartbeat()), 0.5);
        }
        let lists = b
            .sent()
            .into_iter()
            .filter(|m| matches!(m, MavMessage::PARAM_REQUEST_LIST(r) if r.target_component == osd::COMPONENT))
            .count();
        assert_eq!(lists, usize::from(COMPONENT_LIST_TRIES));
        assert_eq!(b.osd().state, ComponentState::NoAnswer);
        // Asking again starts over.
        b.src
            .command(Command::RequestComponentParams(osd::COMPONENT))
            .unwrap();
        assert_eq!(b.osd().state, ComponentState::Waiting);
    }

    #[test]
    fn an_osd_write_goes_to_157_as_int32_and_the_answer_is_what_is_shown() {
        let mut b = Bench::connected();
        let set = |name: &str, value: f32| Command::SetComponentParam {
            component: osd::COMPONENT,
            name: name.into(),
            value,
        };
        // Not before the list is known.
        let e = b.src.command(set("OSD_ARM_POS", 1066.0)).unwrap_err();
        assert!(e.contains("not read yet"), "{e}");
        b.src
            .command(Command::RequestComponentParams(osd::COMPONENT))
            .unwrap();
        b.feed(&osd_list(&OSD_DEFAULTS), 0.01);
        let _ = b.sent();
        assert!(b.src.command(set("OSD_ARM_POS", 1066.5)).is_err());
        assert!(b.src.command(set("OSD_NOPE_POS", 1066.0)).is_err());
        b.src.command(set("OSD_ARM_POS", 1066.0)).unwrap();
        let sets: Vec<_> = b
            .sent()
            .into_iter()
            .filter_map(|m| match m {
                MavMessage::PARAM_SET(p) => Some(p),
                _ => None,
            })
            .collect();
        assert_eq!(sets.len(), 1);
        let p = &sets[0];
        assert_eq!((p.target_system, p.target_component), (1, osd::COMPONENT));
        assert_eq!(p.param_id.to_str().unwrap(), "OSD_ARM_POS");
        assert_eq!(p.param_value, 1066.0);
        assert_eq!(p.param_type, INT32);
        // The vehicle refuses (answers the old value): the old value stays.
        #[allow(clippy::cast_precision_loss)]
        let old = OSD_DEFAULTS[6].1 as f32;
        b.feed(
            &from(osd::COMPONENT, &pv("OSD_ARM_POS", old, 6, 18, INT32)),
            0.01,
        );
        let o = b.osd();
        assert_eq!(o.params[6].value, old);
        assert_eq!(o.params[6].updates, 2);
        assert!(o.unsaved.is_empty());
        // Accepted: unsaved until a save.
        b.feed(
            &from(osd::COMPONENT, &pv("OSD_ARM_POS", 1066.0, 6, 18, INT32)),
            0.01,
        );
        assert_eq!(b.osd().unsaved, vec!["OSD_ARM_POS".to_string()]);
        // The autopilot's parameter with the same index is unchanged.
        assert_eq!(b.src.params().len(), 2);
    }

    #[test]
    fn an_accepted_save_makes_the_osd_values_the_stored_ones() {
        use mavlink::dialects::common::{COMMAND_ACK_DATA, MavCmd, MavResult};
        let mut b = Bench::connected();
        b.src
            .command(Command::RequestComponentParams(osd::COMPONENT))
            .unwrap();
        b.feed(&osd_list(&OSD_DEFAULTS), 0.01);
        b.feed(
            &from(osd::COMPONENT, &pv("OSD_ARM_POS", 1066.0, 6, 18, INT32)),
            0.01,
        );
        assert_eq!(b.osd().unsaved.len(), 1);
        b.src.command(Command::SaveParams).unwrap();
        let ack = MavMessage::COMMAND_ACK(COMMAND_ACK_DATA {
            command: MavCmd::MAV_CMD_PREFLIGHT_STORAGE,
            result: MavResult::MAV_RESULT_ACCEPTED,
        });
        b.feed(&from(1, &ack), 0.01);
        assert!(b.osd().unsaved.is_empty());
    }

    #[test]
    fn the_osd_list_is_read_again_when_the_link_comes_back() {
        let mut b = Bench::connected();
        b.src
            .command(Command::RequestComponentParams(osd::COMPONENT))
            .unwrap();
        b.feed(&osd_list(&OSD_DEFAULTS), 0.01);
        assert_eq!(b.osd().state, ComponentState::Complete);
        // Silent for more than the 2 s link timeout (a restart after Save).
        for _ in 0..6 {
            let _ = b.src.step(0.5);
        }
        assert_eq!(b.osd().state, ComponentState::Waiting);
        assert!(b.osd().params.is_empty());
        let _ = b.sent();
        b.feed(&from(1, &heartbeat()), 0.01);
        b.feed(&from(1, &heartbeat()), 0.01);
        let asked = b
            .sent()
            .into_iter()
            .any(|m| matches!(m, MavMessage::PARAM_REQUEST_LIST(r) if r.target_component == osd::COMPONENT));
        assert!(asked);
    }

    #[test]
    fn neither_the_broadcast_nor_the_autopilot_is_another_component() {
        let mut b = Bench::connected();
        assert!(b.src.command(Command::RequestComponentParams(0)).is_err());
        assert!(b.src.command(Command::RequestComponentParams(1)).is_err());
    }
}

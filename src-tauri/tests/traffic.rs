// SPDX-License-Identifier: GPL-3.0-or-later
//! Air traffic: synthesised `ADSB_VEHICLE` frames through the MAVLink state
//! into the traffic table (update by ICAO address, ageing, the bound),
//! distances and relative altitude to our vehicle, alert levels, and fields
//! the message's validity flags mark invalid.

use mavlink::MavHeader;
use mavlink::dialects::common::{
    ADSB_VEHICLE_DATA, AdsbAltitudeType, AdsbEmitterType, AdsbFlags, GLOBAL_POSITION_INT_DATA,
    HEARTBEAT_DATA, MavAutopilot, MavMessage, MavModeFlag, MavState, MavType,
};
use oxideck::hub::Hub;
use oxideck::mavlink_link::{MavlinkState, adsb_report};
use oxideck::traffic::*;

/// Our vehicle: a field near Ankara, 900 m MSL.
const HOME: (f64, f64) = (39.9, 32.8);
const OWN_ALT_M: f32 = 900.0;
/// Metres per degree of latitude (as the back end uses).
const M_PER_DEG: f64 = 111_320.0;
const S: u64 = 1_000_000;

fn frame(system_id: u8, msg: &MavMessage) -> Vec<u8> {
    let mut v = Vec::new();
    let h = MavHeader {
        system_id,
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

fn own_position(vn: i16, ve: i16) -> MavMessage {
    MavMessage::GLOBAL_POSITION_INT(GLOBAL_POSITION_INT_DATA {
        time_boot_ms: 10_000,
        lat: (HOME.0 * 1e7) as i32,
        lon: (HOME.1 * 1e7) as i32,
        alt: (OWN_ALT_M * 1000.0) as i32,
        relative_alt: 30_000,
        vx: vn,
        vy: ve,
        vz: 0,
        hdg: 0,
    })
}

fn all_valid() -> AdsbFlags {
    AdsbFlags::ADSB_FLAGS_VALID_COORDS
        | AdsbFlags::ADSB_FLAGS_VALID_ALTITUDE
        | AdsbFlags::ADSB_FLAGS_VALID_HEADING
        | AdsbFlags::ADSB_FLAGS_VALID_VELOCITY
        | AdsbFlags::ADSB_FLAGS_VALID_CALLSIGN
        | AdsbFlags::ADSB_FLAGS_VALID_SQUAWK
        | AdsbFlags::ADSB_FLAGS_VERTICAL_VELOCITY_VALID
}

/// An aircraft `north`/`east` metres from our vehicle at `alt_m` MSL
/// (geometric), heading `hdg_deg` at `speed_mps`.
fn aircraft(
    icao: u32,
    north: f64,
    east: f64,
    alt_m: f32,
    hdg_deg: f32,
    speed_mps: f32,
) -> ADSB_VEHICLE_DATA {
    let lat = HOME.0 + north / M_PER_DEG;
    let lon = HOME.1 + east / (M_PER_DEG * HOME.0.to_radians().cos());
    ADSB_VEHICLE_DATA {
        ICAO_address: icao,
        lat: (lat * 1e7).round() as i32,
        lon: (lon * 1e7).round() as i32,
        altitude: (alt_m * 1000.0) as i32,
        heading: (hdg_deg * 100.0) as u16,
        hor_velocity: (speed_mps * 100.0) as u16,
        ver_velocity: -250,
        flags: all_valid(),
        squawk: 0o7000,
        altitude_type: AdsbAltitudeType::ADSB_ALTITUDE_TYPE_GEOMETRIC,
        callsign: "TCABC   ".into(),
        emitter_type: AdsbEmitterType::ADSB_EMITTER_TYPE_LIGHT,
        tslc: 0,
    }
}

/// A state that knows our vehicle (HEARTBEAT, then our position).
fn state() -> MavlinkState {
    let mut s = MavlinkState::new();
    s.apply_datagram(0, &frame(1, &heartbeat()));
    s.apply_datagram(0, &frame(1, &own_position(0, 0)));
    s
}

fn send(s: &mut MavlinkState, now_us: u64, a: ADSB_VEHICLE_DATA) {
    assert_eq!(
        s.apply_datagram(now_us, &frame(1, &MavMessage::ADSB_VEHICLE(a))),
        1
    );
}

fn snap(s: &MavlinkState, now_us: u64) -> TrafficSnapshot {
    s.traffic().snapshot(now_us, &AlertSettings::default())
}

#[test]
fn a_report_fills_the_table_with_distance_and_relative_altitude() {
    let mut s = state();
    send(
        &mut s,
        S,
        aircraft(0x4B_A9C1, 300.0, 400.0, 1_000.0, 270.0, 50.0),
    );
    let t = snap(&s, S);
    assert!(t.own_position && t.own_altitude);
    assert_eq!(t.entries.len(), 1);
    let e = &t.entries[0];
    assert_eq!(e.icao, "4BA9C1");
    assert_eq!(e.callsign.as_deref(), Some("TCABC"));
    assert_eq!(e.squawk, Some(0o7000));
    assert_eq!(e.datum, AltDatum::Gnss);
    assert!((e.distance_m.unwrap() - 500.0).abs() < 2.0, "{e:?}");
    assert!((e.bearing_deg.unwrap() - 53.13).abs() < 0.5, "{e:?}");
    assert!((e.rel_alt_m.unwrap() - 100.0).abs() < 0.01);
    assert!((e.heading_deg.unwrap() - 270.0).abs() < 0.01);
    assert!((e.speed_mps.unwrap() - 50.0).abs() < 0.01);
    assert!((e.climb_mps.unwrap() + 2.5).abs() < 0.01);
    assert!(!e.stale && !e.simulated);
}

#[test]
fn the_same_icao_updates_one_entry_and_keeps_its_callsign() {
    let mut s = state();
    send(&mut s, S, aircraft(1, 1_000.0, 0.0, 1_200.0, 180.0, 40.0));
    send(&mut s, S, aircraft(2, -3_000.0, 0.0, 1_200.0, 0.0, 40.0));
    let mut later = aircraft(1, 900.0, 0.0, 1_150.0, 180.0, 40.0);
    later
        .flags
        .remove(AdsbFlags::ADSB_FLAGS_VALID_CALLSIGN | AdsbFlags::ADSB_FLAGS_VALID_SQUAWK);
    later.callsign = "".into();
    send(&mut s, 2 * S, later);
    let t = snap(&s, 2 * S);
    assert_eq!(t.entries.len(), 2);
    let one = t.entries.iter().find(|e| e.icao == "000001").unwrap();
    assert!((one.distance_m.unwrap() - 900.0).abs() < 2.0);
    assert!((one.alt_m.unwrap() - 1_150.0).abs() < 0.01);
    assert_eq!(
        one.callsign.as_deref(),
        Some("TCABC"),
        "kept from the first report"
    );
    assert_eq!(one.squawk, Some(0o7000));
}

#[test]
fn entries_dim_then_go_and_tslc_counts_towards_the_age() {
    let mut s = state();
    send(&mut s, 0, aircraft(1, 1_000.0, 0.0, 1_200.0, 0.0, 40.0));
    let mut heard_earlier = aircraft(2, 2_000.0, 0.0, 1_200.0, 0.0, 40.0);
    heard_earlier.tslc = 4;
    send(&mut s, 0, heard_earlier);
    let at = |t: u64| snap(&s, t);
    let find = |t: &TrafficSnapshot, id: &str| t.entries.iter().find(|e| e.icao == id).cloned();
    let t = at(2 * S);
    assert!(!find(&t, "000001").unwrap().stale);
    let two = find(&t, "000002").unwrap();
    assert!(two.stale, "2 s here + 4 s at the receiver");
    assert!((two.age_s - 6.0).abs() < 0.01);
    assert!(find(&at(6 * S), "000001").unwrap().stale);
    let t = at(17 * S);
    assert!(find(&t, "000001").is_some());
    assert!(find(&t, "000002").is_none(), "21 s old: removed");
    assert!(at(21 * S).entries.is_empty());
    // A new report drops the old ones from the table itself.
    send(&mut s, 30 * S, aircraft(3, 0.0, 3_000.0, 900.0, 0.0, 40.0));
    assert_eq!(s.traffic().len(), 1);
}

#[test]
fn the_table_is_bounded_and_drops_the_oldest() {
    let mut t = TrafficTable::new();
    let mut r = adsb_report(&aircraft(0, 1_000.0, 0.0, 1_000.0, 0.0, 40.0));
    for i in 0..TABLE_MAX as u32 {
        r.icao = 100 + i;
        t.update(u64::from(i) * 1_000, r.clone());
    }
    assert_eq!(t.len(), TABLE_MAX);
    r.icao = 9_999;
    t.update(1_000_000, r);
    assert_eq!(t.len(), TABLE_MAX);
    let ids: Vec<String> = t
        .snapshot(1_000_000, &AlertSettings::default())
        .entries
        .into_iter()
        .map(|e| e.icao)
        .collect();
    assert!(!ids.contains(&format!("{:06X}", 100)), "the oldest went");
    assert!(ids.contains(&format!("{:06X}", 101)));
    assert!(ids.contains(&format!("{:06X}", 9_999)));
}

#[test]
fn alert_levels_follow_distance_and_height() {
    let mut s = state();
    // Close and near our height.
    send(&mut s, S, aircraft(1, 400.0, 0.0, 1_000.0, 90.0, 30.0));
    // Close but 400 m above: over the advisory height.
    send(&mut s, S, aircraft(2, 300.0, 0.0, 1_300.0, 90.0, 30.0));
    // 1.5 km, 200 m above: advisory.
    send(&mut s, S, aircraft(3, 1_500.0, 0.0, 1_100.0, 90.0, 30.0));
    // 3 km, flying away: nothing.
    send(&mut s, S, aircraft(4, 3_000.0, 0.0, 900.0, 0.0, 60.0));
    // 3 km, coming straight at us at 60 m/s: closest approach in 50 s.
    send(&mut s, S, aircraft(5, 3_000.0, 0.0, 900.0, 180.0, 60.0));
    let t = snap(&s, S);
    let level = |id: u32| {
        t.entries
            .iter()
            .find(|e| e.icao == format!("{id:06X}"))
            .unwrap()
            .clone()
    };
    assert_eq!(level(1).level, AlertLevel::Warning);
    assert_eq!(level(2).level, AlertLevel::None);
    assert_eq!(level(3).level, AlertLevel::Advisory);
    assert_eq!(level(4).level, AlertLevel::None);
    assert_eq!(level(4).cpa_s, None, "diverging");
    let five = level(5);
    assert_eq!(five.level, AlertLevel::Advisory);
    assert!((five.cpa_s.unwrap() - 50.0).abs() < 0.5, "{five:?}");
    assert!(five.cpa_m.unwrap() < 5.0);
    // Most urgent first.
    assert_eq!(t.entries[0].icao, "000001");
    // Thresholds are settings: a wider warning distance makes 3 a warning.
    let wide = AlertSettings {
        warn_h_m: 1_600.0,
        warn_v_m: 250.0,
        ..AlertSettings::default()
    };
    let w = s.traffic().snapshot(S, &wide);
    assert_eq!(
        w.entries.iter().find(|e| e.icao == "000003").unwrap().level,
        AlertLevel::Warning
    );
}

#[test]
fn our_velocity_counts_in_the_closest_approach() {
    let mut s = state();
    // We fly north at 20 m/s towards a hovering aircraft 1.5 km ahead,
    // whose heading and speed are known (speed 0).
    s.apply_datagram(S, &frame(1, &own_position(2_000, 0)));
    send(&mut s, S, aircraft(7, 1_500.0, 0.0, 900.0, 0.0, 0.0));
    let e = snap(&s, S).entries[0].clone();
    assert!((e.cpa_s.unwrap() - 75.0).abs() < 0.5, "{e:?}");
    assert_eq!(e.level, AlertLevel::Advisory, "within 2 km anyway");
}

#[test]
fn invalid_fields_are_not_used() {
    let mut s = state();
    let mut a = aircraft(1, 200.0, 0.0, 1_000.0, 90.0, 30.0);
    a.flags = AdsbFlags::ADSB_FLAGS_VALID_ALTITUDE;
    send(&mut s, S, a);
    let e = snap(&s, S).entries[0].clone();
    assert_eq!((e.lat, e.lon), (None, None));
    assert_eq!(e.distance_m, None);
    assert_eq!(e.level, AlertLevel::None, "no position: no level");
    assert_eq!(
        (e.heading_deg, e.speed_mps, e.climb_mps),
        (None, None, None)
    );
    assert_eq!((e.callsign, e.squawk), (None, None));
    assert!(e.rel_alt_m.is_some());

    // Flags set but "no value" numbers in the fields.
    let mut b = aircraft(2, 200.0, 0.0, 1_000.0, 90.0, 30.0);
    b.altitude = i32::MAX;
    b.heading = u16::MAX;
    b.ver_velocity = i16::MAX;
    let r = adsb_report(&b);
    assert_eq!((r.alt_m, r.heading_deg, r.climb_mps), (None, None, None));
    assert!(r.lat_lon.is_some() && r.speed_mps.is_some());
    let mut c = b.clone();
    c.lat = i32::MAX;
    assert_eq!(adsb_report(&c).lat_lon, None);

    // Unknown altitude counts as close: a warning on distance alone.
    send(&mut s, S, b);
    let two = snap(&s, S)
        .entries
        .into_iter()
        .find(|e| e.icao == "000002")
        .unwrap();
    assert_eq!(two.rel_alt_m, None);
    assert_eq!(two.level, AlertLevel::Warning);

    // QNH and simulated are carried through.
    let mut d = aircraft(3, 0.0, 0.0, 0.0, 0.0, 0.0);
    d.altitude_type = AdsbAltitudeType::ADSB_ALTITUDE_TYPE_PRESSURE_QNH;
    d.flags |= AdsbFlags::ADSB_FLAGS_SIMULATED;
    let r = adsb_report(&d);
    assert_eq!(r.datum, AltDatum::Qnh);
    assert!(r.simulated);
}

#[test]
fn without_our_position_there_are_no_distances() {
    let mut s = MavlinkState::new();
    s.apply_datagram(0, &frame(1, &heartbeat()));
    send(&mut s, S, aircraft(1, 100.0, 0.0, 900.0, 0.0, 10.0));
    let t = snap(&s, S);
    assert!(!t.own_position && !t.own_altitude);
    assert_eq!(t.entries[0].distance_m, None);
    assert_eq!(t.entries[0].rel_alt_m, None);
    assert_eq!(t.entries[0].level, AlertLevel::None);
}

#[test]
fn reports_from_another_system_on_the_link_are_taken() {
    let mut s = state();
    // A receiver sharing the link with an id of its own.
    s.apply_datagram(
        S,
        &frame(
            42,
            &MavMessage::ADSB_VEHICLE(aircraft(9, 800.0, 0.0, 900.0, 0.0, 30.0)),
        ),
    );
    assert_eq!(s.traffic().len(), 1);
}

#[test]
fn a_level_rise_is_logged_once() {
    let mut s = state();
    let mut mem = AlertMemory::default();
    send(&mut s, S, aircraft(1, 1_500.0, 0.0, 950.0, 0.0, 30.0));
    let lines = mem.rises(&snap(&s, S));
    assert_eq!(lines.len(), 1);
    assert!(
        lines[0].contains("TCABC") && lines[0].contains("advisory"),
        "{lines:?}"
    );
    assert!(mem.rises(&snap(&s, S)).is_empty(), "same level: not again");
    send(&mut s, 2 * S, aircraft(1, 400.0, 0.0, 950.0, 0.0, 30.0));
    let lines = mem.rises(&snap(&s, 2 * S));
    assert_eq!(lines.len(), 1);
    assert!(
        lines[0].contains("warning") && lines[0].contains("+50 m"),
        "{lines:?}"
    );
    // Falling back is not logged.
    send(&mut s, 3 * S, aircraft(1, 1_500.0, 0.0, 950.0, 0.0, 30.0));
    assert!(mem.rises(&snap(&s, 3 * S)).is_empty());
}

#[test]
fn settings_are_checked() {
    assert!(AlertSettings::default().validate().is_ok());
    let bad = |f: fn(&mut AlertSettings)| {
        let mut s = AlertSettings::default();
        f(&mut s);
        s.validate().unwrap_err()
    };
    assert!(bad(|s| s.warn_h_m = 3_000.0).contains("must not exceed"));
    assert!(bad(|s| s.warn_v_m = 400.0).contains("must not exceed"));
    assert!(bad(|s| s.advise_h_m = f32::NAN).contains("Advisory distance"));
    assert!(bad(|s| s.cpa_time_s = -1.0).contains("Closest-approach"));
    let mut hub = Hub::new();
    let wrong = AlertSettings {
        warn_v_m: 1.0,
        ..AlertSettings::default()
    };
    assert!(hub.set_traffic_settings(wrong).is_err());
    assert_eq!(hub.traffic_settings(), AlertSettings::default());
    assert!(hub.traffic().is_none(), "no source: no traffic");
}

#[test]
fn closest_approach_geometry() {
    // Head-on from 1 km north at 10 m/s: 100 s, passing through us.
    let (t, miss) = closest_approach([1_000.0, 0.0], [-10.0, 0.0]).unwrap();
    assert!((t - 100.0).abs() < 1e-3 && miss < 1e-3);
    // Crossing 300 m east of us.
    let (t, miss) = closest_approach([1_000.0, 300.0], [-10.0, 0.0]).unwrap();
    assert!((t - 100.0).abs() < 1e-3 && (miss - 300.0).abs() < 1e-3);
    assert!(closest_approach([1_000.0, 0.0], [10.0, 0.0]).is_none());
    assert!(closest_approach([1_000.0, 0.0], [0.0, 0.0]).is_none());
}

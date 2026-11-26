// SPDX-License-Identifier: GPL-3.0-or-later
//! Air traffic the vehicle forwards (MAVLink `ADSB_VEHICLE`, common id 246):
//! a table keyed by ICAO address, ageing, distance and relative altitude to
//! our vehicle, and simple alert levels. Display only: nothing here goes to
//! the vehicle.
//!
//! **Fields:** [`mavlink_link`](crate::mavlink_link) turns each message into
//! an [`AdsbReport`], using a field only when the message's validity flag
//! says so (and its "no value" number is not set). A report replaces the
//! position, altitude, heading, speed and climb of its aircraft as they are
//! in that report (a field the report does not carry becomes unknown: an
//! older value with a newer age would mislead); the callsign and squawk are
//! kept from an earlier report when the new one has none.
//!
//! **Age:** time since the station received the report plus the report's own
//! `tslc` (seconds since the receiver last heard the aircraft). Older than
//! [`STALE_S`]: shown dimmed. Older than [`DROP_S`]: removed. At most
//! [`TABLE_MAX`] aircraft; a new one past that replaces the oldest.
//!
//! **Altitude datum:** `ADSB_VEHICLE` altitude is either pressure altitude
//! (QNH) or geometric (GNSS); ours is `GLOBAL_POSITION_INT.alt` (MSL, from
//! the vehicle's estimator). The relative altitude is the difference either
//! way, and the snapshot says which datum each aircraft reports, because a
//! QNH altitude against a GNSS one can be tens of metres apart.
//!
//! **Alert levels** ([`AlertSettings`], station settings): `warning` when
//! the aircraft is within the warning distance and the warning height,
//! `advisory` within the advisory distance and height, or when the
//! straight-line closest approach is within [`AlertSettings::cpa_time_s`]
//! and passes within the warning distance (and the advisory height). An
//! unknown relative altitude counts as close (cautious: the aircraft may be
//! at our height). Without our position or its position: no level.

use serde::{Deserialize, Serialize};

/// Older than this (s): shown dimmed. A display choice (ADS-B Out sends
/// position at about 2 Hz, so 5 s is several missed reports), not taken from
/// any reference.
pub const STALE_S: f32 = 5.0;
/// Older than this (s): removed. 20 s is the time PX4's detect-and-avoid
/// keeps a conflict without news (`DAA_TRAFF_TOUT` default).
pub const DROP_S: f32 = 20.0;
/// Most aircraft kept (a busy airspace near an airport has a few dozen in
/// receiver range).
pub const TABLE_MAX: usize = 100;

/// Altitude datum of a report (`ADSB_ALTITUDE_TYPE`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AltDatum {
    /// Pressure altitude, QNH (`ADSB_ALTITUDE_TYPE_PRESSURE_QNH`).
    Qnh,
    /// Geometric, from GNSS (`ADSB_ALTITUDE_TYPE_GEOMETRIC`).
    Gnss,
}

/// One `ADSB_VEHICLE`, fields already checked against its validity flags
/// (`None`: not valid in this report).
#[derive(Debug, Clone, PartialEq)]
pub struct AdsbReport {
    /// ICAO 24-bit address (the table key).
    pub icao: u32,
    /// Latitude, longitude (degrees).
    pub lat_lon: Option<(f64, f64)>,
    /// Altitude (m) in `datum`.
    pub alt_m: Option<f32>,
    /// Datum of `alt_m`.
    pub datum: AltDatum,
    /// Course over ground (degrees, clockwise from north).
    pub heading_deg: Option<f32>,
    /// Horizontal speed (m/s).
    pub speed_mps: Option<f32>,
    /// Vertical speed (m/s, up positive).
    pub climb_mps: Option<f32>,
    /// Callsign, trimmed.
    pub callsign: Option<String>,
    /// Transponder code.
    pub squawk: Option<u16>,
    /// `ADSB_EMITTER_TYPE` number (0: no information).
    pub emitter: u8,
    /// Seconds since the receiver last heard the aircraft.
    pub tslc_s: u8,
    /// The sender marks the report as simulated.
    pub simulated: bool,
}

/// Our vehicle as the alert levels see it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OwnShip {
    /// Latitude, longitude (degrees).
    pub lat_lon: (f64, f64),
    /// Altitude MSL (m), `None` when the vehicle sent none.
    pub alt_msl_m: Option<f32>,
    /// Ground velocity north, east (m/s).
    pub vel_ne_mps: [f32; 2],
}

/// Alert level of one aircraft, lowest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AlertLevel {
    /// Shown, no alert.
    None,
    /// Worth watching.
    Advisory,
    /// Close.
    Warning,
}

impl AlertLevel {
    /// The word the log uses.
    pub fn label(self) -> &'static str {
        match self {
            AlertLevel::None => "no alert",
            AlertLevel::Advisory => "advisory",
            AlertLevel::Warning => "warning",
        }
    }
}

/// Alert thresholds, station settings (SETTINGS -> TRAFFIC).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AlertSettings {
    /// Warning distance, horizontal (m). Default 500 m: PX4's crosstrack
    /// detect-and-avoid default horizontal separation.
    pub warn_h_m: f32,
    /// Warning height, |relative altitude| (m). Default 150 m: roughly the
    /// 500 ft minimum height of manned flight over open country, so an
    /// aircraft obeying it and a drone near the ground are just inside.
    pub warn_v_m: f32,
    /// Advisory distance (m). Default 2000 m: about a minute of a light
    /// aircraft at 120 km/h, time to look and decide.
    pub advise_h_m: f32,
    /// Advisory height (m). Default 300 m: 1000 ft, the usual vertical
    /// separation between manned aircraft.
    pub advise_v_m: f32,
    /// Closest-approach horizon (s). Default 60 s: PX4's crosstrack default
    /// time horizon.
    pub cpa_time_s: f32,
}

impl Default for AlertSettings {
    fn default() -> Self {
        Self {
            warn_h_m: 500.0,
            warn_v_m: 150.0,
            advise_h_m: 2000.0,
            advise_v_m: 300.0,
            cpa_time_s: 60.0,
        }
    }
}

/// Smallest and largest distance threshold accepted (m).
pub const DIST_RANGE_M: (f32, f32) = (10.0, 50_000.0);
/// Smallest and largest height threshold accepted (m).
pub const HEIGHT_RANGE_M: (f32, f32) = (5.0, 5_000.0);
/// Smallest and largest closest-approach horizon accepted (s).
pub const CPA_RANGE_S: (f32, f32) = (0.0, 600.0);

impl AlertSettings {
    /// Checks the ranges and that each warning threshold is within its
    /// advisory one.
    ///
    /// # Errors
    /// Which value is out of range, in English.
    pub fn validate(&self) -> Result<(), String> {
        let check = |name: &str, v: f32, (lo, hi): (f32, f32), unit: &str| {
            if v.is_finite() && (lo..=hi).contains(&v) {
                Ok(())
            } else {
                Err(format!("{name} must be {lo} to {hi} {unit}"))
            }
        };
        check("Warning distance", self.warn_h_m, DIST_RANGE_M, "m")?;
        check("Advisory distance", self.advise_h_m, DIST_RANGE_M, "m")?;
        check("Warning height", self.warn_v_m, HEIGHT_RANGE_M, "m")?;
        check("Advisory height", self.advise_v_m, HEIGHT_RANGE_M, "m")?;
        check("Closest-approach time", self.cpa_time_s, CPA_RANGE_S, "s")?;
        if self.warn_h_m > self.advise_h_m {
            return Err("Warning distance must not exceed the advisory distance".into());
        }
        if self.warn_v_m > self.advise_v_m {
            return Err("Warning height must not exceed the advisory height".into());
        }
        Ok(())
    }
}

/// One aircraft as the UI gets it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TrafficEntry {
    /// ICAO address, six hex digits.
    pub icao: String,
    /// Callsign (else the UI shows the ICAO address).
    pub callsign: Option<String>,
    /// Latitude (degrees).
    pub lat: Option<f64>,
    /// Longitude (degrees).
    pub lon: Option<f64>,
    /// Altitude (m) in `datum`.
    pub alt_m: Option<f32>,
    /// Datum of `alt_m`.
    pub datum: AltDatum,
    /// Course over ground (degrees).
    pub heading_deg: Option<f32>,
    /// Horizontal speed (m/s).
    pub speed_mps: Option<f32>,
    /// Vertical speed (m/s, up positive).
    pub climb_mps: Option<f32>,
    /// Transponder code.
    pub squawk: Option<u16>,
    /// `ADSB_EMITTER_TYPE` number.
    pub emitter: u8,
    /// The sender marks it as simulated.
    pub simulated: bool,
    /// Age (s), see the module notes.
    pub age_s: f32,
    /// Older than [`STALE_S`].
    pub stale: bool,
    /// Horizontal distance from our vehicle (m).
    pub distance_m: Option<f32>,
    /// Bearing from our vehicle (degrees).
    pub bearing_deg: Option<f32>,
    /// Its altitude minus ours (m, positive: above us).
    pub rel_alt_m: Option<f32>,
    /// Time to the straight-line closest approach (s), when closing.
    pub cpa_s: Option<f32>,
    /// Horizontal distance at that approach (m).
    pub cpa_m: Option<f32>,
    /// Alert level.
    pub level: AlertLevel,
}

/// The `traffic` event: every aircraft, most urgent first, then nearest.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TrafficSnapshot {
    /// Our position is known (else no distances or levels).
    pub own_position: bool,
    /// Our MSL altitude is known (else no relative altitudes).
    pub own_altitude: bool,
    /// The aircraft.
    pub entries: Vec<TrafficEntry>,
}

#[derive(Debug, Clone)]
struct Track {
    report: AdsbReport,
    rx_us: u64,
}

impl Track {
    fn age_s(&self, now_us: u64) -> f32 {
        #[allow(clippy::cast_precision_loss, reason = "seconds")]
        let since = now_us.saturating_sub(self.rx_us) as f32 * 1e-6;
        since + f32::from(self.report.tslc_s)
    }
}

/// The traffic table.
#[derive(Debug, Clone, Default)]
pub struct TrafficTable {
    tracks: Vec<Track>,
    own: Option<OwnShip>,
}

impl TrafficTable {
    /// Empty table.
    pub fn new() -> Self {
        Self::default()
    }

    /// Our vehicle's latest position (from `GLOBAL_POSITION_INT`).
    pub fn set_own(&mut self, own: OwnShip) {
        self.own = Some(own);
    }

    /// Forgets our position (the vehicle restarted or the link was lost).
    pub fn clear_own(&mut self) {
        self.own = None;
    }

    /// Aircraft in the table (stale ones too, until removed).
    pub fn len(&self) -> usize {
        self.tracks.len()
    }

    /// No aircraft.
    pub fn is_empty(&self) -> bool {
        self.tracks.is_empty()
    }

    /// Empties the table (a new source).
    pub fn clear(&mut self) {
        self.tracks.clear();
    }

    /// Takes one report received at `now_us`.
    pub fn update(&mut self, now_us: u64, mut report: AdsbReport) {
        self.tracks.retain(|t| t.age_s(now_us) <= DROP_S);
        if let Some(t) = self
            .tracks
            .iter_mut()
            .find(|t| t.report.icao == report.icao)
        {
            if report.callsign.is_none() {
                report.callsign = t.report.callsign.take();
            }
            if report.squawk.is_none() {
                report.squawk = t.report.squawk;
            }
            *t = Track {
                report,
                rx_us: now_us,
            };
            return;
        }
        if self.tracks.len() >= TABLE_MAX
            && let Some(oldest) = self
                .tracks
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.age_s(now_us).total_cmp(&b.1.age_s(now_us)))
                .map(|(i, _)| i)
        {
            self.tracks.swap_remove(oldest);
        }
        self.tracks.push(Track {
            report,
            rx_us: now_us,
        });
    }

    /// Every aircraft not older than [`DROP_S`] at `now_us`, with distances
    /// and levels from `settings`; most urgent first, then nearest.
    pub fn snapshot(&self, now_us: u64, settings: &AlertSettings) -> TrafficSnapshot {
        let mut entries: Vec<TrafficEntry> = self
            .tracks
            .iter()
            .filter(|t| t.age_s(now_us) <= DROP_S)
            .map(|t| entry(t, now_us, self.own.as_ref(), settings))
            .collect();
        entries.sort_by(|a, b| {
            b.level.cmp(&a.level).then_with(|| {
                let d = |e: &TrafficEntry| e.distance_m.unwrap_or(f32::INFINITY);
                d(a).total_cmp(&d(b))
            })
        });
        TrafficSnapshot {
            own_position: self.own.is_some(),
            own_altitude: self.own.and_then(|o| o.alt_msl_m).is_some(),
            entries,
        }
    }
}

/// Straight-line closest approach of `rel` (its position minus ours, north
/// and east, m) moving at `vel` (its velocity minus ours, m/s): time (s) and
/// horizontal distance then (m). `None` when not closing.
pub fn closest_approach(rel: [f32; 2], vel: [f32; 2]) -> Option<(f32, f32)> {
    let v2 = vel[0] * vel[0] + vel[1] * vel[1];
    if v2 < 1e-4 {
        return None;
    }
    let t = -(rel[0] * vel[0] + rel[1] * vel[1]) / v2;
    if t <= 0.0 {
        return None;
    }
    let n = rel[0] + vel[0] * t;
    let e = rel[1] + vel[1] * t;
    Some((t, n.hypot(e)))
}

/// Level from the geometry (see the module notes).
pub fn alert_level(
    distance_m: f32,
    rel_alt_m: Option<f32>,
    cpa: Option<(f32, f32)>,
    s: &AlertSettings,
) -> AlertLevel {
    let within = |limit: f32| rel_alt_m.is_none_or(|v| v.abs() <= limit);
    if distance_m <= s.warn_h_m && within(s.warn_v_m) {
        return AlertLevel::Warning;
    }
    let near = distance_m <= s.advise_h_m;
    let converging = cpa.is_some_and(|(t, miss)| t <= s.cpa_time_s && miss <= s.warn_h_m);
    if (near || converging) && within(s.advise_v_m) {
        AlertLevel::Advisory
    } else {
        AlertLevel::None
    }
}

fn entry(t: &Track, now_us: u64, own: Option<&OwnShip>, s: &AlertSettings) -> TrafficEntry {
    let r = &t.report;
    let age_s = t.age_s(now_us);
    let rel_alt_m = match (r.alt_m, own.and_then(|o| o.alt_msl_m)) {
        (Some(a), Some(b)) => Some(a - b),
        _ => None,
    };
    let mut e = TrafficEntry {
        icao: format!("{:06X}", r.icao & 0x00FF_FFFF),
        callsign: r.callsign.clone(),
        lat: r.lat_lon.map(|p| p.0),
        lon: r.lat_lon.map(|p| p.1),
        alt_m: r.alt_m,
        datum: r.datum,
        heading_deg: r.heading_deg,
        speed_mps: r.speed_mps,
        climb_mps: r.climb_mps,
        squawk: r.squawk,
        emitter: r.emitter,
        simulated: r.simulated,
        age_s,
        stale: age_s > STALE_S,
        distance_m: None,
        bearing_deg: None,
        rel_alt_m,
        cpa_s: None,
        cpa_m: None,
        level: AlertLevel::None,
    };
    let (Some(o), Some(pos)) = (own, r.lat_lon) else {
        return e;
    };
    let (n, east) = crate::mavlink_link::north_east_m(o.lat_lon, pos);
    let d = n.hypot(east);
    e.distance_m = Some(d);
    e.bearing_deg = Some(east.atan2(n).to_degrees().rem_euclid(360.0));
    let cpa = match (r.heading_deg, r.speed_mps) {
        (Some(h), Some(v)) => {
            let (sin, cos) = h.to_radians().sin_cos();
            closest_approach(
                [n, east],
                [v * cos - o.vel_ne_mps[0], v * sin - o.vel_ne_mps[1]],
            )
        }
        _ => None,
    };
    e.cpa_s = cpa.map(|c| c.0);
    e.cpa_m = cpa.map(|c| c.1);
    e.level = alert_level(d, rel_alt_m, cpa, s);
    e
}

/// Remembers each aircraft's level between snapshots, so a rise is logged
/// once.
#[derive(Debug, Clone, Default)]
pub struct AlertMemory {
    last: Vec<(String, AlertLevel)>,
}

impl AlertMemory {
    /// Log lines for every aircraft whose level rose since the last call
    /// (an aircraft new to the table rises from `None`). Aircraft no longer
    /// in `snap` are forgotten.
    pub fn rises(&mut self, snap: &TrafficSnapshot) -> Vec<String> {
        let mut out = Vec::new();
        let mut next = Vec::with_capacity(snap.entries.len());
        for e in &snap.entries {
            let before = self
                .last
                .iter()
                .find(|(id, _)| *id == e.icao)
                .map_or(AlertLevel::None, |p| p.1);
            if e.level > before {
                out.push(rise_text(e));
            }
            next.push((e.icao.clone(), e.level));
        }
        self.last = next;
        out
    }
}

fn rise_text(e: &TrafficEntry) -> String {
    let name = e.callsign.as_deref().unwrap_or(&e.icao);
    let mut t = format!("Traffic {name} ({}): {}", e.icao, e.level.label());
    if let Some(d) = e.distance_m {
        t.push_str(&format!(", {d:.0} m"));
    }
    if let Some(b) = e.bearing_deg {
        t.push_str(&format!(" at {b:03.0}°"));
    }
    match e.rel_alt_m {
        Some(v) => t.push_str(&format!(", {v:+.0} m relative")),
        None => t.push_str(", relative altitude unknown"),
    }
    t
}

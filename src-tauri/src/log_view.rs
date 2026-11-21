// SPDX-License-Identifier: GPL-3.0-or-later
//! The flight log viewer's model: an `.oxl` file decoded once into time
//! series, events and mode spans ([`FlightLog::from_bytes`]), then asked
//! for what the page shows: the summary ([`FlightLog::summary`]), a
//! window of chosen series reduced to the chart's width
//! ([`FlightLog::window`]) and the values under the cursor
//! ([`FlightLog::at`]).
//!
//! The page never gets the raw samples: a window comes back as at most
//! two points (the minimum and the maximum, in time order) per pixel
//! column, so a spike survives the reduction and a long log costs the page
//! no more than a short one. Times on the wire are seconds since the
//! log's first record.

use crate::oxl::{self, EventKind, Header, Record, Stats};
use serde::Serialize;

/// The most events the summary carries (repeats are merged first).
pub const MAX_EVENTS: usize = 5000;
/// Identical events closer than this are merged into one with a count, s.
pub const MERGE_S: f64 = 1.0;
/// The most points per series a window may ask for (2 per bucket).
pub const MAX_BUCKETS: usize = 4000;

const RAD2DEG: f32 = 57.295_78;

/// A chart group: the series drawn on one shared axis.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct Group {
    /// Stable id the page uses.
    pub id: &'static str,
    /// Title.
    pub title: &'static str,
    /// Unit of the axis.
    pub unit: &'static str,
    /// A note under the title (what the series are, what is not logged).
    pub note: &'static str,
    /// Shown when a log is opened.
    pub default_on: bool,
}

/// The chart groups, in display order.
pub const GROUPS: &[Group] = &[
    Group {
        id: "attitude",
        title: "Attitude",
        unit: "deg",
        note: "estimator attitude; the log carries no attitude setpoint (the rate setpoint below is the attitude loop's output)",
        default_on: true,
    },
    Group {
        id: "rate_roll",
        title: "Roll rate",
        unit: "deg/s",
        note: "estimator body rate against the rate loop's target",
        default_on: true,
    },
    Group {
        id: "rate_pitch",
        title: "Pitch rate",
        unit: "deg/s",
        note: "estimator body rate against the rate loop's target",
        default_on: true,
    },
    Group {
        id: "rate_yaw",
        title: "Yaw rate",
        unit: "deg/s",
        note: "estimator body rate against the rate loop's target",
        default_on: false,
    },
    Group {
        id: "gyro",
        title: "Raw gyro",
        unit: "deg/s",
        note: "IMU samples as logged (every 4th in LOG_MODE 1)",
        default_on: false,
    },
    Group {
        id: "motors",
        title: "Motors",
        unit: "command",
        note: "motor commands, 0 idle .. 1 full",
        default_on: true,
    },
    Group {
        id: "thrust",
        title: "Thrust demand",
        unit: "N",
        note: "collective thrust the controller demanded (body up)",
        default_on: false,
    },
    Group {
        id: "height",
        title: "Height",
        unit: "m",
        note: "height above the ground reference, and altitude above the estimator's origin",
        default_on: true,
    },
    Group {
        id: "vspeed",
        title: "Vertical speed",
        unit: "m/s",
        note: "estimator, up positive",
        default_on: true,
    },
    Group {
        id: "battery_v",
        title: "Battery voltage",
        unit: "V",
        note: "battery monitor samples",
        default_on: true,
    },
    Group {
        id: "battery_a",
        title: "Battery current",
        unit: "A",
        note: "battery monitor samples (when the board measures current)",
        default_on: false,
    },
    Group {
        id: "rc",
        title: "RC channels 1-4",
        unit: "us",
        note: "receiver pulses as the core got them",
        default_on: false,
    },
    Group {
        id: "loop",
        title: "Step time",
        unit: "us",
        note: "time the control step took, when the platform measured it",
        default_on: false,
    },
];

/// One series' description for the page.
#[derive(Debug, Clone, Serialize)]
pub struct SeriesInfo {
    /// Id the page asks for.
    pub id: String,
    /// Group id.
    pub group: &'static str,
    /// Legend label.
    pub label: String,
    /// Drawn dashed (a setpoint).
    pub dashed: bool,
    /// Samples in the log.
    pub samples: usize,
}

/// Samples of one rate: one time column, several value columns.
#[derive(Debug, Default)]
struct Stream {
    t: Vec<f64>,
    cols: Vec<Vec<f32>>,
}

impl Stream {
    fn with_cols(n: usize) -> Self {
        Self {
            t: Vec::new(),
            cols: (0..n).map(|_| Vec::new()).collect(),
        }
    }
    fn push(&mut self, t: f64, vals: &[f32]) {
        self.t.push(t);
        for (c, v) in self.cols.iter_mut().zip(vals) {
            c.push(*v);
        }
    }
}

/// Where a series' values are.
#[derive(Debug, Clone)]
struct SeriesRef {
    info: SeriesInfo,
    stream: usize,
    col: usize,
}

/// A stretch of one flight mode.
#[derive(Debug, Clone, Serialize)]
pub struct ModeSpan {
    /// Start, s.
    pub t0: f64,
    /// End, s.
    pub t1: f64,
    /// Mode name.
    pub mode: &'static str,
    /// Armed (any mode but Disarmed).
    pub armed: bool,
}

/// An event for the timeline and the list.
#[derive(Debug, Clone, Serialize)]
pub struct LogEvent {
    /// Time, s.
    pub t: f64,
    /// Last time when merged, s.
    pub t_end: f64,
    /// Category (the event log's colour class).
    pub kind: EventKind,
    /// In words.
    pub text: String,
    /// How many identical events were merged into this one.
    pub count: u32,
}

/// What the page shows about the file.
#[derive(Debug, Clone, Serialize)]
pub struct Summary {
    /// File name (no folder).
    pub file: String,
    /// File size, bytes.
    pub bytes: u64,
    /// The header.
    pub header: Header,
    /// `LOG_MODE` from the header's parameters, if present.
    pub log_mode: Option<i64>,
    /// Frame counts and damage.
    pub stats: Stats,
    /// Warnings for the user (damage, skipped frames, cut events).
    pub warnings: Vec<String>,
    /// Time of the log's first record, us since boot.
    pub t0_us: u64,
    /// Length, s.
    pub duration_s: f64,
    /// Chart groups that have data.
    pub groups: Vec<Group>,
    /// Every series with data.
    pub series: Vec<SeriesInfo>,
    /// Flight-mode stretches.
    pub modes: Vec<ModeSpan>,
    /// Events, merged and capped at [`MAX_EVENTS`].
    pub events: Vec<LogEvent>,
    /// Events before merging and capping.
    pub events_total: u64,
}

/// One series reduced to a window.
#[derive(Debug, Clone, Serialize)]
pub struct WindowSeries {
    /// Series id.
    pub id: String,
    /// Times, s.
    pub t: Vec<f64>,
    /// Values (`null` in JSON for a NaN).
    pub v: Vec<f32>,
    /// Reduced (min/max per bucket) rather than every sample.
    pub reduced: bool,
}

/// A value under the cursor.
#[derive(Debug, Clone, Serialize)]
pub struct CursorValue {
    /// Series id.
    pub id: String,
    /// The sample's time, s (the last sample at or before the cursor).
    pub t: f64,
    /// Its value.
    pub v: f32,
}

/// What is under the cursor.
#[derive(Debug, Clone, Serialize)]
pub struct Cursor {
    /// The cursor, s.
    pub t: f64,
    /// Mode then (`None` before the first output record).
    pub mode: Option<&'static str>,
    /// Armed then.
    pub armed: Option<bool>,
    /// The values.
    pub values: Vec<CursorValue>,
}

/// A decoded flight log.
#[derive(Debug)]
pub struct FlightLog {
    summary: Summary,
    streams: Vec<Stream>,
    series: Vec<SeriesRef>,
}

const S_OUT: usize = 0;
const S_IMU: usize = 1;
const S_BAT: usize = 2;
const S_RC: usize = 3;
const S_LOOP: usize = 4;

// Output stream columns.
const O_ROLL: usize = 0;
const O_PITCH: usize = 1;
const O_YAW: usize = 2;
const O_RATE: usize = 3; // 3 columns
const O_RATE_SP: usize = 6; // 3 columns
const O_HEIGHT: usize = 9;
const O_ALT: usize = 10;
const O_VS: usize = 11;
const O_THRUST: usize = 12;
const O_MOTOR: usize = 13; // 12 columns
const O_COLS: usize = 25;

struct Builder {
    t0: Option<u64>,
    streams: Vec<Stream>,
    motor_max: usize,
    current_seen: bool,
    imu_id: Option<u8>,
    raw: Vec<(u64, EventKind, String)>,
    modes: Vec<(u64, u8)>,
    held: bool,
    overloaded: bool,
    clipped: bool,
    dropped_events: u64,
    last_t: u64,
}

impl Builder {
    fn rel(&mut self, t_us: u64) -> f64 {
        let t0 = *self.t0.get_or_insert(t_us);
        (t_us as f64 - t0 as f64) / 1e6
    }

    fn take(&mut self, rec: Record) {
        match rec {
            Record::Step(s) => self.step(s),
            Record::Outputs(o) => self.outputs(o),
            Record::Note(reason, n) => {
                let text = match reason {
                    1 => "Logger: the flight ran out of room, inputs off from here".to_string(),
                    2 => format!("Logger: {n} frames lost (queue full)"),
                    r => format!("Logger note {r} ({n})"),
                };
                self.raw.push((self.last_t, EventKind::Logger, text));
            }
        }
    }

    fn step(&mut self, s: oxl::Step) {
        self.rel(s.t_us);
        self.last_t = s.t_us;
        for i in &s.imu {
            // One IMU: the first id seen (a second IMU would interleave).
            if *self.imu_id.get_or_insert(i.id) != i.id {
                continue;
            }
            let t = self.rel(i.t_us);
            let g = i.gyro_rps.map(|v| v * RAD2DEG);
            self.streams[S_IMU].push(t, &g);
            if i.gyro_clipped != self.clipped {
                self.clipped = i.gyro_clipped;
                let text = if i.gyro_clipped {
                    "Gyro at full scale (clipped)"
                } else {
                    "Gyro back within its range"
                };
                self.raw.push((i.t_us, EventKind::Warning, text.into()));
            }
        }
        for b in &s.battery {
            let t = self.rel(b.t_us);
            self.current_seen |= b.current_a.is_some();
            self.streams[S_BAT].push(t, &[b.voltage_v, b.current_a.unwrap_or(f32::NAN)]);
        }
        if let Some(rc) = s.rc {
            let t = self.rel(rc.t_us);
            let ch: Vec<f32> = (0..4)
                .map(|i| {
                    if i < usize::from(rc.count) {
                        f32::from(rc.channels[i])
                    } else {
                        f32::NAN
                    }
                })
                .collect();
            self.streams[S_RC].push(t, &ch);
        }
        for c in s.commands {
            self.raw.push((
                c.t_us,
                EventKind::Command,
                format!("Command from {}: {}", c.source, c.text),
            ));
        }
        for p in s.params {
            self.raw.push((
                p.t_us,
                EventKind::Param,
                format!("Parameter {} = {}", p.name, p.value),
            ));
        }
        if s.motor_outputs_held != self.held {
            self.held = s.motor_outputs_held;
            let text = if self.held {
                "Platform holds the motor outputs (arming blocked)"
            } else {
                "Platform released the motor outputs"
            };
            self.raw.push((s.t_us, EventKind::Warning, text.into()));
        }
        if s.system_overloaded != self.overloaded {
            self.overloaded = s.system_overloaded;
            let text = if self.overloaded {
                "Control loop overloaded (arming blocked)"
            } else {
                "Control loop load back to normal"
            };
            self.raw.push((s.t_us, EventKind::Warning, text.into()));
        }
    }

    fn outputs(&mut self, o: oxl::Outputs) {
        // The estimator's time stamps the record; before it runs (t = 0)
        // the last step's time does.
        let t_us = if o.t_us > 0 { o.t_us } else { self.last_t };
        let t = self.rel(t_us);
        let mut v = [f32::NAN; O_COLS];
        if o.attitude_valid {
            let e = oxl::euler(o.att);
            v[O_ROLL] = e[0] * RAD2DEG;
            v[O_PITCH] = e[1] * RAD2DEG;
            v[O_YAW] = e[2] * RAD2DEG;
        }
        for k in 0..3 {
            v[O_RATE + k] = o.gyro_rps[k] * RAD2DEG;
            v[O_RATE_SP + k] = o.rate_sp_rps[k] * RAD2DEG;
        }
        v[O_HEIGHT] = o.height_m;
        v[O_ALT] = -o.pos_ned_m[2];
        v[O_VS] = -o.vel_ned_mps[2];
        v[O_THRUST] = -o.force_n[2];
        let n = usize::from(o.motor_count).min(12);
        self.motor_max = self.motor_max.max(n);
        v[O_MOTOR..O_MOTOR + n].copy_from_slice(&o.motors[..n]);
        self.streams[S_OUT].push(t, &v);
        if let Some(us) = o.step_us {
            self.streams[S_LOOP].push(t, &[us as f32]);
        }
        if self.modes.last().is_none_or(|&(_, m)| m != o.mode) {
            self.modes.push((t_us, o.mode));
        }
        self.dropped_events += u64::from(o.events_dropped);
        for e in o.events {
            self.raw.push((e.t_us, e.kind, e.text));
        }
    }
}

impl FlightLog {
    /// Decodes a whole file. `file` is the name shown.
    ///
    /// # Errors
    /// The file is not a log this reader may read ([`oxl::OpenError`]).
    pub fn from_bytes(file: &str, bytes: &[u8]) -> Result<Self, oxl::OpenError> {
        let mut b = Builder {
            t0: None,
            streams: vec![
                Stream::with_cols(O_COLS),
                Stream::with_cols(3),
                Stream::with_cols(2),
                Stream::with_cols(4),
                Stream::with_cols(1),
            ],
            motor_max: 0,
            current_seen: false,
            imu_id: None,
            raw: Vec::new(),
            modes: Vec::new(),
            held: false,
            overloaded: false,
            clipped: false,
            dropped_events: 0,
            last_t: 0,
        };
        let (header, stats, mut warnings) = oxl::walk(bytes, |r| b.take(r))?;
        let t0 = b.t0.unwrap_or(0);
        let rel = |t: u64| (t as f64 - t0 as f64) / 1e6;
        let duration_s = b
            .streams
            .iter()
            .filter_map(|s| s.t.last().copied())
            .fold(0.0, f64::max);

        // Series that have data.
        let mut series = Vec::new();
        let mut add = |group: &'static str, label: &str, stream: usize, col: usize, dashed| {
            let samples = b.streams[stream].t.len();
            if samples > 0 {
                series.push(SeriesRef {
                    info: SeriesInfo {
                        id: format!("{group}.{col}"),
                        group,
                        label: label.to_string(),
                        dashed,
                        samples,
                    },
                    stream,
                    col,
                });
            }
        };
        add("attitude", "roll", S_OUT, O_ROLL, false);
        add("attitude", "pitch", S_OUT, O_PITCH, false);
        add("attitude", "yaw", S_OUT, O_YAW, false);
        for (k, g) in ["rate_roll", "rate_pitch", "rate_yaw"]
            .into_iter()
            .enumerate()
        {
            add(g, "measured", S_OUT, O_RATE + k, false);
            add(g, "setpoint", S_OUT, O_RATE_SP + k, true);
        }
        for (k, l) in ["x (roll)", "y (pitch)", "z (yaw)"].into_iter().enumerate() {
            add("gyro", l, S_IMU, k, false);
        }
        for m in 0..b.motor_max {
            add(
                "motors",
                &format!("motor {}", m + 1),
                S_OUT,
                O_MOTOR + m,
                false,
            );
        }
        add("thrust", "thrust", S_OUT, O_THRUST, false);
        add("height", "height above ground", S_OUT, O_HEIGHT, false);
        add("height", "altitude (estimator)", S_OUT, O_ALT, true);
        add("vspeed", "vertical speed", S_OUT, O_VS, false);
        add("battery_v", "voltage", S_BAT, 0, false);
        if b.current_seen {
            add("battery_a", "current", S_BAT, 1, false);
        }
        for (k, l) in ["ch 1", "ch 2", "ch 3", "ch 4"].into_iter().enumerate() {
            add("rc", l, S_RC, k, false);
        }
        add("loop", "step time", S_LOOP, 0, false);
        let groups = GROUPS
            .iter()
            .filter(|g| series.iter().any(|s| s.info.group == g.id))
            .copied()
            .collect();

        // Mode spans.
        let end = duration_s;
        let modes = b
            .modes
            .iter()
            .enumerate()
            .map(|(i, &(t, m))| ModeSpan {
                t0: rel(t),
                t1: b.modes.get(i + 1).map_or(end, |&(n, _)| rel(n)),
                mode: oxl::MODES[usize::from(m)],
                armed: m != 0,
            })
            .collect();

        // Events: in time order, identical ones merged, capped.
        b.raw.sort_by_key(|e| e.0);
        let events_total = b.raw.len() as u64;
        let mut events: Vec<LogEvent> = Vec::new();
        for (t, kind, text) in b.raw {
            let t = rel(t);
            if let Some(prev) = events
                .iter_mut()
                .rev()
                .take(8)
                .find(|e| e.text == text && t - e.t_end <= MERGE_S)
            {
                prev.count += 1;
                prev.t_end = t;
                continue;
            }
            events.push(LogEvent {
                t,
                t_end: t,
                kind,
                text,
                count: 1,
            });
        }
        if events.len() > MAX_EVENTS {
            warnings.push(format!(
                "{} events after merging; the first {MAX_EVENTS} are listed",
                events.len()
            ));
            events.truncate(MAX_EVENTS);
        }
        if b.dropped_events > 0 {
            warnings.push(format!(
                "the core's event queue dropped {} events in flight",
                b.dropped_events
            ));
        }
        if stats.steps == 0 && stats.output_frames == 0 {
            warnings.push("the log has a header but no steps or outputs".into());
        }
        let log_mode = header.param("LOG_MODE").map(|v| match v {
            oxl::ParamValue::Int(i) => i64::from(i),
            oxl::ParamValue::Real(f) => f as i64,
            oxl::ParamValue::Bool(b) => i64::from(b),
        });
        Ok(Self {
            summary: Summary {
                file: file.to_string(),
                bytes: bytes.len() as u64,
                header,
                log_mode,
                stats,
                warnings,
                t0_us: t0,
                duration_s,
                groups,
                series: series.iter().map(|s| s.info.clone()).collect(),
                modes,
                events,
                events_total,
            },
            streams: b.streams,
            series,
        })
    }

    /// What the page shows about the file.
    pub fn summary(&self) -> &Summary {
        &self.summary
    }

    fn find(&self, id: &str) -> Option<&SeriesRef> {
        self.series.iter().find(|s| s.info.id == id)
    }

    /// The series `ids` between `t0` and `t1` (s), each reduced to at most
    /// two points per bucket of `buckets`; the samples just outside the
    /// window are included so a line reaches the edges. Unknown ids are
    /// left out.
    pub fn window(&self, ids: &[String], t0: f64, t1: f64, buckets: usize) -> Vec<WindowSeries> {
        let buckets = buckets.clamp(1, MAX_BUCKETS);
        let (t0, t1) = if t1 > t0 { (t0, t1) } else { (t1, t0) };
        ids.iter()
            .filter_map(|id| {
                let s = self.find(id)?;
                let st = &self.streams[s.stream];
                let col = &st.cols[s.col];
                let lo = st.t.partition_point(|&t| t < t0).saturating_sub(1);
                let hi = (st.t.partition_point(|&t| t <= t1) + 1).min(st.t.len());
                let (t, v, reduced) = reduce(&st.t[lo..hi], &col[lo..hi], t0, t1, buckets);
                Some(WindowSeries {
                    id: id.clone(),
                    t,
                    v,
                    reduced,
                })
            })
            .collect()
    }

    /// The values of `ids` at time `t` (s): each series' last sample at or
    /// before it, with the mode and arm state.
    pub fn at(&self, ids: &[String], t: f64) -> Cursor {
        let values = ids
            .iter()
            .filter_map(|id| {
                let s = self.find(id)?;
                let st = &self.streams[s.stream];
                let i = st.t.partition_point(|&x| x <= t).checked_sub(1)?;
                Some(CursorValue {
                    id: id.clone(),
                    t: st.t[i],
                    v: st.cols[s.col][i],
                })
            })
            .collect();
        let span = self
            .summary
            .modes
            .iter()
            .rev()
            .find(|m| m.t0 <= t)
            .map(|m| (m.mode, m.armed));
        Cursor {
            t,
            mode: span.map(|s| s.0),
            armed: span.map(|s| s.1),
            values,
        }
    }
}

/// Min/max reduction: for each of `buckets` equal slices of `[t0, t1]` the
/// smallest and the largest finite value, in the order they occur. With no
/// more samples than two per bucket, every sample as it is. A bucket with
/// only NaN gives one NaN point (a gap).
pub fn reduce(
    t: &[f64],
    v: &[f32],
    t0: f64,
    t1: f64,
    buckets: usize,
) -> (Vec<f64>, Vec<f32>, bool) {
    if t.len() <= 2 * buckets {
        return (t.to_vec(), v.to_vec(), false);
    }
    let width = (t1 - t0).max(1e-9) / buckets as f64;
    let mut ot = Vec::with_capacity(2 * buckets + 4);
    let mut ov = Vec::with_capacity(2 * buckets + 4);
    let mut i = 0;
    while i < t.len() {
        let b = ((t[i] - t0) / width).floor();
        let start = i;
        let (mut lo, mut hi): (Option<usize>, Option<usize>) = (None, None);
        while i < t.len() && ((t[i] - t0) / width).floor() == b {
            if v[i].is_finite() {
                if lo.is_none_or(|j| v[i] < v[j]) {
                    lo = Some(i);
                }
                if hi.is_none_or(|j| v[i] > v[j]) {
                    hi = Some(i);
                }
            }
            i += 1;
        }
        match (lo, hi) {
            (Some(a), Some(c)) if a == c => {
                ot.push(t[a]);
                ov.push(v[a]);
            }
            (Some(a), Some(c)) => {
                let (f, s) = if a < c { (a, c) } else { (c, a) };
                ot.push(t[f]);
                ov.push(v[f]);
                ot.push(t[s]);
                ov.push(v[s]);
            }
            _ => {
                ot.push(t[start]);
                ov.push(f32::NAN);
            }
        }
    }
    (ot, ov, true)
}

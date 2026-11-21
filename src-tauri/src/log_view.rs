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
//! no more than a short one. Times on the wire are seconds on the viewer's
//! axis: since the log's first record.
//!
//! **Segments.** Every header starts a segment with its own reset cause and
//! parameters. When its clock continues the previous one (a capture that
//! restarted) it stays on the same axis; when it starts again (a processor
//! reset) it is laid out [`RESET_GAP_S`] after the previous one, never on
//! top of it, and the reset is an event ([`EventKind::Reset`]) and a gap.
//!
//! **Gaps.** Damaged or unread frames, logger drops and records further
//! apart than [`GAP_INTERVALS`] median intervals are placed in time
//! ([`Gap`]) and break the chart lines: a window puts a `NaN` point there.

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
        id: "clipping",
        title: "IMU clipping",
        unit: "flag",
        note: "1 while a gyro or accelerometer axis reads its full scale; gyro from schema 25 (STEP records), both from 26 (STEP and BLOCK); empty where the log does not carry it",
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

/// Samples of one rate: one time column, several value columns, and where a
/// line must not join one sample to the next.
#[derive(Debug, Default)]
struct Stream {
    t: Vec<f64>,
    cols: Vec<Vec<f32>>,
    /// Sample indices `i` where the line breaks between `i - 1` and `i`
    /// (a segment start, damage, or a time gap), ascending.
    breaks: Vec<usize>,
    /// The next sample starts after a break.
    break_next: bool,
}

impl Stream {
    fn with_cols(n: usize) -> Self {
        Self {
            cols: (0..n).map(|_| Vec::new()).collect(),
            ..Self::default()
        }
    }
    fn push(&mut self, t: f64, vals: &[f32]) {
        if std::mem::take(&mut self.break_next) && !self.t.is_empty() {
            self.breaks.push(self.t.len());
        }
        self.t.push(t);
        for (c, v) in self.cols.iter_mut().zip(vals) {
            c.push(*v);
        }
    }
    /// Adds a break wherever the time between two samples is more than
    /// [`GAP_INTERVALS`] times the stream's median interval (as Oxipilot's
    /// `logdec` counts gaps); returns those gaps as (from, to) times.
    fn find_time_gaps(&mut self) -> Vec<(f64, f64)> {
        let Some(median) = median_interval(&self.t, &self.breaks) else {
            return Vec::new();
        };
        let mut gaps = Vec::new();
        let mut breaks = std::mem::take(&mut self.breaks);
        for i in 1..self.t.len() {
            let dt = self.t[i] - self.t[i - 1];
            if dt > GAP_INTERVALS * median && breaks.binary_search(&i).is_err() {
                breaks.push(i);
                gaps.push((self.t[i - 1], self.t[i]));
            }
        }
        breaks.sort_unstable();
        self.breaks = breaks;
        gaps
    }
}

/// The median time between neighbouring samples, not counting pairs a
/// break already separates (`None`: too few, or no positive interval).
fn median_interval(t: &[f64], breaks: &[usize]) -> Option<f64> {
    let mut d: Vec<f64> = (1..t.len())
        .filter(|i| breaks.binary_search(i).is_err())
        .map(|i| t[i] - t[i - 1])
        .filter(|d| *d > 0.0)
        .collect();
    if d.len() < 8 {
        return None;
    }
    let mid = d.len() / 2;
    let (_, m, _) = d.select_nth_unstable_by(mid, f64::total_cmp);
    Some(*m)
}

/// A time gap is an interval longer than this many median intervals.
pub const GAP_INTERVALS: f64 = 3.0;

/// The time put between two segments whose clocks do not continue (a
/// reset: how long the vehicle was without a log is not known), s.
pub const RESET_GAP_S: f64 = 1.0;

/// The most gaps the summary lists.
pub const MAX_GAPS: usize = 2000;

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

/// How a segment follows the one before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Restart {
    /// The file's first segment.
    First,
    /// Its clock started again (lower times than the previous segment's
    /// last): the processor reset. Laid out [`RESET_GAP_S`] after the
    /// previous one; the real time between them is not known.
    Reset,
    /// A new header but the clock went on (a capture that restarted):
    /// on the same time axis as the previous segment.
    Continued,
}

/// One part of the file under one header.
#[derive(Debug, Clone, Serialize)]
pub struct Segment {
    /// Its header (reset cause, parameters, schema).
    pub header: Header,
    /// How it follows the previous one.
    pub restart: Restart,
    /// Start on the viewer's time axis, s.
    pub t0: f64,
    /// End, s.
    pub t1: f64,
    /// Time of its first record, us since that boot.
    pub boot_us: u64,
    /// Steps read in it.
    pub steps: u64,
    /// Parameters whose start-up value differs from the previous segment's:
    /// `[name, before, now]` (a missing one is `-`).
    pub params_changed: Vec<[String; 3]>,
}

/// Why there is a gap.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GapKind {
    /// Between two segments: the processor reset (or the capture
    /// restarted).
    Reset,
    /// Bytes or frames that could not be read.
    Damaged,
    /// The logger says it dropped frames.
    Dropped,
    /// Records further apart than [`GAP_INTERVALS`] median intervals.
    Time,
}

/// A stretch without data, as drawn on the timeline.
#[derive(Debug, Clone, Serialize)]
pub struct Gap {
    /// From, s.
    pub t0: f64,
    /// To, s.
    pub t1: f64,
    /// Why.
    pub kind: GapKind,
    /// In words.
    pub text: String,
}

/// What the page shows about the file.
#[derive(Debug, Clone, Serialize)]
pub struct Summary {
    /// File name (no folder).
    pub file: String,
    /// File size, bytes.
    pub bytes: u64,
    /// The first segment's header.
    pub header: Header,
    /// `LOG_MODE` from the header's parameters, if present.
    pub log_mode: Option<i64>,
    /// Frame counts and damage.
    pub stats: Stats,
    /// Warnings for the user (damage, skipped frames, cut events).
    pub warnings: Vec<String>,
    /// Time of the log's first record, us since boot.
    pub t0_us: u64,
    /// Length on the viewer's axis, s (segments and the gaps between them).
    pub duration_s: f64,
    /// The segments, one per header (one for a log without a reset).
    pub segments: Vec<Segment>,
    /// Stretches without data, in time order (at most [`MAX_GAPS`]).
    pub gaps: Vec<Gap>,
    /// Gaps found before the cap.
    pub gaps_total: u64,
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
    /// Values (`null` in JSON for a NaN: a break in the line).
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
    /// Mode then (`None` before the first output record, or between
    /// segments).
    pub mode: Option<&'static str>,
    /// Armed then.
    pub armed: Option<bool>,
    /// The segment the cursor is in (index into `segments`; `None` before
    /// the first or between two).
    pub segment: Option<usize>,
    /// Time since that segment's boot, s.
    pub since_boot_s: Option<f64>,
    /// The values.
    pub values: Vec<CursorValue>,
}

/// A decoded flight log.
#[derive(Debug)]
pub struct FlightLog {
    summary: Summary,
    streams: Vec<Stream>,
    series: Vec<SeriesRef>,
    /// Per segment: its offset on the axis and its clock's base, us.
    clocks: Vec<(f64, u64)>,
}

const S_OUT: usize = 0;
const S_IMU: usize = 1;
const S_BAT: usize = 2;
const S_RC: usize = 3;
const S_LOOP: usize = 4;
/// Every record's time (steps and outputs), for the timeline's gaps.
const S_REC: usize = 5;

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

/// A segment while it is read.
struct Seg {
    header: Header,
    restart: Restart,
    /// The clock's base (`None` until its first record).
    base_us: Option<u64>,
    /// Where the base sits on the axis, s.
    offset: f64,
    t0: f64,
    t1: f64,
    first_us: u64,
    last_us: u64,
    steps: u64,
}

/// Damage waiting for the next record to be placed.
struct Pending {
    from: f64,
    bytes: u64,
    frames: u32,
    dropped: u32,
}

struct Builder {
    segs: Vec<Seg>,
    streams: Vec<Stream>,
    motor_max: usize,
    current_seen: bool,
    imu_id: Option<u8>,
    raw: Vec<(f64, EventKind, String)>,
    /// (time, mode, segment).
    modes: Vec<(f64, u8, usize)>,
    held: bool,
    overloaded: bool,
    gyro_clip: bool,
    accel_clip: bool,
    gyro_clip_seen: bool,
    accel_clip_seen: bool,
    dropped_events: u64,
    /// The latest time placed on the axis, s.
    last_t: f64,
    /// The last step's time, us since boot.
    last_step_us: u64,
    pending: Option<Pending>,
    gaps: Vec<Gap>,
}

impl Builder {
    /// A time of the current segment on the viewer's axis, s. The first
    /// record of a segment decides how it follows the previous one.
    fn place(&mut self, t_us: u64) -> f64 {
        let n = self.segs.len();
        if n == 0 {
            return 0.0;
        }
        if self.segs[n - 1].base_us.is_none() {
            let (base, offset, restart) = match n.checked_sub(2).map(|i| &self.segs[i]) {
                Some(p) => match p.base_us {
                    Some(pb) if t_us > p.last_us => (pb, p.offset, Restart::Continued),
                    _ => (t_us, p.t1 + RESET_GAP_S, Restart::Reset),
                },
                None => (t_us, 0.0, Restart::First),
            };
            let prev_end = self.last_t;
            let s = &mut self.segs[n - 1];
            s.base_us = Some(base);
            s.offset = offset;
            s.restart = restart;
            s.first_us = t_us;
            s.last_us = t_us;
            s.t0 = offset + (t_us as f64 - base as f64) / 1e6;
            s.t1 = s.t0;
            let (t0, cause) = (s.t0, s.header.reset_cause);
            match restart {
                Restart::First => {}
                Restart::Reset => {
                    self.raw.push((
                        t0,
                        EventKind::Reset,
                        format!(
                            "Processor reset ({cause}): log segment {n}, times since this boot"
                        ),
                    ));
                    self.gaps.push(Gap {
                        t0: prev_end,
                        t1: t0,
                        kind: GapKind::Reset,
                        text: format!(
                            "reset ({cause}): the time without a log is not known, drawn as {RESET_GAP_S} s"
                        ),
                    });
                }
                Restart::Continued => {
                    self.raw.push((
                        t0,
                        EventKind::Logger,
                        format!(
                            "New log header on the same clock: segment {n} (the capture restarted)"
                        ),
                    ));
                    if t0 > prev_end {
                        self.gaps.push(Gap {
                            t0: prev_end,
                            t1: t0,
                            kind: GapKind::Reset,
                            text: "the capture restarted: nothing logged in between".into(),
                        });
                    }
                }
            }
        }
        let s = &mut self.segs[n - 1];
        let base = s.base_us.unwrap_or(t_us);
        let t = s.offset + (t_us as f64 - base as f64) / 1e6;
        s.last_us = s.last_us.max(t_us);
        s.t1 = s.t1.max(t);
        if let Some(p) = self.pending.take() {
            let (kind, text) = if p.dropped > 0 && p.bytes == 0 && p.frames == 0 {
                (
                    GapKind::Dropped,
                    format!("the logger dropped {} frames", p.dropped),
                )
            } else {
                let mut parts = Vec::new();
                if p.bytes > 0 {
                    parts.push(format!("{} bytes outside valid frames", p.bytes));
                }
                if p.frames > 0 {
                    parts.push(format!("{} frames not read", p.frames));
                }
                if p.dropped > 0 {
                    parts.push(format!("{} frames dropped by the logger", p.dropped));
                }
                (GapKind::Damaged, parts.join(", "))
            };
            self.gaps.push(Gap {
                t0: p.from,
                t1: t.max(p.from),
                kind,
                text,
            });
            for st in &mut self.streams {
                st.break_next = true;
            }
        }
        self.last_t = self.last_t.max(t);
        t
    }

    fn take(&mut self, rec: Record) {
        match rec {
            Record::Header(h) => {
                let t = self.last_t;
                self.segs.push(Seg {
                    header: h,
                    restart: Restart::First,
                    base_us: None,
                    offset: t,
                    t0: t,
                    t1: t,
                    first_us: 0,
                    last_us: 0,
                    steps: 0,
                });
                for st in &mut self.streams {
                    st.break_next = true;
                }
            }
            Record::Step(s) => self.step(s),
            Record::Outputs(o) => self.outputs(o),
            Record::Note(reason, n) => {
                let text = match reason {
                    1 => "Logger: the flight ran out of room, inputs off from here".to_string(),
                    2 => format!("Logger: {n} frames lost (queue full)"),
                    r => format!("Logger note {r} ({n})"),
                };
                if reason == 2 {
                    self.damage(0, 0, n);
                }
                self.raw.push((self.last_t, EventKind::Logger, text));
            }
            Record::Damage { bytes, frames } => self.damage(bytes, frames, 0),
        }
    }

    fn damage(&mut self, bytes: u64, frames: u32, dropped: u32) {
        let from = self.last_t;
        let p = self.pending.get_or_insert(Pending {
            from,
            bytes: 0,
            frames: 0,
            dropped: 0,
        });
        p.bytes += bytes;
        p.frames = p.frames.saturating_add(frames);
        p.dropped = p.dropped.saturating_add(dropped);
    }

    fn step(&mut self, s: oxl::Step) {
        let ts = self.place(s.t_us);
        self.last_step_us = s.t_us;
        self.streams[S_REC].push(ts, &[]);
        if let Some(seg) = self.segs.last_mut() {
            seg.steps += 1;
        }
        for i in &s.imu {
            // One IMU: the first id seen (a second IMU would interleave).
            if *self.imu_id.get_or_insert(i.id) != i.id {
                continue;
            }
            let t = self.place(i.t_us);
            let g = i.gyro_rps.map(|v| v * RAD2DEG);
            let flag = |c: Option<bool>| c.map_or(f32::NAN, |c| f32::from(u8::from(c)));
            self.streams[S_IMU].push(
                t,
                &[
                    g[0],
                    g[1],
                    g[2],
                    flag(i.gyro_clipped),
                    flag(i.accel_clipped),
                ],
            );
            self.gyro_clip_seen |= i.gyro_clipped.is_some();
            self.accel_clip_seen |= i.accel_clipped.is_some();
            if let Some(c) = i.gyro_clipped
                && c != self.gyro_clip
            {
                self.gyro_clip = c;
                let text = if c {
                    "Gyro at full scale (clipped)"
                } else {
                    "Gyro back within its range"
                };
                self.raw.push((t, EventKind::Warning, text.into()));
            }
            if let Some(c) = i.accel_clipped
                && c != self.accel_clip
            {
                self.accel_clip = c;
                let text = if c {
                    "Accelerometer at full scale (clipped)"
                } else {
                    "Accelerometer back within its range"
                };
                self.raw.push((t, EventKind::Warning, text.into()));
            }
        }
        for b in &s.battery {
            let t = self.place(b.t_us);
            self.current_seen |= b.current_a.is_some();
            self.streams[S_BAT].push(t, &[b.voltage_v, b.current_a.unwrap_or(f32::NAN)]);
        }
        if let Some(rc) = s.rc {
            let t = self.place(rc.t_us);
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
            let t = self.place(c.t_us);
            self.raw.push((
                t,
                EventKind::Command,
                format!("Command from {}: {}", c.source, c.text),
            ));
        }
        for p in s.params {
            let t = self.place(p.t_us);
            self.raw.push((
                t,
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
            self.raw.push((ts, EventKind::Warning, text.into()));
        }
        if s.system_overloaded != self.overloaded {
            self.overloaded = s.system_overloaded;
            let text = if self.overloaded {
                "Control loop overloaded (arming blocked)"
            } else {
                "Control loop load back to normal"
            };
            self.raw.push((ts, EventKind::Warning, text.into()));
        }
    }

    fn outputs(&mut self, o: oxl::Outputs) {
        // The estimator's time stamps the record; before it runs (t = 0)
        // the last step's time does.
        let t_us = if o.t_us > 0 {
            o.t_us
        } else {
            self.last_step_us
        };
        let t = self.place(t_us);
        self.streams[S_REC].push(t, &[]);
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
        let seg = self.segs.len().saturating_sub(1);
        if self
            .modes
            .last()
            .is_none_or(|&(_, m, s)| m != o.mode || s != seg)
        {
            self.modes.push((t, o.mode, seg));
        }
        self.dropped_events += u64::from(o.events_dropped);
        for e in o.events {
            let et = self.place(e.t_us);
            self.raw.push((et, e.kind, e.text));
        }
    }
}

/// Start-up parameters that differ between two headers.
fn params_changed(before: &Header, now: &Header) -> Vec<[String; 3]> {
    let show = |v: Option<oxl::ParamValue>| v.map_or_else(|| "-".to_string(), |v| v.to_string());
    let mut names: Vec<&str> = before
        .params
        .iter()
        .chain(&now.params)
        .map(|(n, _)| n.as_str())
        .collect();
    names.sort_unstable();
    names.dedup();
    names
        .into_iter()
        .filter_map(|n| {
            let (a, b) = (before.param(n), now.param(n));
            (a != b).then(|| [n.to_string(), show(a), show(b)])
        })
        .collect()
}

impl FlightLog {
    /// Decodes a whole file. `file` is the name shown.
    ///
    /// # Errors
    /// The file is not a log this reader may read ([`oxl::OpenError`]).
    pub fn from_bytes(file: &str, bytes: &[u8]) -> Result<Self, oxl::OpenError> {
        let mut b = Builder {
            segs: Vec::new(),
            streams: vec![
                Stream::with_cols(O_COLS),
                Stream::with_cols(5),
                Stream::with_cols(2),
                Stream::with_cols(4),
                Stream::with_cols(1),
                Stream::with_cols(0),
            ],
            motor_max: 0,
            current_seen: false,
            imu_id: None,
            raw: Vec::new(),
            modes: Vec::new(),
            held: false,
            overloaded: false,
            gyro_clip: false,
            accel_clip: false,
            gyro_clip_seen: false,
            accel_clip_seen: false,
            dropped_events: 0,
            last_t: 0.0,
            last_step_us: 0,
            pending: None,
            gaps: Vec::new(),
        };
        let (header, stats, mut warnings) = oxl::walk(bytes, |r| b.take(r))?;
        // Damage at the very end: after the last record, nothing to place
        // it before.
        if let Some(p) = b.pending.take()
            && (p.bytes > 0 || p.frames > 0)
        {
            warnings.push(
                "the file ends in bytes or frames that could not be read (a cut or damaged end)"
                    .into(),
            );
        }
        let duration_s = b.last_t.max(0.0);

        // Time gaps: the lines break there; the timeline shows those of the
        // records (steps and outputs together).
        let mut gaps = std::mem::take(&mut b.gaps);
        for (i, st) in b.streams.iter_mut().enumerate() {
            let found = st.find_time_gaps();
            if i == S_REC {
                gaps.extend(found.into_iter().map(|(t0, t1)| Gap {
                    t0,
                    t1,
                    kind: GapKind::Time,
                    text: format!(
                        "no record for {:.3} s (more than {GAP_INTERVALS} times the usual interval)",
                        t1 - t0
                    ),
                }));
            }
        }
        gaps.sort_by(|a, b| a.t0.total_cmp(&b.t0));
        let gaps_total = gaps.len() as u64;
        if gaps.len() > MAX_GAPS {
            warnings.push(format!(
                "{} gaps in the log; the first {MAX_GAPS} are drawn",
                gaps.len()
            ));
            gaps.truncate(MAX_GAPS);
        }

        // Segments.
        let clocks: Vec<(f64, u64)> = b
            .segs
            .iter()
            .map(|s| (s.offset, s.base_us.unwrap_or(0)))
            .collect();
        let mut segments: Vec<Segment> = Vec::with_capacity(b.segs.len());
        for (i, s) in b.segs.iter().enumerate() {
            let params_changed = match i.checked_sub(1).and_then(|j| b.segs.get(j)) {
                Some(prev) => params_changed(&prev.header, &s.header),
                None => Vec::new(),
            };
            segments.push(Segment {
                header: s.header.clone(),
                restart: s.restart,
                t0: s.t0,
                t1: s.t1,
                boot_us: s.first_us,
                steps: s.steps,
                params_changed,
            });
        }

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
        if b.gyro_clip_seen {
            add("clipping", "gyro clipped", S_IMU, 3, false);
        }
        if b.accel_clip_seen {
            add("clipping", "accel clipped", S_IMU, 4, false);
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

        // Mode spans: each ends at the next change or at its segment's end.
        let modes = b
            .modes
            .iter()
            .enumerate()
            .map(|(i, &(t, m, seg))| {
                let seg_end = segments.get(seg).map_or(duration_s, |s| s.t1);
                let t1 = match b.modes.get(i + 1) {
                    Some(&(n, _, s)) if s == seg => n,
                    _ => seg_end,
                };
                ModeSpan {
                    t0: t,
                    t1: t1.max(t),
                    mode: oxl::MODES[usize::from(m)],
                    armed: m != 0,
                }
            })
            .collect();

        // Events: in time order, identical ones merged, capped.
        b.raw.sort_by(|a, b| a.0.total_cmp(&b.0));
        let events_total = b.raw.len() as u64;
        let mut events: Vec<LogEvent> = Vec::new();
        for (t, kind, text) in b.raw {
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
        let t0_us = segments.first().map_or(0, |s| s.boot_us);
        Ok(Self {
            summary: Summary {
                file: file.to_string(),
                bytes: bytes.len() as u64,
                header,
                log_mode,
                stats,
                warnings,
                t0_us,
                duration_s,
                segments,
                gaps,
                gaps_total,
                groups,
                series: series.iter().map(|s| s.info.clone()).collect(),
                modes,
                events,
                events_total,
            },
            streams: b.streams,
            series,
            clocks,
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
    /// window are included so a line reaches the edges. Where the line
    /// breaks (a segment start, damage, a time gap) a `NaN` point is put
    /// between the two samples, so a chart does not join across it.
    /// Unknown ids are left out.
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
                let (mut t, mut v, mut reduced) = (Vec::new(), Vec::new(), false);
                let inner = st.breaks.iter().copied().filter(|&b| b > lo && b < hi);
                let mut start = lo;
                for end in inner.chain(std::iter::once(hi)) {
                    if start > lo {
                        // The break: half way between the two samples.
                        t.push((st.t[start - 1] + st.t[start]) / 2.0);
                        v.push(f32::NAN);
                    }
                    let (rt, rv, r) = reduce(&st.t[start..end], &col[start..end], t0, t1, buckets);
                    t.extend(rt);
                    v.extend(rv);
                    reduced |= r;
                    start = end;
                }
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
    /// before it, with the mode, the arm state and the segment.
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
            .find(|m| m.t0 <= t && t <= m.t1)
            .map(|m| (m.mode, m.armed));
        let segment = self
            .summary
            .segments
            .iter()
            .position(|s| s.t0 <= t && t <= s.t1);
        let since_boot_s = segment
            .and_then(|i| self.clocks.get(i))
            .map(|&(offset, base)| t - offset + base as f64 / 1e6);
        Cursor {
            t,
            mode: span.map(|s| s.0),
            armed: span.map(|s| s.1),
            segment,
            since_boot_s,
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

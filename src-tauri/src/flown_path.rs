// SPDX-License-Identifier: GPL-3.0-or-later
//! The height a vehicle flies at along a mission leg, as a function of the
//! distance along it: the path the clearance check measures (`terrain.rs`),
//! not the straight line between the two waypoints.
//!
//! # What is modelled
//!
//! Oxipilot's Mission mode (its `core-autopilot`, `FlightMode::Mission`,
//! `begin_item` / `advance_mission`, read 2026-11-21) does not fly the line
//! between two waypoints. When an item starts it takes the item's height as
//! its target at once and then runs two independent loops:
//!
//! - **Vertical:** climb rate `ALT_P * (target - height)`, `ALT_P` = 1.5 /s,
//!   capped at `ALT_HOLD_MAX_MPS` = 1 m/s down and `RTL_CLIMB_VEL` (a
//!   parameter, 2.5 m/s by default) up; the climb-rate controller follows
//!   that with a gain of 3 /s.
//! - **Horizontal:** speed toward the waypoint `POS_P * distance`, `POS_P` =
//!   1 /s, capped at `POS_HOLD_MAX_MPS` = 3 m/s; the velocity controller
//!   follows that with a gain of 2 /s and at most 5 m/s², and the tilt limit
//!   `POS_TILT_MAX` (25 degrees by default) caps the acceleration at
//!   `g * tan(tilt)`.
//! - **Arrival:** a waypoint is done when the vehicle is inside its
//!   acceptance radius (1 m when the item gives 0, `core_mission`) **and**
//!   within 1 m of its height; a take-off when it is no more than 0.5 m below
//!   the take-off height. Then the next item starts from wherever the vehicle
//!   is.
//!
//! So a descending leg comes down at up to 1 m/s while it flies at 3 m/s
//! (low early: a 1 in 3 slope whatever the planned one), and a steep
//! climbing leg reaches the waypoint first and climbs in place.
//!
//! # How
//!
//! Each leg is flown twice as a point in a straight line, with two bounding
//! assumptions about the start: once with the horizontal speed at its
//! target at once and the vertical one lagging (the lowest path when
//! climbing), once with the horizontal speed building up from rest and the
//! vertical one at its target at once (the lowest when descending). The path
//! the check uses is the lower of the two at every distance, and a leg
//! starts at the lower of the previous target and the height the previous
//! leg ended at. Not modelled: overshoot of either loop, wind, the geofence's
//! braking (only its ceiling, which lowers a target), and the small offset
//! of a leg that starts anywhere inside the previous acceptance radius.
//!
//! The numbers are inputs ([`FlightModel`]) with Oxipilot's values as
//! defaults; the vehicle's own `RTL_CLIMB_VEL` and `POS_TILT_MAX` replace
//! them when it reports them. Another autopilot flies missions differently
//! (ArduPilot and PX4 follow the line between waypoints within limits), so
//! for another vehicle this is a conservative guess, not its path.

use serde::{Deserialize, Serialize};

/// Standard gravity, m/s².
const G_MPS2: f32 = 9.806_65;

/// The vehicle's mission behaviour the path is modelled from. Missing or
/// unusable fields take Oxipilot's values ([`FlightModel::default`]).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FlightModel {
    /// Height error to climb rate, 1/s (Oxipilot `ALT_P`).
    pub alt_p: f32,
    /// Fastest climb, m/s (Oxipilot `RTL_CLIMB_VEL`, a parameter).
    pub climb_max_mps: f32,
    /// Fastest descent, m/s (Oxipilot `ALT_HOLD_MAX_MPS`).
    pub descent_max_mps: f32,
    /// Climb-rate controller gain, 1/s (Oxipilot `ClimbRateController` kp).
    pub climb_kp: f32,
    /// Distance to horizontal speed, 1/s (Oxipilot `POS_P`).
    pub pos_p: f32,
    /// Fastest horizontal speed, m/s (Oxipilot `POS_HOLD_MAX_MPS`).
    pub speed_max_mps: f32,
    /// Horizontal velocity controller gain, 1/s (Oxipilot
    /// `HorizontalVelocityController` kp).
    pub vel_kp: f32,
    /// Its acceleration limit, m/s² (`accel_max`).
    pub accel_max_mps2: f32,
    /// Tilt limit, degrees (Oxipilot `POS_TILT_MAX`, a parameter).
    pub tilt_max_deg: f32,
    /// Acceptance radius of a waypoint that gives 0, m
    /// (`core_mission::DEFAULT_ACCEPT_RADIUS_M`).
    pub accept_m: f32,
    /// A waypoint is reached within this of its height, m.
    pub alt_window_m: f32,
    /// A take-off (and Return's climb) is done this far below its height, m.
    pub climb_done_below_m: f32,
    /// Targets are capped at this height above home (the geofence ceiling
    /// less its margin, `core-compliance` `ceiling_m`), m; `None`: no cap.
    pub ceiling_m: Option<f32>,
}

impl Default for FlightModel {
    fn default() -> Self {
        Self {
            alt_p: 1.5,
            climb_max_mps: 2.5,
            descent_max_mps: 1.0,
            climb_kp: 3.0,
            pos_p: 1.0,
            speed_max_mps: 3.0,
            vel_kp: 2.0,
            accel_max_mps2: 5.0,
            tilt_max_deg: 25.0,
            accept_m: 1.0,
            alt_window_m: 1.0,
            climb_done_below_m: 0.5,
            ceiling_m: None,
        }
    }
}

impl FlightModel {
    /// Every field finite and in a range that keeps the model meaningful;
    /// anything else takes the default.
    #[must_use]
    pub fn sanitized(self) -> Self {
        let d = Self::default();
        let pick = |v: f32, def: f32, lo: f32, hi: f32| {
            if v.is_finite() && (lo..=hi).contains(&v) {
                v
            } else {
                def
            }
        };
        Self {
            alt_p: pick(self.alt_p, d.alt_p, 0.05, 20.0),
            climb_max_mps: pick(self.climb_max_mps, d.climb_max_mps, 0.1, 30.0),
            descent_max_mps: pick(self.descent_max_mps, d.descent_max_mps, 0.1, 30.0),
            climb_kp: pick(self.climb_kp, d.climb_kp, 0.1, 100.0),
            pos_p: pick(self.pos_p, d.pos_p, 0.05, 20.0),
            speed_max_mps: pick(self.speed_max_mps, d.speed_max_mps, 0.1, 100.0),
            vel_kp: pick(self.vel_kp, d.vel_kp, 0.1, 100.0),
            accel_max_mps2: pick(self.accel_max_mps2, d.accel_max_mps2, 0.1, 50.0),
            tilt_max_deg: pick(self.tilt_max_deg, d.tilt_max_deg, 1.0, 80.0),
            accept_m: pick(self.accept_m, d.accept_m, 0.01, 1000.0),
            alt_window_m: pick(self.alt_window_m, d.alt_window_m, 0.01, 100.0),
            climb_done_below_m: pick(self.climb_done_below_m, d.climb_done_below_m, 0.0, 100.0),
            ceiling_m: self.ceiling_m.filter(|c| c.is_finite()),
        }
    }

    /// The horizontal acceleration the vehicle can reach: the velocity
    /// controller's limit or what the tilt limit allows, the smaller.
    #[must_use]
    pub fn horizontal_accel_mps2(&self) -> f32 {
        let tilt = (G_MPS2 * self.tilt_max_deg.to_radians().tan()).max(0.1);
        self.accel_max_mps2.min(tilt)
    }

    /// A target height as the vehicle takes it (capped at the ceiling).
    #[must_use]
    pub fn target(&self, alt_m: f32) -> f32 {
        match self.ceiling_m {
            Some(c) => alt_m.min(c),
            None => alt_m,
        }
    }
}

/// When a leg is done.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Arrival {
    /// Horizontal acceptance radius, m.
    pub accept_m: f32,
    /// Done no more than this below the target, m.
    pub below_m: f32,
    /// Done no more than this above the target, m (`INFINITY`: any height
    /// above).
    pub above_m: f32,
}

/// One leg as flown.
#[derive(Debug, Clone, PartialEq)]
pub struct FlownLeg {
    /// Horizontal at once, vertical lagging: (distance, height) in time
    /// order.
    fast: Vec<(f32, f32)>,
    /// Horizontal from rest, vertical at once.
    slow: Vec<(f32, f32)>,
    /// Height the leg ends at (the lower of the two and the target).
    pub end_m: f32,
    /// Neither run arrived within the time limit (the path past the last
    /// sample is then the last height).
    pub timed_out: bool,
}

/// Samples within this distance count for a height (a vehicle climbing in
/// place gives many at nearly one distance), m.
const SAME_PLACE_M: f32 = 0.5;

/// Steps one run takes at most (at 0.05 s a step, 28 hours: a leg that does
/// not arrive within it is reported as `timed_out`).
const MAX_STEPS: usize = 2_000_000;

impl FlownLeg {
    /// The lowest height the model puts the vehicle at, `s_m` along the leg.
    #[must_use]
    pub fn height_at(&self, s_m: f32) -> f32 {
        let a = lowest(&self.fast, s_m, self.end_m);
        let b = lowest(&self.slow, s_m, self.end_m);
        a.min(b)
    }
}

/// The lowest height of one run at a distance: interpolated where the run
/// passes it, and the lowest of every sample nearly there.
fn lowest(run: &[(f32, f32)], s: f32, end: f32) -> f32 {
    let Some(&(last_s, _)) = run.last() else {
        return end;
    };
    if s >= last_s {
        // Past where the run arrived: the leg's end, and every height it had
        // nearly there (a climb finished in place starts low).
        let from = run.partition_point(|p| p.0 < last_s.min(s) - SAME_PLACE_M);
        return run
            .get(from..)
            .unwrap_or(&[])
            .iter()
            .fold(end, |h, p| h.min(p.1));
    }
    let k = run.partition_point(|p| p.0 <= s);
    let mut h = match (k.checked_sub(1).and_then(|i| run.get(i)), run.get(k)) {
        (Some(&(s0, h0)), Some(&(s1, h1))) if s1 > s0 => h0 + (h1 - h0) * (s - s0) / (s1 - s0),
        (Some(&(_, h0)), _) => h0,
        (None, Some(&(_, h1))) => h1,
        (None, None) => end,
    };
    let lo = run.partition_point(|p| p.0 < s - SAME_PLACE_M);
    let hi = run.partition_point(|p| p.0 <= s + SAME_PLACE_M);
    for p in run.get(lo..hi).unwrap_or(&[]) {
        h = h.min(p.1);
    }
    h
}

/// Flies one run: `lag_h` the horizontal speed builds up from rest through
/// the velocity loop (otherwise it is at its target at once), `lag_v` the
/// climb rate follows its target through the climb loop.
#[allow(
    clippy::too_many_arguments,
    reason = "the leg and the two switches, plain values"
)]
fn run(
    m: &FlightModel,
    len: f64,
    h0: f64,
    target: f64,
    arr: Arrival,
    lag_h: bool,
    lag_v: bool,
) -> (Vec<(f32, f32)>, f64, bool) {
    let vmax = f64::from(m.speed_max_mps);
    let (up, down) = (f64::from(m.climb_max_mps), f64::from(m.descent_max_mps));
    // A step well inside every loop's time constant (stable, and close to
    // the continuous loops).
    let fastest = m.alt_p.max(m.pos_p).max(m.climb_kp).max(m.vel_kp);
    let dt = f64::from((0.2 / fastest).min(0.05));
    // Samples are kept when the vehicle moved this far along or up.
    let keep_ds = (len / 20_000.0).max(0.1);
    let amax = f64::from(m.horizontal_accel_mps2());
    let (pos_p, alt_p) = (f64::from(m.pos_p), f64::from(m.alt_p));
    let vel_k = (f64::from(m.vel_kp) * dt).min(1.0);
    let climb_k = (f64::from(m.climb_kp) * dt).min(1.0);
    let (accept, below, above) = (
        f64::from(arr.accept_m),
        f64::from(arr.below_m),
        f64::from(arr.above_m),
    );
    let (mut s, mut h, mut vh, mut vz) = (0.0f64, h0, 0.0f64, 0.0f64);
    let mut out = Vec::with_capacity(1024);
    #[allow(clippy::cast_possible_truncation, reason = "metres")]
    out.push((0.0, h0 as f32));
    let mut kept = (0.0f64, h0);
    for _ in 0..MAX_STEPS {
        let r = (len - s).max(0.0);
        let vh_sp = (pos_p * r).min(vmax);
        vh = if lag_h {
            vh + (vel_k * (vh_sp - vh) / dt).clamp(-amax, amax) * dt
        } else {
            vh_sp
        };
        s = (s + vh.max(0.0) * dt).min(len);
        let vz_sp = (alt_p * (target - h)).clamp(-down, up);
        vz = if lag_v {
            vz + (vz_sp - vz) * climb_k
        } else {
            vz_sp
        };
        h += vz * dt;
        let err = h - target;
        let done = len - s < accept && err > -below && err < above;
        if done || s - kept.0 >= keep_ds || (h - kept.1).abs() >= 0.05 {
            kept = (s, h);
            #[allow(clippy::cast_possible_truncation, reason = "metres")]
            out.push((s as f32, h as f32));
        }
        if done {
            return (out, h, false);
        }
    }
    #[allow(clippy::cast_possible_truncation, reason = "metres")]
    out.push((s as f32, h as f32));
    (out, h, true)
}

/// The leg from `h0` (m above home) to `target_m` over `len_m` metres.
#[must_use]
pub fn fly_leg(m: &FlightModel, len_m: f32, h0: f32, target_m: f32, arr: Arrival) -> FlownLeg {
    let m = m.sanitized();
    let ok = |v: f32| if v.is_finite() { v } else { 0.0 };
    let (len, h0, target) = (
        f64::from(ok(len_m).max(0.0)),
        f64::from(ok(h0)),
        f64::from(m.target(ok(target_m))),
    );
    let arr = Arrival {
        accept_m: if arr.accept_m.is_finite() && arr.accept_m > 0.0 {
            arr.accept_m
        } else {
            m.accept_m
        },
        below_m: if arr.below_m.is_finite() {
            arr.below_m.max(0.01)
        } else {
            m.alt_window_m
        },
        above_m: if arr.above_m.is_nan() {
            m.alt_window_m
        } else {
            arr.above_m.max(0.01)
        },
    };
    let (fast, ef, tf) = run(&m, len, h0, target, arr, false, true);
    let (slow, es, ts) = run(&m, len, h0, target, arr, true, false);
    #[allow(clippy::cast_possible_truncation, reason = "metres")]
    let end_m = ef.min(es).min(target) as f32;
    FlownLeg {
        fast,
        slow,
        end_m,
        timed_out: tf && ts,
    }
}

// SPDX-License-Identifier: GPL-3.0-or-later
//! Board alignment: how the flight controller board sits in the vehicle
//! (Oxipilot ADR-0045, book "Board mounting and the alignment tool").
//!
//! Four parameters, read by the vehicle at boot and changed only while
//! disarmed: `BRD_ROT` (0..=7, a coarse turn of the board, the eight names
//! of [`ROTATION_NAMES`]) and the fine angles `BRD_ROLL_OFF`,
//! `BRD_PITCH_OFF`, `BRD_YAW_OFF` (degrees, -180..=180), composed as
//!
//! ```text
//! v_vehicle = Rz(yaw) Ry(pitch) Rx(roll) * C(BRD_ROT) * v_board
//! ```
//!
//! both frames forward-right-down. [`BoardMounting::matrix`] is that
//! product, written from the book's definition (the coarse codes are the
//! chip table in the chip's z-up frame, seen through forward-left-up to
//! forward-right-down); a code outside 0..=7 counts as 0, an angle that is
//! not a number as 0, and an angle beyond half a turn is held there, as the
//! vehicle does.
//!
//! The two-pose tool ([`two_pose`]): pose 1 level, pose 2 nose raised; the
//! "down" of each, from the averaged roll and pitch of `ATTITUDE`
//! ([`StillCapture`]), fixes the vehicle's down and forward in the frame
//! the estimator uses now, so the new mounting is that rotation times the
//! one in use. Everything here is plain arithmetic; the session that feeds
//! it is [`crate::align_session`].

use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

/// A row-major 3x3 matrix.
pub type Mat3 = [[f64; 3]; 3];
/// A 3-vector.
pub type Vec3 = [f64; 3];

/// The identity.
pub const IDENTITY: Mat3 = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

/// The parameters, in the order they are written.
pub const PARAM_NAMES: [&str; 4] = ["BRD_ROT", "BRD_ROLL_OFF", "BRD_PITCH_OFF", "BRD_YAW_OFF"];

/// `BRD_ROT` codes 0..=7 by name (Betaflight's names, as the board file's
/// `rotation`), and what each means for the board in the vehicle.
pub const ROTATION_NAMES: [(&str, &str); 8] = [
    ("cw0", "as the maker intends: top up, arrow forward"),
    ("cw90", "top up, arrow to the right"),
    ("cw180", "top up, arrow backward"),
    ("cw270", "top up, arrow to the left"),
    ("cw0_flip", "upside down, arrow backward"),
    ("cw90_flip", "upside down, arrow to the left"),
    ("cw180_flip", "upside down, arrow forward"),
    ("cw270_flip", "upside down, arrow to the right"),
];

/// Largest `BRD_ROT`.
pub const ROT_MAX: i32 = 7;
/// Largest fine angle, degrees (either sign).
pub const OFFSET_MAX_DEG: f64 = 180.0;

/// Stillness test of one pose: the window, s, as µs.
pub const STILL_WINDOW_US: u64 = 1_000_000;
/// Stillness test: largest spread of roll and of pitch over the window.
pub const STILL_SPREAD_DEG: f64 = 0.5;
/// Stillness test: every body rate under this, rad/s.
pub const STILL_RATE_RPS: f64 = 0.05;
/// Smallest angle between the two poses, degrees.
pub const MIN_POSE_ANGLE_DEG: f64 = 15.0;
/// A forward direction moved by more than this, degrees, is confirmed by
/// the user before it is written.
pub const CONFIRM_FORWARD_DEG: f64 = 45.0;

/// How the board sits in the vehicle: the four parameters.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BoardMounting {
    /// `BRD_ROT`, 0..=7 ([`ROTATION_NAMES`]).
    pub rot: i32,
    /// `BRD_ROLL_OFF`, degrees.
    pub roll_deg: f32,
    /// `BRD_PITCH_OFF`, degrees.
    pub pitch_deg: f32,
    /// `BRD_YAW_OFF`, degrees.
    pub yaw_deg: f32,
}

impl BoardMounting {
    /// Mounted as the board's maker intends: all zero (the defaults).
    pub const FLAT: Self = Self {
        rot: 0,
        roll_deg: 0.0,
        pitch_deg: 0.0,
        yaw_deg: 0.0,
    };

    /// The four from the vehicle's parameters; `None` while one of them
    /// has not arrived.
    pub fn from_params(value: impl Fn(&str) -> Option<f32>) -> Option<Self> {
        Some(Self {
            rot: value(PARAM_NAMES[0])?.round() as i32,
            roll_deg: value(PARAM_NAMES[1])?,
            pitch_deg: value(PARAM_NAMES[2])?,
            yaw_deg: value(PARAM_NAMES[3])?,
        })
    }

    /// The values to write, in [`PARAM_NAMES`] order.
    pub fn values(&self) -> [f32; 4] {
        [self.rot as f32, self.roll_deg, self.pitch_deg, self.yaw_deg]
    }

    /// The same values checked for writing: `BRD_ROT` a whole number in
    /// 0..=7, each angle a number in -180..=180. The error names the first
    /// parameter that is not.
    pub fn checked(rot: f64, roll: f64, pitch: f64, yaw: f64) -> Result<Self, String> {
        if !(rot.is_finite() && rot.fract() == 0.0 && (0.0..=f64::from(ROT_MAX)).contains(&rot)) {
            return Err(format!(
                "{}: a whole number from 0 to {ROT_MAX}, not {rot}",
                PARAM_NAMES[0]
            ));
        }
        let angle = |name: &str, v: f64| -> Result<f32, String> {
            if v.is_finite() && (-OFFSET_MAX_DEG..=OFFSET_MAX_DEG).contains(&v) {
                Ok(v as f32)
            } else {
                Err(format!(
                    "{name}: degrees from -{OFFSET_MAX_DEG} to {OFFSET_MAX_DEG}, not {v}"
                ))
            }
        };
        Ok(Self {
            rot: rot as i32,
            roll_deg: angle(PARAM_NAMES[1], roll)?,
            pitch_deg: angle(PARAM_NAMES[2], pitch)?,
            yaw_deg: angle(PARAM_NAMES[3], yaw)?,
        })
    }

    /// The values the vehicle uses for these: a code outside 0..=7 is 0,
    /// an angle that is not a number is 0, any other is held within
    /// -180..=180 degrees.
    pub fn clamped(&self) -> Self {
        Self {
            rot: self.code() as i32,
            roll_deg: clamp_offset(f64::from(self.roll_deg)) as f32,
            pitch_deg: clamp_offset(f64::from(self.pitch_deg)) as f32,
            yaw_deg: clamp_offset(f64::from(self.yaw_deg)) as f32,
        }
    }

    /// The coarse code in use.
    pub fn code(&self) -> u8 {
        match u8::try_from(self.rot) {
            Ok(c) if c as i32 <= ROT_MAX => c,
            _ => 0,
        }
    }

    /// Name of the coarse code in use.
    pub fn rotation_name(&self) -> &'static str {
        ROTATION_NAMES[usize::from(self.code())].0
    }

    /// The fine rotation, `Rz(yaw) * Ry(pitch) * Rx(roll)`.
    pub fn fine(&self) -> Mat3 {
        let (sr, cr) = sin_cos_deg(self.roll_deg);
        let (sp, cp) = sin_cos_deg(self.pitch_deg);
        let (sy, cy) = sin_cos_deg(self.yaw_deg);
        [
            [cp * cy, sr * sp * cy - cr * sy, cr * sp * cy + sr * sy],
            [cp * sy, sr * sp * sy + cr * cy, cr * sp * sy - sr * cy],
            [-sp, sr * cp, cr * cp],
        ]
    }

    /// Board frame to vehicle frame: the fine rotation after the coarse.
    pub fn matrix(&self) -> Mat3 {
        mul(&self.fine(), &coarse_matrix(self.code()))
    }
}

/// An angle as the vehicle uses it: not a number is 0, else held within
/// -180..=180 degrees.
pub fn clamp_offset(deg: f64) -> f64 {
    if deg.is_finite() {
        deg.clamp(-OFFSET_MAX_DEG, OFFSET_MAX_DEG)
    } else {
        0.0
    }
}

fn sin_cos_deg(deg: f32) -> (f64, f64) {
    let r = clamp_offset(f64::from(deg)).to_radians();
    // Zero gives exactly (0, 1): no offsets keep exact axis signs.
    if r == 0.0 { (0.0, 1.0) } else { r.sin_cos() }
}

/// The chip table of the book (chip frame, z up) for code 0..=7; another
/// code leaves the vector as it is.
fn chip_turn(code: u8, [x, y, z]: Vec3) -> Vec3 {
    match code {
        1 => [y, -x, z],
        2 => [-x, -y, z],
        3 => [-y, x, z],
        4 => [-x, y, -z],
        5 => [y, x, -z],
        6 => [x, -y, -z],
        7 => [-y, -x, -z],
        _ => [x, y, z],
    }
}

/// A board-frame vector in the vehicle frame for the coarse code alone
/// (both forward-right-down): the chip table seen through the turn from
/// forward-right-down to forward-left-up and back.
pub fn coarse(code: u8, v: Vec3) -> Vec3 {
    let [x, y, z] = chip_turn(code, [v[0], -v[1], -v[2]]);
    [x, -y, -z]
}

fn coarse_matrix(code: u8) -> Mat3 {
    let c = [
        coarse(code, [1.0, 0.0, 0.0]),
        coarse(code, [0.0, 1.0, 0.0]),
        coarse(code, [0.0, 0.0, 1.0]),
    ];
    transpose(&[c[0], c[1], c[2]])
}

/// "Down" in the estimator's body frame from the roll and pitch of
/// `ATTITUDE`, radians.
pub fn down_from_attitude(roll: f64, pitch: f64) -> Vec3 {
    [
        -pitch.sin(),
        roll.sin() * pitch.cos(),
        roll.cos() * pitch.cos(),
    ]
}

/// Roll and pitch, radians, an estimator shows for a "down" in its body
/// frame (the inverse of [`down_from_attitude`]).
pub fn attitude_from_down(d: Vec3) -> (f64, f64) {
    let d = unit(d);
    (d[1].atan2(d[2]), -d[0].clamp(-1.0, 1.0).asin())
}

/// What the tool found.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Solution {
    /// The new values.
    pub mounting: BoardMounting,
    /// How far the vehicle's forward moves from the forward in use, degrees.
    pub forward_change_deg: f64,
    /// [`Self::forward_change_deg`] is over [`CONFIRM_FORWARD_DEG`]: ask.
    pub confirm_forward: bool,
    /// Angle between the two poses, degrees (0 for level only).
    pub pose_angle_deg: f64,
}

/// The two-pose solve. `old` is the mounting in use while the poses were
/// taken; `d1` the "down" of pose 1 (level), `d2` of pose 2 (nose raised),
/// both in the estimator's body frame ([`down_from_attitude`]). Errors are
/// for the user ("Raise the nose more ...").
pub fn two_pose(old: &BoardMounting, d1: Vec3, d2: Vec3) -> Result<Solution, String> {
    let between = angle_deg(d1, d2);
    if !between.is_finite() || between < MIN_POSE_ANGLE_DEG {
        return Err(format!(
            "Raise the nose more (at least {MIN_POSE_ANGLE_DEG:.0} degrees)"
        ));
    }
    let mut s = solve(old, d1, d2)?;
    s.pose_angle_deg = between;
    Ok(s)
}

/// Level only (roll and pitch): the same solve with a pose 2 just behind
/// pose 1, which keeps the forward direction in use.
pub fn level_only(old: &BoardMounting, d1: Vec3) -> Result<Solution, String> {
    solve(old, d1, [d1[0] - 0.5, d1[1], d1[2]])
}

fn solve(old: &BoardMounting, d1: Vec3, d2: Vec3) -> Result<Solution, String> {
    let z = unit(d1);
    let along = dot(d2, z);
    let back = [
        d2[0] - along * z[0],
        d2[1] - along * z[1],
        d2[2] - along * z[2],
    ];
    if !(norm(back) > 1e-6 && norm(d1) > 1e-6) {
        return Err("The poses do not give a forward direction: measure again".into());
    }
    // The nose is where "down" moved away from.
    let x = unit([-back[0], -back[1], -back[2]]);
    let y = cross(z, x);
    let total = mul(&[x, y, z], &old.matrix());
    // The coarse code nearest the whole turn; the rest as angles.
    let mut best: Option<(u8, f64, Mat3)> = None;
    for code in 0..=ROT_MAX as u8 {
        let rest = mul(&total, &transpose(&coarse_matrix(code)));
        let trace = rest[0][0] + rest[1][1] + rest[2][2];
        if best.is_none_or(|(_, t, _)| trace > t) {
            best = Some((code, trace, rest));
        }
    }
    let (code, _, a) = best.unwrap_or((0, 0.0, IDENTITY));
    let mounting = BoardMounting {
        rot: i32::from(code),
        roll_deg: a[2][1].atan2(a[2][2]).to_degrees() as f32,
        pitch_deg: (-a[2][0].clamp(-1.0, 1.0).asin()).to_degrees() as f32,
        yaw_deg: a[1][0].atan2(a[0][0]).to_degrees() as f32,
    }
    .clamped();
    let forward_change_deg = x[0].clamp(-1.0, 1.0).acos().to_degrees();
    Ok(Solution {
        mounting,
        forward_change_deg,
        confirm_forward: forward_change_deg > CONFIRM_FORWARD_DEG,
        pose_angle_deg: 0.0,
    })
}

/// Waits for one still second of `ATTITUDE` and averages it: roll and
/// pitch spread under [`STILL_SPREAD_DEG`], every rate under
/// [`STILL_RATE_RPS`], over [`STILL_WINDOW_US`].
#[derive(Debug, Clone, Default)]
pub struct StillCapture {
    /// (time µs, roll from the first sample's roll, pitch), radians.
    samples: VecDeque<(u64, f64, f64)>,
    /// Roll of the oldest kept sample: rolls are kept relative to it, so a
    /// board upside down (roll near 180 degrees, either sign) averages
    /// right.
    roll_ref: f64,
}

impl StillCapture {
    /// Starts over.
    pub fn reset(&mut self) {
        self.samples.clear();
    }

    /// One fresh `ATTITUDE`: time µs, roll and pitch rad, the three rates
    /// rad/s. Returns "down" ([`down_from_attitude`] of the averages) once
    /// the last second was still.
    pub fn push(&mut self, t_us: u64, roll: f32, pitch: f32, rates: [f32; 3]) -> Option<Vec3> {
        let (roll, pitch) = (f64::from(roll), f64::from(pitch));
        let calm = rates
            .iter()
            .all(|r| r.is_finite() && f64::from(r.abs()) < STILL_RATE_RPS);
        let backwards = self.samples.back().is_some_and(|s| s.0 > t_us);
        if !(roll.is_finite() && pitch.is_finite() && calm) || backwards {
            self.samples.clear();
            return None;
        }
        if self.samples.is_empty() {
            self.roll_ref = roll;
        }
        self.samples
            .push_back((t_us, wrap_pi(roll - self.roll_ref), pitch));
        // Keep the shortest tail that still spans the window.
        while self.samples.len() >= 2 && t_us - self.samples[1].0 >= STILL_WINDOW_US {
            self.samples.pop_front();
        }
        let first = self.samples.front()?.0;
        if t_us - first < STILL_WINDOW_US {
            return None;
        }
        let spread = |f: fn(&(u64, f64, f64)) -> f64| {
            let (lo, hi) = self
                .samples
                .iter()
                .map(f)
                .fold((f64::MAX, f64::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)));
            (hi - lo).to_degrees()
        };
        if spread(|s| s.1) >= STILL_SPREAD_DEG || spread(|s| s.2) >= STILL_SPREAD_DEG {
            return None;
        }
        let n = self.samples.len() as f64;
        let roll = self.roll_ref + self.samples.iter().map(|s| s.1).sum::<f64>() / n;
        let pitch = self.samples.iter().map(|s| s.2).sum::<f64>() / n;
        Some(down_from_attitude(roll, pitch))
    }

    /// How much of the still window is filled now, 0..=1 (for a progress bar).
    pub fn progress(&self) -> f64 {
        match (self.samples.front(), self.samples.back()) {
            (Some(a), Some(b)) => ((b.0 - a.0) as f64 / STILL_WINDOW_US as f64).min(1.0),
            _ => 0.0,
        }
    }
}

fn wrap_pi(a: f64) -> f64 {
    let t = core::f64::consts::TAU;
    let r = a.rem_euclid(t);
    if r > core::f64::consts::PI { r - t } else { r }
}

/// The angle between two vectors, degrees.
pub fn angle_deg(a: Vec3, b: Vec3) -> f64 {
    let c = dot(unit(a), unit(b)).clamp(-1.0, 1.0);
    c.acos().to_degrees()
}

/// `m * v`.
pub fn mul_vec(m: &Mat3, v: Vec3) -> Vec3 {
    [dot(m[0], v), dot(m[1], v), dot(m[2], v)]
}

/// `a * b`.
pub fn mul(a: &Mat3, b: &Mat3) -> Mat3 {
    let bt = transpose(b);
    let row = |r: Vec3| [dot(r, bt[0]), dot(r, bt[1]), dot(r, bt[2])];
    [row(a[0]), row(a[1]), row(a[2])]
}

/// The transpose (the inverse of a rotation).
pub fn transpose(m: &Mat3) -> Mat3 {
    [
        [m[0][0], m[1][0], m[2][0]],
        [m[0][1], m[1][1], m[2][1]],
        [m[0][2], m[1][2], m[2][2]],
    ]
}

fn dot(a: Vec3, b: Vec3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn norm(a: Vec3) -> f64 {
    dot(a, a).sqrt()
}

fn unit(a: Vec3) -> Vec3 {
    let n = norm(a);
    if n > 0.0 {
        [a[0] / n, a[1] / n, a[2] / n]
    } else {
        a
    }
}

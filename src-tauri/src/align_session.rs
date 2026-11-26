// SPDX-License-Identifier: GPL-3.0-or-later
//! The two-pose board alignment, step by step (Oxipilot book, "The ground
//! station's alignment tool"): the hub feeds every telemetry frame in; the
//! page starts it, asks for pose 2 and reads [`AlignSession::status`].
//!
//! 1. Preconditions: disarmed, `ATTITUDE` arriving, the current `BRD_*`
//!    known ("Disarm first", "No attitude from the vehicle").
//! 2. Pose 1, level: one still second ([`StillCapture`]) within 20 s,
//!    else "Motion during pose 1".
//! 3. Pose 2, nose raised 20 to 60 degrees: the same, at least 15 degrees
//!    from pose 1 (else "Raise the nose more", and pose 2 can be taken
//!    again), else "Motion during pose 2".
//! 4. The solve ([`board_align::two_pose`]), or level only from pose 1.
//!
//! Writing, saving and the restart are the page's (each is a parameter or
//! command the user confirms); nothing here talks to the vehicle.

use crate::board_align::{self, BoardMounting, Solution, StillCapture, Vec3};
use crate::telemetry::{LinkState, TelemetryFrame};
use serde::Serialize;

/// A pose gives up after this long without a still second, µs.
pub const POSE_TIMEOUT_US: u64 = 20_000_000;
/// An `ATTITUDE` older than this counts as none, µs.
pub const ATTITUDE_STALE_US: u64 = 500_000;

/// Where the tool is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum AlignStage {
    /// Not running.
    Idle,
    /// Measuring pose 1 (level).
    Pose1,
    /// Pose 1 measured: waiting for the user to raise the nose.
    WaitPose2,
    /// Measuring pose 2 (nose up).
    Pose2,
    /// Values found: shown for confirmation.
    Solved,
    /// Stopped; the message says why.
    Failed,
}

/// What the page shows.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AlignStatus {
    /// Where the tool is.
    pub stage: AlignStage,
    /// Why it stopped, or what to do now (empty when nothing to say).
    pub message: String,
    /// The still window filled so far, 0..=1, while measuring.
    pub progress: f64,
    /// Seconds left of the pose's 20 s, while measuring.
    pub seconds_left: f64,
    /// The mounting in use when the tool started.
    pub old: Option<BoardMounting>,
    /// Pose 1 as roll and pitch, degrees, once measured.
    pub pose1_deg: Option<(f64, f64)>,
    /// The result, once solved.
    pub solution: Option<Solution>,
}

/// One run of the tool.
#[derive(Debug, Clone)]
pub struct AlignSession {
    stage: AlignStage,
    message: String,
    capture: StillCapture,
    /// When the pose being measured started, µs (frame clock).
    pose_started_us: u64,
    /// The frame clock now.
    now_us: u64,
    /// The last `ATTITUDE` fed to the capture.
    fed_attitude_us: u64,
    old: Option<BoardMounting>,
    d1: Option<Vec3>,
    solution: Option<Solution>,
}

impl Default for AlignSession {
    fn default() -> Self {
        Self::new()
    }
}

/// "Disarm first" / "No attitude from the vehicle", or fine.
pub fn precondition(f: &TelemetryFrame) -> Result<(), String> {
    if f.armed {
        return Err("Disarm first".into());
    }
    let fresh = f.attitude_us != 0
        && f.time_us >= f.attitude_us
        && f.time_us - f.attitude_us <= ATTITUDE_STALE_US;
    if f.link != LinkState::Connected || !fresh {
        return Err("No attitude from the vehicle".into());
    }
    Ok(())
}

impl AlignSession {
    /// Not running.
    pub fn new() -> Self {
        Self {
            stage: AlignStage::Idle,
            message: String::new(),
            capture: StillCapture::default(),
            pose_started_us: 0,
            now_us: 0,
            fed_attitude_us: 0,
            old: None,
            d1: None,
            solution: None,
        }
    }

    /// Where it is.
    pub fn stage(&self) -> AlignStage {
        self.stage
    }

    /// Starts over with pose 1, the vehicle already standing level; `old`
    /// is the current `BRD_*` (`None` while not all four have arrived).
    pub fn start(&mut self, f: &TelemetryFrame, old: Option<BoardMounting>) -> Result<(), String> {
        precondition(f)?;
        let old = old.ok_or("The vehicle has not sent BRD_ROT and the BRD_*_OFF offsets")?;
        *self = Self::new();
        self.old = Some(old);
        self.begin_pose(AlignStage::Pose1, f);
        Ok(())
    }

    /// Measures pose 2 (the nose raised and held).
    pub fn pose2(&mut self, f: &TelemetryFrame) -> Result<(), String> {
        if self.stage != AlignStage::WaitPose2 {
            return Err("Measure pose 1 first".into());
        }
        precondition(f)?;
        self.begin_pose(AlignStage::Pose2, f);
        Ok(())
    }

    /// Solves from pose 1 alone: roll and pitch, keeping the forward in use.
    pub fn level_only(&mut self) -> Result<(), String> {
        let (Some(old), Some(d1), AlignStage::WaitPose2) = (self.old, self.d1, self.stage) else {
            return Err("Measure pose 1 first".into());
        };
        let s = board_align::level_only(&old, d1)?;
        self.solved(s);
        Ok(())
    }

    /// Stops; nothing was written.
    pub fn cancel(&mut self) {
        *self = Self::new();
    }

    fn begin_pose(&mut self, stage: AlignStage, f: &TelemetryFrame) {
        self.stage = stage;
        self.message.clear();
        self.capture.reset();
        self.pose_started_us = f.time_us;
        self.now_us = f.time_us;
        // Only an ATTITUDE that arrives from now on counts.
        self.fed_attitude_us = f.attitude_us;
    }

    fn fail(&mut self, why: String) {
        self.stage = AlignStage::Failed;
        self.message = why;
        self.capture.reset();
    }

    fn solved(&mut self, s: Solution) {
        self.stage = AlignStage::Solved;
        self.message = if s.confirm_forward {
            format!(
                "The nose points {:.0} degrees from the current forward: confirm",
                s.forward_change_deg
            )
        } else {
            String::new()
        };
        self.solution = Some(s);
    }

    /// One telemetry frame (every pump tick).
    pub fn feed(&mut self, f: &TelemetryFrame) {
        let pose = match self.stage {
            AlignStage::Pose1 => 1,
            AlignStage::Pose2 => 2,
            _ => return,
        };
        self.now_us = f.time_us;
        if let Err(e) = precondition(f) {
            self.fail(e);
            return;
        }
        let mut down = None;
        if f.attitude_us != self.fed_attitude_us {
            self.fed_attitude_us = f.attitude_us;
            down = self
                .capture
                .push(f.attitude_us, f.roll_rad, f.pitch_rad, f.rate_rps);
        }
        let Some(d) = down else {
            if f.time_us.saturating_sub(self.pose_started_us) > POSE_TIMEOUT_US {
                self.fail(format!("Motion during pose {pose}"));
            }
            return;
        };
        self.capture.reset();
        match pose {
            1 => {
                self.d1 = Some(d);
                self.stage = AlignStage::WaitPose2;
                self.message.clear();
            }
            _ => {
                let (Some(old), Some(d1)) = (self.old, self.d1) else {
                    self.fail("Measure pose 1 first".into());
                    return;
                };
                match board_align::two_pose(&old, d1, d) {
                    Ok(s) => self.solved(s),
                    Err(e) => {
                        // Pose 1 still holds: take pose 2 again.
                        self.stage = AlignStage::WaitPose2;
                        self.message = e;
                    }
                }
            }
        }
    }

    /// What the page shows.
    pub fn status(&self) -> AlignStatus {
        let measuring = matches!(self.stage, AlignStage::Pose1 | AlignStage::Pose2);
        let left = POSE_TIMEOUT_US.saturating_sub(self.now_us.saturating_sub(self.pose_started_us));
        AlignStatus {
            stage: self.stage,
            message: self.message.clone(),
            progress: if measuring {
                self.capture.progress()
            } else {
                0.0
            },
            seconds_left: if measuring { left as f64 / 1e6 } else { 0.0 },
            old: self.old,
            pose1_deg: self.d1.map(|d| {
                let (r, p) = board_align::attitude_from_down(d);
                (r.to_degrees(), p.to_degrees())
            }),
            solution: self.solution,
        }
    }
}

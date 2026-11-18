// SPDX-License-Identifier: GPL-3.0-or-later
//! Virtual sticks: the `MANUAL_CONTROL` stream a vehicle without a
//! receiver takes as its RC input (Oxipilot ADR-0024 D2; plan section 2a).
//!
//! The stream is the keep-alive and the RC input in one. It runs at
//! [`STICK_RATE_HZ`] while the operator holds manual control (the Sticks
//! switch, on by default for the Bluetooth source) or a hop is active,
//! with neutral sticks (`x = y = r = 0`, throttle `z = 0`) unless the hop
//! says otherwise. It stops at once when the link drops, the source
//! changes or the page stops pinging the back end for [`UI_FRESH_US`]: the
//! vehicle then runs its RC-loss chain (lands after `RC_TIMEOUT_T`,
//! 0.5 s).
//!
//! [`StickClock`] is the timing, pure: the caller supplies the time.

use serde::Serialize;

/// Stick frames per second (plan section 2a: 12 frames of margin under
/// the vehicle's 0.5 s `RC_TIMEOUT_T`).
pub const STICK_RATE_HZ: u64 = 25;
/// Period of the stream, us.
pub const STICK_PERIOD_US: u64 = 1_000_000 / STICK_RATE_HZ;
/// The page must have pinged the back end this recently for sticks to be
/// sent (plan section 2a: a frozen or closed UI stops them), us.
pub const UI_FRESH_US: u64 = 300_000;

/// `MANUAL_CONTROL.z` with the throttle at the bottom (the AETR mapping:
/// `z` 0..1000 is 1000..2000 us; Oxipilot `docs/book/src/reference/mavlink.md`).
pub const THROTTLE_DOWN: i16 = 0;
/// `z` at centre: AltHold holds its height (Oxipilot `sim/runner/src/tests_nano.rs`).
pub const THROTTLE_HOLD: i16 = 500;
/// `z` of the climb: about 1 m/s in the SITL nano plant (`tests_nano.rs`);
/// on the real vehicle unknown until the desk (ADR-0024 CF8).
pub const THROTTLE_CLIMB: i16 = 700;

/// One stick frame (`MANUAL_CONTROL` axes).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Sticks {
    /// Pitch, -1000..1000.
    pub x: i16,
    /// Roll, -1000..1000.
    pub y: i16,
    /// Throttle, 0..1000.
    pub z: i16,
    /// Yaw, -1000..1000.
    pub r: i16,
}

impl Sticks {
    /// Centred sticks with throttle `z`.
    pub const fn throttle(z: i16) -> Self {
        Self {
            x: 0,
            y: 0,
            z,
            r: 0,
        }
    }

    /// Centred sticks, throttle at the bottom.
    pub const NEUTRAL: Self = Self::throttle(THROTTLE_DOWN);
}

/// When the next stick frame is due.
#[derive(Debug, Clone, Default)]
pub struct StickClock {
    next_us: Option<u64>,
    /// Send times in the last second (rate shown in the UI).
    recent: std::collections::VecDeque<u64>,
}

impl StickClock {
    /// Whether a frame is due at `now_us`; when it is, the frame counts as
    /// sent. On a coarse caller tick (30 Hz) frames still average
    /// [`STICK_RATE_HZ`]: the due time advances by one period, and a caller
    /// that fell more than a period behind starts again from now.
    pub fn due(&mut self, now_us: u64) -> bool {
        let next = self.next_us.unwrap_or(now_us);
        if now_us < next {
            return false;
        }
        let mut after = next + STICK_PERIOD_US;
        if after <= now_us {
            after = now_us + STICK_PERIOD_US;
        }
        self.next_us = Some(after);
        self.recent.push_back(now_us);
        while self
            .recent
            .front()
            .is_some_and(|t| now_us.saturating_sub(*t) >= 1_000_000)
        {
            self.recent.pop_front();
        }
        true
    }

    /// The stream stopped: the next frame goes out at once when it starts
    /// again.
    pub fn stop(&mut self) {
        self.next_us = None;
    }

    /// Whether the stream is running (a frame was sent within two periods
    /// of `now_us`).
    pub fn running(&self, now_us: u64) -> bool {
        self.recent
            .back()
            .is_some_and(|t| now_us.saturating_sub(*t) <= 2 * STICK_PERIOD_US)
            && self.next_us.is_some()
    }

    /// Frames sent in the last second before `now_us`.
    pub fn rate_hz(&self, now_us: u64) -> u32 {
        let n = self
            .recent
            .iter()
            .filter(|t| now_us.saturating_sub(**t) < 1_000_000)
            .count();
        u32::try_from(n).unwrap_or(u32::MAX)
    }
}

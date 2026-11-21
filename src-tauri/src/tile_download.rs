// SPDX-License-Identifier: GPL-3.0-or-later
//! Downloading an area for offline use: the planner (what a download would
//! fetch, how long it takes, whether the provider's terms allow it) and the
//! download itself as a state machine without I/O (time as an argument);
//! `map_service` runs it on a thread and does the fetching.
//!
//! Rules, in order:
//! 1. A provider whose terms forbid downloading in advance is refused, with
//!    the reason from its definition (OpenStreetMap's tile server).
//! 2. A provider whose URL needs a key the user has not set is refused.
//! 3. The zoom range is cut to what the provider serves.
//! 4. More tiles than the provider's cap (and [`MAX_JOB_TILES`]) is refused,
//!    with the count and the cap, so the user picks a smaller area or fewer
//!    zoom levels; nothing is silently cut.
//! 5. A download is paced at the provider's `rate_per_s`; tiles already
//!    fresh in the cache are skipped and not fetched.
//!
//! [`MAX_JOB_TILES`]: crate::map_provider::MAX_JOB_TILES

use crate::map_provider::{OfflineMode, Provider, TileFormat};
use crate::tile_math::{self, Bbox, TileId, TileRange};
use serde::Serialize;

/// Typical tile size when the cache has none of the provider's tiles yet.
fn typical_bytes(format: TileFormat) -> u64 {
    match format {
        TileFormat::Png => 20_000,
        TileFormat::Jpeg => 25_000,
        TileFormat::Webp => 15_000,
        // Elevation PNGs are noisy in the low bits: about 50 kB (a
        // Terrarium tile at zoom 12-13).
        TileFormat::TerrariumPng | TileFormat::MapboxRgbPng => 50_000,
    }
}

/// After this many failures in a row the download stops (the server is
/// gone or refuses).
pub const MAX_FAILURES_IN_A_ROW: u32 = 10;

/// What a download would do.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Plan {
    /// Provider id.
    pub provider: String,
    /// The area, clamped to the map.
    pub bbox: Option<Bbox>,
    /// Shallowest zoom (cut to the provider's range).
    pub min_zoom: u8,
    /// Deepest zoom (cut to the provider's range).
    pub max_zoom: u8,
    /// Tiles in the area over the zoom range.
    pub tiles: u64,
    /// Tiles per zoom level, shallowest first.
    pub per_zoom: Vec<(u8, u64)>,
    /// Estimated size, bytes.
    pub est_bytes: u64,
    /// Estimated time at the provider's pace, s (tiles already cached
    /// are faster).
    pub est_seconds: u64,
    /// Most tiles this provider allows per download (0: none).
    pub max_tiles: u64,
    /// Pace, tiles per second.
    pub rate_per_s: f32,
    /// The download may start.
    pub ok: bool,
    /// Why not, or what was changed (zoom range cut): shown to the user.
    pub note: Option<String>,
}

/// Plans a download of `bbox` over `min_zoom..=max_zoom` from `p`.
/// `avg_bytes`: the average size of the provider's tiles in the cache, if
/// any.
pub fn plan(p: &Provider, bbox: Bbox, min_zoom: u8, max_zoom: u8, avg_bytes: Option<u64>) -> Plan {
    let lo = min_zoom.max(p.min_zoom);
    let hi = max_zoom.min(p.max_zoom);
    let mut out = Plan {
        provider: p.id.clone(),
        bbox: bbox.clamped(),
        min_zoom: lo,
        max_zoom: hi,
        tiles: 0,
        per_zoom: Vec::new(),
        est_bytes: 0,
        est_seconds: 0,
        max_tiles: p.offline.max_tiles,
        rate_per_s: p.offline.rate_per_s,
        ok: false,
        note: None,
    };
    if p.offline.mode == OfflineMode::Forbidden {
        out.note = Some(format!("{}: {}", p.name, p.offline.reason));
        return out;
    }
    if p.needs_key && !p.has_key {
        out.note = Some(format!(
            "{}: its URL needs a key; set it in SETTINGS",
            p.name
        ));
        return out;
    }
    let Some(area) = out.bbox else {
        out.note = Some("the area is empty".into());
        return out;
    };
    if lo > hi {
        out.note = Some(format!(
            "{} serves zoom {}..{}; the range {min_zoom}..{max_zoom} is outside it",
            p.name, p.min_zoom, p.max_zoom
        ));
        return out;
    }
    out.per_zoom = tile_math::ranges(area, lo, hi)
        .iter()
        .map(|r| (r.z, r.len()))
        .collect();
    out.tiles = out.per_zoom.iter().map(|z| z.1).sum();
    out.est_bytes = out
        .tiles
        .saturating_mul(avg_bytes.unwrap_or_else(|| typical_bytes(p.format)));
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "an estimate in whole seconds"
    )]
    let secs = (out.tiles as f64 / f64::from(p.offline.rate_per_s)).ceil() as u64;
    out.est_seconds = secs;
    if out.tiles > out.max_tiles {
        out.note = Some(format!(
            "{} tiles: {} allows at most {} per download ({}); choose a smaller area or fewer zoom levels",
            out.tiles, p.name, out.max_tiles, p.offline.reason
        ));
        return out;
    }
    out.ok = true;
    if lo != min_zoom || hi != max_zoom {
        out.note = Some(format!(
            "zoom cut to {lo}..{hi}, the range {} serves",
            p.name
        ));
    }
    out
}

/// Where a download is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum JobState {
    /// No download has run since start.
    Idle,
    /// Fetching.
    Running,
    /// Every tile is in the cache (some may have failed: `failed`).
    Done,
    /// Stopped by the user.
    Cancelled,
    /// Stopped: too many failures in a row, or the cache could not be
    /// written.
    Failed,
}

/// A download's progress, for the page.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct JobStatus {
    /// State.
    pub state: JobState,
    /// Provider id.
    pub provider: String,
    /// Tiles to go through.
    pub total: u64,
    /// Tiles gone through (fetched + skipped + failed).
    pub done: u64,
    /// Fetched from the server.
    pub fetched: u64,
    /// Already fresh in the cache.
    pub skipped: u64,
    /// Not fetched (error or not a picture).
    pub failed: u64,
    /// Bytes fetched.
    pub bytes: u64,
    /// The last error, or why it stopped.
    pub message: Option<String>,
}

impl JobStatus {
    /// Nothing run yet.
    pub fn idle() -> Self {
        Self {
            state: JobState::Idle,
            provider: String::new(),
            total: 0,
            done: 0,
            fetched: 0,
            skipped: 0,
            failed: 0,
            bytes: 0,
            message: None,
        }
    }
}

/// What happened to one tile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Fetched (or confirmed by the server), this many bytes.
    Fetched(u64),
    /// Already fresh in the cache: not fetched.
    Skipped,
    /// Not fetched; why.
    Failed(String),
}

/// One download, without I/O.
#[derive(Debug, Clone)]
pub struct Job {
    ranges: Vec<TileRange>,
    range_i: usize,
    tile_i: u64,
    interval_us: u64,
    next_due_us: u64,
    failures_in_a_row: u32,
    status: JobStatus,
}

impl Job {
    /// A download of what `plan` describes (`None` when the plan does not
    /// allow it).
    pub fn new(plan: &Plan) -> Option<Self> {
        if !plan.ok {
            return None;
        }
        let ranges = tile_math::ranges(plan.bbox?, plan.min_zoom, plan.max_zoom);
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "rate is 0..20 per second"
        )]
        let interval_us = (1e6 / f64::from(plan.rate_per_s.max(0.05))) as u64;
        Some(Self {
            ranges,
            range_i: 0,
            tile_i: 0,
            interval_us,
            next_due_us: 0,
            failures_in_a_row: 0,
            status: JobStatus {
                state: JobState::Running,
                provider: plan.provider.clone(),
                total: plan.tiles,
                ..JobStatus::idle()
            },
        })
    }

    /// The next tile, shallowest zoom first (`None`: none left, or the
    /// download has stopped).
    pub fn next_tile(&mut self) -> Option<TileId> {
        if self.status.state != JobState::Running {
            return None;
        }
        while let Some(r) = self.ranges.get(self.range_i) {
            if let Some(t) = r.nth(self.tile_i) {
                self.tile_i += 1;
                return Some(t);
            }
            self.range_i += 1;
            self.tile_i = 0;
        }
        self.status.state = JobState::Done;
        None
    }

    /// How long to wait before the next request may go out (the pace).
    pub fn wait_us(&self, now_us: u64) -> u64 {
        self.next_due_us.saturating_sub(now_us)
    }

    /// Records what happened to the tile [`Job::next_tile`] gave, at
    /// `now_us`. A request (fetched or failed) moves the next one by the
    /// pace; a skipped tile does not.
    pub fn record(&mut self, outcome: Outcome, now_us: u64) {
        let s = &mut self.status;
        s.done += 1;
        match outcome {
            Outcome::Fetched(bytes) => {
                s.fetched += 1;
                s.bytes += bytes;
                self.failures_in_a_row = 0;
                self.next_due_us = now_us + self.interval_us;
            }
            Outcome::Skipped => s.skipped += 1,
            Outcome::Failed(why) => {
                s.failed += 1;
                self.failures_in_a_row += 1;
                self.next_due_us = now_us + self.interval_us;
                if self.failures_in_a_row >= MAX_FAILURES_IN_A_ROW {
                    s.state = JobState::Failed;
                    s.message = Some(format!(
                        "stopped after {MAX_FAILURES_IN_A_ROW} failures in a row: {why}"
                    ));
                } else {
                    s.message = Some(why);
                }
            }
        }
        if s.state == JobState::Running && s.done >= s.total {
            s.state = JobState::Done;
        }
    }

    /// Stops the download (the tiles fetched so far stay in the cache).
    pub fn cancel(&mut self) {
        if self.status.state == JobState::Running {
            self.status.state = JobState::Cancelled;
        }
    }

    /// Stops the download because the cache cannot be written.
    pub fn fail(&mut self, why: String) {
        self.status.state = JobState::Failed;
        self.status.message = Some(why);
    }

    /// Progress.
    pub fn status(&self) -> &JobStatus {
        &self.status
    }
}

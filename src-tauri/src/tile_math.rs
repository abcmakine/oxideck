// SPDX-License-Identifier: GPL-3.0-or-later
//! Web Mercator tile arithmetic ("slippy map" tiles, as the OpenStreetMap
//! wiki and the OGC WMTS `GoogleMapsCompatible` tile matrix set define
//! them): tile `x` grows east from 180° W, tile `y` grows south from
//! 85.0511° N, zoom `z` has `2^z` tiles on each side.
//!
//! Pure functions, no I/O; the tile cache, the provider URLs and the
//! offline-download planner are built on them.

use serde::{Deserialize, Serialize};

/// The latitude where the Web Mercator square ends (atan(sinh(π))).
pub const MAX_LAT_DEG: f64 = 85.051_128_779_806_59;

/// The deepest zoom OxiDeck asks any provider for (about 2 cm per pixel at
/// the equator, far past every source's resolution).
pub const MAX_ZOOM: u8 = 24;

/// One tile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct TileId {
    /// Zoom level.
    pub z: u8,
    /// Column, from 180° W eastwards.
    pub x: u32,
    /// Row, from the north edge southwards.
    pub y: u32,
}

impl TileId {
    /// The tile, or `None` when `z` is past [`MAX_ZOOM`] or `x`/`y` are
    /// outside the `2^z` grid.
    pub fn new(z: u8, x: u32, y: u32) -> Option<Self> {
        let n = tiles_per_side(z)?;
        (u64::from(x) < n && u64::from(y) < n).then_some(Self { z, x, y })
    }

    /// The row counted from the south edge (TMS order, `{-y}` in a URL).
    pub fn y_tms(self) -> u32 {
        let n = 1u64 << self.z;
        #[allow(clippy::cast_possible_truncation, reason = "y < 2^z <= 2^24")]
        let flipped = (n - 1 - u64::from(self.y)) as u32;
        flipped
    }

    /// The area the tile covers.
    pub fn bounds(self) -> Bbox {
        let n = f64::from(1u32 << self.z);
        let lon = |x: f64| x / n * 360.0 - 180.0;
        let lat = |y: f64| {
            (std::f64::consts::PI * (1.0 - 2.0 * y / n))
                .sinh()
                .atan()
                .to_degrees()
        };
        Bbox {
            west: lon(f64::from(self.x)),
            east: lon(f64::from(self.x) + 1.0),
            north: lat(f64::from(self.y)),
            south: lat(f64::from(self.y) + 1.0),
        }
    }
}

/// `2^z`, or `None` past [`MAX_ZOOM`].
pub fn tiles_per_side(z: u8) -> Option<u64> {
    (z <= MAX_ZOOM).then(|| 1u64 << z)
}

/// An area in degrees (WGS-84 latitude/longitude). `west <= east`; an area
/// across the antimeridian is two areas.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Bbox {
    /// Southern edge, degrees.
    pub south: f64,
    /// Western edge, degrees.
    pub west: f64,
    /// Northern edge, degrees.
    pub north: f64,
    /// Eastern edge, degrees.
    pub east: f64,
}

impl Bbox {
    /// The area clamped to the Web Mercator square, or `None` when it is
    /// empty, inverted or not finite.
    pub fn clamped(self) -> Option<Self> {
        let all = [self.south, self.west, self.north, self.east];
        if all.iter().any(|v| !v.is_finite()) {
            return None;
        }
        let b = Self {
            south: self.south.clamp(-MAX_LAT_DEG, MAX_LAT_DEG),
            north: self.north.clamp(-MAX_LAT_DEG, MAX_LAT_DEG),
            west: self.west.clamp(-180.0, 180.0),
            east: self.east.clamp(-180.0, 180.0),
        };
        (b.south < b.north && b.west < b.east).then_some(b)
    }
}

/// Fractional tile column of a longitude at zoom `z` (no clamping: the
/// caller keeps the longitude in -180..=180).
pub fn x_frac(lon: f64, z: u8) -> f64 {
    (lon + 180.0) / 360.0 * f64::from(1u32 << z)
}

/// Fractional tile row of a latitude at zoom `z` (clamped to the Mercator
/// edge).
pub fn y_frac(lat: f64, z: u8) -> f64 {
    let r = lat.clamp(-MAX_LAT_DEG, MAX_LAT_DEG).to_radians();
    (1.0 - (r.tan() + 1.0 / r.cos()).ln() / std::f64::consts::PI) / 2.0 * f64::from(1u32 << z)
}

/// Clamps a fractional tile index into `0..n`.
fn index(v: f64, n: u64) -> u32 {
    #[allow(clippy::cast_precision_loss, reason = "n <= 2^24 is exact")]
    let max = (n - 1) as f64;
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to 0..2^24"
    )]
    let i = v.floor().clamp(0.0, max) as u32;
    i
}

/// The tile that holds a point at zoom `z` (`None` past [`MAX_ZOOM`] or
/// for a value that is not finite). Latitudes past the Mercator edge fall
/// in the edge row; longitude 180 falls in the last column.
pub fn tile_at(lat: f64, lon: f64, z: u8) -> Option<TileId> {
    let n = tiles_per_side(z)?;
    if !lat.is_finite() || !lon.is_finite() {
        return None;
    }
    let lon = lon.clamp(-180.0, 180.0);
    TileId::new(z, index(x_frac(lon, z), n), index(y_frac(lat, z), n))
}

/// The tiles of one zoom level that an area touches (inclusive ranges).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TileRange {
    /// Zoom level.
    pub z: u8,
    /// Western column.
    pub x0: u32,
    /// Eastern column.
    pub x1: u32,
    /// Northern row.
    pub y0: u32,
    /// Southern row.
    pub y1: u32,
}

impl TileRange {
    /// The tiles of `bbox` at zoom `z`, or `None` for an empty area or a
    /// zoom past [`MAX_ZOOM`].
    pub fn of(bbox: Bbox, z: u8) -> Option<Self> {
        let b = bbox.clamped()?;
        let nw = tile_at(b.north, b.west, z)?;
        // The east and south edges are exclusive: an edge that lies exactly
        // on a tile boundary does not pull in the next tile.
        let n = tiles_per_side(z)?;
        let shrink = |v: f64| {
            if v.fract() == 0.0 && v > 0.0 {
                v - 1.0
            } else {
                v
            }
        };
        let x1 = index(shrink(x_frac(b.east, z)), n);
        let y1 = index(shrink(y_frac(b.south, z)), n);
        Some(Self {
            z,
            x0: nw.x,
            x1: x1.max(nw.x),
            y0: nw.y,
            y1: y1.max(nw.y),
        })
    }

    /// Number of tiles in the range.
    pub fn len(&self) -> u64 {
        (u64::from(self.x1) - u64::from(self.x0) + 1)
            * (u64::from(self.y1) - u64::from(self.y0) + 1)
    }

    /// Always false: a range holds at least one tile.
    pub fn is_empty(&self) -> bool {
        false
    }

    /// Whether the range holds a tile.
    pub fn contains(&self, t: TileId) -> bool {
        t.z == self.z && (self.x0..=self.x1).contains(&t.x) && (self.y0..=self.y1).contains(&t.y)
    }

    /// The `i`-th tile, row by row from the north-west corner (`None` past
    /// the end).
    pub fn nth(&self, i: u64) -> Option<TileId> {
        let w = u64::from(self.x1) - u64::from(self.x0) + 1;
        if i >= self.len() {
            return None;
        }
        #[allow(
            clippy::cast_possible_truncation,
            reason = "below the range width / height"
        )]
        let (dx, dy) = ((i % w) as u32, (i / w) as u32);
        TileId::new(self.z, self.x0 + dx, self.y0 + dy)
    }
}

/// The ranges of `bbox` for every zoom in `min_zoom..=max_zoom` (empty for
/// an empty area or an inverted zoom range).
pub fn ranges(bbox: Bbox, min_zoom: u8, max_zoom: u8) -> Vec<TileRange> {
    (min_zoom..=max_zoom.min(MAX_ZOOM))
        .filter_map(|z| TileRange::of(bbox, z))
        .collect()
}

/// Number of tiles of `bbox` over `min_zoom..=max_zoom`.
pub fn count(bbox: Bbox, min_zoom: u8, max_zoom: u8) -> u64 {
    ranges(bbox, min_zoom, max_zoom)
        .iter()
        .map(TileRange::len)
        .sum()
}

// SPDX-License-Identifier: GPL-3.0-or-later
//! Terrain elevation: decoding elevation tiles, reading the ground height at
//! a point, the ground along a mission plan and the vehicle's height above
//! ground. Pure functions, no I/O: tiles come through a [`TileSource`]
//! (`terrain_service.rs` reads them from the tile cache or the network).
//!
//! - **Encodings** are generic ([`TileFormat::TerrariumPng`],
//!   [`TileFormat::MapboxRgbPng`]); nothing here is specific to a
//!   provider.
//! - **Sampling** reads the four pixel centres around the point, across
//!   tile edges (the neighbouring tile is read), across the antimeridian
//!   (columns wrap) and up to the Mercator edge (85.05°; past it a point is
//!   outside the model). A read-out (the cursor, the vehicle) is bilinear
//!   between them ([`ground_at`]); the clearance check takes the highest of
//!   the four under the track ([`ground_max_at`]) and the lowest at home
//!   ([`ground_min_at`]), so smoothing never lowers the terrain it checks.
//! - **Nothing rather than a wrong number**: a missing tile, a void pixel
//!   (outside -12 000..9 000 m, or transparent) or a point outside the model
//!   gives [`Unknown`], never a height. A height computed from it is
//!   unknown too.
//!
//! Heights of a mission plan are above home, as the MISSION tab plans them.
//! The ground is turned into the same reference with the model's height at
//! home: `ground above home = model(point) - model(home)`, and
//! `height above ground = height above home - ground above home`. The
//! model's datum cancels out; its errors do not: a leg below the user's
//! clearance fails, one inside clearance + the provider's stated error at
//! home and at the point is a caution (`docs/map.md`).
//!
//! The height a leg is checked at is the one the vehicle is modelled to fly
//! ([`crate::flown_path`]), not the straight line between its ends.

use crate::flown_path::{Arrival, FlightModel, fly_leg};
use crate::map_provider::TileFormat;
use crate::tile_math::{self, MAX_LAT_DEG, TileId};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// Metres per degree of latitude: the MISSION plan's and the Oxipilot
/// SITL's constant between north/east and latitude/longitude.
pub const M_PER_DEG: f64 = 111_320.0;

/// Lowest height a decoded pixel may have (the deepest ocean is about
/// -10 935 m); anything below is a void or a fill value.
pub const VOID_BELOW_M: f32 = -12_000.0;
/// Highest height a decoded pixel may have (Everest is 8 849 m).
pub const VOID_ABOVE_M: f32 = 9_000.0;

/// Why a ground height is not known.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Unknown {
    /// No terrain provider is chosen.
    NoProvider,
    /// The tile is not in the cache and could not be fetched (no network,
    /// refused, or the per-request fetch limit was reached).
    NoTile,
    /// The model has no height there (a void or fill value).
    Void,
    /// Outside the model: past 85.05° N/S, or a value that is not finite.
    Outside,
}

impl Unknown {
    /// Shown to the user.
    pub fn text(self) -> &'static str {
        match self {
            Self::NoProvider => "no terrain provider chosen",
            Self::NoTile => "terrain tile not available (not cached, no network or fetch limit)",
            Self::Void => "the terrain model has no height here (void)",
            Self::Outside => "outside the terrain model",
        }
    }
}

/// The height one pixel encodes, metres (`None`: a void or fill value, or
/// a format that holds no heights).
pub fn decode_pixel(format: TileFormat, r: u8, g: u8, b: u8) -> Option<f32> {
    let (r, g, b) = (f32::from(r), f32::from(g), f32::from(b));
    let h = match format {
        TileFormat::TerrariumPng => r * 256.0 + g + b / 256.0 - 32_768.0,
        TileFormat::MapboxRgbPng => -10_000.0 + (r * 65_536.0 + g * 256.0 + b) * 0.1,
        TileFormat::Png | TileFormat::Jpeg | TileFormat::Webp => return None,
    };
    (VOID_BELOW_M..=VOID_ABOVE_M).contains(&h).then_some(h)
}

/// The pixels of a Terrarium tile for a height, the inverse of
/// [`decode_pixel`] (test fixtures; `None` outside the encoding's range).
pub fn encode_terrarium(h: f32) -> Option<[u8; 3]> {
    let v = f64::from(h) + 32_768.0;
    if !(0.0..65_536.0).contains(&v) {
        return None;
    }
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "0 <= v < 65536"
    )]
    let (r, g, b) = (
        (v / 256.0).floor() as u8,
        (v % 256.0).floor() as u8,
        ((v - v.floor()) * 256.0).floor() as u8,
    );
    Some([r, g, b])
}

/// One decoded elevation tile: a square of heights, row by row from the
/// north-west corner; `NaN` marks a void.
#[derive(Debug, Clone, PartialEq)]
pub struct ElevationTile {
    /// Which tile.
    pub id: TileId,
    /// Edge, pixels.
    pub size: u32,
    heights: Vec<f32>,
}

impl ElevationTile {
    /// A tile from heights (`NaN` or out-of-range values become voids);
    /// `None` unless `heights` holds `size * size` values.
    pub fn from_heights(id: TileId, size: u32, mut heights: Vec<f32>) -> Option<Self> {
        if size == 0 || heights.len() as u64 != u64::from(size) * u64::from(size) {
            return None;
        }
        for h in &mut heights {
            if !(VOID_BELOW_M..=VOID_ABOVE_M).contains(h) {
                *h = f32::NAN;
            }
        }
        Some(Self { id, size, heights })
    }

    /// Decodes a PNG in an elevation encoding. A transparent pixel is a
    /// void; a grey or palette image is expanded and read as RGB.
    ///
    /// # Errors
    /// Not a PNG, not square, larger than 1024 px, or a format that holds
    /// no heights.
    pub fn from_png(id: TileId, format: TileFormat, bytes: &[u8]) -> Result<Self, String> {
        if decode_pixel(format, 128, 0, 0).is_none() {
            return Err(format!("{format:?} holds no heights"));
        }
        let mut dec = png::Decoder::new(std::io::Cursor::new(bytes));
        dec.set_transformations(png::Transformations::normalize_to_color8());
        let mut reader = dec.read_info().map_err(|e| format!("elevation PNG: {e}"))?;
        let (w, h) = (reader.info().width, reader.info().height);
        if w != h || w == 0 || w > 1024 {
            return Err(format!("elevation PNG: {w} x {h} px, not a square tile"));
        }
        let len = reader
            .output_buffer_size()
            .ok_or("elevation PNG: image too large")?;
        let mut buf = vec![0u8; len];
        let frame = reader
            .next_frame(&mut buf)
            .map_err(|e| format!("elevation PNG: {e}"))?;
        let channels = match frame.color_type {
            png::ColorType::Rgb => 3,
            png::ColorType::Rgba => 4,
            png::ColorType::Grayscale => 1,
            png::ColorType::GrayscaleAlpha => 2,
            png::ColorType::Indexed => return Err("elevation PNG: palette not expanded".into()),
        };
        let stride = frame.line_size;
        let mut heights = Vec::with_capacity((w * w) as usize);
        for row in 0..w as usize {
            let line = buf
                .get(row * stride..row * stride + w as usize * channels)
                .ok_or("elevation PNG: short image data")?;
            for px in line.chunks_exact(channels) {
                let (r, g, b, a) = match px {
                    [r, g, b, a] => (*r, *g, *b, *a),
                    [r, g, b] => (*r, *g, *b, 255),
                    [v, a] => (*v, *v, *v, *a),
                    [v] => (*v, *v, *v, 255),
                    _ => (0, 0, 0, 0),
                };
                let v = if a == 0 {
                    None
                } else {
                    decode_pixel(format, r, g, b)
                };
                heights.push(v.unwrap_or(f32::NAN));
            }
        }
        Self::from_heights(id, w, heights).ok_or_else(|| "elevation PNG: bad size".into())
    }

    /// The height of a pixel (`None`: outside the tile or a void).
    pub fn get(&self, px: u32, py: u32) -> Option<f32> {
        if px >= self.size || py >= self.size {
            return None;
        }
        let h = *self
            .heights
            .get(py as usize * self.size as usize + px as usize)?;
        h.is_finite().then_some(h)
    }
}

/// Where elevation tiles come from.
pub trait TileSource {
    /// The decoded tile (`None`: not available).
    fn tile(&mut self, t: TileId) -> Option<Arc<ElevationTile>>;
}

/// A fixed set of tiles (tests, and anything already in memory).
impl TileSource for Vec<Arc<ElevationTile>> {
    fn tile(&mut self, t: TileId) -> Option<Arc<ElevationTile>> {
        self.iter().find(|x| x.id == t).cloned()
    }
}

/// Longitude brought into -180..180.
pub fn wrap_lon(lon: f64) -> f64 {
    (lon + 180.0).rem_euclid(360.0) - 180.0
}

/// The model's ground height at a point, metres, read at zoom `z` from
/// tiles `tile_size` pixels wide; bilinear between the four pixel centres
/// around the point.
///
/// # Errors
/// [`Unknown::Outside`] past the Mercator edge or for a value that is not
/// finite, [`Unknown::NoTile`] when one of the tiles needed is missing (or
/// has another size), [`Unknown::Void`] when one of the four pixels is.
pub fn ground_at(
    lat: f64,
    lon: f64,
    z: u8,
    tile_size: u32,
    src: &mut impl TileSource,
) -> Result<f32, Unknown> {
    let ([h00, h10, h01, h11], fx, fy) = four_pixels(lat, lon, z, tile_size, src)?;
    let top = f64::from(h00) * (1.0 - fx) + f64::from(h10) * fx;
    let bottom = f64::from(h01) * (1.0 - fx) + f64::from(h11) * fx;
    #[allow(clippy::cast_possible_truncation, reason = "a height in metres")]
    let h = (top * (1.0 - fy) + bottom * fy) as f32;
    Ok(h)
}

/// The highest of the four pixels around a point, metres: what the
/// clearance check takes for the ground under the track, so a ridge or a
/// peak between two pixel centres is not smoothed away by the bilinear
/// value.
///
/// # Errors
/// As [`ground_at`].
pub fn ground_max_at(
    lat: f64,
    lon: f64,
    z: u8,
    tile_size: u32,
    src: &mut impl TileSource,
) -> Result<f32, Unknown> {
    let (h, _, _) = four_pixels(lat, lon, z, tile_size, src)?;
    Ok(h.into_iter().fold(f32::NEG_INFINITY, f32::max))
}

/// The lowest of the four pixels around a point, metres: the check's ground
/// at home (a lower home puts the rest of the terrain higher above it).
///
/// # Errors
/// As [`ground_at`].
pub fn ground_min_at(
    lat: f64,
    lon: f64,
    z: u8,
    tile_size: u32,
    src: &mut impl TileSource,
) -> Result<f32, Unknown> {
    let (h, _, _) = four_pixels(lat, lon, z, tile_size, src)?;
    Ok(h.into_iter().fold(f32::INFINITY, f32::min))
}

/// The four pixel heights around a point (north-west, north-east,
/// south-west, south-east) and the point's fraction between their centres.
fn four_pixels(
    lat: f64,
    lon: f64,
    z: u8,
    tile_size: u32,
    src: &mut impl TileSource,
) -> Result<([f32; 4], f64, f64), Unknown> {
    let n = tile_math::tiles_per_side(z).ok_or(Unknown::Outside)?;
    if !lat.is_finite() || !lon.is_finite() || lat.abs() > MAX_LAT_DEG || tile_size == 0 {
        return Err(Unknown::Outside);
    }
    let lon = wrap_lon(lon);
    let s = f64::from(tile_size);
    let world = n * u64::from(tile_size);
    #[allow(clippy::cast_precision_loss, reason = "at most 2^24 * 1024, exact")]
    let world_f = world as f64;
    // Pixel centres sit at i + 0.5.
    let gx = tile_math::x_frac(lon, z) * s - 0.5;
    let gy = (tile_math::y_frac(lat, z) * s - 0.5).clamp(0.0, world_f - 1.0);
    let (x0, y0) = (gx.floor(), gy.floor());
    let (fx, fy) = (gx - x0, gy - y0);
    #[allow(clippy::cast_possible_truncation, reason = "within +-2^34")]
    let (x0, y0) = (x0 as i64, y0 as i64);
    #[allow(clippy::cast_possible_wrap, reason = "world <= 2^34")]
    let world_i = world as i64;
    let mut held: Vec<Arc<ElevationTile>> = Vec::with_capacity(4);
    let mut px = |gx: i64, gy: i64| -> Result<f32, Unknown> {
        // Columns wrap around the antimeridian; rows stop at the edge.
        let gx = gx.rem_euclid(world_i);
        let gy = gy.clamp(0, world_i - 1);
        let ts = i64::from(tile_size);
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "0 <= value < 2^24 (tiles) or < tile_size (pixels)"
        )]
        let (tx, ty, ix, iy) = (
            (gx / ts) as u32,
            (gy / ts) as u32,
            (gx % ts) as u32,
            (gy % ts) as u32,
        );
        let id = TileId::new(z, tx, ty).ok_or(Unknown::Outside)?;
        let tile = match held.iter().find(|t| t.id == id) {
            Some(t) => t.clone(),
            None => {
                let t = src.tile(id).ok_or(Unknown::NoTile)?;
                if t.size != tile_size {
                    return Err(Unknown::NoTile);
                }
                held.push(t.clone());
                t
            }
        };
        tile.get(ix, iy).ok_or(Unknown::Void)
    };
    let h00 = px(x0, y0)?;
    let h10 = px(x0 + 1, y0)?;
    let h01 = px(x0, y0 + 1)?;
    let h11 = px(x0 + 1, y0 + 1)?;
    Ok(([h00, h10, h01, h11], fx, fy))
}

/// Ground pixel size at zoom `z` and latitude `lat`, metres.
pub fn pixel_m(lat: f64, z: u8, tile_size: u32) -> f64 {
    let n = f64::from(1u32 << z.min(24));
    40_075_016.7 * lat.to_radians().cos().abs() / (n * f64::from(tile_size.max(1)))
}

/// A home position, degrees.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Home {
    /// Latitude.
    pub lat: f64,
    /// Longitude.
    pub lon: f64,
}

/// North/east metres from home to latitude/longitude, as the map draws the
/// plan (equirectangular, [`M_PER_DEG`]); the longitude wraps.
pub fn ned_to_geo(home: Home, north_m: f64, east_m: f64) -> (f64, f64) {
    let lat = home.lat + north_m / M_PER_DEG;
    let c = home.lat.to_radians().cos().max(1e-6);
    (lat, wrap_lon(home.lon + east_m / (M_PER_DEG * c)))
}

/// What a route point is: how the vehicle arrives there
/// ([`crate::flown_path`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PointKind {
    /// Home, the start.
    Home,
    /// A take-off's height: done 0.5 m below it.
    Takeoff,
    /// A waypoint: inside its acceptance radius and within 1 m of its
    /// height.
    #[default]
    Waypoint,
    /// A landing.
    Land,
    /// Return: its climb (done 0.5 m below the return height) and its
    /// arrival over home.
    Return,
}

/// One point of the route the vehicle would fly (the MISSION tab's track).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PlanPoint {
    /// North of home, m.
    pub n: f64,
    /// East of home, m.
    pub e: f64,
    /// Height above home, m.
    pub alt: f32,
    /// The plan item this point belongs to (`None`: home).
    #[serde(default)]
    pub item: Option<u32>,
    /// What the point is.
    #[serde(default)]
    pub kind: PointKind,
    /// The waypoint's acceptance radius, m (0: the model's default).
    #[serde(default)]
    pub accept_m: f32,
}

/// The ground at one point along the route.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct ProfileSample {
    /// Distance along the route, horizontal, m.
    pub d_m: f32,
    /// Planned height above home (the straight line between the points),
    /// m.
    pub alt_m: f32,
    /// The height the vehicle is modelled to fly at here (the lower bound
    /// of [`crate::flown_path`]), m above home.
    pub flown_m: f32,
    /// Ground above home (the highest model pixel around the point minus
    /// the lowest around home), m.
    pub ground_m: Option<f32>,
    /// Height above ground of the flown path, m.
    pub agl_m: Option<f32>,
}

/// One leg between two route points.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LegReport {
    /// Route point the leg starts at.
    pub from: usize,
    /// Route point it ends at.
    pub to: usize,
    /// Plan item of the end point (`None`: home).
    pub item: Option<u32>,
    /// Horizontal length, m.
    pub length_m: f32,
    /// A climb or descent in place (shorter than 1 m): take-off and
    /// landing, not checked against the clearance.
    pub vertical: bool,
    /// Lowest height above ground along the leg (over the known samples),
    /// m.
    pub min_agl_m: Option<f32>,
    /// Where it is, distance along the route, m.
    pub min_at_m: f32,
    /// Samples along the leg without a ground height.
    pub unknown: u32,
    /// Samples along the leg.
    pub samples: u32,
    /// The flown path comes below the clearance somewhere: a failure.
    pub below: bool,
    /// Not below the clearance, but inside clearance + model margin
    /// somewhere: a caution (the terrain model may be wrong by that much),
    /// not a failure.
    pub caution: bool,
}

/// One route point.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct PointReport {
    /// Plan item (`None`: home).
    pub item: Option<u32>,
    /// Planned height above home, m.
    pub alt_m: f32,
    /// Ground above home, m.
    pub ground_m: Option<f32>,
    /// Height above ground, m.
    pub agl_m: Option<f32>,
    /// Why there is no ground height.
    pub why: Option<Unknown>,
}

/// How a route is checked.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Check {
    /// The user's clearance, m.
    pub clearance_m: f32,
    /// The terrain model's error margin, m (the provider's stated error at
    /// home plus the same at the point): a leg inside clearance + margin is
    /// a caution, not a failure.
    pub margin_m: f32,
    /// Sample spacing, m (wider when the route would need more than
    /// `max_samples`).
    pub step_m: f32,
    /// Most samples.
    pub max_samples: usize,
    /// How the vehicle flies a leg.
    pub model: FlightModel,
}

/// The ground along a mission plan and the clearance check.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Profile {
    /// The model's height at home (above its own datum; the lowest of the
    /// four pixels around it), m.
    pub home_ground_m: Option<f32>,
    /// Why there is none (then no height above ground is known anywhere).
    pub home_why: Option<Unknown>,
    /// Samples, in route order.
    pub samples: Vec<ProfileSample>,
    /// The legs.
    pub legs: Vec<LegReport>,
    /// The route points.
    pub points: Vec<PointReport>,
    /// Sample spacing used, m.
    pub step_m: f32,
    /// The user's clearance, m.
    pub clearance_m: f32,
    /// The terrain model's error margin, m.
    pub margin_m: f32,
    /// Clearance plus margin: a flown path under this (and not under the
    /// clearance) is a caution, m.
    pub caution_m: f32,
    /// The flight model the path was computed with.
    pub model: FlightModel,
    /// Route length, horizontal, m.
    pub total_m: f32,
    /// Every checked leg is known and above the clearance (cautions do
    /// not count against it).
    pub clear: bool,
    /// Some checked leg is a caution.
    pub caution: bool,
}

/// How the vehicle arrives at a route point.
fn arrival(p: &PlanPoint, m: &FlightModel) -> Arrival {
    let accept_m = if p.accept_m.is_finite() && p.accept_m > 0.0 {
        p.accept_m
    } else {
        m.accept_m
    };
    match p.kind {
        PointKind::Takeoff | PointKind::Return => Arrival {
            accept_m,
            below_m: m.climb_done_below_m,
            above_m: f32::INFINITY,
        },
        _ => Arrival {
            accept_m,
            below_m: m.alt_window_m,
            above_m: m.alt_window_m,
        },
    }
}

/// Samples the ground along `route` every `check.step_m` (wider when the
/// route would need more than `check.max_samples`), models the height the
/// vehicle flies each leg at ([`fly_leg`]) and checks it against the
/// clearance (a failure below it, a caution inside clearance + model
/// margin).
pub fn profile(
    home: Home,
    route: &[PlanPoint],
    check: &Check,
    z: u8,
    tile_size: u32,
    src: &mut impl TileSource,
) -> Profile {
    let non_neg = |v: f32| if v.is_finite() { v.max(0.0) } else { 0.0 };
    let clearance_m = non_neg(check.clearance_m);
    let margin_m = non_neg(check.margin_m);
    let caution_m = clearance_m + margin_m;
    let model = check.model.sanitized();
    let home_ground = ground_min_at(home.lat, home.lon, z, tile_size, src);
    let lengths: Vec<f64> = route
        .windows(2)
        .map(|w| (w[1].n - w[0].n).hypot(w[1].e - w[0].e))
        .map(|l| if l.is_finite() { l } else { 0.0 })
        .collect();
    let total: f64 = lengths.iter().sum();
    let mut step = f64::from(check.step_m).max(1.0);
    #[allow(clippy::cast_precision_loss, reason = "a sample count")]
    let budget = check.max_samples.max(2) as f64;
    if total / step > budget {
        step = total / budget;
    }
    let mut ground = |n: f64, e: f64| -> (Option<f32>, Option<Unknown>) {
        let hg = match home_ground {
            Ok(h) => h,
            Err(u) => return (None, Some(u)),
        };
        let (lat, lon) = ned_to_geo(home, n, e);
        match ground_max_at(lat, lon, z, tile_size, src) {
            Ok(g) => (Some(g - hg), None),
            Err(u) => (None, Some(u)),
        }
    };
    let agl = |alt: f32, g: Option<f32>| g.map(|g| alt - g);
    let finite = |v: f32| if v.is_finite() { v } else { 0.0 };
    let mut out = Profile {
        home_ground_m: home_ground.ok(),
        home_why: home_ground.err(),
        samples: Vec::new(),
        legs: Vec::new(),
        points: Vec::new(),
        #[allow(clippy::cast_possible_truncation, reason = "metres")]
        step_m: step as f32,
        clearance_m,
        margin_m,
        caution_m,
        model,
        #[allow(clippy::cast_possible_truncation, reason = "metres")]
        total_m: total as f32,
        clear: true,
        caution: false,
    };
    for p in route {
        let (g, why) = ground(p.n, p.e);
        out.points.push(PointReport {
            item: p.item,
            alt_m: p.alt,
            ground_m: g,
            agl_m: agl(p.alt, g),
            why,
        });
    }
    let mut d0 = 0.0f64;
    // The height the vehicle is at when a leg starts.
    let mut h = route.first().map_or(0.0, |p| finite(p.alt));
    for (k, w) in route.windows(2).enumerate() {
        let (a, b) = (w[0], w[1]);
        let len = lengths[k];
        let vertical = len < 1.0;
        let target = model.target(finite(b.alt));
        let arr = arrival(&b, &model);
        #[allow(clippy::cast_possible_truncation, reason = "metres")]
        let flown = (!vertical).then(|| fly_leg(&model, len as f32, h, target, arr));
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a small positive count"
        )]
        let parts = ((len / step).ceil() as usize).max(1);
        let mut leg = LegReport {
            from: k,
            to: k + 1,
            item: b.item,
            #[allow(clippy::cast_possible_truncation, reason = "metres")]
            length_m: len as f32,
            vertical,
            min_agl_m: None,
            #[allow(clippy::cast_possible_truncation, reason = "metres")]
            min_at_m: d0 as f32,
            unknown: 0,
            samples: 0,
            below: false,
            caution: false,
        };
        let note = |leg: &mut LegReport, d: f32, v: Option<f32>| match v {
            None => leg.unknown += 1,
            Some(v) if leg.min_agl_m.is_none_or(|m| v < m) => {
                leg.min_agl_m = Some(v);
                leg.min_at_m = d;
            }
            Some(_) => {}
        };
        // The leg's start counts too: the previous leg's last sample was
        // drawn at the height that leg ended at, this one starts where the
        // vehicle is (no higher).
        if k > 0 && !vertical {
            #[allow(clippy::cast_possible_truncation, reason = "metres")]
            note(&mut leg, d0 as f32, agl(h, out.points[k].ground_m));
        }
        // The first leg includes its start; later legs start where the
        // previous one ended.
        let first = usize::from(k > 0);
        for i in first..=parts {
            #[allow(clippy::cast_precision_loss, reason = "a small count")]
            let t = i as f64 / parts as f64;
            let n = a.n + (b.n - a.n) * t;
            let e = a.e + (b.e - a.e) * t;
            #[allow(clippy::cast_possible_truncation, reason = "a height in metres")]
            let alt = a.alt + (b.alt - a.alt) * t as f32;
            #[allow(clippy::cast_possible_truncation, reason = "metres")]
            let fh = match &flown {
                Some(f) => f.height_at((len * t) as f32),
                None => alt,
            };
            let (g, _) = ground(n, e);
            let v = agl(fh, g);
            #[allow(clippy::cast_possible_truncation, reason = "metres")]
            let d = (d0 + len * t) as f32;
            out.samples.push(ProfileSample {
                d_m: d,
                alt_m: alt,
                flown_m: fh,
                ground_m: g,
                agl_m: v,
            });
            leg.samples += 1;
            note(&mut leg, d, v);
        }
        if k > 0 && vertical && out.points[k].agl_m.is_none() {
            leg.unknown += 1;
        }
        if !vertical {
            leg.below = leg.min_agl_m.is_some_and(|m| m < clearance_m);
            leg.caution = !leg.below && leg.min_agl_m.is_some_and(|m| m < caution_m);
            if leg.below || leg.unknown > 0 {
                out.clear = false;
            }
            out.caution |= leg.caution;
        }
        // Where the next leg starts: the lower of this target and where
        // the model ended (a climb ends below its target).
        h = match &flown {
            Some(f) => f.end_m,
            None if target > h => (target - arr.below_m).max(h),
            None => target,
        };
        d0 += len;
        out.legs.push(leg);
    }
    out
}

/// What the page knows about the vehicle, for its height above ground.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct VehicleInput {
    /// Latitude, degrees x 1e7 (with `global`).
    pub lat_1e7: i32,
    /// Longitude, degrees x 1e7.
    pub lon_1e7: i32,
    /// The vehicle's height above home, m (`-z` of its NED position:
    /// `LOCAL_POSITION_NED` or `GLOBAL_POSITION_INT.relative_alt`).
    pub height_m: f32,
    /// Home latitude, degrees x 1e7 (with `home`).
    pub home_lat_1e7: i32,
    /// Home longitude, degrees x 1e7.
    pub home_lon_1e7: i32,
    /// The vehicle reports a latitude/longitude fix.
    pub global: bool,
    /// The vehicle reports its height.
    pub position: bool,
    /// The home is known.
    pub home: bool,
    /// The home is where the height is counted from, on the ground: the
    /// vehicle's own HOME_POSITION, or the session's first fix taken while
    /// it was disarmed and at about zero height.
    pub home_on_ground: bool,
}

/// The vehicle's height above ground, or why it is not known.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct VehicleAgl {
    /// Height above ground, m (`None`: not trustworthy, see `why`).
    pub agl_m: Option<f32>,
    /// The model's height under the vehicle, m (above the model's datum).
    pub ground_m: Option<f32>,
    /// The model's height at home, m.
    pub home_ground_m: Option<f32>,
    /// Why there is no height above ground.
    pub why: Option<String>,
}

/// The vehicle's height above ground: its height above home plus the
/// model's height at home minus the model's height under it.
pub fn vehicle_agl(
    v: VehicleInput,
    z: u8,
    tile_size: u32,
    src: &mut impl TileSource,
) -> VehicleAgl {
    let mut out = VehicleAgl {
        agl_m: None,
        ground_m: None,
        home_ground_m: None,
        why: None,
    };
    let deg = |v: i32| f64::from(v) * 1e-7;
    if v.global {
        match ground_at(deg(v.lat_1e7), deg(v.lon_1e7), z, tile_size, src) {
            Ok(g) => out.ground_m = Some(g),
            Err(u) => out.why = Some(format!("under the vehicle: {}", u.text())),
        }
    } else {
        out.why = Some("no position fix from the vehicle".into());
    }
    if v.home {
        match ground_at(deg(v.home_lat_1e7), deg(v.home_lon_1e7), z, tile_size, src) {
            Ok(g) => out.home_ground_m = Some(g),
            Err(u) => {
                out.why
                    .get_or_insert_with(|| format!("at home: {}", u.text()));
            }
        }
    } else {
        out.why
            .get_or_insert_with(|| "home position not known".into());
    }
    if !v.position || !v.height_m.is_finite() {
        out.why
            .get_or_insert_with(|| "no height from the vehicle".into());
    }
    if !v.home_on_ground {
        out.why.get_or_insert_with(|| {
            "the home was taken in flight: the vehicle's height may not count from the ground there"
                .into()
        });
    }
    if out.why.is_none()
        && let (Some(g), Some(hg)) = (out.ground_m, out.home_ground_m)
    {
        out.agl_m = Some(v.height_m + hg - g);
    }
    out
}

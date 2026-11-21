// SPDX-License-Identifier: GPL-3.0-or-later
//! Map tile providers as data.
//!
//! Every provider OxiDeck ships is a file in `map-providers/` (one per
//! provider, the file name is its id), read here and checked; nothing in
//! the code is specific to a provider. The user adds their own providers
//! (a URL template, an optional key, the attribution) in SETTINGS; those
//! live in the user's configuration ([`UserProvider`]), never in the
//! repository, and go through the same checks.
//!
//! What each bundled provider's terms allow, and where they were read, is
//! in `docs/map.md`.

use crate::tile_math::{MAX_ZOOM, TileId};
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

/// The bundled provider files (file name, text). A test checks that every
/// file in `map-providers/` is listed here.
pub const BUNDLED: &[(&str, &str)] = &[
    (
        "osm-standard.toml",
        include_str!("../../map-providers/osm-standard.toml"),
    ),
    (
        "opentopomap.toml",
        include_str!("../../map-providers/opentopomap.toml"),
    ),
    (
        "usgs-imagery.toml",
        include_str!("../../map-providers/usgs-imagery.toml"),
    ),
    (
        "aws-terrain-terrarium.toml",
        include_str!("../../map-providers/aws-terrain-terrarium.toml"),
    ),
];

/// Most tiles one offline download may hold, whatever the provider allows
/// (about 1 GB of typical raster tiles).
pub const MAX_JOB_TILES: u64 = 50_000;

/// What a provider's tiles hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TileKind {
    /// A picture to draw (street map, topographic map, aerial imagery).
    Image,
    /// Terrain heights, encoded in the pixels (never drawn; read by
    /// `terrain.rs`, `docs/map.md` "Terrain elevation").
    Elevation,
}

/// How a tile is encoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TileFormat {
    /// PNG.
    #[serde(rename = "png")]
    Png,
    /// JPEG.
    #[serde(rename = "jpeg")]
    Jpeg,
    /// WebP.
    #[serde(rename = "webp")]
    Webp,
    /// Elevation in an RGB PNG, Terrarium encoding:
    /// `h = R * 256 + G + B / 256 - 32768` metres.
    #[serde(rename = "terrarium-png")]
    TerrariumPng,
    /// Elevation in an RGB PNG, Mapbox Terrain-RGB encoding:
    /// `h = -10000 + (R * 65536 + G * 256 + B) * 0.1` metres.
    #[serde(rename = "mapbox-rgb-png")]
    MapboxRgbPng,
}

impl TileFormat {
    /// File extension in the cache.
    pub fn ext(self) -> &'static str {
        match self {
            Self::Png | Self::TerrariumPng | Self::MapboxRgbPng => "png",
            Self::Jpeg => "jpg",
            Self::Webp => "webp",
        }
    }

    /// MIME type served to the map view.
    pub fn mime(self) -> &'static str {
        match self {
            Self::Png | Self::TerrariumPng | Self::MapboxRgbPng => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Webp => "image/webp",
        }
    }

    /// What tiles in this format hold.
    pub fn kind(self) -> TileKind {
        match self {
            Self::Png | Self::Jpeg | Self::Webp => TileKind::Image,
            Self::TerrariumPng | Self::MapboxRgbPng => TileKind::Elevation,
        }
    }

    /// The format of a cache file extension.
    pub fn from_ext(ext: &str) -> Option<Self> {
        match ext {
            "png" => Some(Self::Png),
            "jpg" => Some(Self::Jpeg),
            "webp" => Some(Self::Webp),
            _ => None,
        }
    }

    /// The format a server's `Content-Type` names (`None`: not a picture
    /// OxiDeck shows, e.g. an HTML error page).
    pub fn from_mime(mime: &str) -> Option<Self> {
        let m = mime
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        match m.as_str() {
            "image/png" => Some(Self::Png),
            "image/jpeg" | "image/jpg" => Some(Self::Jpeg),
            "image/webp" => Some(Self::Webp),
            _ => None,
        }
    }
}

/// Whether the provider's terms let OxiDeck download an area in advance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OfflineMode {
    /// Refused: only the tiles the user is looking at are fetched.
    Forbidden,
    /// Allowed up to `max_tiles` per download.
    Limited,
    /// Allowed (up to [`MAX_JOB_TILES`]).
    Allowed,
}

/// The offline-download rule of a provider.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct OfflinePolicy {
    /// Forbidden, limited or allowed.
    pub mode: OfflineMode,
    /// Most tiles per download (the smaller of the provider's cap and
    /// [`MAX_JOB_TILES`]; 0 when forbidden).
    pub max_tiles: u64,
    /// Tiles per second a download may fetch.
    pub rate_per_s: f32,
    /// Why, in the provider's terms (shown when a download is refused or
    /// capped).
    pub reason: String,
}

/// The vertical error an elevation provider is taken to have when its file
/// states none (and for the user's): SRTM's specified absolute height
/// error, 16 m at 90 % (Farr et al. 2007, "The Shuttle Radar Topography
/// Mission", Rev. Geophys. 45), the global base most elevation tiles are
/// built on.
pub const DEFAULT_VERTICAL_ERROR_M: f32 = 16.0;

/// One tile provider, bundled or the user's.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Provider {
    /// Id: the file name without `.toml`, or `user-...` for the user's.
    pub id: String,
    /// Shown in the layer list.
    pub name: String,
    /// What the tiles hold.
    pub kind: TileKind,
    /// How they are encoded.
    pub format: TileFormat,
    /// URL template; `{z}`, `{x}`, `{y}` (or `{-y}`, rows from the south),
    /// `{s}` (one of `subdomains`), `{key}`. Not sent to the map view.
    #[serde(skip)]
    pub url: String,
    /// Values `{s}` takes.
    #[serde(skip)]
    pub subdomains: Vec<String>,
    /// Shallowest zoom served.
    pub min_zoom: u8,
    /// Deepest zoom served.
    pub max_zoom: u8,
    /// Tile edge, pixels.
    pub tile_size: u16,
    /// Elevation: the zoom heights are read at (the deepest zoom for an
    /// image provider).
    pub sample_zoom: u8,
    /// Elevation: the stated vertical error of one height, m (90 %); twice
    /// it (home and the point) is the clearance check's caution band.
    pub vertical_error_m: f32,
    /// Attribution shown on the map, always.
    pub attribution: String,
    /// Where the attribution links to.
    pub attribution_url: String,
    /// Where the provider covers (shown in the layer list).
    pub coverage: String,
    /// The URL needs a key (`{key}`).
    pub needs_key: bool,
    /// A key is set (the key itself never leaves the back end).
    pub has_key: bool,
    /// The key, from the user's configuration.
    #[serde(skip)]
    pub key: Option<String>,
    /// Most parallel requests while the user looks at the map.
    pub max_connections: u8,
    /// Offline-download rule.
    pub offline: OfflinePolicy,
    /// The usage policy that was read for a bundled provider.
    pub policy_url: String,
    /// When it was read (YYYY-MM-DD).
    pub policy_checked: String,
    /// Added by the user.
    pub user: bool,
}

/// A provider file as written.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFile {
    name: String,
    kind: TileKind,
    format: TileFormat,
    url: String,
    #[serde(default)]
    subdomains: Vec<String>,
    min_zoom: u8,
    max_zoom: u8,
    tile_size: u16,
    #[serde(default)]
    sample_zoom: Option<u8>,
    #[serde(default)]
    vertical_error_m: Option<f32>,
    attribution: String,
    attribution_url: String,
    coverage: String,
    max_connections: u8,
    offline: RawOffline,
    policy: RawPolicy,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawOffline {
    mode: OfflineMode,
    #[serde(default)]
    max_tiles: Option<u64>,
    rate_per_s: f32,
    reason: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawPolicy {
    url: String,
    checked: String,
}

/// Is `id` a usable provider id (lower-case letters, digits, `-`)?
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 48
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Checks a URL template: http(s), the three tile placeholders, no
/// placeholder OxiDeck does not know, `{s}` only with subdomains.
fn check_url(url: &str, subdomains: &[String]) -> Result<(), String> {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err("the URL must start with https:// (or http://)".into());
    }
    if url.chars().any(char::is_whitespace) {
        return Err("the URL must not contain spaces".into());
    }
    let mut rest = url;
    let mut seen = Vec::new();
    while let Some(open) = rest.find('{') {
        let after = &rest[open + 1..];
        let close = after.find('}').ok_or("an unclosed { in the URL")?;
        let name = &after[..close];
        if !["z", "x", "y", "-y", "s", "key"].contains(&name) {
            return Err(format!("unknown placeholder {{{name}}} in the URL"));
        }
        seen.push(name.to_string());
        rest = &after[close + 1..];
    }
    let has = |n: &str| seen.iter().any(|s| s == n);
    if !has("z") || !has("x") || !(has("y") || has("-y")) {
        return Err("the URL needs {z}, {x} and {y} (or {-y})".into());
    }
    if has("s") && subdomains.is_empty() {
        return Err("the URL uses {s} but no subdomains are given".into());
    }
    Ok(())
}

/// Checks a zoom range and tile size.
fn check_zoom(min_zoom: u8, max_zoom: u8, tile_size: u16) -> Result<(), String> {
    if min_zoom > max_zoom || max_zoom > MAX_ZOOM {
        return Err(format!(
            "zoom range {min_zoom}..{max_zoom}: needs min <= max <= {MAX_ZOOM}"
        ));
    }
    if tile_size != 256 && tile_size != 512 {
        return Err(format!("tile size {tile_size}: 256 or 512"));
    }
    Ok(())
}

impl Provider {
    /// Parses a bundled provider file; the id is the file name without
    /// `.toml`. Errors name the file.
    ///
    /// # Errors
    /// Text that is not valid TOML, an unknown or missing field, or a value
    /// the checks refuse.
    pub fn parse(file: &str, text: &str) -> Result<Self, String> {
        let id = file.strip_suffix(".toml").unwrap_or(file);
        let fail = |e: String| format!("{file}: {e}");
        if !valid_id(id) || id.starts_with("user-") {
            return Err(fail(
                "the file name must be lower-case letters, digits and -, not user-...".into(),
            ));
        }
        let r: RawFile = toml::from_str(text).map_err(|e| fail(e.to_string()))?;
        check_url(&r.url, &r.subdomains).map_err(fail)?;
        check_zoom(r.min_zoom, r.max_zoom, r.tile_size).map_err(fail)?;
        if r.format.kind() != r.kind {
            return Err(fail(format!(
                "format {:?} does not hold kind {:?} tiles",
                r.format, r.kind
            )));
        }
        let sample_zoom = match (r.kind, r.sample_zoom) {
            (TileKind::Image, None) => r.max_zoom,
            (TileKind::Image, Some(_)) => {
                return Err(fail("sample_zoom is for elevation providers".into()));
            }
            (TileKind::Elevation, Some(z)) if (r.min_zoom..=r.max_zoom).contains(&z) => z,
            (TileKind::Elevation, _) => {
                return Err(fail(
                    "an elevation provider needs sample_zoom within its zoom range".into(),
                ));
            }
        };
        let vertical_error_m = match (r.kind, r.vertical_error_m) {
            (TileKind::Image, None) => 0.0,
            (TileKind::Image, Some(_)) => {
                return Err(fail("vertical_error_m is for elevation providers".into()));
            }
            (TileKind::Elevation, None) => DEFAULT_VERTICAL_ERROR_M,
            (TileKind::Elevation, Some(e)) if e.is_finite() && (0.0..=500.0).contains(&e) => e,
            (TileKind::Elevation, Some(_)) => {
                return Err(fail("vertical_error_m: 0..500 m".into()));
            }
        };
        if r.name.trim().is_empty() || r.attribution.trim().is_empty() {
            return Err(fail("name and attribution must not be empty".into()));
        }
        if r.max_connections == 0 || r.max_connections > 6 {
            return Err(fail("max_connections: 1..6".into()));
        }
        if !(r.offline.rate_per_s > 0.0 && r.offline.rate_per_s <= 20.0) {
            return Err(fail("offline.rate_per_s: above 0, at most 20".into()));
        }
        if r.offline.reason.trim().is_empty() || r.policy.url.trim().is_empty() {
            return Err(fail(
                "offline.reason and policy.url must not be empty".into(),
            ));
        }
        let max_tiles = match (r.offline.mode, r.offline.max_tiles) {
            (OfflineMode::Forbidden, _) => 0,
            (OfflineMode::Limited, Some(n)) if n > 0 => n.min(MAX_JOB_TILES),
            (OfflineMode::Limited, _) => {
                return Err(fail("offline.mode \"limited\" needs max_tiles > 0".into()));
            }
            (OfflineMode::Allowed, n) => n.unwrap_or(MAX_JOB_TILES).min(MAX_JOB_TILES),
        };
        let needs_key = r.url.contains("{key}");
        Ok(Self {
            id: id.to_string(),
            name: r.name,
            kind: r.kind,
            format: r.format,
            url: r.url,
            subdomains: r.subdomains,
            min_zoom: r.min_zoom,
            max_zoom: r.max_zoom,
            tile_size: r.tile_size,
            sample_zoom,
            vertical_error_m,
            attribution: r.attribution,
            attribution_url: r.attribution_url,
            coverage: r.coverage,
            needs_key,
            has_key: false,
            key: None,
            max_connections: r.max_connections,
            offline: OfflinePolicy {
                mode: r.offline.mode,
                max_tiles,
                rate_per_s: r.offline.rate_per_s,
                reason: r.offline.reason,
            },
            policy_url: r.policy.url,
            policy_checked: r.policy.checked,
            user: false,
        })
    }

    /// The URL of a tile (`None` for a zoom the provider does not serve,
    /// or a key the URL needs and the user has not set).
    pub fn tile_url(&self, t: TileId) -> Option<String> {
        if t.z < self.min_zoom || t.z > self.max_zoom {
            return None;
        }
        let key = match (&self.key, self.needs_key) {
            (Some(k), true) if !k.is_empty() => k.as_str(),
            (_, true) => return None,
            (_, false) => "",
        };
        let sub = if self.subdomains.is_empty() {
            ""
        } else {
            let i = (u64::from(t.x) + u64::from(t.y)) % self.subdomains.len() as u64;
            #[allow(clippy::cast_possible_truncation, reason = "below the list length")]
            self.subdomains[i as usize].as_str()
        };
        Some(
            self.url
                .replace("{z}", &t.z.to_string())
                .replace("{x}", &t.x.to_string())
                .replace("{-y}", &t.y_tms().to_string())
                .replace("{y}", &t.y.to_string())
                .replace("{s}", sub)
                .replace("{key}", key),
        )
    }
}

/// A provider the user added in SETTINGS (stored in the user's
/// configuration, `map.json`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UserProvider {
    /// `user-` and letters, digits, `-`.
    pub id: String,
    /// Shown in the layer list.
    pub name: String,
    /// URL template (as [`Provider::url`]).
    pub url: String,
    /// Values for `{s}`.
    #[serde(default)]
    pub subdomains: Vec<String>,
    /// Shallowest zoom.
    pub min_zoom: u8,
    /// Deepest zoom.
    pub max_zoom: u8,
    /// 256 or 512.
    #[serde(default = "default_tile_size")]
    pub tile_size: u16,
    /// Encoding: an image format, or an elevation encoding (which makes it
    /// an elevation provider, read at its deepest zoom).
    #[serde(default = "default_format")]
    pub format: TileFormat,
    /// Shown on the map, always.
    pub attribution: String,
    /// Where it links to (may be empty).
    #[serde(default)]
    pub attribution_url: String,
    /// The key for `{key}`, if the URL has one.
    #[serde(default)]
    pub key: Option<String>,
    /// The user states that the provider's terms allow downloading areas
    /// in advance.
    #[serde(default)]
    pub offline_allowed: bool,
}

fn default_tile_size() -> u16 {
    256
}

fn default_format() -> TileFormat {
    TileFormat::Png
}

impl UserProvider {
    /// The provider it describes, after the same checks a bundled file
    /// goes through.
    ///
    /// # Errors
    /// An id that is not `user-...`, a URL, zoom range or attribution the
    /// checks refuse, or a URL with `{key}` and no key.
    pub fn to_provider(&self) -> Result<Provider, String> {
        let rest = self.id.strip_prefix("user-").unwrap_or("");
        if rest.is_empty() || !valid_id(&self.id) {
            return Err("id must be user- followed by lower-case letters, digits and -".into());
        }
        if self.name.trim().is_empty() {
            return Err("a name is needed".into());
        }
        if self.attribution.trim().is_empty() {
            return Err("an attribution is needed: it is shown on the map".into());
        }
        let subdomains: Vec<String> = self
            .subdomains
            .iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        check_url(&self.url, &subdomains)?;
        check_zoom(self.min_zoom, self.max_zoom, self.tile_size)?;
        let needs_key = self.url.contains("{key}");
        let key = self.key.clone().filter(|k| !k.trim().is_empty());
        if needs_key && key.is_none() {
            return Err("the URL has {key}: enter the key".into());
        }
        let (mode, max_tiles, reason) = if self.offline_allowed {
            (
                OfflineMode::Allowed,
                MAX_JOB_TILES,
                "allowed by the user (their provider's terms)".to_string(),
            )
        } else {
            (
                OfflineMode::Forbidden,
                0,
                "not marked as allowed: tick \"terms allow offline download\" in the provider's settings if they do".to_string(),
            )
        };
        Ok(Provider {
            id: self.id.clone(),
            name: self.name.trim().to_string(),
            kind: self.format.kind(),
            format: self.format,
            url: self.url.clone(),
            subdomains,
            min_zoom: self.min_zoom,
            max_zoom: self.max_zoom,
            tile_size: self.tile_size,
            sample_zoom: self.max_zoom,
            vertical_error_m: if self.format.kind() == TileKind::Elevation {
                DEFAULT_VERTICAL_ERROR_M
            } else {
                0.0
            },
            attribution: self.attribution.trim().to_string(),
            attribution_url: self.attribution_url.trim().to_string(),
            coverage: "user-defined".into(),
            needs_key,
            has_key: key.is_some(),
            key,
            max_connections: 2,
            offline: OfflinePolicy {
                mode,
                max_tiles,
                rate_per_s: 4.0,
                reason,
            },
            policy_url: String::new(),
            policy_checked: String::new(),
            user: true,
        })
    }
}

/// Parses a list of (file name, text) pairs; the first error wins.
///
/// # Errors
/// The first file that does not parse, or two providers with one id.
pub fn parse_all(files: &[(&str, &str)]) -> Result<Vec<Provider>, String> {
    let mut out: Vec<Provider> = Vec::new();
    for (file, text) in files {
        let p = Provider::parse(file, text)?;
        if out.iter().any(|o| o.id == p.id) {
            return Err(format!("{file}: duplicate provider id {}", p.id));
        }
        out.push(p);
    }
    Ok(out)
}

/// The bundled providers. A bundled file that does not parse is left out
/// (a test makes sure none is).
pub fn bundled() -> &'static [Provider] {
    static ALL: OnceLock<Vec<Provider>> = OnceLock::new();
    ALL.get_or_init(|| parse_all(BUNDLED).unwrap_or_default())
}

// SPDX-License-Identifier: GPL-3.0-or-later
//! The map's back end: providers (bundled and the user's), the map
//! settings, the tile cache, fetching tiles over HTTPS and the offline
//! download thread.
//!
//! The map view never talks to a tile server: it asks for
//! `tile://localhost/<provider>/<z>/<x>/<y>` (on Windows
//! `http://tile.localhost/...`), `lib.rs` hands the request to
//! [`MapService::serve`], which answers from the cache, or fetches, stores
//! and answers. Without the network (or with "Use the network" off) the map
//! works from the cache alone; an expired tile is still shown.
//!
//! Every request carries OxiDeck's own `User-Agent` (name, version and the
//! project page; nothing about the user), as the OpenStreetMap tile policy
//! asks; no `Cache-Control: no-cache` is sent, and an expired tile is asked
//! for with `If-Modified-Since`.

use crate::map_provider::{self, Provider, TileFormat, TileKind, UserProvider};
use crate::tile_cache::{CacheStats, OfflineArea, TileCache};
use crate::tile_download::{self, Job, JobState, JobStatus, Outcome, Plan};
use crate::tile_math::{Bbox, TileId};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// `User-Agent` of every tile request: the application, its version and
/// where it comes from (no personal data).
pub const USER_AGENT: &str = concat!(
    "OxiDeck/",
    env!("CARGO_PKG_VERSION"),
    " (ground station; +https://github.com/abcmakine/oxideck)"
);

/// Largest tile accepted from a server.
const MAX_TILE_BYTES: u64 = 4 << 20;

/// After a connection failure the network is not tried again for this
/// long (the map stays quick in the field without internet).
const NET_BACKOFF: Duration = Duration::from_secs(20);

/// Lock that carries on after a panic elsewhere (display data only).
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Seconds since the Unix epoch now.
fn now_s() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// An HTTP date (RFC 9110 IMF-fixdate) for `If-Modified-Since`.
pub fn http_date(secs: u64) -> String {
    const DAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let days = secs / 86_400;
    let rem = secs % 86_400;
    // Civil date from days since 1970-01-01 (proleptic Gregorian).
    #[allow(clippy::cast_possible_wrap, reason = "dates of this era")]
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "0..12 and 0..7"
    )]
    let (m, wd) = ((month - 1) as usize, (days % 7) as usize);
    format!(
        "{}, {day:02} {} {year} {:02}:{:02}:{:02} GMT",
        DAYS[wd],
        MONTHS[m],
        rem / 3600,
        rem / 60 % 60,
        rem % 60
    )
}

/// Map settings, stored in the user's configuration (`map.json`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MapSettings {
    /// Size limit of the cache outside offline areas, MB.
    #[serde(default = "default_limit")]
    pub cache_limit_mb: u32,
    /// A tile older than this is fetched again when the network is there,
    /// days (at least 7: the OpenStreetMap policy's floor for a cache that
    /// does not read the server's headers).
    #[serde(default = "default_expiry")]
    pub expiry_days: u32,
    /// Fetch tiles from the network (off: the cache only).
    #[serde(default = "default_true")]
    pub use_network: bool,
    /// The user's own providers.
    #[serde(default)]
    pub user_providers: Vec<UserProvider>,
    /// The elevation provider terrain heights come from: an id, empty for
    /// the first one available, `off` for none.
    #[serde(default)]
    pub terrain_provider: String,
    /// Height above ground the mission profile warns below, m.
    #[serde(default = "default_clearance")]
    pub clearance_m: f32,
}

fn default_clearance() -> f32 {
    30.0
}

/// Allowed clearance, m.
pub const CLEARANCE_M_RANGE: (f32, f32) = (0.0, 1000.0);

fn default_limit() -> u32 {
    500
}
fn default_expiry() -> u32 {
    30
}
fn default_true() -> bool {
    true
}

/// Allowed values (SETTINGS shows them).
pub const LIMIT_MB_RANGE: (u32, u32) = (50, 20_000);
/// Allowed expiry, days.
pub const EXPIRY_DAYS_RANGE: (u32, u32) = (7, 365);

impl Default for MapSettings {
    fn default() -> Self {
        Self {
            cache_limit_mb: default_limit(),
            expiry_days: default_expiry(),
            use_network: true,
            user_providers: Vec::new(),
            terrain_provider: String::new(),
            clearance_m: default_clearance(),
        }
    }
}

impl MapSettings {
    /// Brings values written by hand back into range; drops user providers
    /// that no longer pass the checks.
    pub fn sanitized(mut self) -> Self {
        self.cache_limit_mb = self
            .cache_limit_mb
            .clamp(LIMIT_MB_RANGE.0, LIMIT_MB_RANGE.1);
        self.expiry_days = self
            .expiry_days
            .clamp(EXPIRY_DAYS_RANGE.0, EXPIRY_DAYS_RANGE.1);
        self.user_providers.retain(|u| u.to_provider().is_ok());
        self.clearance_m = if self.clearance_m.is_finite() {
            self.clearance_m
                .clamp(CLEARANCE_M_RANGE.0, CLEARANCE_M_RANGE.1)
        } else {
            default_clearance()
        };
        if self.terrain_provider != "off" && !map_provider::valid_id(&self.terrain_provider) {
            self.terrain_provider.clear();
        }
        self
    }
}

/// A user provider as the page sees it: the key is never sent back.
#[derive(Debug, Clone, Serialize)]
pub struct UserProviderView {
    /// The definition, without its key.
    #[serde(flatten)]
    pub def: UserProvider,
    /// A key is stored.
    pub has_key: bool,
}

/// The settings as the page sees them.
#[derive(Debug, Clone, Serialize)]
pub struct SettingsView {
    /// Cache size limit, MB.
    pub cache_limit_mb: u32,
    /// Expiry, days.
    pub expiry_days: u32,
    /// Fetch from the network.
    pub use_network: bool,
    /// The user's providers.
    pub user_providers: Vec<UserProviderView>,
    /// Limit range, MB.
    pub limit_mb_range: (u32, u32),
    /// Expiry range, days.
    pub expiry_days_range: (u32, u32),
    /// Where the cache is.
    pub cache_dir: String,
    /// The chosen elevation provider (`""`: the first one, `off`: none).
    pub terrain_provider: String,
    /// The elevation provider in use (`None`: off or none available).
    pub terrain_active: Option<String>,
    /// Mission clearance, m.
    pub clearance_m: f32,
    /// Clearance range, m.
    pub clearance_m_range: (f32, f32),
}

/// Where a served tile came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// Fresh in the cache.
    Cache,
    /// Expired in the cache, the network not reachable or not used.
    Stale,
    /// Fetched (or confirmed) just now.
    Network,
}

/// A tile for the map view.
#[derive(Debug, Clone)]
pub struct Served {
    /// HTTP status for the view (200 or 404).
    pub status: u16,
    /// MIME type.
    pub mime: &'static str,
    /// The picture (empty unless 200).
    pub body: Vec<u8>,
    /// Where it came from, for the `X-Tile-Origin` header.
    pub origin: Option<Origin>,
}

impl Served {
    fn none() -> Self {
        Self {
            status: 404,
            mime: "text/plain",
            body: Vec::new(),
            origin: None,
        }
    }
    fn tile(body: Vec<u8>, ext: &str, origin: Origin) -> Self {
        Self {
            status: 200,
            mime: TileFormat::from_ext(ext).map_or("application/octet-stream", TileFormat::mime),
            body,
            origin: Some(origin),
        }
    }
}

/// What a server answered.
enum Fetched {
    Body(Vec<u8>, TileFormat),
    NotModified,
}

/// Parses `<provider>/<z>/<x>/<y>` (leading `/`, an extension on `y` and
/// `%2F` for `/` are accepted).
pub fn parse_tile_path(path: &str) -> Option<(String, TileId)> {
    let p = path.replace("%2F", "/").replace("%2f", "/");
    let parts: Vec<&str> = p.trim_matches('/').split('/').collect();
    let [provider, z, x, y] = parts.as_slice() else {
        return None;
    };
    let y = y.split('.').next()?;
    if !map_provider::valid_id(provider) {
        return None;
    }
    let t = TileId::new(z.parse().ok()?, x.parse().ok()?, y.parse().ok()?)?;
    Some(((*provider).to_string(), t))
}

/// Per-provider connection count, so a provider never gets more parallel
/// requests than its definition allows.
#[derive(Default)]
struct Permits {
    busy: Mutex<HashMap<String, u8>>,
    freed: Condvar,
}

struct Permit<'a> {
    permits: &'a Permits,
    id: String,
}

impl Permits {
    fn take(&self, id: &str, max: u8) -> Permit<'_> {
        let mut busy = lock(&self.busy);
        while busy.get(id).copied().unwrap_or(0) >= max.max(1) {
            busy = self.freed.wait(busy).unwrap_or_else(|e| e.into_inner());
        }
        *busy.entry(id.to_string()).or_insert(0) += 1;
        Permit {
            permits: self,
            id: id.to_string(),
        }
    }
}

impl Drop for Permit<'_> {
    fn drop(&mut self) {
        let mut busy = lock(&self.permits.busy);
        if let Some(n) = busy.get_mut(&self.id) {
            *n = n.saturating_sub(1);
        }
        self.permits.freed.notify_all();
    }
}

struct Inner {
    cache_dir: PathBuf,
    config_path: PathBuf,
    cache: Mutex<TileCache>,
    settings: Mutex<MapSettings>,
    agent: ureq::Agent,
    permits: Permits,
    net_down_until: Mutex<Option<Instant>>,
    job: Mutex<Option<Job>>,
    last_status: Mutex<JobStatus>,
}

/// The map back end; cheap to clone (shared).
#[derive(Clone)]
pub struct MapService(Arc<Inner>);

impl MapService {
    /// Opens the cache in `cache_dir` and the settings in `config_path`
    /// (missing or damaged settings: defaults).
    ///
    /// # Errors
    /// The cache folder cannot be created.
    pub fn open(cache_dir: &Path, config_path: &Path) -> Result<Self, String> {
        let cache = TileCache::open(cache_dir)
            .map_err(|e| format!("map cache {}: {e}", cache_dir.display()))?;
        let settings: MapSettings = std::fs::read_to_string(config_path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        let tls = ureq::tls::TlsConfig::builder()
            .provider(ureq::tls::TlsProvider::NativeTls)
            .root_certs(ureq::tls::RootCerts::PlatformVerifier)
            .build();
        let config = ureq::Agent::config_builder()
            .user_agent(USER_AGENT)
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(15)))
            .max_redirects(3)
            .tls_config(tls)
            .build();
        Ok(Self(Arc::new(Inner {
            cache_dir: cache_dir.to_path_buf(),
            config_path: config_path.to_path_buf(),
            cache: Mutex::new(cache),
            settings: Mutex::new(settings.sanitized()),
            agent: ureq::Agent::new_with_config(config),
            permits: Permits::default(),
            net_down_until: Mutex::new(None),
            job: Mutex::new(None),
            last_status: Mutex::new(JobStatus::idle()),
        })))
    }

    /// Bundled providers, then the user's.
    pub fn providers(&self) -> Vec<Provider> {
        let mut all = map_provider::bundled().to_vec();
        let s = lock(&self.0.settings);
        all.extend(s.user_providers.iter().filter_map(|u| u.to_provider().ok()));
        all
    }

    fn provider(&self, id: &str) -> Option<Provider> {
        self.providers().into_iter().find(|p| p.id == id)
    }

    /// The settings for the page.
    pub fn settings(&self) -> SettingsView {
        let s = lock(&self.0.settings).clone();
        SettingsView {
            cache_limit_mb: s.cache_limit_mb,
            expiry_days: s.expiry_days,
            use_network: s.use_network,
            user_providers: s
                .user_providers
                .into_iter()
                .map(|mut def| {
                    let has_key = def.key.as_ref().is_some_and(|k| !k.is_empty());
                    def.key = None;
                    UserProviderView { def, has_key }
                })
                .collect(),
            limit_mb_range: LIMIT_MB_RANGE,
            expiry_days_range: EXPIRY_DAYS_RANGE,
            cache_dir: self.0.cache_dir.display().to_string(),
            terrain_provider: s.terrain_provider.clone(),
            terrain_active: self.terrain_provider().map(|p| p.id),
            clearance_m: s.clearance_m,
            clearance_m_range: CLEARANCE_M_RANGE,
        }
    }

    /// The elevation provider terrain heights come from: the chosen one,
    /// else the first available (bundled first); `None` when the user
    /// turned terrain off or there is none.
    pub fn terrain_provider(&self) -> Option<Provider> {
        let chosen = lock(&self.0.settings).terrain_provider.clone();
        if chosen == "off" {
            return None;
        }
        let all: Vec<Provider> = self
            .providers()
            .into_iter()
            .filter(|p| p.kind == TileKind::Elevation)
            .collect();
        all.iter()
            .find(|p| p.id == chosen)
            .or_else(|| all.first())
            .cloned()
    }

    /// Chooses the elevation provider (`""`: the first, `off`: none) and
    /// the mission clearance, and stores them.
    ///
    /// # Errors
    /// An unknown provider, or the settings cannot be written.
    pub fn set_terrain(&self, provider: &str, clearance_m: f32) -> Result<(), String> {
        let known = provider.is_empty()
            || provider == "off"
            || self
                .providers()
                .iter()
                .any(|p| p.id == provider && p.kind == TileKind::Elevation);
        if !known {
            return Err(format!("no elevation provider {provider}"));
        }
        let s = {
            let mut s = lock(&self.0.settings);
            s.terrain_provider = provider.to_string();
            s.clearance_m = clearance_m;
            *s = s.clone().sanitized();
            s.clone()
        };
        self.save_settings(&s)
    }

    /// A tile's bytes for the back end itself (elevation tiles): from the
    /// cache (expired too), or, with `fetch`, the way the map gets a tile
    /// (fresh from the cache, else fetched and stored, within the
    /// provider's connection limit; an expired tile when offline).
    ///
    /// # Errors
    /// Not cached and not fetched, with the reason.
    pub fn tile_bytes(&self, p: &Provider, t: TileId, fetch: bool) -> Result<Vec<u8>, String> {
        if !fetch {
            let c = lock(&self.0.cache).get(&p.id, t, now_s(), u64::MAX);
            return c.map(|c| c.data).ok_or_else(|| "not in the cache".into());
        }
        match self.obtain(p, t, false)? {
            Some(s) => Ok(s.body),
            None => Err("not in the cache".into()),
        }
    }

    fn save_settings(&self, s: &MapSettings) -> Result<(), String> {
        if let Some(dir) = self.0.config_path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let text = serde_json::to_string_pretty(s).map_err(|e| e.to_string())?;
        std::fs::write(&self.0.config_path, text)
            .map_err(|e| format!("{}: {e}", self.0.config_path.display()))
    }

    /// Changes the cache limit, expiry and network use (values are brought
    /// into range) and stores them; evicts at once if the limit shrank.
    ///
    /// # Errors
    /// The settings file cannot be written.
    pub fn set_options(
        &self,
        cache_limit_mb: u32,
        expiry_days: u32,
        use_network: bool,
    ) -> Result<(), String> {
        let s = {
            let mut s = lock(&self.0.settings);
            s.cache_limit_mb = cache_limit_mb;
            s.expiry_days = expiry_days;
            s.use_network = use_network;
            *s = s.clone().sanitized();
            s.clone()
        };
        self.save_settings(&s)?;
        lock(&self.0.cache).evict(u64::from(s.cache_limit_mb) << 20);
        Ok(())
    }

    /// Adds or replaces a user provider. `key: None` keeps the key stored
    /// for that id; `Some("")` removes it.
    ///
    /// # Errors
    /// The definition does not pass the checks, or cannot be stored.
    pub fn save_user_provider(&self, mut def: UserProvider) -> Result<(), String> {
        let s = {
            let mut s = lock(&self.0.settings);
            if def.key.is_none() {
                def.key = s
                    .user_providers
                    .iter()
                    .find(|u| u.id == def.id)
                    .and_then(|u| u.key.clone());
            }
            def.to_provider()?;
            match s.user_providers.iter_mut().find(|u| u.id == def.id) {
                Some(u) => *u = def,
                None => s.user_providers.push(def),
            }
            s.clone()
        };
        self.save_settings(&s)
    }

    /// Removes a user provider (its cached tiles go with the next eviction
    /// or a cache clear).
    ///
    /// # Errors
    /// No such provider, or the settings cannot be stored.
    pub fn delete_user_provider(&self, id: &str) -> Result<(), String> {
        let s = {
            let mut s = lock(&self.0.settings);
            let n = s.user_providers.len();
            s.user_providers.retain(|u| u.id != id);
            if s.user_providers.len() == n {
                return Err(format!("no user provider {id}"));
            }
            s.clone()
        };
        self.save_settings(&s)
    }

    /// Cache totals.
    pub fn cache_stats(&self) -> CacheStats {
        lock(&self.0.cache).stats()
    }

    /// Deletes the cache outside offline areas (`all`: everything).
    pub fn clear_cache(&self, all: bool) -> usize {
        lock(&self.0.cache).clear(all)
    }

    /// The offline areas.
    pub fn areas(&self) -> Vec<OfflineArea> {
        lock(&self.0.cache).areas().to_vec()
    }

    /// Forgets an offline area.
    ///
    /// # Errors
    /// No such area, or the list cannot be stored.
    pub fn delete_area(&self, id: u64) -> Result<(), String> {
        let mut c = lock(&self.0.cache);
        c.remove_area(id).map_err(|e| e.to_string())?;
        let limit = u64::from(lock(&self.0.settings).cache_limit_mb) << 20;
        c.evict(limit);
        Ok(())
    }

    fn network_on(&self) -> bool {
        lock(&self.0.settings).use_network
            && lock(&self.0.net_down_until).is_none_or(|t| Instant::now() >= t)
    }

    /// One HTTP request.
    fn fetch(&self, p: &Provider, url: &str, since_s: Option<u64>) -> Result<Fetched, String> {
        let _permit = self.0.permits.take(&p.id, p.max_connections);
        let mut req = self.0.agent.get(url);
        if let Some(s) = since_s {
            req = req.header("If-Modified-Since", http_date(s));
        }
        let resp = req.call().map_err(|e| {
            *lock(&self.0.net_down_until) = Some(Instant::now() + NET_BACKOFF);
            format!("{}: {e}", p.name)
        })?;
        let status = resp.status().as_u16();
        if status == 304 {
            return Ok(Fetched::NotModified);
        }
        if status != 200 {
            return Err(format!("{}: HTTP {status}", p.name));
        }
        let mime = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        let format = TileFormat::from_mime(&mime)
            .ok_or_else(|| format!("{}: not a picture ({mime})", p.name))?;
        let body = resp
            .into_body()
            .with_config()
            .limit(MAX_TILE_BYTES)
            .read_to_vec()
            .map_err(|e| format!("{}: {e}", p.name))?;
        Ok(Fetched::Body(body, format))
    }

    /// A tile from the cache or the network, stored on the way. `Ok(None)`:
    /// fresh in the cache and `skip_fresh` (the download does not need it).
    fn obtain(&self, p: &Provider, t: TileId, skip_fresh: bool) -> Result<Option<Served>, String> {
        let (max_age, limit) = {
            let s = lock(&self.0.settings);
            (
                u64::from(s.expiry_days) * 86_400,
                u64::from(s.cache_limit_mb) << 20,
            )
        };
        let now = now_s();
        let cached = lock(&self.0.cache).get(&p.id, t, now, max_age);
        if let Some(c) = &cached
            && !c.stale
        {
            if skip_fresh {
                return Ok(None);
            }
            return Ok(Some(Served::tile(c.data.clone(), &c.ext, Origin::Cache)));
        }
        let stale = |why: String| match &cached {
            Some(c) => Ok(Some(Served::tile(c.data.clone(), &c.ext, Origin::Stale))),
            None => Err(why),
        };
        if !self.network_on() {
            return stale("offline: not in the cache".into());
        }
        let Some(url) = p.tile_url(t) else {
            return stale(format!("{}: no URL for this tile (zoom or key)", p.name));
        };
        match self.fetch(p, &url, cached.as_ref().map(|c| c.fetched_s)) {
            Ok(Fetched::Body(body, format)) => {
                let mut cache = lock(&self.0.cache);
                cache
                    .put(&p.id, t, format.ext(), &body, now)
                    .map_err(|e| format!("map cache: {e}"))?;
                cache.evict(limit);
                Ok(Some(Served::tile(body, format.ext(), Origin::Network)))
            }
            Ok(Fetched::NotModified) => {
                lock(&self.0.cache).touch(&p.id, t, now);
                match cached {
                    Some(c) => Ok(Some(Served::tile(c.data, &c.ext, Origin::Network))),
                    None => Err(format!("{}: 304 for a tile not in the cache", p.name)),
                }
            }
            Err(e) => stale(e),
        }
    }

    /// Answers the map view's request for `<provider>/<z>/<x>/<y>`.
    pub fn serve(&self, path: &str) -> Served {
        let Some((id, t)) = parse_tile_path(path) else {
            return Served::none();
        };
        let Some(p) = self.provider(&id) else {
            return Served::none();
        };
        match self.obtain(&p, t, false) {
            Ok(Some(s)) => s,
            _ => Served::none(),
        }
    }

    /// What downloading `bbox` over a zoom range from `provider` would do.
    ///
    /// # Errors
    /// Unknown provider.
    pub fn plan(
        &self,
        provider: &str,
        bbox: Bbox,
        min_zoom: u8,
        max_zoom: u8,
    ) -> Result<Plan, String> {
        let p = self
            .provider(provider)
            .ok_or_else(|| format!("unknown provider {provider}"))?;
        let avg = lock(&self.0.cache).average_bytes(provider);
        Ok(tile_download::plan(&p, bbox, min_zoom, max_zoom, avg))
    }

    /// Starts downloading an area on its own thread. The area is recorded
    /// at once (so the size limit never evicts what it fetches) and
    /// forgotten again if the download is cancelled or fails.
    ///
    /// # Errors
    /// Another download runs, the network is off, or the plan refuses.
    pub fn start_download(
        &self,
        provider: &str,
        bbox: Bbox,
        min_zoom: u8,
        max_zoom: u8,
    ) -> Result<Plan, String> {
        self.start_download_with(provider, bbox, min_zoom, max_zoom, None)
            .map(|(p, _)| p)
    }

    /// What downloading the terrain of `bbox` from elevation provider
    /// `terrain` would do: its sample zoom only, through the same planner
    /// and caps as a map area.
    ///
    /// # Errors
    /// Unknown provider, or not an elevation provider.
    pub fn plan_terrain(&self, terrain: &str, bbox: Bbox) -> Result<Plan, String> {
        let p = self
            .provider(terrain)
            .filter(|p| p.kind == TileKind::Elevation)
            .ok_or_else(|| format!("no elevation provider {terrain}"))?;
        self.plan(terrain, bbox, p.sample_zoom, p.sample_zoom)
    }

    /// As [`Self::start_download`], and then, when the map area is done,
    /// the terrain of the same area from elevation provider `terrain` (its
    /// sample zoom) as a second offline area. Both plans must pass, and
    /// together stay within [`map_provider::MAX_JOB_TILES`].
    ///
    /// # Errors
    /// As [`Self::start_download`], or the terrain plan refuses.
    pub fn start_download_with(
        &self,
        provider: &str,
        bbox: Bbox,
        min_zoom: u8,
        max_zoom: u8,
        terrain: Option<&str>,
    ) -> Result<(Plan, Option<Plan>), String> {
        if !lock(&self.0.settings).use_network {
            return Err("\"Use the network\" is off in SETTINGS".into());
        }
        let plan = self.plan(provider, bbox, min_zoom, max_zoom)?;
        let p = self.provider(provider).ok_or("unknown provider")?;
        let second = match terrain {
            Some(t) => {
                let tp = self.plan_terrain(t, bbox)?;
                if !tp.ok {
                    return Err(format!(
                        "terrain: {}",
                        tp.note.clone().unwrap_or_else(|| "not allowed".into())
                    ));
                }
                if plan.tiles.saturating_add(tp.tiles) > map_provider::MAX_JOB_TILES {
                    return Err(format!(
                        "{} map and {} terrain tiles: at most {} per download",
                        plan.tiles,
                        tp.tiles,
                        map_provider::MAX_JOB_TILES
                    ));
                }
                let terrain_p = self.provider(t).ok_or("unknown provider")?;
                Some((tp, terrain_p))
            }
            None => None,
        };
        let mut slot = lock(&self.0.job);
        if slot
            .as_ref()
            .is_some_and(|j| j.status().state == JobState::Running)
        {
            return Err("a download is already running".into());
        }
        let job = Job::new(&plan)
            .ok_or_else(|| plan.note.clone().unwrap_or_else(|| "not allowed".into()))?;
        let area_id = lock(&self.0.cache)
            .add_area(OfflineArea {
                id: 0,
                provider: p.id.clone(),
                bbox: plan.bbox.unwrap_or(bbox),
                min_zoom: plan.min_zoom,
                max_zoom: plan.max_zoom,
                created_s: now_s(),
                tiles: plan.tiles,
            })
            .map_err(|e| format!("map cache: {e}"))?;
        *lock(&self.0.last_status) = job.status().clone();
        *slot = Some(job);
        drop(slot);
        let svc = self.clone();
        let terrain_plan = second.as_ref().map(|(tp, _)| tp.clone());
        std::thread::Builder::new()
            .name("map-download".into())
            .spawn(move || {
                svc.run_download(&p, area_id);
                if let Some((tp, terrain_p)) = second {
                    svc.chain_download(&tp, &terrain_p, bbox);
                }
            })
            .map_err(|e| e.to_string())?;
        Ok((plan, terrain_plan))
    }

    /// Runs a second download (the terrain of the area) after the first
    /// finished; not when it was cancelled or stopped.
    fn chain_download(&self, plan: &Plan, p: &Provider, bbox: Bbox) {
        let first_done = lock(&self.0.job)
            .as_ref()
            .is_some_and(|j| j.status().state == JobState::Done);
        if !first_done {
            return;
        }
        let Some(job) = Job::new(plan) else { return };
        let Ok(area_id) = lock(&self.0.cache).add_area(OfflineArea {
            id: 0,
            provider: p.id.clone(),
            bbox: plan.bbox.unwrap_or(bbox),
            min_zoom: plan.min_zoom,
            max_zoom: plan.max_zoom,
            created_s: now_s(),
            tiles: plan.tiles,
        }) else {
            return;
        };
        *lock(&self.0.last_status) = job.status().clone();
        *lock(&self.0.job) = Some(job);
        self.run_download(p, area_id);
    }

    fn run_download(&self, p: &Provider, area_id: u64) {
        let start = Instant::now();
        let now_us = || u64::try_from(start.elapsed().as_micros()).unwrap_or(u64::MAX);
        loop {
            let (tile, wait) = {
                let mut slot = lock(&self.0.job);
                let Some(job) = slot.as_mut() else { return };
                let t = job.next_tile();
                *lock(&self.0.last_status) = job.status().clone();
                (t, job.wait_us(now_us()))
            };
            let Some(t) = tile else { break };
            let fresh = {
                let max_age = u64::from(lock(&self.0.settings).expiry_days) * 86_400;
                let c = lock(&self.0.cache);
                c.fetched_at(&p.id, t)
                    .is_some_and(|f| now_s().saturating_sub(f) <= max_age)
            };
            let outcome = if fresh {
                Outcome::Skipped
            } else {
                std::thread::sleep(Duration::from_micros(wait));
                // A cancel during the wait stops before the request.
                if lock(&self.0.job)
                    .as_ref()
                    .is_none_or(|j| j.status().state != JobState::Running)
                {
                    break;
                }
                match self.obtain(p, t, true) {
                    Ok(Some(s)) if s.origin == Some(Origin::Network) => {
                        Outcome::Fetched(s.body.len() as u64)
                    }
                    Ok(None) => Outcome::Skipped,
                    Ok(Some(_)) => Outcome::Failed("the network is not reachable".into()),
                    Err(e) => Outcome::Failed(e),
                }
            };
            let mut slot = lock(&self.0.job);
            if let Some(job) = slot.as_mut() {
                job.record(outcome, now_us());
                *lock(&self.0.last_status) = job.status().clone();
            }
        }
        let state = lock(&self.0.job)
            .as_ref()
            .map_or(JobState::Cancelled, |j| j.status().state);
        if state != JobState::Done {
            let _ = lock(&self.0.cache).remove_area(area_id);
        }
    }

    /// Progress of the current or last download.
    pub fn download_status(&self) -> JobStatus {
        lock(&self.0.last_status).clone()
    }

    /// Stops the running download.
    pub fn cancel_download(&self) {
        if let Some(j) = lock(&self.0.job).as_mut() {
            j.cancel();
            *lock(&self.0.last_status) = j.status().clone();
        }
    }
}

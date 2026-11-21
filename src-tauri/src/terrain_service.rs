// SPDX-License-Identifier: GPL-3.0-or-later
//! Terrain heights for the page: the ground under a point (the cursor, the
//! vehicle), the vehicle's height above ground and the ground along the
//! mission plan, read from the chosen elevation provider (SETTINGS → MAP →
//! Terrain) through the map's tile cache.
//!
//! Tiles are fetched the way the map fetches its own (the cache first, the
//! provider's connection limit, OxiDeck's User-Agent, nothing without "Use
//! the network"), with two limits of its own so that a moving cursor or a
//! long plan never turns into a burst of requests: each request may fetch
//! only a few new tiles ([`Budget`]), and a tile that failed is not asked
//! for again for [`RETRY_AFTER`]. Decoded tiles are kept in memory (the
//! last [`DECODED_KEPT`]).

use crate::flown_path::FlightModel;
use crate::map_provider::Provider;
use crate::map_service::MapService;
use crate::terrain::{
    self, Check, ElevationTile, Home, PlanPoint, Profile, TileSource, Unknown, VehicleAgl,
    VehicleInput,
};
use crate::tile_math::TileId;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Decoded tiles kept in memory (256 x 256 heights are 256 kB each).
pub const DECODED_KEPT: usize = 48;

/// A tile that could not be had is not asked for again before this.
pub const RETRY_AFTER: Duration = Duration::from_secs(30);

/// New tiles one ground-height request (cursor, vehicle) may fetch.
pub const POINT_FETCHES: u32 = 2;

/// New tiles one profile may fetch.
pub const PROFILE_FETCHES: u32 = 24;

/// Samples one profile holds at most.
pub const PROFILE_MAX_SAMPLES: usize = 3000;

/// Points one ground-height request may ask for.
pub const MAX_POINTS: usize = 64;

/// How many new tiles a request may still fetch from the network.
#[derive(Debug, Clone, Copy)]
pub struct Budget(pub u32);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Default)]
struct Memory {
    tiles: HashMap<(String, TileId), Arc<ElevationTile>>,
    order: VecDeque<(String, TileId)>,
    failed: HashMap<(String, TileId), Instant>,
}

/// The terrain back end; cheap to clone (shared).
#[derive(Clone)]
pub struct TerrainService {
    map: MapService,
    memory: Arc<Mutex<Memory>>,
}

/// Tiles of one provider for one request.
struct Source<'a> {
    svc: &'a TerrainService,
    p: &'a Provider,
    budget: Budget,
    /// Tiles the request needed and could not get.
    missing: u32,
}

impl TileSource for Source<'_> {
    fn tile(&mut self, t: TileId) -> Option<Arc<ElevationTile>> {
        let key = (self.p.id.clone(), t);
        {
            let mut m = lock(&self.svc.memory);
            if let Some(x) = m.tiles.get(&key).cloned() {
                return Some(x);
            }
            if let Some(at) = m.failed.get(&key) {
                if at.elapsed() < RETRY_AFTER {
                    self.missing += 1;
                    return None;
                }
                m.failed.remove(&key);
            }
        }
        // The cache first (no request); the network only within budget.
        let bytes = match self.svc.map.tile_bytes(self.p, t, false) {
            Ok(b) => Ok(b),
            Err(_) if self.budget.0 > 0 => {
                self.budget.0 -= 1;
                self.svc.map.tile_bytes(self.p, t, true)
            }
            Err(_) => {
                // Over the budget: not a failure, asked again next time.
                self.missing += 1;
                return None;
            }
        };
        let tile = bytes.and_then(|b| ElevationTile::from_png(t, self.p.format, &b));
        let mut m = lock(&self.svc.memory);
        match tile {
            Ok(x) => {
                let x = Arc::new(x);
                m.tiles.insert(key.clone(), x.clone());
                m.order.push_back(key);
                while m.order.len() > DECODED_KEPT {
                    if let Some(old) = m.order.pop_front() {
                        m.tiles.remove(&old);
                    }
                }
                Some(x)
            }
            Err(_) => {
                m.failed.insert(key, Instant::now());
                self.missing += 1;
                None
            }
        }
    }
}

/// The elevation provider in use, as the page shows it.
#[derive(Debug, Clone, Serialize)]
pub struct TerrainInfo {
    /// Provider id.
    pub id: String,
    /// Name.
    pub name: String,
    /// Attribution, shown wherever heights are.
    pub attribution: String,
    /// Where it links to.
    pub attribution_url: String,
    /// Zoom the heights are read at.
    pub zoom: u8,
    /// Pixel size there at the equator, m.
    pub pixel_m: f32,
    /// Stated vertical error of one height, m (90 %).
    pub vertical_error_m: f32,
}

impl TerrainInfo {
    fn of(p: &Provider) -> Self {
        #[allow(clippy::cast_possible_truncation, reason = "metres")]
        let pixel_m = terrain::pixel_m(0.0, p.sample_zoom, u32::from(p.tile_size)) as f32;
        Self {
            id: p.id.clone(),
            name: p.name.clone(),
            attribution: p.attribution.clone(),
            attribution_url: p.attribution_url.clone(),
            zoom: p.sample_zoom,
            pixel_m,
            vertical_error_m: p.vertical_error_m,
        }
    }
}

/// A point the page asks the ground height of.
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct LatLon {
    /// Latitude, degrees.
    pub lat: f64,
    /// Longitude, degrees.
    pub lon: f64,
}

/// The ground height at one point.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct GroundView {
    /// The model's height, m (`None`: see `why`).
    pub m: Option<f32>,
    /// Why there is none.
    pub why: Option<Unknown>,
    /// Its text.
    pub text: Option<&'static str>,
}

/// Ground heights, with the provider they come from.
#[derive(Debug, Clone, Serialize)]
pub struct GroundAnswer {
    /// The provider (`None`: terrain off or no provider).
    pub provider: Option<TerrainInfo>,
    /// One per point asked.
    pub points: Vec<GroundView>,
}

/// The vehicle's height above ground, with the provider.
#[derive(Debug, Clone, Serialize)]
pub struct AglAnswer {
    /// The provider.
    pub provider: Option<TerrainInfo>,
    /// The result.
    #[serde(flatten)]
    pub agl: VehicleAgl,
}

/// A mission profile, with the provider.
#[derive(Debug, Clone, Serialize)]
pub struct ProfileAnswer {
    /// The provider.
    pub provider: Option<TerrainInfo>,
    /// The profile (`None` without a provider).
    pub profile: Option<Profile>,
    /// Tile reads that came back empty (not cached, over the fetch limit,
    /// or failed): the profile has unknown parts.
    pub missing_tiles: u32,
}

impl TerrainService {
    /// On top of the map back end (its providers, settings and cache).
    pub fn new(map: MapService) -> Self {
        Self {
            map,
            memory: Arc::new(Mutex::new(Memory::default())),
        }
    }

    fn source<'a>(&'a self, p: &'a Provider, budget: Budget) -> Source<'a> {
        Source {
            svc: self,
            p,
            budget,
            missing: 0,
        }
    }

    /// Ground heights at up to [`MAX_POINTS`] points.
    pub fn ground(&self, points: &[LatLon]) -> GroundAnswer {
        let Some(p) = self.map.terrain_provider() else {
            let none = GroundView {
                m: None,
                why: Some(Unknown::NoProvider),
                text: Some(Unknown::NoProvider.text()),
            };
            return GroundAnswer {
                provider: None,
                points: vec![none; points.len().min(MAX_POINTS)],
            };
        };
        let mut src = self.source(&p, Budget(POINT_FETCHES));
        let points = points
            .iter()
            .take(MAX_POINTS)
            .map(|q| {
                match terrain::ground_at(
                    q.lat,
                    q.lon,
                    p.sample_zoom,
                    u32::from(p.tile_size),
                    &mut src,
                ) {
                    Ok(m) => GroundView {
                        m: Some(m),
                        why: None,
                        text: None,
                    },
                    Err(u) => GroundView {
                        m: None,
                        why: Some(u),
                        text: Some(u.text()),
                    },
                }
            })
            .collect();
        GroundAnswer {
            provider: Some(TerrainInfo::of(&p)),
            points,
        }
    }

    /// The vehicle's height above ground.
    pub fn vehicle(&self, v: VehicleInput) -> AglAnswer {
        let Some(p) = self.map.terrain_provider() else {
            return AglAnswer {
                provider: None,
                agl: VehicleAgl {
                    agl_m: None,
                    ground_m: None,
                    home_ground_m: None,
                    why: Some(Unknown::NoProvider.text().into()),
                },
            };
        };
        let mut src = self.source(&p, Budget(POINT_FETCHES));
        let agl = terrain::vehicle_agl(v, p.sample_zoom, u32::from(p.tile_size), &mut src);
        AglAnswer {
            provider: Some(TerrainInfo::of(&p)),
            agl,
        }
    }

    /// The ground along a mission route from `home`, flown as `model`
    /// says, checked against the clearance in the settings (or
    /// `clearance_m` when given): below it a failure, inside it plus the
    /// provider's model margin (its stated error at home plus the same at
    /// the point) a caution.
    pub fn profile(
        &self,
        home: Home,
        route: &[PlanPoint],
        clearance_m: Option<f32>,
        model: FlightModel,
    ) -> ProfileAnswer {
        let Some(p) = self.map.terrain_provider() else {
            return ProfileAnswer {
                provider: None,
                profile: None,
                missing_tiles: 0,
            };
        };
        let clearance = clearance_m.unwrap_or_else(|| self.map.settings().clearance_m);
        let ts = u32::from(p.tile_size);
        // About one sample per model pixel, never closer than 5 m.
        #[allow(clippy::cast_possible_truncation, reason = "metres")]
        let step = terrain::pixel_m(home.lat, p.sample_zoom, ts).max(5.0) as f32;
        let mut src = self.source(&p, Budget(PROFILE_FETCHES));
        let check = Check {
            clearance_m: clearance,
            margin_m: 2.0 * p.vertical_error_m,
            step_m: step,
            max_samples: PROFILE_MAX_SAMPLES,
            model,
        };
        let profile = terrain::profile(home, route, &check, p.sample_zoom, ts, &mut src);
        ProfileAnswer {
            provider: Some(TerrainInfo::of(&p)),
            profile: Some(profile),
            missing_tiles: src.missing,
        }
    }
}

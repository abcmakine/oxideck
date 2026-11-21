// SPDX-License-Identifier: GPL-3.0-or-later
//! The on-disk tile cache.
//!
//! Layout under the cache root (the app's local data folder, `map-cache`):
//!
//! ```text
//! tiles/<provider id>/<z>/<x>/<y>.<ext>   one file per tile, as the server sent it
//! areas.json                              the areas downloaded for offline use
//! ```
//!
//! A tile's file time is when it was fetched (or last confirmed by the
//! server with `304 Not Modified`). The cache keeps an index in memory,
//! built by one scan at start.
//!
//! - **Expiry** never deletes: an expired tile is fetched again when the
//!   network is there, and still shown when it is not (in the field, an old
//!   tile beats a grey square).
//! - **Size limit**: when the tiles that are *not* in an offline area pass
//!   the limit, the ones used longest ago are deleted down to 90 % of it.
//!   Tiles in an offline area are never evicted; deleting the area makes
//!   them ordinary cache tiles again.
//!
//! The cache does not know what a tile holds: a map picture today, an
//! elevation tile later is just another provider id and extension.
//! Time is an argument (seconds since the Unix epoch), as everywhere in the
//! back end.

use crate::tile_math::{Bbox, TileId, TileRange};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Seconds since the Unix epoch of a file time (0 for a time before it).
fn secs(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// What the cache holds for one tile.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    /// File extension (the encoding the server sent).
    ext: String,
    /// File size.
    bytes: u64,
    /// When it was fetched or confirmed, s.
    fetched_s: u64,
    /// When it was last read, s (start-up: the fetch time).
    used_s: u64,
}

/// A cached tile read back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cached {
    /// The file's content.
    pub data: Vec<u8>,
    /// Its extension (`png`, `jpg`, ...).
    pub ext: String,
    /// When it was fetched or confirmed, s.
    pub fetched_s: u64,
    /// Older than the expiry: fetch again when possible.
    pub stale: bool,
}

/// An area downloaded for offline use; its tiles are kept whatever the
/// size limit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OfflineArea {
    /// Unique among the areas.
    pub id: u64,
    /// Provider id.
    pub provider: String,
    /// The area.
    pub bbox: Bbox,
    /// Shallowest zoom.
    pub min_zoom: u8,
    /// Deepest zoom.
    pub max_zoom: u8,
    /// When the download finished, s.
    pub created_s: u64,
    /// Tiles in the area.
    pub tiles: u64,
}

impl OfflineArea {
    /// Whether the area holds this tile of this provider.
    pub fn holds(&self, provider: &str, t: TileId) -> bool {
        provider == self.provider
            && (self.min_zoom..=self.max_zoom).contains(&t.z)
            && TileRange::of(self.bbox, t.z).is_some_and(|r| r.contains(t))
    }
}

/// Totals for SETTINGS.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub struct CacheStats {
    /// Tiles on disk.
    pub tiles: u64,
    /// Their size, bytes.
    pub bytes: u64,
    /// Of those, tiles in an offline area.
    pub kept_tiles: u64,
    /// Their size, bytes.
    pub kept_bytes: u64,
}

/// The tile cache.
#[derive(Debug)]
pub struct TileCache {
    root: PathBuf,
    index: HashMap<(String, TileId), Entry>,
    areas: Vec<OfflineArea>,
}

impl TileCache {
    /// Opens (or creates) the cache at `root` and indexes what is there.
    /// Files that are not tiles are left alone; unfinished writes are
    /// removed.
    ///
    /// # Errors
    /// The root cannot be created.
    pub fn open(root: &Path) -> io::Result<Self> {
        fs::create_dir_all(root.join("tiles"))?;
        let mut c = Self {
            root: root.to_path_buf(),
            index: HashMap::new(),
            areas: Vec::new(),
        };
        c.scan();
        c.areas = fs::read_to_string(root.join("areas.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        Ok(c)
    }

    /// Indexes `tiles/<provider>/<z>/<x>/<y>.<ext>`.
    fn scan(&mut self) {
        let dirs = |p: &Path| -> Vec<(String, PathBuf)> {
            fs::read_dir(p)
                .map(|rd| {
                    rd.flatten()
                        .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
                        .collect()
                })
                .unwrap_or_default()
        };
        for (provider, pdir) in dirs(&self.root.join("tiles")) {
            for (z, zdir) in dirs(&pdir) {
                let Ok(z) = z.parse::<u8>() else { continue };
                for (x, xdir) in dirs(&zdir) {
                    let Ok(x) = x.parse::<u32>() else { continue };
                    for (name, file) in dirs(&xdir) {
                        if name.ends_with(".part") {
                            let _ = fs::remove_file(&file);
                            continue;
                        }
                        let Some((y, ext)) = name.split_once('.') else {
                            continue;
                        };
                        let Ok(y) = y.parse::<u32>() else { continue };
                        let Some(tile) = TileId::new(z, x, y) else {
                            continue;
                        };
                        let Ok(meta) = fs::metadata(&file) else {
                            continue;
                        };
                        let fetched_s = meta.modified().map_or(0, secs);
                        self.index.insert(
                            (provider.clone(), tile),
                            Entry {
                                ext: ext.to_string(),
                                bytes: meta.len(),
                                fetched_s,
                                used_s: fetched_s,
                            },
                        );
                    }
                }
            }
        }
    }

    fn dir(&self, provider: &str, t: TileId) -> PathBuf {
        self.root
            .join("tiles")
            .join(provider)
            .join(t.z.to_string())
            .join(t.x.to_string())
    }

    fn path(&self, provider: &str, t: TileId, ext: &str) -> PathBuf {
        self.dir(provider, t).join(format!("{}.{ext}", t.y))
    }

    /// Whether the cache holds the tile, and when it was fetched.
    pub fn fetched_at(&self, provider: &str, t: TileId) -> Option<u64> {
        self.index
            .get(&(provider.to_string(), t))
            .map(|e| e.fetched_s)
    }

    /// Reads a tile; `stale` when it is older than `max_age_s` at `now_s`.
    /// A file that vanished from the disk is dropped from the index.
    pub fn get(&mut self, provider: &str, t: TileId, now_s: u64, max_age_s: u64) -> Option<Cached> {
        let key = (provider.to_string(), t);
        let e = self.index.get(&key)?.clone();
        match fs::read(self.path(provider, t, &e.ext)) {
            Ok(data) => {
                if let Some(x) = self.index.get_mut(&key) {
                    x.used_s = now_s;
                }
                Some(Cached {
                    data,
                    ext: e.ext,
                    fetched_s: e.fetched_s,
                    stale: now_s.saturating_sub(e.fetched_s) > max_age_s,
                })
            }
            Err(_) => {
                self.index.remove(&key);
                None
            }
        }
    }

    /// Stores a tile fetched at `now_s` (replacing what was there, in
    /// whatever encoding).
    ///
    /// # Errors
    /// The file cannot be written.
    pub fn put(
        &mut self,
        provider: &str,
        t: TileId,
        ext: &str,
        data: &[u8],
        now_s: u64,
    ) -> io::Result<()> {
        if !crate::map_provider::valid_id(provider)
            || ext.is_empty()
            || !ext.bytes().all(|b| b.is_ascii_alphanumeric())
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "bad provider id or extension",
            ));
        }
        let dir = self.dir(provider, t);
        fs::create_dir_all(&dir)?;
        let path = self.path(provider, t, ext);
        let part = dir.join(format!("{}.{ext}.part", t.y));
        fs::write(&part, data)?;
        let f = fs::File::options().write(true).open(&part)?;
        f.set_modified(UNIX_EPOCH + Duration::from_secs(now_s))?;
        drop(f);
        fs::rename(&part, &path)?;
        let key = (provider.to_string(), t);
        if let Some(old) = self.index.get(&key)
            && old.ext != ext
        {
            let _ = fs::remove_file(self.path(provider, t, &old.ext));
        }
        self.index.insert(
            key,
            Entry {
                ext: ext.to_string(),
                bytes: data.len() as u64,
                fetched_s: now_s,
                used_s: now_s,
            },
        );
        Ok(())
    }

    /// The server confirmed the cached tile (`304 Not Modified`): it is
    /// fresh again from `now_s`.
    pub fn touch(&mut self, provider: &str, t: TileId, now_s: u64) {
        let key = (provider.to_string(), t);
        let Some(e) = self.index.get(&key).cloned() else {
            return;
        };
        let ok = fs::File::options()
            .write(true)
            .open(self.path(provider, t, &e.ext))
            .and_then(|f| f.set_modified(UNIX_EPOCH + Duration::from_secs(now_s)))
            .is_ok();
        if ok && let Some(x) = self.index.get_mut(&key) {
            x.fetched_s = now_s;
            x.used_s = now_s;
        }
    }

    /// Whether an offline area holds the tile.
    pub fn kept(&self, provider: &str, t: TileId) -> bool {
        self.areas.iter().any(|a| a.holds(provider, t))
    }

    /// Deletes the tiles used longest ago, outside the offline areas, while
    /// they total more than `limit_bytes`: down to 90 % of it. Returns how
    /// many were deleted.
    pub fn evict(&mut self, limit_bytes: u64) -> usize {
        let mut loose: Vec<((String, TileId), u64, u64)> = self
            .index
            .iter()
            .filter(|((p, t), _)| !self.kept(p, *t))
            .map(|(k, e)| (k.clone(), e.used_s, e.bytes))
            .collect();
        let mut total: u64 = loose.iter().map(|l| l.2).sum();
        if total <= limit_bytes {
            return 0;
        }
        let target = limit_bytes / 10 * 9;
        loose.sort_by_key(|l| l.1);
        let mut n = 0;
        for ((p, t), _, bytes) in loose {
            if total <= target {
                break;
            }
            if let Some(e) = self.index.remove(&(p.clone(), t)) {
                let _ = fs::remove_file(self.path(&p, t, &e.ext));
                total = total.saturating_sub(bytes);
                n += 1;
            }
        }
        n
    }

    /// Deletes every tile outside the offline areas (`all`: every tile and
    /// every area). Returns how many tiles were deleted.
    pub fn clear(&mut self, all: bool) -> usize {
        if all {
            self.areas.clear();
            let _ = self.save_areas();
        }
        let doomed: Vec<(String, TileId)> = self
            .index
            .keys()
            .filter(|(p, t)| all || !self.kept(p, *t))
            .cloned()
            .collect();
        for (p, t) in &doomed {
            if let Some(e) = self.index.remove(&(p.clone(), *t)) {
                let _ = fs::remove_file(self.path(p, *t, &e.ext));
            }
        }
        doomed.len()
    }

    /// Totals.
    pub fn stats(&self) -> CacheStats {
        let mut s = CacheStats::default();
        for ((p, t), e) in &self.index {
            s.tiles += 1;
            s.bytes += e.bytes;
            if self.kept(p, *t) {
                s.kept_tiles += 1;
                s.kept_bytes += e.bytes;
            }
        }
        s
    }

    /// Average size of a provider's cached tiles (`None`: none cached).
    pub fn average_bytes(&self, provider: &str) -> Option<u64> {
        let (n, b) = self
            .index
            .iter()
            .filter(|((p, _), _)| p == provider)
            .fold((0u64, 0u64), |(n, b), (_, e)| (n + 1, b + e.bytes));
        (n > 0).then(|| b / n)
    }

    /// The offline areas.
    pub fn areas(&self) -> &[OfflineArea] {
        &self.areas
    }

    /// Records an offline area (its id is chosen here) and saves the list.
    ///
    /// # Errors
    /// The list cannot be written.
    pub fn add_area(&mut self, mut area: OfflineArea) -> io::Result<u64> {
        area.id = self.areas.iter().map(|a| a.id).max().unwrap_or(0) + 1;
        let id = area.id;
        self.areas.push(area);
        self.save_areas()?;
        Ok(id)
    }

    /// Forgets an offline area (its tiles stay, as ordinary cache tiles).
    ///
    /// # Errors
    /// No such area, or the list cannot be written.
    pub fn remove_area(&mut self, id: u64) -> io::Result<()> {
        let before = self.areas.len();
        self.areas.retain(|a| a.id != id);
        if self.areas.len() == before {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "no such offline area",
            ));
        }
        self.save_areas()
    }

    fn save_areas(&self) -> io::Result<()> {
        let text = serde_json::to_string_pretty(&self.areas).map_err(io::Error::other)?;
        let part = self.root.join("areas.json.part");
        fs::write(&part, text)?;
        fs::rename(part, self.root.join("areas.json"))
    }
}

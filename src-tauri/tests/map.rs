// SPDX-License-Identifier: GPL-3.0-or-later
//! The map: tile arithmetic, the provider files and the user's providers,
//! the tile cache, the offline-download planner and download state
//! machine, and the map service working from its cache without a network.
//! No test touches the network.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

/// A fresh, empty folder for one test.
fn scratch(name: &str) -> PathBuf {
    static N: AtomicU32 = AtomicU32::new(0);
    let d = std::env::temp_dir().join(format!(
        "oxideck-map-test-{}-{name}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

mod tile_math {
    use oxideck::tile_math::*;

    #[test]
    fn zoom_zero_is_one_tile_for_the_whole_world() {
        assert_eq!(tile_at(41.0, 29.0, 0), TileId::new(0, 0, 0));
        assert_eq!(tile_at(-85.0, -179.9, 0), TileId::new(0, 0, 0));
        let world = Bbox {
            south: -90.0,
            west: -180.0,
            north: 90.0,
            east: 180.0,
        };
        assert_eq!(count(world, 0, 0), 1);
        assert_eq!(count(world, 2, 2), 16);
        assert_eq!(count(world, 0, 3), 1 + 4 + 16 + 64);
    }

    #[test]
    fn a_point_lies_inside_the_bounds_of_its_tile() {
        for &(lat, lon) in &[
            (41.0082, 28.9784),
            (-33.86, 151.21),
            (64.1, -21.9),
            (0.0, 0.0),
        ] {
            for z in [1u8, 5, 12, 18, 24] {
                let t = tile_at(lat, lon, z).unwrap();
                let b = t.bounds();
                assert!(
                    b.south <= lat && lat <= b.north,
                    "{lat} not in {b:?} at z{z}"
                );
                assert!(b.west <= lon && lon <= b.east, "{lon} not in {b:?} at z{z}");
            }
        }
    }

    #[test]
    fn rows_grow_southwards_and_columns_eastwards() {
        let a = tile_at(10.0, 10.0, 8).unwrap();
        let south = tile_at(5.0, 10.0, 8).unwrap();
        let east = tile_at(10.0, 15.0, 8).unwrap();
        assert!(south.y > a.y);
        assert!(east.x > a.x);
        // Istanbul at zoom 10 (slippy-map formula worked by hand).
        assert_eq!(tile_at(41.0082, 28.9784, 10), TileId::new(10, 594, 383));
    }

    #[test]
    fn the_tms_row_counts_from_the_south() {
        let t = TileId::new(3, 1, 0).unwrap();
        assert_eq!(t.y_tms(), 7);
        assert_eq!(TileId::new(3, 1, 7).unwrap().y_tms(), 0);
    }

    #[test]
    fn out_of_range_tiles_and_values_are_refused_without_panicking() {
        assert_eq!(TileId::new(2, 4, 0), None);
        assert_eq!(TileId::new(2, 0, 4), None);
        assert_eq!(TileId::new(MAX_ZOOM + 1, 0, 0), None);
        assert_eq!(tile_at(f64::NAN, 0.0, 5), None);
        assert_eq!(tile_at(0.0, f64::INFINITY, 5), None);
        // Past the poles and the antimeridian: the edge tile.
        assert_eq!(tile_at(89.9, 180.0, 2), TileId::new(2, 3, 0));
        assert_eq!(tile_at(-89.9, -180.0, 2), TileId::new(2, 0, 3));
        let inverted = Bbox {
            south: 10.0,
            west: 0.0,
            north: 5.0,
            east: 1.0,
        };
        assert_eq!(TileRange::of(inverted, 5), None);
        assert_eq!(count(inverted, 0, 10), 0);
        let nan = Bbox {
            south: f64::NAN,
            west: 0.0,
            north: 5.0,
            east: 1.0,
        };
        assert_eq!(count(nan, 0, 10), 0);
    }

    #[test]
    fn an_area_that_is_exactly_one_tile_counts_one_tile() {
        let t = TileId::new(12, 2380, 1534).unwrap();
        let r = TileRange::of(t.bounds(), 12).unwrap();
        assert_eq!(r.len(), 1);
        assert!(r.contains(t));
        assert_eq!(r.nth(0), Some(t));
        assert_eq!(r.nth(1), None);
        // One zoom deeper it is four.
        assert_eq!(TileRange::of(t.bounds(), 13).unwrap().len(), 4);
    }

    #[test]
    fn a_range_lists_every_tile_once_row_by_row() {
        let b = Bbox {
            south: 40.9,
            west: 28.9,
            north: 41.1,
            east: 29.1,
        };
        let r = TileRange::of(b, 11).unwrap();
        let all: Vec<TileId> = (0..r.len()).map(|i| r.nth(i).unwrap()).collect();
        assert_eq!(all.len() as u64, r.len());
        assert!(all.iter().all(|t| r.contains(*t)));
        let mut dedup = all.clone();
        dedup.sort();
        dedup.dedup();
        assert_eq!(dedup.len(), all.len());
        assert_eq!(all[0], TileId::new(11, r.x0, r.y0).unwrap());
    }
}

mod providers {
    use oxideck::map_provider::*;
    use oxideck::tile_math::TileId;

    #[test]
    fn every_bundled_file_parses() {
        let all = parse_all(BUNDLED).expect("bundled providers parse");
        assert_eq!(all.len(), BUNDLED.len());
        assert_eq!(bundled().len(), BUNDLED.len());
        for p in all {
            assert!(!p.attribution.is_empty(), "{}: attribution", p.id);
            assert!(p.policy_url.starts_with("https://"), "{}: policy url", p.id);
            assert!(!p.policy_checked.is_empty(), "{}: policy date", p.id);
            assert!(p.url.starts_with("https://"), "{}: https", p.id);
            assert!(!p.needs_key, "{}: bundled providers need no key", p.id);
        }
    }

    #[test]
    fn every_file_in_the_provider_directory_is_bundled() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../map-providers");
        let mut on_disk: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".toml"))
            .collect();
        on_disk.sort();
        let mut listed: Vec<String> = BUNDLED.iter().map(|(n, _)| (*n).to_string()).collect();
        listed.sort();
        assert_eq!(on_disk, listed, "a provider file is missing from BUNDLED");
    }

    #[test]
    fn openstreetmap_refuses_offline_download_as_its_policy_requires() {
        let osm = bundled().iter().find(|p| p.id == "osm-standard").unwrap();
        assert_eq!(osm.offline.mode, OfflineMode::Forbidden);
        assert_eq!(osm.offline.max_tiles, 0);
        assert_eq!(
            osm.tile_url(TileId::new(3, 4, 2).unwrap()).as_deref(),
            Some("https://tile.openstreetmap.org/3/4/2.png")
        );
        // Past the provider's deepest zoom there is no URL.
        assert_eq!(osm.tile_url(TileId::new(20, 0, 0).unwrap()), None);
    }

    const BASE: &str = r#"
name = "Test"
kind = "image"
format = "png"
url = "https://{s}.example.org/{z}/{x}/{-y}.png"
subdomains = ["a", "b"]
min_zoom = 0
max_zoom = 18
tile_size = 256
attribution = "Test"
attribution_url = "https://example.org"
coverage = "World"
max_connections = 2
[offline]
mode = "limited"
max_tiles = 100
rate_per_s = 1.0
reason = "test"
[policy]
url = "https://example.org/terms"
checked = "2026-11-21"
"#;

    #[test]
    fn placeholders_are_filled_in_and_the_subdomain_rotates() {
        let p = Provider::parse("test.toml", BASE).unwrap();
        assert_eq!(p.id, "test");
        let t = TileId::new(3, 1, 0).unwrap();
        assert_eq!(p.tile_url(t).unwrap(), "https://b.example.org/3/1/7.png");
        let t = TileId::new(3, 2, 0).unwrap();
        assert_eq!(p.tile_url(t).unwrap(), "https://a.example.org/3/2/7.png");
        assert_eq!(p.offline.max_tiles, 100);
    }

    #[test]
    fn a_provider_file_with_a_mistake_is_refused_with_its_name() {
        let cases = [
            BASE.replace("{z}/", ""),
            BASE.replace("{-y}", "{q}"),
            BASE.replace("subdomains = [\"a\", \"b\"]", ""),
            BASE.replace("max_zoom = 18", "max_zoom = 30"),
            BASE.replace("tile_size = 256", "tile_size = 300"),
            BASE.replace("https://{s}", "ftp://{s}"),
            BASE.replace("max_tiles = 100", ""),
            BASE.replace("coverage = \"World\"", "coverage = \"World\"\nsurprise = 1"),
            BASE.replace("attribution = \"Test\"", "attribution = \" \""),
        ];
        for text in &cases {
            let e = Provider::parse("broken.toml", text).unwrap_err();
            assert!(e.starts_with("broken.toml: "), "{e}");
        }
        assert!(Provider::parse("Bad Name.toml", BASE).is_err());
        assert!(Provider::parse("user-x.toml", BASE).is_err());
        assert!(parse_all(&[("a.toml", BASE), ("a.toml", BASE)]).is_err());
    }

    fn user() -> UserProvider {
        UserProvider {
            id: "user-mine".into(),
            name: "Mine".into(),
            url: "https://tiles.example.com/{z}/{x}/{y}.jpg?key={key}".into(),
            subdomains: vec![],
            min_zoom: 0,
            max_zoom: 20,
            tile_size: 256,
            format: TileFormat::Jpeg,
            attribution: "© Example".into(),
            attribution_url: String::new(),
            key: Some("SECRET".into()),
            offline_allowed: false,
        }
    }

    #[test]
    fn a_user_provider_goes_through_the_same_checks_and_keeps_its_key_private() {
        let p = user().to_provider().unwrap();
        assert!(p.user && p.needs_key && p.has_key);
        assert_eq!(p.offline.mode, OfflineMode::Forbidden);
        assert_eq!(
            p.tile_url(TileId::new(1, 0, 1).unwrap()).unwrap(),
            "https://tiles.example.com/1/0/1.jpg?key=SECRET"
        );
        let json = serde_json::to_string(&p).unwrap();
        assert!(
            !json.contains("SECRET"),
            "the key must not reach the page: {json}"
        );
        assert!(!json.contains("tiles.example.com"), "nor the URL: {json}");
        let allowed = UserProvider {
            offline_allowed: true,
            ..user()
        };
        assert_eq!(
            allowed.to_provider().unwrap().offline.mode,
            OfflineMode::Allowed
        );
    }

    #[test]
    fn a_user_provider_without_its_key_or_attribution_is_refused() {
        assert!(
            UserProvider {
                key: None,
                ..user()
            }
            .to_provider()
            .is_err()
        );
        assert!(
            UserProvider {
                key: Some(" ".into()),
                ..user()
            }
            .to_provider()
            .is_err()
        );
        assert!(
            UserProvider {
                attribution: String::new(),
                ..user()
            }
            .to_provider()
            .is_err()
        );
        assert!(
            UserProvider {
                id: "mine".into(),
                ..user()
            }
            .to_provider()
            .is_err()
        );
        assert!(
            UserProvider {
                id: "user-".into(),
                ..user()
            }
            .to_provider()
            .is_err()
        );
        assert!(
            UserProvider {
                min_zoom: 10,
                max_zoom: 5,
                ..user()
            }
            .to_provider()
            .is_err()
        );
    }

    #[test]
    fn server_content_types_map_to_formats() {
        assert_eq!(TileFormat::from_mime("image/png"), Some(TileFormat::Png));
        assert_eq!(
            TileFormat::from_mime("image/jpeg; charset=binary"),
            Some(TileFormat::Jpeg)
        );
        assert_eq!(TileFormat::from_mime("text/html"), None);
        assert_eq!(TileFormat::from_ext("jpg"), Some(TileFormat::Jpeg));
    }
}

mod cache {
    use super::scratch;
    use oxideck::tile_cache::*;
    use oxideck::tile_math::{Bbox, TileId};

    const DAY: u64 = 86_400;

    fn t(z: u8, x: u32, y: u32) -> TileId {
        TileId::new(z, x, y).unwrap()
    }

    #[test]
    fn a_stored_tile_reads_back_and_expires_without_being_deleted() {
        let d = scratch("roundtrip");
        let mut c = TileCache::open(&d).unwrap();
        c.put("osm-standard", t(5, 3, 4), "png", b"PNGDATA", 1_000)
            .unwrap();
        let got = c
            .get("osm-standard", t(5, 3, 4), 1_000 + DAY, 7 * DAY)
            .unwrap();
        assert_eq!(got.data, b"PNGDATA");
        assert_eq!(got.ext, "png");
        assert!(!got.stale);
        let old = c
            .get("osm-standard", t(5, 3, 4), 1_000 + 8 * DAY, 7 * DAY)
            .unwrap();
        assert!(old.stale, "older than the expiry");
        assert_eq!(old.data, b"PNGDATA", "an expired tile is still there");
        assert!(c.get("osm-standard", t(5, 3, 5), 0, DAY).is_none());
        assert!(c.get("other", t(5, 3, 4), 0, DAY).is_none());
    }

    #[test]
    fn the_index_is_rebuilt_from_the_disk_with_the_fetch_time() {
        let d = scratch("reopen");
        {
            let mut c = TileCache::open(&d).unwrap();
            c.put("p", t(2, 1, 1), "jpg", b"abc", 5_000).unwrap();
            c.put("p", t(2, 1, 2), "png", b"defg", 6_000).unwrap();
        }
        std::fs::write(d.join("tiles/p/2/1/9.png.part"), b"half").unwrap();
        let mut c = TileCache::open(&d).unwrap();
        assert_eq!(c.stats().tiles, 2);
        assert_eq!(c.stats().bytes, 7);
        assert_eq!(c.fetched_at("p", t(2, 1, 1)), Some(5_000));
        assert_eq!(c.get("p", t(2, 1, 2), 6_000, DAY).unwrap().ext, "png");
        assert!(
            !d.join("tiles/p/2/1/9.png.part").exists(),
            "unfinished write removed"
        );
    }

    #[test]
    fn a_new_encoding_replaces_the_old_file() {
        let d = scratch("ext");
        let mut c = TileCache::open(&d).unwrap();
        c.put("p", t(1, 0, 0), "png", b"one", 1).unwrap();
        c.put("p", t(1, 0, 0), "jpg", b"two", 2).unwrap();
        assert!(!d.join("tiles/p/1/0/0.png").exists());
        assert_eq!(c.get("p", t(1, 0, 0), 2, DAY).unwrap().data, b"two");
        assert_eq!(c.stats().tiles, 1);
    }

    #[test]
    fn the_size_limit_deletes_the_tiles_used_longest_ago_but_never_an_offline_area() {
        let d = scratch("evict");
        let mut c = TileCache::open(&d).unwrap();
        let kept = t(10, 600, 380);
        c.add_area(OfflineArea {
            id: 0,
            provider: "p".into(),
            bbox: kept.bounds(),
            min_zoom: 10,
            max_zoom: 10,
            created_s: 0,
            tiles: 1,
        })
        .unwrap();
        c.put("p", kept, "png", &[0; 100], 1).unwrap();
        for i in 0..10u32 {
            c.put("p", t(12, i, 0), "png", &[0; 100], 10 + u64::from(i))
                .unwrap();
        }
        // Reading tile 0 makes it the most recently used.
        c.get("p", t(12, 0, 0), 100, DAY).unwrap();
        let gone = c.evict(500);
        assert!(gone >= 5, "{gone}");
        assert!(c.fetched_at("p", kept).is_some(), "offline tile kept");
        assert!(
            c.fetched_at("p", t(12, 0, 0)).is_some(),
            "recently used kept"
        );
        assert!(c.fetched_at("p", t(12, 1, 0)).is_none(), "oldest gone");
        let s = c.stats();
        assert!(s.bytes - s.kept_bytes <= 450, "{s:?}");
        assert_eq!(s.kept_tiles, 1);
        // Under the limit nothing goes.
        assert_eq!(c.evict(10_000), 0);
    }

    #[test]
    fn clearing_keeps_offline_areas_unless_everything_is_asked_for() {
        let d = scratch("clear");
        let mut c = TileCache::open(&d).unwrap();
        let kept = t(8, 10, 10);
        let id = c
            .add_area(OfflineArea {
                id: 0,
                provider: "p".into(),
                bbox: Bbox {
                    south: kept.bounds().south,
                    west: kept.bounds().west,
                    north: kept.bounds().north,
                    east: kept.bounds().east,
                },
                min_zoom: 8,
                max_zoom: 8,
                created_s: 0,
                tiles: 1,
            })
            .unwrap();
        c.put("p", kept, "png", b"k", 1).unwrap();
        c.put("p", t(8, 50, 50), "png", b"x", 1).unwrap();
        assert_eq!(c.clear(false), 1);
        assert_eq!(c.stats().tiles, 1);
        // The area list survives a restart.
        let mut c = TileCache::open(&d).unwrap();
        assert_eq!(c.areas().len(), 1);
        c.remove_area(id).unwrap();
        assert!(c.remove_area(id).is_err());
        assert_eq!(
            c.stats().kept_tiles,
            0,
            "its tiles are ordinary cache tiles now"
        );
        c.put("p", t(8, 1, 1), "png", b"y", 1).unwrap();
        assert_eq!(c.clear(true), 2);
        assert_eq!(c.stats().tiles, 0);
    }

    #[test]
    fn a_provider_id_that_could_leave_the_cache_folder_is_refused() {
        let d = scratch("ids");
        let mut c = TileCache::open(&d).unwrap();
        assert!(c.put("../evil", t(1, 0, 0), "png", b"x", 1).is_err());
        assert!(c.put("p", t(1, 0, 0), "p/ng", b"x", 1).is_err());
    }
}

mod planner {
    use oxideck::map_provider::{Provider, TileFormat, UserProvider, bundled};
    use oxideck::tile_download::*;
    use oxideck::tile_math::{self, Bbox};

    fn find(id: &str) -> Provider {
        bundled().iter().find(|p| p.id == id).unwrap().clone()
    }

    /// About 2 km x 2 km.
    const FIELD: Bbox = Bbox {
        south: 41.000,
        west: 29.000,
        north: 41.018,
        east: 29.024,
    };

    #[test]
    fn openstreetmap_is_refused_with_the_reason_from_its_definition() {
        let p = plan(&find("osm-standard"), FIELD, 10, 16, None);
        assert!(!p.ok);
        assert!(p.note.as_deref().unwrap().contains("forbids"));
        assert!(Job::new(&p).is_none());
    }

    #[test]
    fn a_limited_provider_is_refused_past_its_cap_with_the_count() {
        let topo = find("opentopomap");
        let small = plan(&topo, FIELD, 10, 15, None);
        assert!(small.ok, "{:?}", small.note);
        assert_eq!(small.tiles, tile_math::count(FIELD, 10, 15));
        assert_eq!(small.est_bytes, small.tiles * 20_000);
        assert_eq!(small.est_seconds, small.tiles);
        let big = plan(
            &topo,
            Bbox {
                south: 40.0,
                west: 28.0,
                north: 42.0,
                east: 30.0,
            },
            10,
            17,
            None,
        );
        assert!(!big.ok);
        let note = big.note.unwrap();
        assert!(
            note.contains(&big.tiles.to_string()) && note.contains("2000"),
            "{note}"
        );
    }

    #[test]
    fn the_zoom_range_is_cut_to_what_the_provider_serves_and_said_so() {
        let usgs = find("usgs-imagery");
        let p = plan(&usgs, FIELD, 12, 20, Some(10_000));
        assert!(p.ok);
        assert_eq!((p.min_zoom, p.max_zoom), (12, 16));
        assert!(p.note.as_deref().unwrap().contains("12..16"));
        assert_eq!(p.est_bytes, p.tiles * 10_000, "the cache's average is used");
        assert_eq!(p.per_zoom.len(), 5);
        let none = plan(&usgs, FIELD, 17, 20, None);
        assert!(!none.ok);
    }

    #[test]
    fn a_user_provider_needs_the_users_word_that_offline_is_allowed() {
        let u = UserProvider {
            id: "user-a".into(),
            name: "A".into(),
            url: "https://a.example/{z}/{x}/{y}.png".into(),
            subdomains: vec![],
            min_zoom: 0,
            max_zoom: 18,
            tile_size: 256,
            format: TileFormat::Png,
            attribution: "A".into(),
            attribution_url: String::new(),
            key: None,
            offline_allowed: false,
        };
        assert!(!plan(&u.to_provider().unwrap(), FIELD, 10, 12, None).ok);
        let u = UserProvider {
            offline_allowed: true,
            ..u
        };
        assert!(plan(&u.to_provider().unwrap(), FIELD, 10, 12, None).ok);
    }

    #[test]
    fn a_download_goes_through_every_tile_at_the_providers_pace() {
        let usgs = find("usgs-imagery");
        let p = plan(&usgs, FIELD, 13, 14, None);
        let mut job = Job::new(&p).unwrap();
        let mut now = 0u64;
        let mut seen = Vec::new();
        while let Some(t) = job.next_tile() {
            assert_eq!(job.wait_us(now), 0, "never asked to wait at the due time");
            seen.push(t);
            // Every other tile is already cached: skipped, no wait added.
            if seen.len() % 2 == 0 {
                job.record(Outcome::Skipped, now);
            } else {
                job.record(Outcome::Fetched(1_000), now);
                assert_eq!(job.wait_us(now), 250_000, "4 tiles per second");
                now += 250_000;
            }
        }
        let s = job.status();
        assert_eq!(s.state, JobState::Done);
        assert_eq!(seen.len() as u64, p.tiles);
        assert_eq!(s.done, p.tiles);
        assert_eq!(s.fetched + s.skipped, p.tiles);
        assert_eq!(s.bytes, s.fetched * 1_000);
        assert!(
            seen.windows(2).all(|w| w[0].z <= w[1].z),
            "shallow zoom first"
        );
    }

    #[test]
    fn a_download_stops_on_cancel_and_after_failures_in_a_row() {
        let usgs = find("usgs-imagery");
        let p = plan(&usgs, FIELD, 10, 16, None);
        let mut job = Job::new(&p).unwrap();
        job.next_tile().unwrap();
        job.cancel();
        assert_eq!(job.status().state, JobState::Cancelled);
        assert_eq!(job.next_tile(), None);

        let mut job = Job::new(&p).unwrap();
        for i in 0..MAX_FAILURES_IN_A_ROW {
            job.next_tile().unwrap();
            job.record(Outcome::Failed("HTTP 503".into()), u64::from(i));
        }
        assert_eq!(job.status().state, JobState::Failed);
        assert!(job.status().message.as_ref().unwrap().contains("HTTP 503"));
        assert_eq!(job.next_tile(), None);
    }
}

mod service {
    use super::scratch;
    use oxideck::map_provider::{TileFormat, UserProvider};
    use oxideck::map_service::*;
    use oxideck::tile_cache::TileCache;
    use oxideck::tile_math::{Bbox, TileId};
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn http_dates_are_imf_fixdate() {
        assert_eq!(http_date(784_111_777), "Sun, 06 Nov 1994 08:49:37 GMT");
        assert_eq!(http_date(0), "Thu, 01 Jan 1970 00:00:00 GMT");
        assert_eq!(http_date(1_709_164_800), "Thu, 29 Feb 2024 00:00:00 GMT");
    }

    #[test]
    fn the_user_agent_names_the_application_and_nothing_personal() {
        assert!(USER_AGENT.starts_with("OxiDeck/"));
        assert!(USER_AGENT.contains("github.com/abcmakine/oxideck"));
        assert!(!USER_AGENT.contains('@'));
    }

    #[test]
    fn tile_paths_are_parsed_and_anything_else_refused() {
        let t = TileId::new(3, 2, 1).unwrap();
        assert_eq!(
            parse_tile_path("/osm-standard/3/2/1"),
            Some(("osm-standard".into(), t))
        );
        assert_eq!(
            parse_tile_path("osm-standard%2F3%2F2%2F1.png"),
            Some(("osm-standard".into(), t))
        );
        assert_eq!(parse_tile_path("/../3/2/1"), None);
        assert_eq!(parse_tile_path("/osm-standard/3/9/1"), None);
        assert_eq!(parse_tile_path("/osm-standard/3/2"), None);
        assert_eq!(parse_tile_path(""), None);
    }

    #[test]
    fn settings_written_by_hand_are_brought_into_range() {
        let s = MapSettings {
            cache_limit_mb: 1,
            expiry_days: 1,
            ..MapSettings::default()
        }
        .sanitized();
        assert_eq!(s.cache_limit_mb, LIMIT_MB_RANGE.0);
        assert_eq!(
            s.expiry_days, 7,
            "never below the OpenStreetMap policy's 7 days"
        );
    }

    fn now() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs()
    }

    #[test]
    fn without_the_network_the_map_works_from_the_cache_even_expired() {
        let d = scratch("service");
        let cache = d.join("cache");
        let t = TileId::new(4, 9, 5).unwrap();
        {
            let mut c = TileCache::open(&cache).unwrap();
            c.put("osm-standard", t, "png", b"fresh", now()).unwrap();
            // Fetched a year ago: expired.
            c.put(
                "osm-standard",
                TileId::new(4, 9, 6).unwrap(),
                "png",
                b"old",
                now() - 365 * 86_400,
            )
            .unwrap();
        }
        let m = MapService::open(&cache, &d.join("config/map.json")).unwrap();
        m.set_options(100, 30, false).unwrap();
        let s = m.serve("/osm-standard/4/9/5");
        assert_eq!(
            (s.status, s.mime, s.body.as_slice()),
            (200, "image/png", &b"fresh"[..])
        );
        assert_eq!(s.origin, Some(Origin::Cache));
        let s = m.serve("/osm-standard/4/9/6");
        assert_eq!((s.status, s.body.as_slice()), (200, &b"old"[..]));
        assert_eq!(s.origin, Some(Origin::Stale));
        assert_eq!(
            m.serve("/osm-standard/4/9/7").status,
            404,
            "not cached, no network"
        );
        assert_eq!(m.serve("/no-such-provider/4/9/5").status, 404);
        // A download needs the network.
        let b = Bbox {
            south: 41.0,
            west: 29.0,
            north: 41.01,
            east: 29.01,
        };
        assert!(m.start_download("usgs-imagery", b, 10, 12).is_err());
        // The settings were stored.
        let again = MapService::open(&cache, &d.join("config/map.json")).unwrap();
        assert!(!again.settings().use_network);
        assert_eq!(again.settings().cache_limit_mb, 100);
    }

    #[test]
    fn a_user_provider_is_stored_without_sending_its_key_back() {
        let d = scratch("userprov");
        let m = MapService::open(&d.join("cache"), &d.join("map.json")).unwrap();
        let def = UserProvider {
            id: "user-keyed".into(),
            name: "Keyed".into(),
            url: "https://k.example/{z}/{x}/{y}.png?k={key}".into(),
            subdomains: vec![],
            min_zoom: 0,
            max_zoom: 18,
            tile_size: 256,
            format: TileFormat::Png,
            attribution: "© K".into(),
            attribution_url: String::new(),
            key: Some("TOPSECRET".into()),
            offline_allowed: false,
        };
        m.save_user_provider(def.clone()).unwrap();
        assert!(
            m.providers()
                .iter()
                .any(|p| p.id == "user-keyed" && p.has_key)
        );
        let view = serde_json::to_string(&m.settings()).unwrap();
        assert!(!view.contains("TOPSECRET"), "{view}");
        assert!(view.contains("\"has_key\":true"));
        // Editing without a key keeps the stored one.
        m.save_user_provider(UserProvider {
            name: "Renamed".into(),
            key: None,
            ..def.clone()
        })
        .unwrap();
        assert!(
            m.providers()
                .iter()
                .any(|p| p.name == "Renamed" && p.has_key)
        );
        // A broken definition is refused and nothing changes.
        assert!(
            m.save_user_provider(UserProvider {
                url: "https://k.example/{z}".into(),
                ..def
            })
            .is_err()
        );
        m.delete_user_provider("user-keyed").unwrap();
        assert!(m.delete_user_provider("user-keyed").is_err());
        assert!(!m.providers().iter().any(|p| p.user));
    }
}

mod network {
    //! Against the real tile servers: ignored by default (`bash derle.sh
    //! test --test map -- --ignored`). Fetches one zoom-0 tile per bundled
    //! provider, then reads it back from the cache.
    use super::scratch;
    use oxideck::map_provider::bundled;
    use oxideck::map_service::{MapService, Origin};

    #[test]
    #[ignore = "uses the network"]
    fn one_tile_per_bundled_provider_is_fetched_then_served_from_the_cache() {
        let d = scratch("network");
        let m = MapService::open(&d.join("cache"), &d.join("map.json")).unwrap();
        for p in bundled() {
            let path = format!("/{}/0/0/0", p.id);
            let first = m.serve(&path);
            assert_eq!(first.status, 200, "{}", p.id);
            assert_eq!(first.origin, Some(Origin::Network), "{}", p.id);
            assert!(first.mime.starts_with("image/"), "{}: {}", p.id, first.mime);
            let again = m.serve(&path);
            assert_eq!(again.origin, Some(Origin::Cache), "{}", p.id);
            assert_eq!(again.body, first.body);
        }
        assert_eq!(m.cache_stats().tiles, bundled().len() as u64);
    }
}

// SPDX-License-Identifier: GPL-3.0-or-later
//! Terrain elevation: decoding the encodings, PNG tiles, bilinear ground
//! heights across tile edges, the antimeridian and the Mercator edge, the
//! mission profile and its clearance check, the vehicle's height above
//! ground, the elevation provider definitions and the terrain service
//! working from the cache. No test touches the network except the one
//! marked ignored.

use oxideck::flown_path::FlightModel;
use oxideck::map_provider::TileFormat;
use oxideck::terrain::*;
use oxideck::tile_math::{self, TileId};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

/// A fresh, empty folder for one test.
fn scratch(name: &str) -> PathBuf {
    static N: AtomicU32 = AtomicU32::new(0);
    let d = std::env::temp_dir().join(format!(
        "oxideck-terrain-test-{}-{name}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A Terrarium PNG of `size` x `size` from a height per pixel (`None`: a
/// transparent pixel).
fn terrarium_png(size: u32, h: impl Fn(u32, u32) -> Option<f32>) -> Vec<u8> {
    let mut data = Vec::new();
    for y in 0..size {
        for x in 0..size {
            match h(x, y) {
                Some(v) => {
                    let [r, g, b] = encode_terrarium(v).unwrap();
                    data.extend_from_slice(&[r, g, b, 255]);
                }
                None => data.extend_from_slice(&[0, 0, 0, 0]),
            }
        }
    }
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, size, size);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header().unwrap();
        w.write_image_data(&data).unwrap();
    }
    out
}

/// Tiles made on demand from a height per global pixel (column, row at
/// the zoom), with some tiles missing.
struct Procedural<F: Fn(u64, u64) -> f32> {
    z: u8,
    size: u32,
    f: F,
    missing: Vec<TileId>,
    asked: Vec<TileId>,
}

impl<F: Fn(u64, u64) -> f32> Procedural<F> {
    fn new(z: u8, size: u32, f: F) -> Self {
        Self {
            z,
            size,
            f,
            missing: Vec::new(),
            asked: Vec::new(),
        }
    }
}

impl<F: Fn(u64, u64) -> f32> TileSource for Procedural<F> {
    fn tile(&mut self, t: TileId) -> Option<Arc<ElevationTile>> {
        self.asked.push(t);
        if t.z != self.z || self.missing.contains(&t) {
            return None;
        }
        let s = u64::from(self.size);
        let mut h = Vec::new();
        for y in 0..s {
            for x in 0..s {
                h.push((self.f)(u64::from(t.x) * s + x, u64::from(t.y) * s + y));
            }
        }
        ElevationTile::from_heights(t, self.size, h).map(Arc::new)
    }
}

/// The latitude/longitude of a global pixel centre at zoom `z`.
fn pixel_centre(z: u8, size: u32, gx: f64, gy: f64) -> (f64, f64) {
    let n = f64::from(1u32 << z) * f64::from(size);
    let lon = (gx + 0.5) / n * 360.0 - 180.0;
    let lat = (std::f64::consts::PI * (1.0 - 2.0 * (gy + 0.5) / n))
        .sinh()
        .atan()
        .to_degrees();
    (lat, lon)
}

mod decoding {
    use super::*;

    #[test]
    fn terrarium_decodes_the_documented_example() {
        // Terrain Tiles formats page: rgb(137, 219, 68) is 2523.265625 m.
        assert_eq!(
            decode_pixel(TileFormat::TerrariumPng, 137, 219, 68),
            Some(2_523.265_6)
        );
        assert_eq!(decode_pixel(TileFormat::TerrariumPng, 128, 0, 0), Some(0.0));
    }

    #[test]
    fn mapbox_terrain_rgb_decodes_sea_level() {
        // 1 * 65536 + 134 * 256 + 160 = 100000 -> 0 m.
        assert_eq!(
            decode_pixel(TileFormat::MapboxRgbPng, 1, 134, 160),
            Some(0.0)
        );
    }

    #[test]
    fn fill_values_and_picture_formats_give_no_height() {
        // Black in Terrarium is -32768 m: a fill value, not a height.
        assert_eq!(decode_pixel(TileFormat::TerrariumPng, 0, 0, 0), None);
        assert_eq!(decode_pixel(TileFormat::TerrariumPng, 255, 255, 255), None);
        // Black in Terrain-RGB is -10000 m: inside the range, a height.
        assert!(decode_pixel(TileFormat::MapboxRgbPng, 0, 0, 0).is_some());
        assert_eq!(decode_pixel(TileFormat::Png, 128, 0, 0), None);
        assert_eq!(decode_pixel(TileFormat::Jpeg, 128, 0, 0), None);
    }

    #[test]
    fn terrarium_round_trips_to_a_256th_of_a_metre() {
        for h in [-10_900.0f32, -1.5, 0.0, 0.004, 812.25, 8848.86] {
            let [r, g, b] = encode_terrarium(h).unwrap();
            let back = decode_pixel(TileFormat::TerrariumPng, r, g, b).unwrap();
            assert!((back - h).abs() <= 1.0 / 256.0, "{h} -> {back}");
        }
        assert_eq!(encode_terrarium(40_000.0), None);
    }

    #[test]
    fn a_png_tile_decodes_with_transparent_pixels_as_voids() {
        let t = TileId::new(3, 2, 1).unwrap();
        let bytes = terrarium_png(16, |x, y| {
            (x != 5 || y != 7).then(|| f32::from(u16::try_from(x * 10 + y).unwrap()))
        });
        let tile = ElevationTile::from_png(t, TileFormat::TerrariumPng, &bytes).unwrap();
        assert_eq!(tile.size, 16);
        assert_eq!(tile.get(0, 0), Some(0.0));
        assert_eq!(tile.get(3, 2), Some(32.0));
        assert_eq!(tile.get(15, 15), Some(165.0));
        assert_eq!(tile.get(5, 7), None, "transparent: void");
        assert_eq!(tile.get(16, 0), None, "outside the tile");
    }

    #[test]
    fn broken_or_wrong_tiles_are_refused_without_panicking() {
        let t = TileId::new(3, 2, 1).unwrap();
        assert!(ElevationTile::from_png(t, TileFormat::TerrariumPng, b"<html>").is_err());
        assert!(ElevationTile::from_png(t, TileFormat::TerrariumPng, &[]).is_err());
        let ok = terrarium_png(8, |_, _| Some(1.0));
        assert!(ElevationTile::from_png(t, TileFormat::TerrariumPng, &ok[..ok.len() / 2]).is_err());
        assert!(
            ElevationTile::from_png(t, TileFormat::Png, &ok).is_err(),
            "a picture format holds no heights"
        );
        // Not square.
        let mut out = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut out, 4, 2);
            enc.set_color(png::ColorType::Rgb);
            let mut w = enc.write_header().unwrap();
            w.write_image_data(&[128u8; 4 * 2 * 3]).unwrap();
        }
        assert!(ElevationTile::from_png(t, TileFormat::TerrariumPng, &out).is_err());
        assert!(ElevationTile::from_heights(t, 4, vec![0.0; 15]).is_none());
    }
}

mod sampling {
    use super::*;

    const Z: u8 = 4;
    const S: u32 = 8;

    #[test]
    fn a_pixel_centre_reads_its_own_height_and_between_centres_is_bilinear() {
        // Height = global column * 10 + global row.
        let mut src = Procedural::new(Z, S, |x, y| (x * 10 + y) as f32);
        let (lat, lon) = pixel_centre(Z, S, 70.0, 50.0);
        let h = ground_at(lat, lon, Z, S, &mut src).unwrap();
        assert!((h - 750.0).abs() < 0.01, "{h}");
        // Half way to the next column: +5.
        let (lat, lon) = pixel_centre(Z, S, 70.5, 50.0);
        let h = ground_at(lat, lon, Z, S, &mut src).unwrap();
        assert!((h - 755.0).abs() < 0.01, "{h}");
    }

    #[test]
    fn across_a_tile_edge_the_neighbouring_tile_is_read() {
        let mut src = Procedural::new(Z, S, |x, _| x as f32);
        // Global column 79.5 is the edge between tiles x=9 and x=10.
        let (lat, lon) = pixel_centre(Z, S, 79.5, 50.0);
        let h = ground_at(lat, lon, Z, S, &mut src).unwrap();
        assert!((h - 79.5).abs() < 0.01, "{h}");
        assert!(src.asked.iter().any(|t| t.x == 9) && src.asked.iter().any(|t| t.x == 10));
    }

    #[test]
    fn a_missing_neighbour_gives_no_height_at_the_edge_only() {
        let mut src = Procedural::new(Z, S, |x, _| x as f32);
        src.missing.push(TileId::new(Z, 10, 6).unwrap());
        let (lat, lon) = pixel_centre(Z, S, 79.5, 50.0);
        assert_eq!(ground_at(lat, lon, Z, S, &mut src), Err(Unknown::NoTile));
        let (lat, lon) = pixel_centre(Z, S, 76.0, 50.0);
        assert!(ground_at(lat, lon, Z, S, &mut src).is_ok());
    }

    #[test]
    fn a_void_pixel_among_the_four_gives_no_height() {
        let mut src = Procedural::new(
            Z,
            S,
            |x, y| if (x, y) == (71, 50) { f32::NAN } else { 100.0 },
        );
        let (lat, lon) = pixel_centre(Z, S, 70.5, 50.0);
        assert_eq!(ground_at(lat, lon, Z, S, &mut src), Err(Unknown::Void));
        let (lat, lon) = pixel_centre(Z, S, 68.0, 50.0);
        assert_eq!(ground_at(lat, lon, Z, S, &mut src), Ok(100.0));
    }

    #[test]
    fn the_antimeridian_wraps_to_the_first_column() {
        let w = u64::from(S) << Z;
        let mut src = Procedural::new(Z, S, move |x, _| {
            if x == w - 1 {
                10.0
            } else if x == 0 {
                20.0
            } else {
                0.0
            }
        });
        // At 180° the point is half way between the last column and the first.
        let lat = 10.0;
        let east = ground_at(lat, 180.0, Z, S, &mut src).unwrap();
        let west = ground_at(lat, -180.0, Z, S, &mut src).unwrap();
        assert!((east - 15.0).abs() < 0.01, "{east}");
        assert!((west - 15.0).abs() < 0.01, "{west}");
        // Longitudes past 180 wrap.
        assert_eq!(ground_at(lat, 540.0, Z, S, &mut src), Ok(east));
        assert_eq!(wrap_lon(181.0), -179.0);
    }

    #[test]
    fn high_latitudes_are_read_to_the_mercator_edge_and_refused_past_it() {
        let mut src = Procedural::new(Z, S, |_, y| y as f32);
        assert!(ground_at(85.0, 10.0, Z, S, &mut src).is_ok());
        assert!(ground_at(-85.0, 10.0, Z, S, &mut src).is_ok());
        // On the very edge the row is clamped, not read past the grid.
        assert!(ground_at(tile_math::MAX_LAT_DEG, 10.0, Z, S, &mut src).is_ok());
        assert_eq!(ground_at(86.0, 10.0, Z, S, &mut src), Err(Unknown::Outside));
        assert_eq!(
            ground_at(-90.0, 10.0, Z, S, &mut src),
            Err(Unknown::Outside)
        );
        assert_eq!(
            ground_at(f64::NAN, 10.0, Z, S, &mut src),
            Err(Unknown::Outside)
        );
        assert_eq!(
            ground_at(10.0, f64::INFINITY, Z, S, &mut src),
            Err(Unknown::Outside)
        );
        assert_eq!(
            ground_at(10.0, 10.0, 30, S, &mut src),
            Err(Unknown::Outside)
        );
    }

    #[test]
    fn a_tile_of_another_size_is_not_read_as_this_one() {
        let mut src = Procedural::new(Z, 16, |_, _| 5.0);
        assert_eq!(ground_at(10.0, 10.0, Z, S, &mut src), Err(Unknown::NoTile));
    }
}

mod profiles {
    use super::*;

    const Z: u8 = 13;
    const S: u32 = 256;
    const HOME: Home = Home {
        lat: 39.9334,
        lon: 32.85,
    };

    /// Global pixel row of a latitude.
    fn row(lat: f64) -> f64 {
        tile_math::y_frac(lat, Z) * f64::from(S)
    }

    fn pt(n: f64, e: f64, alt: f32, item: Option<u32>) -> PlanPoint {
        PlanPoint {
            n,
            e,
            alt,
            item,
            kind: if item.is_none() {
                PointKind::Home
            } else {
                PointKind::Waypoint
            },
            accept_m: 0.0,
        }
    }

    fn kind(mut p: PlanPoint, k: PointKind) -> PlanPoint {
        p.kind = k;
        p
    }

    /// The user's clearance, no model margin, Oxipilot's flight model.
    fn chk(clearance_m: f32, step_m: f32, max_samples: usize) -> Check {
        Check {
            clearance_m,
            margin_m: 0.0,
            step_m,
            max_samples,
            model: FlightModel::default(),
        }
    }

    /// Take-off to 30 m, 1000 m north, back home, land.
    fn route() -> Vec<PlanPoint> {
        vec![
            pt(0.0, 0.0, 0.0, None),
            kind(pt(0.0, 0.0, 30.0, Some(0)), PointKind::Takeoff),
            pt(1000.0, 0.0, 30.0, Some(1)),
            pt(0.0, 0.0, 30.0, Some(2)),
            kind(pt(0.0, 0.0, 0.0, Some(3)), PointKind::Land),
        ]
    }

    #[test]
    fn flat_ground_keeps_the_planned_height_above_ground() {
        let mut src = Procedural::new(Z, S, |_, _| 900.0);
        let p = profile(HOME, &route(), &chk(20.0, 20.0, 3000), Z, S, &mut src);
        assert_eq!(p.home_ground_m, Some(900.0));
        assert!(p.clear, "{p:?}");
        for s in &p.samples {
            assert_eq!(s.ground_m, Some(0.0));
            assert_eq!(s.agl_m, Some(s.flown_m));
            assert!(s.flown_m <= s.alt_m + 1e-3, "never above the plan: {s:?}");
        }
        assert_eq!(p.points[2].agl_m, Some(30.0));
        // Take-off and landing are climbs in place: not checked.
        assert!(p.legs[0].vertical && p.legs[3].vertical);
        assert!(!p.legs[0].below);
        assert!((p.total_m - 2000.0).abs() < 0.1);
    }

    #[test]
    fn a_hill_under_a_leg_is_found_with_its_depth_and_place() {
        // Ground 900 m, 960 m from 500 m north of home.
        let ridge = row(HOME.lat + 500.0 / M_PER_DEG);
        let mut src = Procedural::new(
            Z,
            S,
            move |_, y| if (y as f64) < ridge { 960.0 } else { 900.0 },
        );
        let p = profile(HOME, &route(), &chk(20.0, 10.0, 3000), Z, S, &mut src);
        assert!(!p.clear);
        let out = &p.legs[1];
        assert!(out.below);
        let min = out.min_agl_m.unwrap();
        assert!((min - -30.0).abs() < 0.01, "30 m below ground: {min}");
        // At the hill's first pixel: the highest of the four around a
        // sample reaches up to one pixel (about 15 m here) before its edge.
        assert!((470.0..=505.0).contains(&out.min_at_m), "{}", out.min_at_m);
        assert_eq!(p.points[2].agl_m, Some(-30.0));
        assert_eq!(p.points[2].ground_m, Some(60.0));
        // Above the hill, well clear: no warning at a lower clearance.
        let low = profile(
            HOME,
            &[
                pt(0.0, 0.0, 0.0, None),
                pt(0.0, 0.0, 100.0, Some(0)),
                pt(1000.0, 0.0, 100.0, Some(1)),
            ],
            &chk(20.0, 10.0, 3000),
            Z,
            S,
            &mut src,
        );
        assert!(low.clear);
    }

    #[test]
    fn a_leg_over_unknown_terrain_is_not_clear_and_shows_no_number() {
        let mut src = Procedural::new(Z, S, |_, _| 900.0);
        let far = tile_math::tile_at(HOME.lat + 3000.0 / M_PER_DEG, HOME.lon, Z).unwrap();
        let home_tile = tile_math::tile_at(HOME.lat, HOME.lon, Z).unwrap();
        assert_ne!(far, home_tile);
        src.missing.push(far);
        let r = [
            pt(0.0, 0.0, 0.0, None),
            pt(0.0, 0.0, 50.0, Some(0)),
            pt(3000.0, 0.0, 50.0, Some(1)),
        ];
        let p = profile(HOME, &r, &chk(20.0, 20.0, 3000), Z, S, &mut src);
        assert!(!p.clear);
        assert!(p.legs[1].unknown > 0 && !p.legs[1].below);
        assert_eq!(p.points[2].agl_m, None);
        assert_eq!(p.points[2].why, Some(Unknown::NoTile));
    }

    #[test]
    fn without_the_ground_at_home_nothing_is_known() {
        let mut src = Procedural::new(Z, S, |_, _| 900.0);
        src.missing
            .push(tile_math::tile_at(HOME.lat, HOME.lon, Z).unwrap());
        let p = profile(HOME, &route(), &chk(20.0, 20.0, 3000), Z, S, &mut src);
        assert_eq!(p.home_why, Some(Unknown::NoTile));
        assert!(p.samples.iter().all(|s| s.agl_m.is_none()));
        assert!(!p.clear);
    }

    #[test]
    fn a_long_route_is_sampled_within_the_budget() {
        let mut src = Procedural::new(Z, S, |_, _| 0.0);
        let r = [pt(0.0, 0.0, 10.0, None), pt(50_000.0, 0.0, 10.0, Some(0))];
        let p = profile(HOME, &r, &chk(5.0, 5.0, 500), Z, S, &mut src);
        assert!(p.samples.len() <= 502, "{}", p.samples.len());
        assert!(p.step_m >= 100.0);
    }

    #[test]
    fn odd_input_does_not_panic() {
        let mut src = Procedural::new(Z, S, |_, _| 0.0);
        assert!(
            profile(HOME, &[], &chk(20.0, 20.0, 100), Z, S, &mut src)
                .legs
                .is_empty()
        );
        let r = [
            pt(0.0, 0.0, 10.0, None),
            pt(f64::NAN, 1e30, f32::NAN, Some(0)),
        ];
        let _ = profile(HOME, &r, &chk(f32::NAN, 0.0, 0), Z, S, &mut src);
        let pole = Home {
            lat: 89.9,
            lon: 179.9,
        };
        let p = profile(pole, &route(), &chk(20.0, 20.0, 100), Z, S, &mut src);
        assert_eq!(p.home_why, Some(Unknown::Outside));
    }

    /// Ground `h` m above the rest (900 m) between `from_m` and `to_m` north
    /// of home, by pixel rows.
    fn band(from_m: f64, to_m: f64, h: f32) -> impl Fn(u64, u64) -> f32 {
        let (south, north) = (
            row(HOME.lat + from_m / M_PER_DEG),
            row(HOME.lat + to_m / M_PER_DEG),
        );
        move |_, y| {
            let y = y as f64 + 0.5;
            if y > north && y < south {
                900.0 + h
            } else {
                900.0
            }
        }
    }

    /// The straight line between the points clears the ground everywhere
    /// past the take-off.
    fn line_clears(p: &Profile, clearance: f32) -> bool {
        p.samples
            .iter()
            .filter(|s| s.d_m > 0.0)
            .all(|s| s.ground_m.is_some_and(|g| s.alt_m - g >= clearance))
    }

    #[test]
    fn a_descending_leg_is_flown_low_early_and_the_check_sees_it() {
        // Take-off to 60 m, then down to 20 m over 400 m north: the line
        // sinks 1 m in 10, the vehicle 1 m/s at 3 m/s (1 in 3). A hill 25 m
        // high 150..200 m north: the line passes it at 40..45 m, the vehicle
        // is already near 20 m there.
        let mut src = Procedural::new(Z, S, band(150.0, 200.0, 25.0));
        let r = [
            pt(0.0, 0.0, 0.0, None),
            kind(pt(0.0, 0.0, 60.0, Some(0)), PointKind::Takeoff),
            pt(400.0, 0.0, 20.0, Some(1)),
        ];
        let p = profile(HOME, &r, &chk(10.0, 5.0, 3000), Z, S, &mut src);
        assert!(line_clears(&p, 10.0), "the straight line passes");
        let leg = &p.legs[1];
        assert!(leg.below && !p.clear, "{leg:?}");
        let min = leg.min_agl_m.unwrap();
        assert!(min < 0.0, "the flown path is below the hill top: {min}");
        assert!((135.0..=215.0).contains(&leg.min_at_m), "{}", leg.min_at_m);
        // Early on the leg the flown path is well below the line.
        let s = p.samples.iter().find(|s| s.d_m >= 100.0).unwrap();
        assert!(s.alt_m - s.flown_m > 15.0, "{s:?}");
    }

    #[test]
    fn a_steep_climbing_leg_arrives_before_it_has_climbed() {
        // From 10 m to 160 m over 90 m north: the vehicle crosses in about
        // 30 s and climbs at 2.5 m/s, so it arrives near 85 m and climbs the
        // rest in place. Ground 100 m high from 75 m north on.
        let mut src = Procedural::new(Z, S, band(75.0, 400.0, 100.0));
        let r = [
            pt(0.0, 0.0, 0.0, None),
            kind(pt(0.0, 0.0, 10.0, Some(0)), PointKind::Takeoff),
            pt(90.0, 0.0, 160.0, Some(1)),
        ];
        let p = profile(HOME, &r, &chk(5.0, 2.0, 3000), Z, S, &mut src);
        assert!(line_clears(&p, 5.0), "the straight line passes");
        let leg = &p.legs[1];
        assert!(leg.below && !p.clear, "{leg:?}");
        let end = p.samples.last().unwrap();
        assert!(
            end.flown_m < 120.0,
            "not yet climbed at the waypoint: {end:?}"
        );
        assert!(end.flown_m > 60.0, "{end:?}");
    }

    #[test]
    fn the_vehicle_s_climb_rate_changes_the_path() {
        let mut src = Procedural::new(Z, S, |_, _| 900.0);
        let r = [
            pt(0.0, 0.0, 0.0, None),
            kind(pt(0.0, 0.0, 10.0, Some(0)), PointKind::Takeoff),
            pt(90.0, 0.0, 160.0, Some(1)),
        ];
        let at_end = |model: FlightModel, src: &mut Procedural<_>| {
            let c = Check {
                model,
                ..chk(5.0, 2.0, 3000)
            };
            let p = profile(HOME, &r, &c, Z, S, src);
            assert_eq!(p.model.climb_max_mps, model.climb_max_mps);
            p.samples.last().unwrap().flown_m
        };
        let slow = at_end(FlightModel::default(), &mut src);
        let fast = at_end(
            FlightModel {
                climb_max_mps: 6.0,
                ..FlightModel::default()
            },
            &mut src,
        );
        assert!(fast > slow + 20.0, "{fast} vs {slow}");
    }

    #[test]
    fn a_leg_is_clear_a_caution_or_a_failure_by_clearance_and_margin() {
        // Flat ground; three level legs at 60 m, 30 m and 15 m above it.
        let mut src = Procedural::new(Z, S, |_, _| 900.0);
        let r = [
            pt(0.0, 0.0, 0.0, None),
            kind(pt(0.0, 0.0, 60.0, Some(0)), PointKind::Takeoff),
            pt(500.0, 0.0, 60.0, Some(1)),
            pt(500.0, 0.0, 30.0, Some(2)),
            pt(0.0, 0.0, 30.0, Some(3)),
            pt(0.0, 0.0, 15.0, Some(4)),
            pt(500.0, 0.0, 15.0, Some(5)),
        ];
        // 20 m clearance, twice SRTM's 16 m as the model margin.
        let c = Check {
            margin_m: 32.0,
            ..chk(20.0, 10.0, 3000)
        };
        let p = profile(HOME, &r, &c, Z, S, &mut src);
        assert_eq!((p.clearance_m, p.margin_m, p.caution_m), (20.0, 32.0, 52.0));
        let state = |i: usize| (p.legs[i].below, p.legs[i].caution);
        assert_eq!(state(1), (false, false), "60 m: clear of 20 + 32 m");
        assert_eq!(state(3), (false, true), "30 m: above 20 m, inside 52 m");
        assert_eq!(state(5), (true, false), "15 m: below the 20 m clearance");
        assert!(!p.clear && p.caution);
        // Without the failing leg the plan is clear, with a caution.
        let p = profile(HOME, &r[..5], &c, Z, S, &mut src);
        assert!(p.clear && p.caution, "a caution is not a failure");
        // Without a margin a 30 m leg is plainly clear.
        let p = profile(HOME, &r[..5], &chk(20.0, 10.0, 3000), Z, S, &mut src);
        assert!(p.clear && !p.caution && p.caution_m == 20.0);
        // A bad margin counts as none, never as a negative one.
        let c = Check {
            margin_m: -5.0,
            ..chk(20.0, 10.0, 3000)
        };
        assert_eq!(profile(HOME, &r, &c, Z, S, &mut src).caution_m, 20.0);
    }

    #[test]
    fn a_ridge_between_pixel_centres_is_checked_at_its_top() {
        // One pixel row 50 m high; the leg runs east exactly between its
        // centre and the next row's, where the bilinear value is half.
        let ridge = row(HOME.lat + 300.0 / M_PER_DEG).floor();
        let mut src = Procedural::new(
            Z,
            S,
            move |_, y| if y as f64 == ridge { 950.0 } else { 900.0 },
        );
        let (lat, _) = pixel_centre(Z, S, 0.0, ridge + 0.5);
        let n = (lat - HOME.lat) * M_PER_DEG;
        let (_, lon) = ned_to_geo(HOME, n, 200.0);
        let bilinear = ground_at(lat, lon, Z, S, &mut src).unwrap();
        let top = ground_max_at(lat, lon, Z, S, &mut src).unwrap();
        assert!((bilinear - 925.0).abs() < 0.5, "{bilinear}");
        assert_eq!(top, 950.0);
        assert_eq!(ground_min_at(lat, lon, Z, S, &mut src), Ok(900.0));
        let r = [
            pt(0.0, 0.0, 0.0, None),
            kind(pt(0.0, 0.0, 40.0, Some(0)), PointKind::Takeoff),
            pt(n - 50.0, 0.0, 40.0, Some(1)),
            pt(n, 50.0, 40.0, Some(2)),
            pt(n, 500.0, 40.0, Some(3)),
        ];
        let p = profile(HOME, &r, &chk(10.0, 10.0, 3000), Z, S, &mut src);
        // Bilinear would put it 25 m above ground (clear of 10 m); the top
        // of the ridge is 10 m under the leg.
        let leg = &p.legs[3];
        assert!(leg.below, "{leg:?}");
        assert!((leg.min_agl_m.unwrap() - -10.0).abs() < 0.5, "{leg:?}");
    }
}

mod vehicle {
    use super::*;

    const Z: u8 = 13;
    const S: u32 = 256;

    fn input() -> VehicleInput {
        VehicleInput {
            lat_1e7: 399_344_000,
            lon_1e7: 328_500_000,
            height_m: 40.0,
            home_lat_1e7: 399_334_000,
            home_lon_1e7: 328_500_000,
            global: true,
            position: true,
            home: true,
            home_on_ground: true,
        }
    }

    #[test]
    fn height_above_ground_counts_the_ground_difference_from_home() {
        // Ground rises northwards, one metre per pixel row, 1000 m at home.
        let home_row = tile_math::y_frac(39.9334, Z) * f64::from(S);
        let mut src = Procedural::new(Z, S, move |_, y| (1000.0 + home_row - y as f64) as f32);
        let a = vehicle_agl(input(), Z, S, &mut src);
        let (g, hg) = (a.ground_m.unwrap(), a.home_ground_m.unwrap());
        assert!(g > hg, "the vehicle is north, uphill");
        assert_eq!(a.agl_m, Some(40.0 + hg - g));
        assert_eq!(a.why, None);
    }

    #[test]
    fn nothing_is_shown_when_a_reference_is_missing_or_untrusted() {
        let mut src = Procedural::new(Z, S, |_, _| 900.0);
        let cases = [
            VehicleInput {
                global: false,
                ..input()
            },
            VehicleInput {
                home: false,
                ..input()
            },
            VehicleInput {
                position: false,
                ..input()
            },
            VehicleInput {
                height_m: f32::NAN,
                ..input()
            },
            VehicleInput {
                home_on_ground: false,
                ..input()
            },
        ];
        for v in cases {
            let a = vehicle_agl(v, Z, S, &mut src);
            assert_eq!(a.agl_m, None, "{v:?}");
            assert!(a.why.is_some(), "{v:?}");
        }
        let mut gone = Procedural::new(Z, S, |_, _| 900.0);
        gone.missing
            .push(tile_math::tile_at(39.9344, 32.85, Z).unwrap());
        let a = vehicle_agl(input(), Z, S, &mut gone);
        assert_eq!(a.agl_m, None);
        assert!(a.why.unwrap().contains("under the vehicle"));
        let mut void = Procedural::new(Z, S, |_, _| f32::NAN);
        assert_eq!(vehicle_agl(input(), Z, S, &mut void).agl_m, None);
    }
}

mod providers {
    use oxideck::map_provider::*;

    #[test]
    fn the_bundled_terrain_provider_is_an_open_elevation_source() {
        let p = bundled()
            .iter()
            .find(|p| p.id == "aws-terrain-terrarium")
            .unwrap();
        assert_eq!(p.kind, TileKind::Elevation);
        assert_eq!(p.format, TileFormat::TerrariumPng);
        assert_eq!(p.sample_zoom, 13);
        assert!(!p.needs_key);
        assert_eq!(p.offline.mode, OfflineMode::Limited);
        assert!(p.attribution.contains("U.S. Geological Survey"));
        assert_eq!(p.vertical_error_m, 16.0, "SRTM's stated error");
        // Image providers read at their deepest zoom.
        assert!(
            bundled()
                .iter()
                .filter(|p| p.kind == TileKind::Image)
                .all(|p| p.sample_zoom == p.max_zoom)
        );
    }

    const BASE: &str = r#"
name = "Test"
kind = "elevation"
format = "terrarium-png"
url = "https://example.org/{z}/{x}/{y}.png"
min_zoom = 0
max_zoom = 15
tile_size = 256
sample_zoom = 12
attribution = "Test"
attribution_url = "https://example.org"
coverage = "World"
max_connections = 2
[offline]
mode = "allowed"
rate_per_s = 1.0
reason = "test"
[policy]
url = "https://example.org/terms"
checked = "2026-11-21"
"#;

    #[test]
    fn an_elevation_file_needs_a_matching_encoding_and_a_sample_zoom() {
        assert!(Provider::parse("t.toml", BASE).is_ok());
        let wrong_kind = BASE.replace("kind = \"elevation\"", "kind = \"image\"");
        assert!(Provider::parse("t.toml", &wrong_kind).is_err());
        let picture = BASE.replace("terrarium-png", "png");
        assert!(Provider::parse("t.toml", &picture).is_err());
        let no_zoom = BASE.replace("sample_zoom = 12\n", "");
        assert!(Provider::parse("t.toml", &no_zoom).is_err());
        let past = BASE.replace("sample_zoom = 12", "sample_zoom = 16");
        assert!(Provider::parse("t.toml", &past).is_err());
        // The stated error: the default when absent, refused out of range
        // or on an image provider.
        assert_eq!(
            Provider::parse("t.toml", BASE).unwrap().vertical_error_m,
            DEFAULT_VERTICAL_ERROR_M
        );
        let stated = BASE.replace(
            "sample_zoom = 12",
            "sample_zoom = 12\nvertical_error_m = 4.0",
        );
        assert_eq!(
            Provider::parse("t.toml", &stated).unwrap().vertical_error_m,
            4.0
        );
        let negative = BASE.replace(
            "sample_zoom = 12",
            "sample_zoom = 12\nvertical_error_m = -1.0",
        );
        assert!(Provider::parse("t.toml", &negative).is_err());
        let image = stated
            .replace("kind = \"elevation\"", "kind = \"image\"")
            .replace("terrarium-png", "png")
            .replace("sample_zoom = 12\n", "");
        assert!(Provider::parse("t.toml", &image).is_err());
        let mapbox = BASE.replace("terrarium-png", "mapbox-rgb-png");
        assert_eq!(
            Provider::parse("t.toml", &mapbox).unwrap().format,
            TileFormat::MapboxRgbPng
        );
    }

    #[test]
    fn a_user_provider_in_an_elevation_encoding_is_an_elevation_provider() {
        let u = UserProvider {
            id: "user-dem".into(),
            name: "My DEM".into(),
            url: "https://dem.example/{z}/{x}/{y}.png?key={key}".into(),
            subdomains: vec![],
            min_zoom: 0,
            max_zoom: 14,
            tile_size: 512,
            format: TileFormat::MapboxRgbPng,
            attribution: "© DEM".into(),
            attribution_url: String::new(),
            key: Some("k".into()),
            offline_allowed: false,
        };
        let p = u.to_provider().unwrap();
        assert_eq!(p.kind, TileKind::Elevation);
        assert_eq!(p.sample_zoom, 14);
        assert_eq!(p.vertical_error_m, DEFAULT_VERTICAL_ERROR_M);
        assert_eq!(p.offline.mode, OfflineMode::Forbidden);
    }
}

mod service {
    use super::*;
    use oxideck::map_service::{MapService, MapSettings};
    use oxideck::terrain_service::{LatLon, TerrainService};
    use oxideck::tile_cache::TileCache;
    use oxideck::tile_math::Bbox;
    use std::time::{SystemTime, UNIX_EPOCH};

    const ID: &str = "aws-terrain-terrarium";

    fn now() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs()
    }

    #[test]
    fn ground_heights_come_from_the_cache_without_the_network() {
        let d = scratch("service");
        let cache = d.join("cache");
        let (lat, lon) = (39.9334, 32.85);
        let t = tile_math::tile_at(lat, lon, 13).unwrap();
        {
            let mut c = TileCache::open(&cache).unwrap();
            let png = terrarium_png(256, |_, _| Some(912.5));
            c.put(ID, t, "png", &png, now() - 400 * 86_400).unwrap();
        }
        let m = MapService::open(&cache, &d.join("map.json")).unwrap();
        m.set_options(100, 30, false).unwrap();
        let ts = TerrainService::new(m.clone());
        let a = ts.ground(&[
            LatLon { lat, lon },
            LatLon {
                lat: lat + 1.0,
                lon,
            },
            LatLon { lat: 89.0, lon },
        ]);
        assert_eq!(a.provider.as_ref().unwrap().id, ID);
        assert_eq!(a.points[0].m, Some(912.5), "an expired tile still serves");
        assert_eq!(a.points[1].why, Some(Unknown::NoTile));
        assert_eq!(a.points[2].why, Some(Unknown::Outside));
        // Terrain off: nothing, and why.
        m.set_terrain("off", 30.0).unwrap();
        let a = ts.ground(&[LatLon { lat, lon }]);
        assert!(a.provider.is_none());
        assert_eq!(a.points[0].why, Some(Unknown::NoProvider));
        assert!(
            m.set_terrain("osm-standard", 30.0).is_err(),
            "not an elevation provider"
        );
        m.set_terrain("", 45.0).unwrap();
        let again = MapService::open(&cache, &d.join("map.json")).unwrap();
        assert_eq!(again.settings().clearance_m, 45.0);
        assert_eq!(again.settings().terrain_active.as_deref(), Some(ID));
    }

    #[test]
    fn the_profile_says_which_parts_are_unknown() {
        let d = scratch("profile");
        let m = MapService::open(&d.join("cache"), &d.join("map.json")).unwrap();
        m.set_options(100, 30, false).unwrap();
        let ts = TerrainService::new(m);
        let a = ts.profile(
            Home {
                lat: 39.9334,
                lon: 32.85,
            },
            &[
                PlanPoint {
                    n: 0.0,
                    e: 0.0,
                    alt: 0.0,
                    item: None,
                    kind: PointKind::Home,
                    accept_m: 0.0,
                },
                PlanPoint {
                    n: 100.0,
                    e: 0.0,
                    alt: 20.0,
                    item: Some(0),
                    kind: PointKind::Waypoint,
                    accept_m: 0.0,
                },
            ],
            None,
            FlightModel::default(),
        );
        let p = a.profile.unwrap();
        assert_eq!(p.home_why, Some(Unknown::NoTile));
        // The bundled provider's 16 m, at home and at the point.
        assert_eq!(p.margin_m, 32.0);
        assert_eq!(a.provider.unwrap().vertical_error_m, 16.0);
        assert!(!p.clear);
        assert!(a.missing_tiles > 0);
    }

    #[test]
    fn settings_written_by_hand_are_brought_into_range() {
        let s = MapSettings {
            clearance_m: f32::NAN,
            terrain_provider: "../../etc".into(),
            ..MapSettings::default()
        }
        .sanitized();
        assert_eq!(s.clearance_m, 30.0);
        assert_eq!(s.terrain_provider, "");
        let s = MapSettings {
            clearance_m: 5000.0,
            ..MapSettings::default()
        }
        .sanitized();
        assert_eq!(s.clearance_m, 1000.0);
    }

    #[test]
    fn terrain_for_an_offline_area_goes_through_the_same_planner_and_caps() {
        let d = scratch("plan");
        let m = MapService::open(&d.join("cache"), &d.join("map.json")).unwrap();
        let b = Bbox {
            south: 39.9,
            west: 32.8,
            north: 39.95,
            east: 32.9,
        };
        let p = m.plan_terrain(ID, b).unwrap();
        assert!(p.ok, "{p:?}");
        assert_eq!((p.min_zoom, p.max_zoom), (13, 13));
        assert!(p.tiles >= 1 && p.tiles <= 9, "{}", p.tiles);
        // A whole country at zoom 13 is past the provider's cap.
        let big = Bbox {
            south: 36.0,
            west: 26.0,
            north: 42.0,
            east: 45.0,
        };
        let p = m.plan_terrain(ID, big).unwrap();
        assert!(!p.ok && p.note.unwrap().contains("at most"));
        assert!(m.plan_terrain("osm-standard", b).is_err());
        // Without the network nothing starts.
        m.set_options(100, 30, false).unwrap();
        assert!(
            m.start_download_with("usgs-imagery", b, 10, 12, Some(ID))
                .is_err()
        );
    }
}

mod network {
    //! Against the real server: ignored by default (`bash derle.sh test
    //! --test terrain -- --ignored`). Reads the ground at Everest's summit
    //! (two tiles at zoom 13 at most).
    use super::scratch;
    use oxideck::map_service::MapService;
    use oxideck::terrain_service::{LatLon, TerrainService};

    #[test]
    #[ignore = "uses the network"]
    fn everest_is_about_8800_m_high() {
        let d = scratch("network");
        let m = MapService::open(&d.join("cache"), &d.join("map.json")).unwrap();
        let ts = TerrainService::new(m.clone());
        let a = ts.ground(&[LatLon {
            lat: 27.988_1,
            lon: 86.925_0,
        }]);
        let h = a.points[0].m.expect("a height");
        assert!((8600.0..8900.0).contains(&h), "{h}");
        assert!(m.cache_stats().tiles >= 1);
    }
}

mod flown {
    use oxideck::flown_path::*;

    fn waypoint() -> Arrival {
        Arrival {
            accept_m: 1.0,
            below_m: 1.0,
            above_m: 1.0,
        }
    }

    #[test]
    fn a_descent_follows_the_rate_limits_not_the_line() {
        let m = FlightModel::default();
        let leg = fly_leg(&m, 300.0, 60.0, 20.0, waypoint());
        // 1 m/s down at up to 3 m/s across: no shallower than 1 in 3 once
        // under way, so 40 m down within about 130 m.
        assert!(leg.height_at(140.0) < 21.5, "{}", leg.height_at(140.0));
        assert!(leg.height_at(30.0) < 60.0 - 8.0, "{}", leg.height_at(30.0));
        // Never below the target.
        for d in [0.0, 50.0, 150.0, 299.0, 300.0] {
            assert!(leg.height_at(d) >= 20.0 - 0.01, "{d}: {}", leg.height_at(d));
        }
        assert!(!leg.timed_out);
        assert_eq!(leg.end_m, 20.0);
    }

    #[test]
    fn a_steep_climb_is_finished_in_place() {
        let m = FlightModel::default();
        let leg = fly_leg(&m, 30.0, 10.0, 110.0, waypoint());
        // 30 m at up to 3 m/s takes about 11 s: about 25 m of climb.
        let near_end = leg.height_at(28.0);
        assert!(near_end < 45.0 && near_end > 20.0, "{near_end}");
        // It arrives within the window below the target.
        assert!(leg.end_m > 108.9 && leg.end_m < 110.0, "{}", leg.end_m);
    }

    #[test]
    fn a_level_leg_stays_level() {
        let leg = fly_leg(&FlightModel::default(), 1000.0, 30.0, 30.0, waypoint());
        for d in [0.0, 1.0, 500.0, 999.0] {
            assert!((leg.height_at(d) - 30.0).abs() < 1e-3);
        }
    }

    #[test]
    fn the_tilt_limit_caps_the_acceleration() {
        let m = FlightModel::default();
        assert!((m.horizontal_accel_mps2() - 9.806_65 * 25f32.to_radians().tan()).abs() < 1e-3);
        let steep = FlightModel {
            tilt_max_deg: 45.0,
            ..m
        };
        assert_eq!(
            steep.horizontal_accel_mps2(),
            5.0,
            "the controller's own limit"
        );
    }

    #[test]
    fn the_ceiling_caps_a_target() {
        let m = FlightModel {
            ceiling_m: Some(115.0),
            ..FlightModel::default()
        };
        let leg = fly_leg(&m, 500.0, 100.0, 200.0, waypoint());
        assert!(leg.end_m <= 115.0, "{}", leg.end_m);
    }

    #[test]
    fn odd_numbers_take_the_defaults_and_do_not_panic() {
        let m = FlightModel {
            alt_p: f32::NAN,
            climb_max_mps: -3.0,
            speed_max_mps: 1e9,
            ..FlightModel::default()
        }
        .sanitized();
        assert_eq!(m, FlightModel::default());
        let leg = fly_leg(&m, f32::NAN, f32::INFINITY, 10.0, waypoint());
        assert!(leg.height_at(0.0).is_finite());
        let leg = fly_leg(&m, 0.0, 10.0, 10.0, waypoint());
        assert!(leg.height_at(5.0).is_finite());
    }
}

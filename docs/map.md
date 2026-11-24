<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
# The map

Terrain elevation (ground heights, height above ground, the mission
profile's clearance check) is in [Terrain elevation](#terrain-elevation).

FLY → **Map** (navbar button, key 4) shows the vehicle, its home, the
flown track and the MISSION plan on a real map. Tiles come from a list of
providers the user chooses from, are kept in a local cache, and an area can
be downloaded in advance for use without internet in the field, where the
provider's terms allow it. Oxipilot roadmap item D9.

![Map (outdated: the tab and ribbon names are from before the 2026-11 restructure; FLIGHT is now FLY)](screenshots/map.png)

## What it shows

| Item | From | Notes |
|---|---|---|
| Vehicle (arrow, turns with the heading) | `GLOBAL_POSITION_INT` `lat`/`lon` with a fix → frame `lat_1e7`, `lon_1e7`, `reported.global`; heading from `ATTITUDE` yaw | Without a fix the map says so at the top and shows no vehicle |
| Home (`H`) | `HOME_POSITION` if the vehicle sends it (`reported.home_from_vehicle`), else the session's first fix (the origin of north/east) → `home_lat_1e7`, `home_lon_1e7`, `reported.home` | A vehicle restart without `HOME_POSITION` takes the next fix as home, as north/east do |
| Track | Live frames, a point every 0.5 m, at most 20 000 points | *Clear trail* (ribbon) clears it and the 3D trail; a new source clears it |
| Mission plan (dashed, numbered) | PLAN tab's local plan (north/east from home) placed with the home position (111 320 m per degree, the back end's and the SITL's constant) | Drawn only when home is known; numbers are the route order (take-off point = home) |
| Attribution | The shown provider's text, bottom right, above the view's control bar, always | Clicking it opens the provider's link in the system browser |

Controls: *Follow* (ribbon) keeps the vehicle centred; dragging the map
turns it off. Navbar `+` / `-` zoom, `⛶` / F fits vehicle, track, home and
plan, H goes to home. *Layers* → MAP: the provider list and *Offline area…*;
the Trail and Mission plan switches apply to the map too. Chase / Top /
Free (keys 1-3) go back to the 3D view. The instruments (numbers, compass,
horizon) stay on top of the map. The chosen provider, the last map view and
whether the map is shown are remembered (`localStorage`).

## How tiles reach the map

```
Leaflet tile layer ── tile://localhost/<provider>/<z>/<x>/<y> ──► lib.rs (`tile:` protocol, 6 worker threads)
   (http://tile.localhost/... on Windows)                         │
                                                                  ▼
                                               map_service.rs  MapService::serve
                                                  1. tile_cache: fresh?  ──► answer
                                                  2. network off / failed 20 s ago? ──► stale tile, else 404
                                                  3. HTTPS GET (ureq, User-Agent, If-Modified-Since for a stale one;
                                                     at most `max_connections` per provider)
                                                  4. 200 image/* → store, evict over the limit; 304 → refresh the time
                                                  5. error → stale tile if any
```

- The web view never contacts a tile server: its CSP allows images only
  from itself, `data:` and the `tile:` protocol (`tauri.conf.json`).
- Every request carries `User-Agent: OxiDeck/<version> (ground station;
  +https://github.com/abcmakine/oxideck)`: the application and where it
  comes from, nothing about the user. No `Cache-Control: no-cache` is
  sent. No `Referer` (a native client; the OSM policy accepts that).
- A response that is not `image/png`, `image/jpeg` or `image/webp` (an
  HTML error page, for instance) is not stored.
- The cache keeps what the server sent (a "MIXED" server like USGS's may
  send JPEG and PNG); the extension follows the `Content-Type`.

## The cache

`<local app data>/org.oxipilot.gcs/map-cache/` (on Windows
`%LOCALAPPDATA%\org.oxipilot.gcs\map-cache`):

```
tiles/<provider id>/<z>/<x>/<y>.<ext>   the tile; its file time is when it was fetched or confirmed
areas.json                              offline areas
```

- **Refresh after** (SETTINGS → MAP, 7..365 days, default 30): an older
  tile is fetched again when the network is there (with
  `If-Modified-Since`); it is **never deleted for its age**, so in the
  field without internet the old tile is still shown. The 7-day floor is
  the OpenStreetMap policy's minimum for a cache that does not read the
  server's caching headers (OxiDeck does not parse `Cache-Control` yet).
- **Cache limit** (50..20 000 MB, default 500): when the tiles outside
  offline areas pass it, the ones used longest ago are deleted down to
  90 %. Tiles inside an offline area never count and are never evicted.
- **Use the network** off: no tile request leaves the computer; the map
  works from the cache alone.
- **Clear cache** deletes everything outside the offline areas.
- The index lives in memory, built by one scan at start; an unfinished
  write (`.part`) is removed then.

Settings and the user's providers are in `<config dir>/org.oxipilot.gcs/map.json`
(`%APPDATA%` on Windows); a value edited out of range by hand is brought
back into range at start.

## Offline areas

*Layers* → *Offline area…* opens a panel on the map:

![Offline area (outdated tab names: FLIGHT is now FLY)](screenshots/map-offline.png)

- The area is **the visible map**; pick a zoom range (cut to what the
  provider serves).
- Before starting it shows the **tile count, estimated size** (the cache's
  average tile size for that provider, else a typical size per format) and
  **time** at the provider's pace.
- **Download** runs on its own thread with **progress** (done of total,
  fetched, already cached, failed, bytes) and **Cancel**. Tiles already
  fresh in the cache are skipped and cost no request. After 10 failures in
  a row it stops with the reason.
- **Rate limit**: one request per `1 / rate_per_s` seconds, from the
  provider's definition (OpenTopoMap 1/s, USGS 4/s, user providers 4/s),
  and never more than one download at a time.
- **Refused or capped, with the reason shown**: a provider whose terms
  forbid downloading in advance is refused outright (OpenStreetMap); a
  "limited" provider is refused past its cap (OpenTopoMap: 2 000 tiles);
  every download is capped at 50 000 tiles. Nothing is silently cut: the
  panel names the count and the cap.
- The area is recorded when the download starts (so the size limit never
  evicts what it fetches) and dropped again if it is cancelled or stops;
  finished areas are listed under SAVED AREAS with *Show* and *Forget*
  (forgetting makes its tiles ordinary cache tiles).

![Refused (outdated tab names: FLIGHT is now FLY)](screenshots/map-offline-refused.png)

## Bundled providers

Only open sources are bundled, and only those whose terms clearly allow use
from a desktop application with attribution and without a key. Each is a
file in `map-providers/` (the file name is the id). Terms read on
**2026-11-21**:

| Provider (id) | Kind | Policy read | What it allows | Offline download in OxiDeck |
|---|---|---|---|---|
| OpenStreetMap (`osm-standard`) | Street map, world, z0-19 | <https://operations.osmfoundation.org/policies/tiles/> | Interactive viewing with attribution shown clearly on the map ("© OpenStreetMap contributors", not hidden); a unique, stable User-Agent naming the application; honour caching headers or keep tiles at least 7 days; conditional requests for expired tiles; a local cache is asked for. No numeric connection limit; best effort, heavy use may be blocked. URL exactly `https://tile.openstreetmap.org/{z}/{x}/{y}.png` | **Forbidden.** The policy prohibits bulk downloading (tiles "other than those a user is actively viewing"), pre-seeding areas, tile archives and "download for offline use" features. OxiDeck refuses with that reason; tiles the user looks at are cached (which the policy asks for) |
| OpenTopoMap (`opentopomap`) | Topographic map (OSM + SRTM), world, z0-17 | <https://opentopomap.org/about> | CC-BY-SA tiles, commercial use allowed, embedding in applications allowed as long as the volunteer server is not overloaded (it names mass downloads); attribution required (OSM contributors, SRTM, OpenTopoMap, CC-BY-SA); no service guarantee; the maintainers ask to be told about the use | **Limited**: 2 000 tiles per download, one tile per second. The page discourages mass downloads without a number; a small field area is the reading taken here (open question below) |
| USGS Imagery (`usgs-imagery`) | Aerial imagery, **United States and territories only**, z0-16 | <https://www.usgs.gov/faqs/what-are-terms-uselicensing-map-services-and-data-national-map> (and <https://apps.nationalmap.gov/help/HowTo.htm>) | Public domain, "no restrictions"; USGS encourages building the services into applications; a credit line is requested ("Map services and data available from U.S. Geological Survey, National Geospatial Program") | **Allowed**, paced at 4 tiles per second, capped at the global 50 000 |

**Aerial imagery outside the United States: no open source clearly
qualifies**, so none is bundled (see the candidates). A user with access to
a commercial imagery provider adds it in SETTINGS.

### Candidates left out

| Candidate | Why it is not bundled | Open question |
|---|---|---|
| EOX Sentinel-2 cloudless (`tiles.maps.eox.at`) | The licence summary (<https://cloudless.eox.at/documentation/license>, read 2026-11-21) puts non-commercial use under CC BY-NC-SA 4.0 and commercial use under a separate EOX commercial licence; OxiDeck is also distributed commercially. The terms for the public WMTS endpoint itself (use in applications, caching) are not stated | Whether EOX allows its public WMTS in a GPL + commercial desktop application (and bulk download); ask EOX, or buy the commercial licence |
| Esri World Imagery (`server.arcgisonline.com`) | Esri's terms tie use to an ArcGIS account / subscription, forbid systematic harvesting and redistribution of tiles and require a subscription for offline use (Esri terms-of-use summary; Esri product-specific terms E300) | Not an open source; a user with an ArcGIS account can add it as their own provider |
| NASA GIBS (`gibs.earthdata.nasa.gov`) | NASA's data policy is full and open, no key; but the global imagery is coarse (MODIS 250 m, Landsat WELD to ~zoom 12) and dated per day, not useful for flying a small vehicle; the attribution text and service limits were not found on the pages read | Worth bundling as a world overview layer? Needs the layer list (3857 tile matrix sets and levels) and GIBS's citation wording |

## Adding a provider

**Bundled** (in the repository, open sources only): add
`map-providers/<id>.toml` like the existing ones and list it in
`BUNDLED` in `src-tauri/src/map_provider.rs` (a test checks that every
file is listed). Fields: `name`, `kind` (`image`), `format` (`png`,
`jpeg`, `webp`), `url` (placeholders `{z}`, `{x}`, `{y}` or `{-y}` for
rows from the south, `{s}` with `subdomains`, `{key}`), `min_zoom`,
`max_zoom`, `tile_size` (256 or 512), `attribution`, `attribution_url`,
`coverage`, `max_connections` (1..6), `[offline]` `mode`
(`forbidden` / `limited` with `max_tiles` / `allowed`), `rate_per_s`,
`reason` (shown to the user), and `[policy]` `url` and `checked` (date).
Unknown fields are refused; errors name the file. Record the terms in the
table above in the same change. No code is specific to a provider.

**The user's own** (SETTINGS → MAP → *Providers*): name, URL template,
subdomains, zoom range, tile size, format, attribution (required: it is
shown on the map), attribution link, key (for `{key}`), and whether the
provider's terms allow downloading areas (off by default: then offline
download is refused). Stored in `map.json`, never in the repository; the
same checks as a bundled file apply. **The key** is stored in plain text
in that file on this computer; it is never sent back to the page (the
field shows "stored", an empty field keeps it, a tick removes it) and is
not part of the cache path.

![Providers (outdated tab names: FLIGHT is now FLY)](screenshots/map-providers.png)

## Terrain elevation

The map's second step: ground heights from an **elevation provider**, a
provider file like the tile providers, with `kind = "elevation"`. Ground
station side only; the vehicle knows nothing of it.

### What it shows

| Where | What | Shown only when |
|---|---|---|
| FLY → Map, bottom left | *Ground at cursor* (model height, m), *Ground under vehicle*, *Above ground*, and the terrain provider's name (its full attribution on hover, its link on click) | Cursor: map zoom 10 or more (each reading may cost a tile). Vehicle rows: a position fix |
| HUD, all views | *AGL*: the vehicle's height above ground, about once a second; the tooltip says how it is made, or why there is none | See "Height above ground" below; otherwise `-` |
| MISSION → height profile | The ground under the track (brown), clearance + model margin above it (dashed), the **path the vehicle flies** (solid; red where it comes below the clearance, amber where it is above the clearance but inside clearance + model margin), the straight line between the points faint and dashed for reference, the rates the path was modelled with, each item's height above ground, a grey band where the ground is not known; *Clearance* (m) in the profile header; the provider's name and attribution | A home position (from the vehicle) and a terrain provider |
| MISSION → CHECKS | Three levels per leg. **Red, a failure**: the flown path comes below the clearance (its lowest height above the terrain model and where). **Amber, a caution, not a failure**: above the clearance but inside clearance + model margin; the line says the terrain model may be wrong by up to that many metres there (the source's stated 90 % error at home plus at the point) and leaves the decision to the pilot. **Green**: "the flown path stays at least N m above the terrain model, with its M m error margin on top" (or, with cautions only, "above the N m clearance everywhere"). One warning per leg with unknown terrain ("not checked there"), unchanged. Take-off, landing and Return's climb (climbs in place) are not checked | As above; otherwise a warning says why terrain is not checked |
| MISSION → item | *Above ground: N m (terrain +M m from home)*, or *not known* with the reason | As above |
| SETTINGS → MAP | *Terrain*: the elevation provider, or *Off* (then no terrain request leaves the computer) | |
| Layers → *Offline area…* | *Also terrain heights*: the area's terrain tiles at the provider's sample zoom, with their own count, size and time | A terrain provider |

### Height references, and when a number is not shown

Everything is computed in the back end (`terrain.rs`); the page shows what
comes back and **shows nothing rather than a number it cannot back**.

- **Ground height** at a point (the cursor, the vehicle): bilinear between
  the four model pixel centres around it, at the provider's `sample_zoom`.
  The **mission check** does not use the bilinear value, which smooths a
  ridge or a peak between two pixel centres down: it takes the highest of
  the four pixels under each sample of the track and the lowest of the four
  at home (`terrain::ground_max_at`, `ground_min_at`). Unknown (no number)
  when a tile needed is not cached and cannot be fetched, a pixel is a void
  (Terrarium fill values; anything outside -12 000..9 000 m; a transparent
  pixel) or the point is past 85.05° N/S (the Web Mercator edge). Points
  near a tile edge read the neighbouring tile; longitudes wrap at the
  antimeridian.
- **Mission plan**: its heights are **above home**, as the PLAN tab plans
  them. The ground is put on the same axis with the model's height at home:
  `ground above home = model(point) - model(home)`, `height above ground =
  flown height above home - ground above home`. The model's datum (EGM96
  geoid for SRTM) cancels out; its errors do not (the margin below).
  North/east are turned into latitude/longitude with the map's constant
  (111 320 m per degree), as the map draws the plan. The route is sampled
  about once per model pixel (at least 5 m apart, at most 3 000 samples);
  both ends of a leg count.
- **The vehicle's height above ground**: `AGL = the vehicle's height above
  home + model(home) - model(under the vehicle)`. The height above home is
  the frame's height, `-z` of `LOCAL_POSITION_NED` or
  `GLOBAL_POSITION_INT.relative_alt` (not the AMSL altitude: GPS altitude
  and the model's absolute heights each carry errors of metres to tens of
  metres). The difference of two model heights is not free of error either:
  the errors at the two points add, and only near home, where they are
  largely the same error, do they cancel; no number for that is stated by
  the sources, so the read-out gives none and the mission check adds the
  full margin below.
  **Not shown** when: there is no fix, no height, no home, a model height
  is unknown, or the home may not be where the height counts from on the
  ground. The home is trusted when it is the vehicle's own `HOME_POSITION`,
  or the session's first fix taken while the vehicle was disarmed at about
  zero height; a home taken in flight (OxiDeck connected to a flying
  vehicle without `HOME_POSITION`) gives no AGL. An autopilot whose local
  origin is not its home would make the value wrong by that difference.
- **What the model is**: heights at 15-30 m resolution (finer where
  national models exist), blended from several sources, of the surface each
  source saw: not bare earth everywhere. SRTM is a radar model whose
  heights lie partly on the canopy and on buildings, some national models
  are surface models, others bare earth, and a tile does not say which
  source a pixel came from. Masts, wires and single trees are not in it;
  features narrower than a pixel are smoothed. The clearance has to cover
  that. Not for landing or terrain following.

### The flown path and the clearance check

**The check measures the path the vehicle flies, not the straight line
between waypoints.** Oxipilot's Mission mode (its `core-autopilot`,
`begin_item` and `advance_mission`, read 2026-11-21) takes the next
item's height as its target at once and flies the vertical and the
horizontal independently, so a descending leg comes down early and a steep
climbing leg arrives at its waypoint before it has climbed and climbs the
rest in place. `src-tauri/src/flown_path.rs` models that from these
numbers:

| What | Value (Oxipilot) | Where in the core | Taken from the vehicle |
|---|---|---|---|
| Height error to climb rate | 1.5 /s | `ALT_P` | no (a constant) |
| Fastest climb | 2.5 m/s | parameter `RTL_CLIMB_VEL` | yes, when it reports it |
| Fastest descent | 1 m/s | `ALT_HOLD_MAX_MPS` | no |
| Climb-rate loop gain | 3 /s | `ClimbRateController` kp | no |
| Distance to horizontal speed | 1 /s | `POS_P` | no |
| Fastest horizontal speed | 3 m/s | `POS_HOLD_MAX_MPS` | no |
| Velocity loop gain, its acceleration limit | 2 /s, 5 m/s² | `HorizontalVelocityController` | no |
| Tilt limit (caps the acceleration at g tan(tilt)) | 25 degrees | parameter `POS_TILT_MAX` | yes, when it reports it |
| Waypoint reached | inside its acceptance radius (1 m when the item gives 0) and within 1 m of its height | `advance_mission`, `core_mission::DEFAULT_ACCEPT_RADIUS_M` | the radius is the item's |
| Take-off and Return's climb done | 0.5 m below the target | `advance_mission`, Return's climb phase | no |
| Target ceiling | the geofence ceiling less its margin (115 m by default) | `core-compliance` `ceiling_m` | no (the fence is not readable yet; its default) |

Each leg is flown twice as a point on the straight line between its ends:
once with the horizontal speed at its target at once and the climb rate
lagging (the lowest path on a climb), once with the horizontal speed
building up from rest and the climb rate at its target at once (the lowest
on a descent). The check uses the lower of the two at every distance, and
a leg starts at the lower of the previous target and the height the
previous leg ended at; when unsure, the lower path. Not modelled: overshoot
of either loop, wind, the geofence's braking (only its ceiling), and the
small offset of a leg that starts anywhere inside the previous acceptance
radius.

**Another autopilot flies differently.** ArduPilot and PX4 follow the line
between waypoints within their own limits; for such a vehicle this path is
a conservative guess (lower than the line where the line is shallow), not
its path. The rates are inputs (`map_terrain_profile`'s `model`, the
fields of `flown_path::FlightModel`); anything not given takes Oxipilot's
values.

**Clearance, margin and the three levels.** A leg **fails** (red) when the
flown path, with the conservative path and the highest pixel above, comes
below the user's clearance: the terrain model's own value, no margin
added. It is a **caution** (amber, not a failure: the plan still counts as
clear) when it stays above the clearance but comes inside clearance +
model margin. The margin is the provider's stated vertical error of one
height (`vertical_error_m` in its file) at home plus the same at the
point, since the heights are differences of two model heights whose
errors add; the caution says so with the number, and the pilot decides.
The margin is a caution rather than part of the failure because it is a
90 % bound for the worst source in the set: added to the failure it would
mark nearly every leg of a 30 m mission as failed. For the
bundled Terrain Tiles that is 16 m each, SRTM's specified absolute height
error at 90 % (Farr et al. 2007, "The Shuttle Radar Topography Mission",
Rev. Geophys. 45), taken for the whole set because a tile does not say
which source a pixel came from: a **32 m** caution band above the
clearance. 3DEP and
several national models are much better; the GMTED2010 and ETOPO1 fill
where neither exists is worse. A provider file without the field, and
every user provider, get the same 16 m. Barometer drift of the vehicle's
own height is not in the margin; the clearance has to cover it.

### Tiles: the same cache, the same rules

- Elevation tiles go through the map's cache (`tiles/<provider>/z/x/y.png`,
  same expiry, size limit, offline areas, "Use the network") and its fetch
  (User-Agent, the provider's connection limit). An expired tile is still
  used without a network.
- So that a moving cursor or a long plan never turns into a burst of
  requests: a ground-height request (cursor, vehicle) may fetch at most 2
  new tiles, a profile 24; a tile that failed is not asked for again for
  30 s; cursor readings wait 200 ms after the mouse stops; the vehicle is
  asked about once a second. Decoded tiles stay in memory (the last 48).
  A profile that hit those limits says so ("some tiles missing") and its
  unknown parts are warned about, never passed.
- **Offline areas**: *Also terrain heights* plans the visible area at the
  provider's sample zoom through the same planner (refusal, the provider's
  cap, its pace); the download starts after the map area is done, as a
  second saved area. Both must pass, and together stay within the
  50 000-tile cap.

### Bundled terrain provider

Only open sources, and only those whose terms allow use from a desktop
application with attribution and without a key. Terms read on
**2026-11-21**:

| Provider (id) | Data | Pages read | What they say | Offline download in OxiDeck |
|---|---|---|---|---|
| Terrain Tiles on AWS Open Data (`aws-terrain-terrarium`) | Terrarium-encoded PNG, Web Mercator, z0-15, read at z13 (about 15-19 m per pixel); built by Mapzen from SRTM, 3DEP (NED), GMTED2010, ETOPO1, EU-DEM, ArcticDEM and national models (Australia, Austria, Canada, Mexico, New Zealand, Norway, UK) | <https://registry.opendata.aws/terrain-tiles/>, <https://github.com/tilezen/joerd/blob/master/docs/attribution.md>, <https://github.com/tilezen/joerd/blob/master/docs/use-service.md>, <https://github.com/tilezen/joerd/blob/master/docs/formats.md> | Registry: public S3 bucket, read without an AWS account; licence = the attribution page. Attribution page: each source's licence (public domain, CC BY 3.0/4.0, Open Government Licences, INEGI free use) and the wording each asks for; attribution "in a place reasonable to the medium". No rate limit or use restriction stated. The use-service page notes the S3 tiles are "meant for efficient networking with EC2 resources" (written when Mapzen ran its own CDN, which is gone) | **Limited**: 5 000 tiles per download, 4 per second, 2 connections (see the open question) |

The attribution string in the provider file carries every source's own
wording; it is shown in full on hover of the provider's name (map) and in
the providers dialog, and the link opens the attribution page.

### Candidates left out

| Candidate | Why it is not bundled | Open question |
|---|---|---|
| Copernicus DEM GLO-30 / GLO-90 (on AWS, `copernicus-dem-30m`) | Not tiles: 1° Cloud Optimized GeoTIFFs (needs a TIFF/DEFLATE decoder and a lat/lon grid, a second sampling path). A surface model (buildings, trees), not bare earth. The data page (<https://dataspace.copernicus.eu/explore-data/data-collections/copernicus-contributing-missions/collections-description/COP-DEM>, read 2026-11-21) says GLO-30/90 are free worldwide and names the notice text; the licence PDF it links could not be read (no PDF reader here), so commercial use and redistribution of derived tiles were not confirmed | Read the ESA licence; whether a GeoTIFF encoding is worth adding |
| SRTM (NASA / USGS) | Public domain, but served from NASA Earthdata (login) as 1° HGT files, not tiles; SRTM is already one of Terrain Tiles' sources | - |
| Mapbox Terrain-RGB, MapTiler terrain-rgb | Commercial, need an account key | A user can add them (format *terrain: Terrain-RGB PNG*, `{key}`) under their own terms |
| Open-Elevation, OpenTopography and similar APIs | Point/area APIs, not tiles; limits per key or per day; nothing to cache with the map | - |

### Adding an elevation provider

**Bundled**: a provider file with `kind = "elevation"`, `format =
"terrarium-png"` or `"mapbox-rgb-png"`, `sample_zoom` (the zoom heights
are read at, within `min_zoom..max_zoom`) and `vertical_error_m` (the
stated vertical error of one height in metres at 90 %, 0..500; 16 when
left out); the rest as for a tile provider. The encoding must match the
kind; an image provider must have neither `sample_zoom` nor
`vertical_error_m`. Encodings: Terrarium `h = R*256 + G + B/256 - 32768`,
Terrain-RGB `h = -10000 + (R*65536 + G*256 + B) * 0.1` (metres).

**The user's own**: SETTINGS → MAP → *Providers*, format *terrain:
Terrarium PNG* or *terrain: Terrain-RGB PNG* (it is then read at its deepest
zoom), with its key and attribution, stored in `map.json` like any user
provider; then choose it under *Terrain*.

### Vehicle-side terrain (not built)

MAVLink's terrain protocol lets the autopilot keep its own grid:
`TERRAIN_REQUEST` (the vehicle asks for 4x4 grids of 30 m spacing around a
point, a bit mask of missing ones), `TERRAIN_DATA` (the GCS answers with
16 heights per message), `TERRAIN_CHECK` / `TERRAIN_REPORT` (state and the
height under a point). OxiDeck would need: answering requests from the same
model (resampled to the vehicle's grid spacing at the requested origin,
WGS-84 metres, not Web Mercator), sending at a rate the link allows,
reporting progress from `TERRAIN_REPORT`, and terrain-relative mission
frames (`MAV_FRAME_GLOBAL_TERRAIN_ALT`) once missions are uploaded. Oxipilot
has no terrain database today; the controller would decide first.

## Source files

| File | What it does |
|---|---|
| `map-providers/*.toml` | The bundled providers as data |
| `src-tauri/src/tile_math.rs` | Web Mercator tile arithmetic: point → tile, tile bounds, ranges and counts for an area |
| `src-tauri/src/map_provider.rs` | Provider files and user providers: parsing, checks, URL filling |
| `src-tauri/src/tile_cache.rs` | The on-disk cache: index, expiry, LRU eviction outside offline areas, areas list |
| `src-tauri/src/tile_download.rs` | The offline planner (count, size, time, refusal) and the download state machine (pace, skip, cancel, stop after failures), without I/O |
| `src-tauri/src/map_service.rs` | Settings, HTTPS fetch, serving tiles, the download thread |
| `src-tauri/src/terrain.rs` | Elevation encodings, PNG tiles decoded, bilinear ground height (and the highest/lowest pixel for the check), the mission profile and clearance check, the vehicle's height above ground; pure |
| `src-tauri/src/flown_path.rs` | The height a vehicle flies a mission leg at, from Oxipilot's rates (the check's path); pure |
| `src-tauri/src/terrain_service.rs` | The same from the chosen elevation provider through the cache: fetch budgets, retry pause, decoded tiles in memory |
| `src-tauri/src/lib.rs` | The `tile:` protocol, its worker threads, the `map_*` commands (`map_terrain_*` off the UI thread) |
| `ui/js/map.js` | The map view, the ground readout and the offline area panel |
| `ui/js/terrain.js` | Asks the back end for the vehicle's AGL (HUD), ground heights and the profile; tracks whether home is on the ground |
| `ui/js/mission.js` | The PLAN tab, with the ground in the profile and the terrain checks |
| `ui/js/mapsettings.js` | SETTINGS → MAP (Terrain too) and the providers dialog |
| `ui/vendor/leaflet/` | Leaflet 1.9.4 (BSD-2-Clause), unmodified, with its licence and source note |
| `src-tauri/tests/map.rs` | Unit tests: tile math, provider parsing, cache, planner, download, the service offline; one ignored test against the real servers |
| `src-tauri/tests/terrain.rs` | Unit tests: encodings, PNG fixtures (voids, broken files), tile edges, missing tiles, the antimeridian, high latitudes, profiles and clearance (a descending and a steep climbing leg the straight line passes and the flown path does not, the margin, a ridge between pixel centres), the flown-path model, AGL refusals, provider files, the service from its cache; one ignored test (Everest, one or two tiles) |

## Why Leaflet

Leaflet 1.9.4 is BSD-2-Clause (fits GPL and the commercial licence, like
three.js's MIT), a single UMD file that loads from `file://` and needs no
bundler (the front end has no build step), and draws raster tiles, which is
all the providers above serve. OpenLayers (BSD-2-Clause) is larger and
built for ES modules; MapLibre GL (BSD-3-Clause) targets vector tiles and
WebGL. It is bundled under `ui/vendor/leaflet/`; nothing is loaded from a
CDN at run time.

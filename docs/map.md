<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
# The map

FLIGHT → **Map** (navbar button, key 4) shows the vehicle, its home, the
flown track and the MISSION plan on a real map. Tiles come from a list of
providers the user chooses from, are kept in a local cache, and an area can
be downloaded in advance for use without internet in the field, where the
provider's terms allow it. Oxipilot roadmap item D9.

![Map](screenshots/map.png)

## What it shows

| Item | From | Notes |
|---|---|---|
| Vehicle (arrow, turns with the heading) | `GLOBAL_POSITION_INT` `lat`/`lon` with a fix → frame `lat_1e7`, `lon_1e7`, `reported.global`; heading from `ATTITUDE` yaw | Without a fix the map says so at the top and shows no vehicle |
| Home (`H`) | `HOME_POSITION` if the vehicle sends it (`reported.home_from_vehicle`), else the session's first fix (the origin of north/east) → `home_lat_1e7`, `home_lon_1e7`, `reported.home` | A vehicle restart without `HOME_POSITION` takes the next fix as home, as north/east do |
| Track | Live frames, a point every 0.5 m, at most 20 000 points | *Clear trail* (ribbon) clears it and the 3D trail; a new source clears it |
| Mission plan (dashed, numbered) | MISSION tab's local plan (north/east from home) placed with the home position (111 320 m per degree, the back end's and the SITL's constant) | Drawn only when home is known; numbers are the route order (take-off point = home) |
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

![Offline area](screenshots/map-offline.png)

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

![Refused](screenshots/map-offline-refused.png)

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

![Providers](screenshots/map-providers.png)

## Terrain elevation later

Not built. A later package (terrain profile and height-above-ground checks
in the MISSION plan) would add elevation tiles without restructuring:

- **Provider definitions**: elevation sources (Terrarium or Mapbox
  Terrain-RGB encoded PNG, or raw formats) get `kind = "elevation"` and a
  `format` naming the encoding (for example `terrarium-png`). That is a new
  value of the `TileKind` and `TileFormat` enums in `map_provider.rs`;
  the file layout, the URL template, the zoom range, the attribution and
  the offline rules stay as they are. The map's layer list already shows
  only `kind == "image"`; elevation providers would be chosen in the plan
  view, not drawn.
- **Cache**: it does not know what a tile holds. Elevation tiles are
  another provider id under `tiles/`, keyed by z/x/y like images, with the
  same expiry, size limit and offline areas (downloading the plan's area at
  one elevation zoom is the same planner call). Only the `Content-Type`
  check in `map_service.rs` would accept the elevation encoding's type.
- **Use**: a decoder (pure, unit-tested: tile pixel → metres) and a
  sampler (lat/lon → bilinear height from the cached tile at a chosen
  zoom) on the back end, exposed as a command that returns heights along a
  path; the MISSION tab's height profile draws the ground under the route
  and flags legs below a clearance. Sources need the same terms check as
  above (open candidates to check: AWS Terrain Tiles / Mapzen Terrarium,
  Copernicus DEM derived tiles).

## Source files

| File | What it does |
|---|---|
| `map-providers/*.toml` | The bundled providers as data |
| `src-tauri/src/tile_math.rs` | Web Mercator tile arithmetic: point → tile, tile bounds, ranges and counts for an area |
| `src-tauri/src/map_provider.rs` | Provider files and user providers: parsing, checks, URL filling |
| `src-tauri/src/tile_cache.rs` | The on-disk cache: index, expiry, LRU eviction outside offline areas, areas list |
| `src-tauri/src/tile_download.rs` | The offline planner (count, size, time, refusal) and the download state machine (pace, skip, cancel, stop after failures), without I/O |
| `src-tauri/src/map_service.rs` | Settings, HTTPS fetch, serving tiles, the download thread |
| `src-tauri/src/lib.rs` | The `tile:` protocol, its worker threads, the `map_*` commands |
| `ui/js/map.js` | The map view and the offline area panel |
| `ui/js/mapsettings.js` | SETTINGS → MAP and the providers dialog |
| `ui/vendor/leaflet/` | Leaflet 1.9.4 (BSD-2-Clause), unmodified, with its licence and source note |
| `src-tauri/tests/map.rs` | Unit tests: tile math, provider parsing, cache, planner, download, the service offline; one ignored test against the real servers |

## Why Leaflet

Leaflet 1.9.4 is BSD-2-Clause (fits GPL and the commercial licence, like
three.js's MIT), a single UMD file that loads from `file://` and needs no
bundler (the front end has no build step), and draws raster tiles, which is
all the providers above serve. OpenLayers (BSD-2-Clause) is larger and
built for ES modules; MapLibre GL (BSD-3-Clause) targets vector tiles and
WebGL. It is bundled under `ui/vendor/leaflet/`; nothing is loaded from a
CDN at run time.

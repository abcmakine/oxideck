<p align="center"><img src="ui/img/logo.svg" width="112" alt="Oxipilot logo"></p>

<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
# OxiDeck: ground control station prototype

OxiDeck is a Tauri v2 desktop application that shows a vehicle's attitude,
position, mode and events live, in a dark "Glass cockpit" or a high-contrast
"Sunlight" theme that follows glass-cockpit colour rules, on a 3D scene or a real map with terrain elevation
(offline areas, height above ground, the mission's terrain clearance),
sets the vehicle up (ports, radio, motors, sensors, VTX, parameters),
downloads its flight logs and shows them in ANALYZE.

It is the ground station of the [Oxipilot](https://github.com/abcmakine/oxipilot)
autopilot. It lives in its own repository: the only contract with the
autopilot is **MAVLink 2** (the wire protocol) and, for flight logs, the
documented `.oxl` file format; there is no link at code level, so Oxipilot's strict dependency policy does not apply to the desktop
stack (Tauri, WebView2). Licence: GPL-3.0-or-later + commercial
([Licence](#licence)). The history was moved here from the `gcs/` directory
of the Oxipilot repository with `git subtree split`.

**This is a prototype**; not for flight. It starts **disconnected** (no
simulated vehicle) and shows data only from a MAVLink source: Oxipilot
firmware over USB/serial, or Oxipilot's SITL over UDP.

![The FLY tab with a GEPRC F405 on USB, disarmed (2026-11-29)](docs/ekran-goruntusu.png)

## Developer documentation

| Page | What it answers |
|---|---|
| [docs/architecture.md](docs/architecture.md) | Threads, the hub, sources, the MAVLink link, recorder, MCP server; a serial byte's path to a pixel and a click's path to the vehicle |
| [docs/ui.md](docs/ui.md) | Tabs, every SETUP card (parameters, messages, STATUSTEXT patterns), the render cache, the live-parameter write flow, UI conventions |
| [docs/howto.md](docs/howto.md) | Step guides: add a telemetry field, a command, a card, a parameter-backed setting, a STATUSTEXT parser, a test; test the UI in a browser with a stubbed bridge |
| [docs/contract.md](docs/contract.md) | What OxiDeck expects from the vehicle (messages, modes, commands, STATUSTEXT, timeouts) and where it differs from the firmware's contract |
| [docs/log-viewer.md](docs/log-viewer.md) | ANALYZE → Flight log: how an `.oxl` flight log is decoded (schema 24 to 27, unknown versions refused), the series and events it shows, the reduced windows for large logs, adding a schema version |
| [docs/map.md](docs/map.md) | The map: providers and what their terms allow, the tile cache, offline areas, user providers, terrain elevation (ground heights, AGL, the mission profile's clearance check) |
| [docs/roadmap.md](docs/roadmap.md) | What is wired, what is a design and what waits for the controller |
| [docs/plan-ble-crazyflie.md](docs/plan-ble-crazyflie.md) | Plan: Bluetooth LE to a Crazyflie 2.1+ running Oxipilot, MAVLink tunnelled in CRTP, a commanded take-off / hover / land with Stop motors and the heartbeat as keep-alive (take-off on board since 2026-11-19), later gamepad flight (the device's numbers are in `ble-profiles/crazyflie-2.toml`) |
| [docs/ui-mil-std-1472.md](docs/ui-mil-std-1472.md) | Which human-engineering requirements of MIL-STD-1472H the UI meets, which it does not yet, and where in the code |
| [CONTRIBUTING.md](CONTRIBUTING.md) | CLA, clean-room rules, PR gates |

## Human-engineering standard

The UI is designed and checked against **MIL-STD-1472H**, *Human Engineering*
(US Department of Defense, Distribution Statement A, approved for public
release). It covers controls, displays, alerts and sound, labels, and
remotely operated systems. Where 1472H says nothing, the colour and alerting
practice of FAA AC 25-11B (electronic flight displays) applies. Where the two
conflict, 1472H wins. The paragraph-by-paragraph status is in
[docs/ui-mil-std-1472.md](docs/ui-mil-std-1472.md). A UI change cites the
paragraph it rests on.

## Screen layout

| Area | Content |
|---|---|
| Title bar | Tabs in the order a pilot works: **SETUP**, **PLAN**, **FLY** (the start view), **ANALYZE**, **SETTINGS** ; the **link strip** beside them on every tab: *Source* (MAVLink USB/serial, UDP or Bluetooth LE, with its port, address or device), *Connect*, the vehicle's sensor lamps (GYRO, ACC, MAG, BARO, GNSS, RC, BATT from `SYS_STATUS`: ✓ healthy, ! not healthy, – not present, ? no data) and the arm state (right: master warning / caution, the alert area, the theme toggle). It fits from the minimum window (1024 px) up: the less used parts give way first, and lit alerts take a line of their own rather than cover the tabs |
| Ribbon (FLY) | MOTORS: Arm (behind a dialog that shows mode, battery, GNSS and failsafes), Disarm (a disarm the vehicle denies in the air is offered again as a forced disarm, after the same dialog) · ACTIONS: Take off (to the vehicle's `TKO_ALT_MAX`, asks first), Land · MODE: Stabilize, AltHold, PosHold, Return. One line from 1024 px; no ribbon scrolls sideways |
| FLY: 3D view and map (`ui/js/viewport.js`, `ui/js/map.js`) | The whole width. **Flight data** top left, always on: mode, arm state, battery, link, missing failsafes, then ALT, V/S, G/S, HDG, home distance and bearing, AGL in two rows, the attitude indicator and a vertical-speed scale (5 m/s full scale). **Control bar** at the bottom: *Chase* (behind the vehicle, turns with it, key 1), *Top* (north up, drag moves, key 2), *Free* (left drag turns, right drag moves, key 3), *Map* (key 4), zoom, fit (F), *Follow*; wheel zooms, double click returns to the vehicle, H is the home view (the button top right). Camera moves turn at most 60°/s. **View tools** top right: *Layers* (remembered: grid, range rings, trail, height line, mission plan, *Clear trail*; map layer, air traffic, *Offline area…*; the instruments), *Details*, *Timeline*. The map has a scale bar and a north mark ([docs/map.md](docs/map.md)). **Emergency group** bottom right: STOP MOTORS (press and hold 0.6 s), and LAND and RETURN while the vehicle is or was last seen armed |
| FLY: Details (side panel, closed by default) | The browser tree (Vehicle → Sensors, Mission → Home) and the properties of the selected item: attitude, position, velocity, battery, alerts; "not reported" where the vehicle sends nothing |
| FLY: Timeline (closed by default) | Slider over the last 10 min; one **LIVE / PAUSED** toggle (closing the timeline returns to live) · **Event log** (click = go to that moment) · **Charts** (height, climb, roll/pitch, last 30 s) |
| Every tab while armed | LAND, RETURN and STOP MOTORS at the same place, bottom right, above the status bar |
| SETUP tab | A menu on the left, one page at a time (`ui/js/vehicle.js`, remembered between runs), in groups ([configurator-design.md](docs/configurator-design.md)): START **Overview** (3D attitude, sensors from SYS_STATUS, what blocks arming, the board, its firmware version and commit and the firmware check, setup steps), **Pre-flight checklist** (every item and its reason) · HARDWARE **Firmware** (load the file, the board's version against the file's in words with a plain question before an older or the same one, one Flash with one progress bar, Recovery collapsed; screenshot `docs/screenshots/setup-firmware-dark.png` / `-light.png`), **Actuators** (laid out like PX4's Actuators page: geometry with *Identify & assign motors*, outputs by timer group with a function per output, and testing with the propellers-off switch, a slider and *Hold to spin* per motor, its spin direction, motor idle and STOP ALL; firmware gaps listed at the bottom), **Sensors and calibration** (live gyro graph, calibrations), **Serial ports**, **Battery** (later) · CONTROL **Radio** (16 live channel bars, stick view), **Flight modes** (switches, mode slots, and the kill and return bands: a 900..2100 µs bar with the live pulse, the band dragged in 25 µs steps, ACTIVE / inactive in words), **Safety** (crash guards `CRASH_AIR` / `CRASH_GND`, launch control and airmode with a confirm for the settings that spin motors at zero throttle, failsafe chain) · TUNE **Tuning** · VIDEO **VTX**, **OSD layout** (arrange the analog OSD on a character grid) · ADVANCED **Parameters** (the full list, search, save), **Vehicle details** (board, firmware, estimator, core events, compliance). Each page has a head with its name and purpose; a mark after an entry says ✓ done or ! check where the state is known. When a vehicle connects with the pre-flight checklist not ready, SETUP → Overview opens by itself (SETTINGS → START VIEW; never while armed, never after you chose a tab, *Do not show again* per vehicle). Screenshots: Overview `docs/screenshots/setup-overview-dark.png` / `-light.png` (rendered headlessly with a placeholder in the 3D attitude's place: headless Edge does not capture WebGL), Radio (live channel bars, sticks) `docs/screenshots/setup-radio-dark.png` / `-light.png`, Sensors (live gyro graph) `docs/screenshots/setup-sensors-dark.png` / `-light.png`, Flight modes with the kill and return bands `docs/screenshots/setup-modes-dark.png` / `-light.png`, Safety `docs/screenshots/setup-safety-dark.png` / `-light.png`, Actuators `docs/screenshots/setup-actuators-dark.png` / `-light.png` |
| PLAN tab (design) | Local plan on the NED grid, height profile, core-mission checks; upload not wired. Screenshot (the example plan): `docs/screenshots/mission.png` |
| ANALYZE tab | A menu: **Flight log**, an Oxipilot `.oxl` flight log from a file (overview of modes, the armed part and events; chart groups over a window to zoom and pan; cursor read-out; event list; decoded in the back end, no link to Oxipilot code, [docs/log-viewer.md](docs/log-viewer.md)), and **Logs on the vehicle** (list, download to `.oxl`). No MAVLink inspector yet. Screenshots (Flight log, Logs on the vehicle): `docs/screenshots/log-viewer.png`, `docs/screenshots/vehicle-logs.png` |
| SETTINGS tab | Its own page, one card per group: THEME (theme, contrast, accent); MAP: cache limit, refresh age, *Use the network*, cache usage, *Clear cache*, *Providers* (bundled open sources and your own), *Terrain* (the elevation provider, or off); TRAFFIC (ADS-B) distances; ALERTS (caution sound, volume, voice, tests); BATTERY and LIMITS cautions; *Abbreviations* |
| Status bar | The one place for always-on state: link + source, mode, ARMED/DISARMED, battery, parameter download, the board and its firmware ("GEPRC F405 HD · Oxipilot 0.1.0"), source time, frame rate |

What is wired, what is a design and what waits for the controller:
[`docs/roadmap.md`](docs/roadmap.md).

Mouse in the 3D view: left drag = turn, right/middle drag (or Shift + left)
= move, wheel = zoom. Moving the view turns *Follow* off.

## Building and running

### A) In a browser (UI only)

The front end is plain HTML/CSS/JS and can be opened from `ui/` with any
static server (or as a file) to look at the layout; without the app it has
no data source (MAVLink needs the desktop app). To drive it with fake data,
see [docs/howto.md](docs/howto.md#test-the-ui-in-a-browser-with-a-stubbed-bridge).

### B) Desktop application (Tauri, Windows `x86_64-pc-windows-gnu`)

```
bash derle.sh build                 # debug build
src-tauri/target/debug/oxideck.exe  # run (WebView2Loader.dll must be next to it; the build puts it there)
bash derle.sh test                  # unit tests
bash derle.sh clippy --all-targets -- -D warnings
bash derle.sh build --release --features custom-protocol   # release build
bash derle.sh run                   # build and run
```

The Tauri CLI and Node.js are **not needed**; `cargo` + `tauri-build` are
enough. `derle.sh` passes its arguments to `cargo` in `src-tauri/`. On
Linux / macOS / MSVC targets it only calls `cargo` (CI runs on Windows
with MSVC, `.github/workflows/ci.yml`). The toolchain is pinned to Rust
1.94.0 (`rust-toolchain.toml`).

#### Why `derle.sh`? (two obstacles to a Windows build without MSVC)

This machine has no MSVC Build Tools; the toolchain is `windows-gnu`. The
MinGW pieces rustup brings are only the *linker*; two tools are missing:

1. **`dlltool` → no `as`.** Tauri's dependencies (windows-link →
   windows-sys, parking_lot) use `raw-dylib`; for that rustc calls GNU
   `dlltool`, which needs the GNU assembler (`as`). The fix: the
   `llvm-dlltool` personality of the toolchain's `llvm-ar.exe`.
   But llvm-dlltool generates the same `__IMPORT_DESCRIPTOR_<dll>` symbol
   for the same DLL in every crate and GNU `ld` links only one of them;
   the other crate's imports are left without a descriptor and the program
   crashes before `main` with `STATUS_ACCESS_VIOLATION` (seen in Tauri's
   build script). `tools/dlltool_shim.rs` changes the letter case of the
   DLL name deterministically per library (`kernel32.dll` →
   `KerNel32.dll`); Windows resolves DLL names case-insensitively, while
   the symbols become distinct. `derle.sh` passes it to rustc with
   `-Cdlltool=`.
2. **No `windres`.** tauri-build always compiles an `.rc` (icon +
   Common-Controls v6 manifest + version info). `tools/windres_shim.rs` is a
   minimal stand-in that writes the subset tauri-build generates (ICON,
   RT_MANIFEST) directly into a COFF `.rsrc` object. **VERSIONINFO is
   skipped** (exe Properties > Details is empty). The manifest is linked
   into the test binaries too (`src-tauri/build.rs`), otherwise the test
   process dies with `STATUS_ENTRYPOINT_NOT_FOUND`; Cargo can pass that
   link argument only to `tests/` targets, which is why the unit tests
   live in `src-tauri/tests/birim.rs` and the library has `test = false`.

Both helpers are built under `src-tauri/target/llvm-tools/`; nothing is
installed or changed on the system. With real MinGW binutils (`as`,
`windres`) or MSVC installed the shims are not needed (`derle.sh` uses a
`windres` it finds on PATH).

### Connecting

- **SITL (Oxipilot simulator, UDP):** in the oxipilot repository run
  `cargo run --release -p sim-runner -- --mavlink 127.0.0.1:14550`;
  in OxiDeck choose *MAVLink UDP*, keep the address `0.0.0.0:14550` and
  press *Connect*. The SITL sends HEARTBEAT, ATTITUDE,
  GLOBAL_POSITION_INT, STATUSTEXT and PARAM_VALUE.
- **Board over USB:** choose *MAVLink USB / serial* and pick the COM port
  from the list (refreshed while the serial source is selected; the last
  port used is chosen again). Oxipilot firmware reports its boot status as
  STATUSTEXT (SETUP → Summary; a failed boot check also raises a
  CRITICAL alert). SETUP → **Firmware** updates it: load the `.img`,
  press *Flash firmware*; the board restarts into its bootloader, the file
  is checked against the board, written over USB and started, with one
  progress bar (refused while armed; `src-tauri/src/flash.rs`, `dfu.rs`,
  `dfu_usb.rs`, `fwimage.rs`). Restarting into the bootloader or the
  chip's own loader is under its collapsed *Recovery*. The ribbon keeps
  *Restart board* (param1 = 1, asks first).
  Serial I/O uses `serial2` (BSD-2-Clause OR Apache-2.0).
- **Connect button** shows the link: grey *Connect* (no source), amber
  *Waiting* (port open, no vehicle data), green *Connected*. Pressing it
  while a source is open disconnects. A board that restarts (saving
  parameters, new firmware) drops off USB and comes back as a new device:
  while there is no data the serial source closes and reopens the port by
  name once a second (`reopen_serial`), so the link returns by itself
  within a few seconds.

### Bluetooth LE

> **Warning: nothing in this section has been tried on a real vehicle.**
> The Bluetooth link reads a real vehicle on the desk; commands over it
> are tested only against a fake carrier and a fake vehicle on the host.
> Do the desk checks below **with the propellers off**.

- **Connect:** choose *MAVLink Bluetooth LE* in the Source list; the
  Device list scans (about 2.5 s) when you choose it and when you open
  the list, never in the background. Each device shows the display name of
  the profile it matched. Pick it and press *Connect*. What is specific
  to a device family (UUIDs, framing, timing) is a profile file in
  `ble-profiles/` ([adding one](docs/ui.md#adding-a-ble-device-profile)).
  With the bundled profile OxiDeck runs MAVLink in Oxipilot's CRTP tunnel
  (port 10, channel 0, 18-byte pieces) over the device's BLE service and
  keeps polling: the vehicle sends a packet only as an answer to one. The
  status bar shows the link quality (answers per packet sent). The USB
  cable must be out to fly (the vehicle refuses to arm on USB power or
  while charging); the stock radio firmware's BLE stops working after
  some other radio traffic until the device is power-cycled. The link is
  unauthenticated: fly only where nobody else can connect.
- **Flying without RC:** with the vehicle parameter `RC_NEED` 0 it arms
  without any RC, takes off on `NAV_TAKEOFF` and lands on `NAV_LAND`;
  OxiDeck's ground-station heartbeat (2 Hz, on every link, from connect to
  close) is what keeps it flying: 3 s without one and it lands by itself.
  With `RC_NEED` 1 it arms only with RC frames; OxiDeck never changes the
  parameter. In FLY: **Arm**, then **Take off** (one `NAV_TAKEOFF` to the
  vehicle's `TKO_ALT_MAX`, after a confirmation), **Land** (`NAV_LAND`,
  sent again while no answer comes), and **STOP MOTORS** (press and hold
  0.6 s, no dialog: a forced disarm repeated every 100 ms, every 500 ms
  after 2 s, until the vehicle accepts it or reports disarmed, 30 s at
  most; a flying vehicle falls). OxiDeck no longer scripts hops (thrust
  hop, take-off/hold/land sequence, virtual sticks): removed on 2026-11-24
  ([docs/restructure-2026-11.md](docs/restructure-2026-11.md)).
- **Desk checks first (props off, USB out, battery in):** the Device list
  shows the vehicle with its profile name; telemetry and the status lines
  arrive; the parameter list loads completely; link quality near 100 %
  in the status bar; the pre-flight card turns green; Arm and Stop motors
  work; closing OxiDeck while armed makes the vehicle land and disarm by
  itself within about 3 s; USB in makes arming refuse with `charging or
  on USB power: unplug`; a power cycle reconnects by itself.

## Architecture in brief

The pump thread (30 Hz, `lib.rs`) calls `Hub::tick(dt)` →
`TelemetrySource::step` and emits `telemetry` (the frame), `gcs-events`
(new log lines), `status-text` (every STATUSTEXT, in order) and
`command-result` (the vehicle's answers to commands)
→ `bridge.js` → `app.js`, `vehicle.js`, `mission.js`. Commands go the other
way as Tauri `invoke` calls (`arm`, `disarm`, `set_mode`, `motor_test`,
`save_params`, `set_param`, `select_source`, ...); the pre-flight
checklist (`preflight`) and the vehicle log transfer (`log_status`) are
polled the same way. Full picture:
[docs/architecture.md](docs/architecture.md).

Time is an argument (the same discipline as the Oxipilot core): sources
never read the wall clock, they get `step(dt)`. The GCS is not the core;
the `f64` and allocation rules do not apply here.

### MAVLink source

`src-tauri/src/mavlink_link.rs` speaks MAVLink 2 (the `mavlink` crate,
MIT/Apache-2.0, `common` dialect only) over UDP (`0.0.0.0:14550` by
default, SITL) or a serial / USB port (Oxipilot firmware on a board). It:

- turns HEARTBEAT (arm state, mode, critical state), ATTITUDE,
  LOCAL_POSITION_NED, GLOBAL_POSITION_INT, HOME_POSITION, SYS_STATUS, GPS_RAW_INT,
  RC_CHANNELS, SERVO_OUTPUT_RAW, STATUSTEXT and PARAM_VALUE into the frame
  (north/east from GLOBAL_POSITION_INT latitude/longitude relative to the
  session's first fix when there is no LOCAL_POSITION_NED);
- takes the vehicle from the first **autopilot** HEARTBEAT (not a GCS, not
  `MAV_AUTOPILOT_INVALID`) and from then on only accepts its system id; on
  UDP, replies go to the address that vehicle sends from, never to another
  ground station on the network;
- reassembles frames split across serial reads (`FrameBuffer`);
- sends a 2 Hz GCS HEARTBEAT while a link is open and reports "waiting"
  after 2 s without data;
- gives every `COMMAND_LONG` (arm, disarm, forced disarm, mode, take-off,
  land, motor test, save, calibration, bootloader reboot) a ticket and
  waits 1.5 s for
  its `COMMAND_ACK`. The answer (accepted, denied, failed, unsupported, or
  no answer) goes to the event log and to the UI, which reports a command
  as done only when the vehicle accepted it; a second answer refusing an
  accepted save or bootloader reboot is reported too;
- logs repeated STATUSTEXT once: warnings and errors within 2 s, the
  informational lines the firmware rotates within 20 s.

Moving to the project's own `oxi-mavlink` crate (Oxipilot `crates/mavlink`,
Apache-2.0) would only change this module; `TelemetrySource` and the front
end stay as they are.

## Source map

| File | What it does, and what it talks to |
|---|---|
| `src-tauri/src/main.rs` | Entry point of the desktop app; calls `oxideck::run()` (no console window in release builds). |
| `src-tauri/src/lib.rs` | Tauri commands the UI invokes, the 30 Hz pump thread that emits `telemetry` / `gcs-events` / `command-result`, the MCP server start-up and the main window. |
| `src-tauri/src/telemetry.rs` | Source-independent types the UI sees as JSON (frame, events, flight modes, parameters, command answers) and the `TelemetrySource` contract. |
| `src-tauri/src/hub.rs` | Holds the active source (none, MAVLink UDP, MAVLink serial, MAVLink Bluetooth), switches it, forwards commands and keeps the event backlog for a reloaded UI. |
| `src-tauri/src/identity.rs` | Which board the vehicle is and what it runs: `AUTOPILOT_VERSION` (#148, asked for on each connect) and Oxipilot's version line ("Oxipilot 0.1.0 (b844767a) geprc-f405-hd"). |
| `src-tauri/src/mavlink_link.rs` | The MAVLink 2 source over UDP or serial: decoding into the frame, parameter download, commands and their `COMMAND_ACK`, serial reconnect after a board restart. Talks to the vehicle. |
| `ble-profiles/*.toml` | Bluetooth LE device profiles as data, one file per device family: display name, advertised name prefixes, GATT UUIDs, value size, framing and its parameters, timings; unverified items are comments. |
| `src-tauri/src/ble_profile.rs` | The profile type, TOML parsing with validation (errors name the file), the bundled profiles (`include_str!`, checked against the directory by a test) and matching a device to a profile. |
| `src-tauri/src/crtp_tunnel.rs` | The `crtp` framing and MAVLink in a CRTP tunnel, numbers from the profile: BLE fragmentation, pieces, null-packet polling, urgent frames, link quality and silence (pure), the `GattCarrier` trait and `CarrierLink`. |
| `src-tauri/src/ble_link.rs` | The Bluetooth LE carrier on `btleplug`: scan, connect, notifications, writes, reconnect. Talks to the vehicle; never run against hardware yet. |
| `src-tauri/src/preflight.rs` | The pre-flight checklist: each readiness item (ready / not ready / unknown, with the reason) from HEARTBEAT, STATUSTEXT lines and arming refusals, RC_CHANNELS, ATTITUDE, SYS_STATUS and the parameters. Pure logic, time as an argument. |
| `src-tauri/src/vehicle_logs.rs` | Listing and downloading the vehicle's flight logs with the MAVLink LOG_* protocol: retries of missing chunks, cancel, armed refusal. A state machine without I/O; the MAVLink source feeds it and writes the file. |
| `src-tauri/src/recorder.rs` | The GCS log of each connection: `.tlog` (every MAVLink message received or sent) and `.events.txt`, under `Documents/OxiDeck/logs`. Arming is refused without it. |
| `src-tauri/src/oxl.rs` | Reader for Oxipilot's `.oxl` flight log, written from the documented format: frames and CRC, the schema check (24 and 25; others refused), `STEP`, `BLOCK`, `OUTPUTS`, `NOTE` records and the events in words. Pure, no I/O. |
| `src-tauri/src/log_view.rs` | The log viewer's model: a decoded log as series, events and mode spans; windows reduced to the chart width (min/max per pixel column) and the cursor read-out. |
| `src-tauri/src/mcp.rs` | AI interface (MCP over HTTP on `127.0.0.1`): status, events, parameters, the pre-flight card, the fly view's state, logs, read-only; bench commands only when OxiDeck is started with `OXIDECK_MCP_COMMANDS=1` (the list: [architecture.md](docs/architecture.md#mcp-server)). |
| `map-providers/*.toml` | Map tile providers as data, one file per provider: URL template, zoom range, attribution, offline-download rule, the policy read and its date ([docs/map.md](docs/map.md)). |
| `src-tauri/src/tile_math.rs`, `map_provider.rs`, `tile_cache.rs`, `tile_download.rs`, `map_service.rs` | The map back end: tile arithmetic; providers (bundled and the user's); the on-disk cache; the offline planner and download; HTTPS fetching, settings and the `tile:` protocol the map view loads from. Talks to tile servers, never to the vehicle. |
| `src-tauri/src/webview_dir.rs` | Chooses a writable WebView2 data folder (probing candidates) so a locked default folder does not stop the window from opening. |
| `src-tauri/build.rs` | Runs `tauri_build::build()` and links the Windows resource (manifest) into the test binaries. |
| `src-tauri/tauri.conf.json` | Window (`main`, created by code: `create: false`), CSP, `frontendDist: ../ui`, `withGlobalTauri: true` (gives the UI `window.__TAURI__`). |
| `src-tauri/patches/option-ext` | Our replacement for the MPL-2.0 `option-ext` crate ([Licence](#licence)). |
| `src-tauri/tests/birim.rs` | Unit tests: telemetry types, MAVLink decoding, frames split across reads, COMMAND_ACK matching and timeouts, STATUSTEXT repeats, other GCS ignored, hub. |
| `src-tauri/tests/log_and_mcp.rs` | The GCS log files, the arming interlock without a log, and the MCP server over a real socket. |
| `src-tauri/tests/preflight_and_logs.rs` | The checklist logic (missing, stale and refused data never "ready") and the log download against a fake vehicle that drops and reorders chunks, also end to end over UDP. |
| `src-tauri/tests/ble.rs` | BLE fragmentation, profiles, the tunnel, and end-to-end runs through a fake carrier and vehicle: polling, the GCS heartbeat, take-off and landing without RC, Stop motors. |
| `src-tauri/src/terrain.rs`, `terrain_service.rs` | Terrain elevation: elevation tiles decoded, ground heights, the mission profile and clearance check, the vehicle's height above ground; served from the map's cache ([docs/map.md](docs/map.md#terrain-elevation)). |
| `src-tauri/tests/terrain.rs` | Terrain: encodings, tile edges, missing tiles, voids, the antimeridian, high latitudes, profiles, AGL refusals, the service from its cache; one ignored network test. |
| `src-tauri/tests/map.rs` | Tile math, provider files and user providers, the cache (expiry, eviction, offline areas), the offline planner and download, the map service from its cache without a network; one ignored test fetching one tile per bundled provider. |
| `src-tauri/tests/flight_log.rs` | The log viewer: a real schema-25 SITL log against Oxipilot's `logdec` values, schema 24 and 25 layouts built frame by frame, unknown schemas refused, damage, frames before the header, repeated headers, the reduction and the cursor. |
| `src-tauri/tests/sitl.rs` | Parameters, status lines and mode reporting, the vehicle class from `MAV_TYPE`; ignored end-to-end tests against Oxipilot's SITL and against a board on a serial port. |
| `ui/index.html` | The page: title bar and tabs, ribbon, 3D view and instruments, the Details panel (browser tree, properties), timeline, emergency group, SETUP pages, SETTINGS page, ANALYZE menu, status bar. |
| `ui/style.css` | The two themes (Glass cockpit, Sunlight) as tokens, and every component's style (ribbon, cards, motor and RC bars, alert area, primary flight data). |
| `ui/js/theme.js` | The theme choice (System / Dark / Light) and the accent, stored; tells the views that keep colours to repaint. |
| `ui/js/alerts.js` | The alert area in the title bar: warnings, cautions, advisories; master warning and master caution. |
| `ui/js/bridge.js` | The only link to the back end: Tauri events and `invoke` commands, waiting for the vehicle's answer to ticketed commands; in a plain browser it has no data source. |
| `ui/js/app.js` | UI glue: history buffer, HUD and instruments, properties panel, event log, timeline, status bar, ribbon buttons, STOP MOTORS (press and hold), command results, battery limits, connection picker, parameter polling. |
| `ui/js/sound.js` | Alert sounds (Web Audio): warning tone until acknowledged, caution chime, optional voice and vibration. |
| `ui/js/dialog.js` | The critical-command dialog (Arm, Take off, Force disarm). |
| `ui/js/parammeta.js` | Parameter metadata (unit, range, default, meaning), a snapshot of the Oxipilot definitions. |
| `ui/js/osd.js` | SETUP → Video / OSD: the vehicle's analog OSD layout (MAVLink component 157) on a 30 x 16 character grid, drag and arrow keys, shown / hidden, video standard and font, Save. |
| `ui/js/vehicle.js` | SETUP tab (and ANALYZE → Logs on the vehicle): board and firmware status from STATUSTEXT, arming checks, failsafe chain, ports, radio and switches (Detect), rates, accelerometer and gyro calibration, motors and the Motor check page, VTX, parameter editor. Talks to the vehicle through `bridge.js`. |
| `ui/js/mission.js` | PLAN tab: a local mission plan on the NED grid with checks and a height profile; nothing is uploaded yet. |
| `ui/js/vehicleclass.js` | The vehicle class from the frame (`vehicle`, from the HEARTBEAT's `MAV_TYPE`): its name, its map / PFD symbol (an arrow, or a plane outline for a fixed wing) and change notifications for the views. |
| `ui/js/viewport.js` | The three.js 3D scene: grid, model (the quad, or a plane for a fixed wing), trail, range rings, mission route, camera modes (moves at most 60°/s). |
| `ui/js/boardid.js` | The board and its firmware in plain words ("GEPRC F405 HD · Oxipilot 0.1.0") for the status bar, the Overview and the Firmware page, and version comparison. |
| `ui/js/live.js` | SETUP's live views: the Overview's 3D attitude (the same quad model) and the Sensors page's gyro graph. |
| `ui/js/terrain.js` | Terrain for the page: the HUD's AGL, ground heights for the map, the mission profile ([docs/map.md](docs/map.md#terrain-elevation)). |
| `ui/js/map.js`, `ui/js/mapsettings.js` | FLY → Map (Leaflet): vehicle, home, track, plan, provider switcher, attribution, offline area panel; SETTINGS → MAP and the providers dialog. |
| `ui/js/logview.js` | ANALYZE → Flight log: open / close, the overview, time axis and chart lanes on canvas, zoom and pan, cursor read-out, event list; asks the back end for reduced windows (`flight_log_*`). |
| `ui/js/charts.js` | Canvas strip charts (height, climb, roll/pitch) over the last 30 s. |
| `ui/vendor/leaflet/` | Leaflet 1.9.4 (BSD-2-Clause), unmodified: `leaflet.js`, `leaflet.css`, `LICENSE`, `KAYNAK.txt` (source, date, SHA-256). |
| `ui/vendor/three/` | three.js r160 (MIT), unmodified: `three.min.js`, its `LICENSE`, and `KAYNAK.txt`, the source note (download URL, version, date, why the UMD build). |
| `derle.sh` | `cargo` wrapper for `x86_64-pc-windows-gnu` without MSVC: builds the `dlltool` and `windres` shims from `tools/` under `src-tauri/target/llvm-tools` and runs `cargo` in `src-tauri/`. |
| `tools/lisans-kapisi.sh` | Third-party licence gate (CI): every dependency must suit both GPL and closed distribution. |

## Parameters and modes (MAVLink)

- **Modes** use the Oxipilot `custom_mode` contract (ADR-0011 in the
  Oxipilot repository): 0 Disarmed, 1 Manual, 2 Stabilize, 3 AltHold,
  4 PositionHold, 5 Mission, 6 Return, 7 Land, 8 Safety override (entered
  by the vehicle, never commanded). Mode buttons send `MAV_CMD_DO_SET_MODE`
  with the number; a mode the vehicle refuses comes back as a
  `COMMAND_ACK` that is not ACCEPTED and is shown in the event log.
- **Parameters are read on connect** (`src-tauri/src/mavlink_link.rs`,
  `sync_params`): the first vehicle HEARTBEAT starts `PARAM_REQUEST_LIST`;
  indices still missing after 1.5 s are asked one by one
  (`PARAM_REQUEST_READ`). Arm, mode, parameter and save commands are
  refused until the list is complete (disarm, the bootloader reboot,
  calibration and the motor test never wait). The list is dropped when the
  link times out and read again when the vehicle is back, so a reboot never
  leaves stale values. Progress is in the status bar.
- **Editing parameters:** SETUP → *Parameters*: search, change one or
  more values (changed rows are marked), then *Save to the vehicle*: each
  change is written (`PARAM_SET`) and the table is stored
  (`MAV_CMD_PREFLIGHT_STORAGE`; Oxipilot restarts to store, the link comes
  back by itself). *Discard* or Escape drops edits. The vehicle answers
  with the value in effect, so a refused change shows the old value again.
  *Save params* in the SETUP ribbon does the same.
- **Serial ports** (ADR-0014 in the Oxipilot repository), two questions in
  two places. SETUP → *Ports*: what is plugged into each UART, a role
  (`SERn_FUNC`: board default, none, telemetry, RC receiver, GPS, VTX).
  SETUP → *Radio*: which protocol the receiver speaks (`RC_PROTO`: board
  default, CRSF / ExpressLRS, SBUS) and the live channels. The vehicle
  says what each port can carry (`SERn_ALLOW`, a bit per protocol), so only
  roles and protocols that fit are offered; OxiDeck has no copy of the
  board file. *Save and reboot* sends the changes and stores them; they
  apply at the vehicle's next boot.
- **Motors** (Oxipilot ADR-0015, ADR-0016), SETUP → *Motors*:
  1. choose the **frame** (`FRAME_TYPE`: quad X/+, hexa X/+, octo X/+);
     the picture and the output list follow it;
  2. tick the "propellers removed" safety switch (it resets when the
     section is left);
  3. hold an output's *Hold to spin* button (`MAV_CMD_DO_MOTOR_TEST`,
     repeated every 250 ms with a 0.5 s timeout, so a lost link stops the
     motor) and click the motor that turned in the picture: that output
     gets that motor (`OUTn_FUNC`), swapping with the output that had it;
  4. tick *reversed* (`MOT_REV`) when it turned against the arrow (digital
     ESC outputs only: on brushed outputs it does nothing, and the board
     file states the spin).

  A choice is only staged (marked *changed*) until the card's *Save*
  sends it; the vehicle applies a saved value at once, so the next test
  shows it, and *Store and restart* keeps it across a restart.
  The frame tables are a copy of the vehicle's
  (`core_vehicle::Frame::geometry`); a self-check at start disables the
  section if a table is not a balanced frame.
- **Tuning** (Oxipilot ADR-0030), SETUP → *Tuning*: the autopilot flies
  PX4's base values as they are; this section shows the parameters to look
  at if they do not hold: the rate gains (`RATE_RP_P/I/D`, `RATE_Y_P/I`),
  the two gyro cut-offs (`GYRO_LPF_HZ`, `GYRO_DLPF_HZ`) and the hover
  thrust (`THR_HOVER`, learned in flight and stored at disarm; the page
  says whether it is still at the base value), with a symptom, parameter,
  direction table. Nothing in it is specific to a vehicle: no presets, no
  per-vehicle values. While `THR_HOVER` is still at the base value the
  pre-flight card adds a note: a new vehicle's first flight should be in
  Stabilize, a few seconds of hover above 1 m, so the hover thrust is
  learned before height hold or a commanded take-off.
- **Switches and flight modes** (Oxipilot ADR-0015, ADR-0017), SETUP →
  *Flight modes*: each function (Arm, Flight mode, Return,
  Kill) and each stick has a channel; press *Detect* and move the switch
  or stick on the transmitter and the channel that moved is taken
  (`detectStep` in `ui/js/vehicle.js`: the first channel that changes by
  more than 300 us). The flight-mode switch has six slots (`RC_MODE1..6`)
  with their pulse ranges; the slot the switch is in is highlighted. Two
  functions on one channel are flagged: the vehicle refuses to arm.
  A found channel or a chosen slot is staged until the card's *Save*
  sends it; *Store and restart* keeps it across a restart.
- **Rates and expo**, SETUP → *Radio* → RATES AND EXPO: Manual (rate)
  mode turns the sticks into rotation rates; the curve shows the rate for
  every stick position (the dot is the stick now), from `ACRO_RATE`,
  `ACRO_YAW_RATE`, `ACRO_EXPO`, `ACRO_EXPO_Y` (PX4's curve
  `(1 - e) x + e x^3`). Manual is mode 1 in the mode slots.
- **Accelerometer calibration**, SETUP → *Sensors*: the six-side
  calibration (`MAV_CMD_PREFLIGHT_CALIBRATION`, param5 1). Six tiles show
  the sides (level, upside down, nose up, nose down, left, right); hold
  the vehicle still on each, in any order, and the vehicle ticks it off
  (STATUSTEXT "accel cal 3/6: nose up done [x-x--x]"). At the end the
  vehicle has written `ACC_OFF_*` / `ACC_SCALE_*` and uses them; the card
  reads them back and offers *Store and restart* to keep them.
- **Gyro calibration**, SETUP → *Sensors*: the live body rates
  (`ATTITUDE` roll/pitch/yaw speed) and a *Calibrate gyro* button
  (`MAV_CMD_PREFLIGHT_CALIBRATION`, param1 1). Oxipilot measures the gyro
  offset by itself at every start, so this is not a setup step: it repeats
  the measurement (disarmed, still, two seconds) and shows the vehicle's
  answer ("gyro calibration done" / "failed: vehicle moved"). Nothing is
  stored.
- **Live motor outputs**, SETUP → *Motors*: what each output gets
  (`SERVO_OUTPUT_RAW`), also while armed, so stick tests show which motor
  answers.
- **Video transmitter** (ADR-0017), SETUP → *VTX*: what the transmitter
  reports (protocol, channel, frequency, power level, pit mode) and its
  settings: protocol (`VTX_PROTO`: SmartAudio or IRC Tramp), band and
  channel, power level (`VTX_LEVEL`, the levels the transmitter itself
  reports) or a power limit (`VTX_POWER`), lowest power and pit mode while
  disarmed. The **VTX table** (band names, frequencies, power labels) lives
  in OxiDeck (`localStorage`), not in the vehicle: the standard five bands,
  or *Import a Betaflight VTX table* (the `.json` files published for
  nearly every transmitter). A band of the standard table is sent as band
  and channel number, any other as a frequency (`VTX_FREQ`).
- **Analog OSD** (Oxipilot ADR-0027), SETUP → *Video / OSD*: the OSD
  layout read from the vehicle's OSD settings (MAVLink component 157, kept
  apart from the autopilot's parameters) on a 30 x 16 character grid (13
  rows on NTSC) with sample text. Drag an element or nudge it with the
  arrow keys, tick it shown or hidden, choose the video standard and the
  font; changes are staged and marked until the card's *Save* writes them
  (the vehicle confirms each, and the goggles show them within 100 ms of
  the Save), *Revert* drops them, *Store and restart* stores the saved
  layout. A vehicle without an OSD says
  so instead of showing a grid. Not tried on a vehicle yet.
- **Ports** lists every UART the board has, used or free.
- **Pre-flight checklist** (Oxipilot roadmap B7), SETUP → *Summary*:
  one card, green only when every item is ready: link, GCS log,
  parameters, boot and reset cause, firmware integrity, parameter
  storage, control loop load, accelerometer calibration, RC receiver,
  switches (assignment, kill, arm and return switch positions), throttle
  low, level, motor outputs, estimator, compliance, battery and the
  vehicle's own pre-arm summary. Each item says why it is not ready. An
  item the vehicle does not report (today: estimator, compliance, battery,
  the pre-arm summary) is **unknown**, never ready, so with today's
  firmware the card cannot turn green; [docs/contract.md](docs/contract.md#pre-flight-checklist)
  lists what each item reads and what the vehicle would have to send. The
  logic is in `src-tauri/src/preflight.rs` (unit-tested); the MCP tool
  `get_preflight_checklist` returns the same list.
- **Flight logs on the vehicle**, ANALYZE → *Logs on the vehicle*: *List logs* asks the
  vehicle for its logs (MAVLink `LOG_REQUEST_LIST`; one log per boot, the
  last is this boot), *Download* asks where to save it (a native "Save as"
  dialog, `.oxl`), fetches it in 90-byte pieces (`LOG_REQUEST_DATA` /
  `LOG_DATA`) with progress, speed and the pieces asked for again, and
  *Show in folder* reveals the file. *Cancel* stops it; every transfer
  ends the vehicle's session (`LOG_REQUEST_END`) so it logs again. The
  vehicle refuses while armed, and arming ends a transfer: the card says
  so in red. *Open in the viewer* shows a saved log in ANALYZE → Flight log
  ([docs/log-viewer.md](docs/log-viewer.md)); Oxipilot's `logdec` /
  `replay` do the analyses and the replay.
- **Arm, Disarm and the mode buttons** work with the board firmware as
  well as SITL. Arm asks for a confirmation first. The vehicle's
  `COMMAND_ACK` says whether the command was taken; whether the core then
  armed (or refused, and why) arrives as HEARTBEAT and STATUSTEXT
  ("arm refused: ...").
- **GCS log:** every connection writes `Documents/OxiDeck/logs/<UTC time>.tlog`
  (each MAVLink message received or sent, 8-byte big-endian microsecond
  timestamp + packet; opens in MAVExplorer/QGroundControl) and a matching
  `.events.txt` (connection, commands, refusals, vehicle messages), flushed
  every second (`OXIDECK_LOG_DIR` overrides the folder). When Windows
  refuses the program writes under Documents ("access denied", seen with
  unsigned builds), the log goes to `logs` next to the executable; the
  event log names the file. If the vehicle is
  lost with its own log, the ground side remains. **Arming is refused
  while the GCS log is not recording** (disarm is never blocked); a red
  alert shows it.
- **AI interface (MCP, read-only):** `http://127.0.0.1:7845/mcp`
  (Streamable HTTP, JSON responses; `OXIDECK_MCP_PORT` overrides). Tools:
  `get_vehicle_status`, `get_events`, `get_parameters` (with
  `component: 157`, the OSD settings decoded),
  `get_preflight_checklist`, `get_flight_status` (link quality, height,
  `TKO_ALT_MAX`, Stop motors), `list_logs`, `summarize_log`. No tool
  commands the vehicle; only loopback origins are
  accepted. Example client config: `{"type": "http", "url":
  "http://127.0.0.1:7845/mcp"}`.
- **Bench commands over MCP (opt-in):** started with
  `OXIDECK_MCP_COMMANDS=1`, the interface gains `send_command` (arm,
  disarm, force_disarm, set_mode, set_param, save_params, request_params,
  calibrate_gyro, calibrate_accel; `request_params` and `set_param` take
  `component: 157` for the OSD, and `set_param` there also takes
  `column`, `row`, `shown`; the flight commands `takeoff` (`height_m`,
  default the vehicle's `TKO_ALT_MAX`), `land`, `stop_motors`) for
  bench work with the propellers off.
  Every use is written to the event log as "AI (MCP): ..." and passes the
  same checks as a click (GCS log interlock, parameters loaded). There is
  no motor test and no mission upload. Without the variable the interface
  is read-only, as before.
- **Source at start-up:** `OXIDECK_SOURCE=serial:COM7` (or
  `ble:<choice>`, `mavlink:0.0.0.0:14550`) connects without a click, for
  unattended bench runs. The connection bar then shows the link's kind and
  target (pickers and status bar) as for a connection made by hand.
- **WebView2 data folder:** `OXIDECK_WEBVIEW_DIR` forces one; otherwise
  the first writable candidate is used (`webview_dir.rs`).
- **End-to-end test** against Oxipilot's SITL (other repository):

```
# oxipilot repository
cargo run --release -p sim-runner -- --mavlink 127.0.0.1:14560 --duration 120
# here
bash derle.sh test --test sitl -- --ignored
```

## Licence

OxiDeck is distributed under the same model as the Oxipilot core:
**GPL-3.0-or-later** (`LICENSE`, an SPDX header in every file) **+ a
commercial licence**. The commercial licence is sold next to the open
licence, not instead of it (Oxipilot `docs/lisanslama.md` §8); its scope
and text are being prepared; ask the project owner.

A dual licence is only possible while the copyright is held in one hand.
Therefore:

- **Contributions need a CLA** ([CONTRIBUTING.md](CONTRIBUTING.md)); until
  the CLA text is ready no outside contribution is accepted.
- **Clean room:** no code is taken from other ground stations
  (QGroundControl, Mission Planner...) or autopilots; only published
  specifications (MAVLink) are implemented.
- **Third-party dependencies** must suit both GPL and closed (commercial)
  distribution: MIT, Apache-2.0, BSD, ISC, Zlib, Unicode, Unlicense, CC0,
  0BSD. A GPL/LGPL/AGPL dependency makes the commercial release impossible
  and is rejected. MPL-2.0 is accepted only for crates used **at build
  time**, unmodified, and listed by name (below); no copyleft third-party
  code goes into the shipped binary. CI checks the rule with
  `tools/lisans-kapisi.sh`.

Components:

- three.js r160 — MIT (`ui/vendor/three/LICENSE`, source:
  `https://cdn.jsdelivr.net/npm/three@0.160.0/build/three.min.js`).
  The r160 UMD build prints a "deprecated" warning to the console at
  start; it was chosen on purpose because the ES module build cannot be
  opened over `file://`.
- Leaflet 1.9.4 — BSD-2-Clause (`ui/vendor/leaflet/LICENSE`, source:
  `https://cdn.jsdelivr.net/npm/leaflet@1.9.4/dist/`), the map view.
- `ureq` 3 — MIT/Apache-2.0, map tiles over HTTPS, with `native-tls`
  (SChannel on Windows through `schannel`, MIT; `openssl` on Linux,
  Apache-2.0; `security-framework` on macOS, MIT/Apache-2.0) and the
  system's root certificates: no rustls/ring and no bundled root list.
- Map tiles are data from third parties under their own terms, fetched at
  run time and never shipped: [docs/map.md](docs/map.md#bundled-providers).
- `mavlink` 0.19 (+ mavlink-core, mavlink-bindgen) — MIT/Apache-2.0.
- `nusb` 0.1.14 — Apache-2.0 OR MIT, pure Rust USB: the firmware
  update's DFU transfers to OxiBoot (WinUSB on Windows, which OxiBoot
  binds by itself; usbfs on Linux; IOKit on macOS). It brings `rustix`,
  `linux-raw-sys` (Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT),
  `core-foundation`, `io-kit-sys`, `mach2` (MIT/Apache-2.0, BSD-2-Clause
  OR MIT OR Apache-2.0) and two older `windows-sys` / `windows-targets`
  lines (0.48, 0.59 / 0.52; MIT OR Apache-2.0). The alternatives were
  `rusb` (needs libusb, a C library this toolchain cannot build), raw
  WinUSB calls (Windows only, unsafe) or running `dfu-util` (GPL-2.0, a
  separate install). Approved by the owner, 2026-11-29.
- `sha2` 0.10 — MIT OR Apache-2.0: checks a firmware image's SHA-256
  before it is written (already in the tree through Tauri).
- `rfd` 0.18 — MIT (Windows only, no default features): the native
  "Save as" dialog for a downloaded vehicle log. On Windows it calls the
  system's file dialog through `windows-sys`, which Tauri already brings;
  the alternative, `tauri-plugin-dialog`, would add `tauri-plugin-fs` and
  a JS plugin API for one dialog.
- Tauri 2.x and its dependency tree — MIT/Apache-2.0/BSD/ISC/Zlib, icu_* —
  Unicode-3.0.
- **Our own crate instead of `option-ext`:** the Tauri → dirs → dirs-sys
  chain brought in the MPL-2.0 `option-ext` 0.2 at run time. It is
  replaced by `src-tauri/patches/option-ext` (GPL-3.0-or-later, our
  copyright) through `[patch.crates-io]`; it was written without looking at
  the original source, only from the API dirs-sys uses
  (`OptionExt::contains`).
- **MPL-2.0 at build time only:** `selectors`, `cssparser`,
  `cssparser-macros`, `dtoa-short` (tauri-build / tauri-codegen /
  tauri-macros → tauri-utils → dom_query). They run in proc-macros and the
  build script, do not go into the exe and are not distributed; they are
  not modified.
- `WebView2Loader.dll` (Microsoft WebView2 SDK, the redistributable binary
  webview2-com-sys brings) is copied next to the exe. **Open item:** a GPLv3
  §7 additional permission for distributing the GPLv3 binary together with
  this closed component (the system library exception is unclear). An IP
  lawyer writes the text; it must be added before the first public
  release.

### Front-end technology decision

The machine has no Node.js/npm and installing it was not wanted, so
instead of a stack that needs a build step (React/Vite) the front end is
**plain HTML/CSS/JS without a build**. Gains: the file can be opened and
judged without Tauri, zero JS toolchain, works offline (the only
third-party library is three.js, under `vendor/`). Cost: no type checking,
no component system; if the UI grows (mission planner, parameter editor)
moving to TypeScript + a bundler makes sense.

### Input-complete `.oxl` log viewing: built without `oxi-log`

Oxipilot's own reader, `oxi-log`, is GPL-3.0-or-later under the same
owner's dual licence, so the licence would allow linking it; but it pulls
in the core crates from the private `oxipilot` repository, which OxiDeck's
build and CI cannot reach, and it would tie OxiDeck's build to the core's.
ANALYZE therefore reads the file with its own decoder
(`src-tauri/src/oxl.rs`), written from the format Oxipilot documents, with
no new dependency: the contract stays a file format, like MAVLink. It
reads the schema versions it knows (24, 25) and refuses any other with the
version named ([docs/log-viewer.md](docs/log-viewer.md)). Downloading the
vehicle's `.oxl` files is in ANALYZE → Logs on the vehicle.

## Known limits

- MAVLink tested against Oxipilot's SITL (end-to-end test) and against
  Oxipilot firmware on a GEPRC F405 over USB (attitude, boot status).
- Bluetooth LE reads a real vehicle on the desk; commands over it are
  host-tested only: never flown ([Bluetooth LE](#bluetooth-le)).
- Map: no open aerial imagery outside the United States is bundled (none
  qualified, [docs/map.md](docs/map.md#candidates-left-out)); the 3D scene
  stays on the local NED grid.
- PLAN tab is a local design: plans are not uploaded yet; parameters are
  editable.
- Not built on platforms other than Windows, nor for the MSVC target
  locally (CI builds with MSVC).
- No VERSIONINFO resource (because of the windres stand-in).

## Next steps

1. **MAVLink:** move to the project's `oxi-mavlink` crate; wire the
   MISSION_* protocol for mission upload (PARAM_* and commands with
   COMMAND_ACK are done).
2. **Pre-flight checklist:** built; it reads the firmware's pre-arm report
   (SYS_STATUS sensor bits, `prearm:` lines, the reset cause in every boot
   line: [docs/contract.md](docs/contract.md#pre-flight-checklist)) and can
   turn green; to be checked against a real board.
3. **Map:** built (FLY → Map, [docs/map.md](docs/map.md)), with terrain
   elevation (ground heights, AGL, the plan's clearance check); next: the
   plan edited on the map, map tiles under the 3D scene, vehicle-side
   terrain (MAVLink TERRAIN_*).
4. An ADR decision for the MPL-2.0 dependencies (see the licence notes
   above).
5. Remove the shims with a real `windres`/`as` or MSVC; VERSIONINFO.

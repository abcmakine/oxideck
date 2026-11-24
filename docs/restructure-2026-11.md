<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
# Restructure, November 2026: a plain, task-ordered ground station

Status: **carried out** on branch `claude/simplify-layout-c4846b`
(2026-11-24). Step 1 of the work wrote this inventory; step 2 changed the
code to match it. Where the two differ, the code changed and this file was
updated with it.

Why: OxiDeck grew during bench work on a Crazyflie 2.1 and carries
features made only for that campaign (scripted thrust hops, a stick-driven
hop, virtual sticks). The vehicle's application layer now follows how
PX4 works (Oxipilot DL57, DL58, DL67 to DL70), so the ground station
follows the arrangement of work PX4 users know from their ground station:
the same kinds of views in the same order. Only the arrangement is
followed: OxiDeck keeps its own names, look and code, and nothing is
copied from another project. Today's goal is a smaller OxiDeck that can be
tried on the boards at hand, not new features.

## Target structure

Views in the order a pilot works. Tab names are OxiDeck's own.

| Tab | What it is for | Contents |
|---|---|---|
| **SETUP** | Get the vehicle ready (once per vehicle, after a change) | Menu: **Summary** (board and firmware, pre-flight checklist, estimator and sensors, core events, compliance) · **Sensors** (accelerometer and gyro calibration) · **Radio** (receiver, rates and expo, RC input) · **Flight modes** (switches and flight-mode slots) · **Power** (later: no battery page yet; the `BAT_*` parameters are in Parameters) · **Motors** (output map, reversal, motor test) · **Ports** (serial port roles) · **Safety** (failsafe chain) · **Tuning** · **VTX** · **Video / OSD** · **Parameters** (the full list, search, save). Ribbon: Bootloader, Save params |
| **PLAN** | Prepare the flight | The local mission plan and its checks, the default fence drawn (upload is not wired yet: there is no `MISSION_*` protocol in the back end) |
| **FLY** (start view) | Fly and watch | 3D view or map, instruments, browser tree, properties, event log and charts, status bar (link and link quality, mode, arm state, battery, parameters). Ribbon: CONNECTION · MOTORS (Arm, Disarm, Stop motors) · ACTIONS (Take off, Land) · MODE (Stabilize, AltHold, PosHold, Return) · VIEW |
| **ANALYZE** | Look back at a flight | Menu: **Flight log** (the `.oxl` viewer) · **Logs on the vehicle** (list and download over MAVLink `LOG_*`). There is no MAVLink inspector or console today (later) |
| **SETTINGS** | The application itself | Accent colour, map cache, providers, terrain (unchanged) |

Deep links follow the tabs: `#setup`, `#setup/<page>`, `#plan`,
`#plan/example`, `#fly`, `#analyze`, `#analyze/vehicle-logs`, `#settings`.
The old ones (`#vehicle`, `#vehicle/<section>`, `#mission`, `#log`,
`#flight`) still open the same place.

## Connection side

Unchanged: **MAVLink USB / serial**, **MAVLink UDP** and **MAVLink
Bluetooth LE**. The BLE profiles in `ble-profiles/` and their link code
(`ble_profile.rs`, `ble_link.rs`, `crtp_tunnel.rs`, the tunnel transport in
`mavlink_link.rs`) stay as they are. The ground-station heartbeat (2 Hz on
every link, from connect to close) stays: a vehicle with `RC_NEED` 0 lands
by itself 3 s after the last one. The tunnel's link quality, shown before
only in the Hop panel, moves to the status bar and to the MCP tool
`get_flight_status`.

## Inventory

Marks: **keep** (stays where it is), **move** (to the view named),
**merge** (into another item), **remove**, **ask** (left in; the owner
decides whether it is unnecessary).

### Screens and panels

| Item | Today | Mark | Reason |
|---|---|---|---|
| FLIGHT tab | 3D view, map, tree, properties, timeline | keep, renamed **FLY** | the fly view |
| Hop panel (`#hop-panel`: phase, height, battery, link quality, way, thrust and height settings, notes, Stop motors) | FLIGHT viewport | **remove** | built for the bench hops; battery is in the status bar, link quality moves there, Stop motors moves to the MOTORS group |
| HOP ribbon group (Take off, Land) | FLIGHT ribbon | merge into **ACTIONS** | a plain Take off (one `NAV_TAKEOFF` to `TKO_ALT_MAX`) and Land (`NAV_LAND`) replace the scripted sequences |
| MODE group's Land button | FLIGHT ribbon | merge into ACTIONS → Land | one Land control |
| MISSION tab | local plan, profile, checks | keep, renamed **PLAN** | the plan view |
| Mission *Example* button (the SITL test shape) | MISSION ribbon | **ask** | a test aid, but harmless and used for screenshots |
| VEHICLE tab | menu of setup sections | keep, renamed **SETUP**, pages reordered | the vehicle setup area |
| VEHICLE → Summary: Board and firmware, Pre-flight checklist, Estimator and sensors | Summary | keep | the setup summary |
| VEHICLE → Summary: Failsafe chain | Summary | move to **SETUP → Safety** | safety settings get their own page |
| VEHICLE → Summary: Core events (static text), Compliance (placeholder) | Summary | **ask** | static cards with little use today; left in |
| VEHICLE → Radio: Switches and flight modes card | Radio | move to **SETUP → Flight modes** | its own page, as pilots expect |
| VEHICLE → Radio: Receiver, Rates and expo, RC input | Radio | keep | radio setup |
| VEHICLE → Sensors, Motors, Ports, Tuning, VTX, Video / OSD, Parameters | VEHICLE | keep (reordered) | setup pages |
| SETUP → Power | none | new menu entry, disabled ("later") | the target names it; no battery card exists, so it is not built now |
| VEHICLE → Logs (flight logs on the vehicle) | VEHICLE | move to **ANALYZE → Logs on the vehicle** | log download belongs with analysis |
| LOG tab (`.oxl` viewer) | LOG | keep, renamed **ANALYZE → Flight log** | the analyze area |
| SETTINGS tab | ribbon only | keep | application settings |
| VEHICLE ribbon: Bootloader, Save params | VEHICLE ribbon | keep | needed to flash and to store parameters |
| VEHICLE ribbon: Reboot, Flash (disabled, not wired) | VEHICLE ribbon | **ask** | placeholders; left in |
| Status bar | always | keep; gains link quality on Bluetooth LE | always-on state |

### Tauri commands (`src-tauri/src/lib.rs`)

| Command | Mark | Reason |
|---|---|---|
| `arm`, `disarm`, `force_disarm`, `set_mode`, `select_source`, `link_info`, `serial_ports`, `ble_scan` | keep | connection and flying |
| `reboot_bootloader`, `request_params`, `save_params`, `set_param`, `params`, `calibrate_gyro`, `calibrate_accel`, `motor_test` | keep | setup |
| `osd_layout`, `osd_request`, `osd_place`, `osd_set` | keep | Video / OSD page |
| `event_backlog`, `preflight` | keep | event log, checklist |
| `log_list`, `log_download`, `log_cancel`, `log_status`, `log_reveal`, `flight_log_*` | keep | analyze |
| `map_*` | keep | map and terrain |
| `flight_takeoff` (thrust hop or height take-off sequence) | **remove** | the scripted hop; replaced by `takeoff` |
| `hop_start` (stick-driven hop), `sticks_enable` (virtual sticks) | **remove** | bench-only, had no control in the page |
| `hop_ping` (page alive + Hop panel state) | **remove** | only the hop and the sticks needed the page ping; replaced by `fly_status` |
| `hop_land` | merge into `land` | one `NAV_LAND`, no sequence |
| `hop_kill` | renamed `stop_motors` | forced disarm repeated until disarmed (at most 2 s); kept for safety, not a bench extra |
| `takeoff` (new) | new | one `NAV_TAKEOFF`, height given by the page from `TKO_ALT_MAX` |
| `fly_status` (new) | new | what the fly view shows besides the frame: the tunnel's link quality for the status bar, `TKO_ALT_MAX` for Take off, whether Stop motors is repeating (`null` without a MAVLink source); also what MCP `get_flight_status` returns |

### MCP tools (`src-tauri/src/mcp.rs`)

| Tool / command | Mark | Reason |
|---|---|---|
| `get_vehicle_status`, `get_events`, `get_parameters`, `get_preflight_checklist`, `list_logs`, `summarize_log` | keep | the coordinator's bench checks |
| `get_flight_status` | keep, **reduced** | was the Hop panel; now the fly view's link and motors state: armed, mode, height and its age, battery, `TKO_ALT_MAX`, `RC_NEED`, whether Stop motors is running, and the Bluetooth LE link's measurements |
| `send_command`: `arm`, `disarm`, `force_disarm`, `set_mode`, `land`, `set_param`, `save_params`, `request_params`, `calibrate_gyro`, `calibrate_accel` | keep | the small command set |
| `send_command`: `takeoff` | keep, `height_m` now **optional** (defaults to `TKO_ALT_MAX` once read) | follows the vehicle's new meaning of `TKO_ALT_MAX` |
| `send_command`: `stop_motors` | keep | same behaviour (forced disarm every 100 ms, 2 s at most), now its own small loop in `mavlink_link.rs`; it also ends on the vehicle's accepted answer |
| `send_command`: `hop`, `thrust_hop`, `thrust_hop_command` | **remove** | scripted hops |

### Back-end modules (`src-tauri/src`)

| Module | One line | Mark |
|---|---|---|
| `lib.rs` | Tauri app, commands, the telemetry thread, the MCP context | keep (hop commands out) |
| `main.rs` | entry point | keep |
| `hub.rs` | holds the active source, switches sources | keep (hop forwarding out) |
| `telemetry.rs` | source-independent types and the source contract | keep (`HopCommand`, `Command::ThrustHop` out; `FlyStatus`, `stop_motors`, `fly_status` in) |
| `mavlink_link.rs` | MAVLink 2 source over UDP, serial or the BLE tunnel | keep (hop, flight and sticks wiring, `MANUAL_CONTROL`, the 31012 encoder out) |
| `ble_profile.rs`, `ble_link.rs`, `crtp_tunnel.rs` | Bluetooth LE profiles, carrier and CRTP tunnel | keep unchanged |
| `flight.rs` | the commanded flight: thrust hop and height take-off sequences | **remove** |
| `hop.rs` | the stick-driven hop | **remove** |
| `sticks.rs` | virtual sticks (`MANUAL_CONTROL` stream) | **remove** |
| `preflight.rs` | the pre-flight checklist | keep (the vehicle's bench-profile line stays: it is the vehicle's state; the cap constant moves here from `flight.rs`) |
| `recorder.rs` | the ground-station `.tlog` | keep |
| `vehicle_logs.rs` | `LOG_*` list and download | keep |
| `oxl.rs`, `log_view.rs` | `.oxl` decoder and viewer model | keep (the vehicle's own thrust-hop log events are still decoded: the firmware still logs them) |
| `osd.rs` | the OSD component's settings | keep |
| `map_provider.rs`, `map_service.rs`, `tile_cache.rs`, `tile_download.rs`, `tile_math.rs`, `terrain.rs`, `terrain_service.rs`, `flown_path.rs` | map, tiles, terrain | keep |
| `mcp.rs` | the MCP server | keep (see above) |
| `webview_dir.rs` | WebView2 data folder | keep |

### Front-end scripts (`ui/js`)

| Script | One line | Mark |
|---|---|---|
| `app.js` | glue: frames, tabs, ribbons, status bar, the Hop panel | keep (Hop panel out; ACTIONS, Stop motors and link quality in; tabs renamed) |
| `bridge.js` | the Tauri bridge | keep (hop calls out; `takeoff`, `land`, `stopMotors`, `flyStatus` in) |
| `viewport.js`, `charts.js`, `map.js`, `terrain.js`, `mapsettings.js` | 3D view, live charts, map, terrain, map settings | keep |
| `mission.js` | the local plan | keep (PLAN) |
| `vehicle.js` | the setup pages | keep (pages reordered; the vehicle-logs card now renders while ANALYZE shows it) |
| `osd.js` | Video / OSD page | keep |
| `logview.js` | the `.oxl` viewer | keep (ANALYZE) |

### Tests

| File | Mark |
|---|---|
| `tests/flight.rs` (the commanded flight state machine) | **remove** |
| `tests/ble_and_hop.rs`: modules `framing`, `profiles`, `tunnel` | keep, file renamed `tests/ble.rs` |
| `tests/ble_and_hop.rs`: modules `sticks`, `hop`, and the end-to-end hop and flight runs | **remove**; the end-to-end runs that check the link itself (telemetry flows only because OxiDeck polls, the GCS heartbeat reaches the vehicle) stay, plus new ones for `stop_motors` and `takeoff` |
| all other test files | keep (references to removed items updated) |

## What is removed, and where it lived

| Feature | Files |
|---|---|
| Thrust hop (Oxipilot `COMMAND_LONG` 31012 sent by OxiDeck, its gate, the bench-cap warning) | `src-tauri/src/flight.rs`, `mavlink_link.rs` (`thrust_hop_command`, `Command::ThrustHop` handling), `telemetry.rs`, `lib.rs`, `mcp.rs`, `ui/index.html`, `ui/js/app.js`, `ui/js/bridge.js`, `ui/style.css`, `tests/flight.rs`, `tests/ble_and_hop.rs` |
| Height take-off sequence (arm, take off, watch height, hold, land) | same files as the thrust hop |
| Stick-driven hop | `src-tauri/src/hop.rs`, `mavlink_link.rs`, `telemetry.rs`, `hub.rs`, `lib.rs`, `tests/ble_and_hop.rs` |
| Virtual sticks (`MANUAL_CONTROL` at 25 Hz), the page ping | `src-tauri/src/sticks.rs`, `mavlink_link.rs`, `hub.rs`, `lib.rs`, `bridge.js`, `tests/ble_and_hop.rs` |
| Hop panel and HOP group | `ui/index.html`, `ui/js/app.js`, `ui/style.css` |
| Bench hop instructions | `README.md` ("Bluetooth LE and the hop"), `docs/ui.md`, `docs/architecture.md`, `docs/howto.md`, `docs/contract.md`; `docs/plan-ble-crazyflie.md` keeps its history with a note at the top |

Kept although they came from the bench work, and why:

- **Stop motors** (forced disarm repeated until disarmed): an emergency
  stop is a normal fly-view control and the MCP `stop_motors` command is
  used in bench checks.
- **Bluetooth LE link and its link quality**: the owner keeps Bluetooth;
  on the Crazyflie it is the only radio link.
- **The pre-flight checklist's bench-profile reading**: the vehicle
  reports it; OxiDeck only shows it.
- **Decoding the vehicle's thrust-hop events in `.oxl` logs**: the
  firmware still writes them; the viewer must read every log.

Nothing removed is the only way to do something the bench work still
needs: arming over Bluetooth stays (Arm), take-off and land without RC
stay (Take off, Land, and the MCP `takeoff` and `land`), and the motors
can still be stopped at once.

## Vehicle-side changes followed

- `STAB_YAW_HOLD` is gone (96 parameters): OxiDeck never named it in code;
  the parameter list is read by name.
- `TKO_ALT_MAX` is the height a take-off without a height climbs to: Take
  off uses it, and the MCP `takeoff` defaults to it. OxiDeck sends the
  value itself rather than NaN, because today's firmware refuses a NaN
  param7 before the core does.
- `ARM_POS_REQ` has three values (0 refuse, 1 allow with a warning, 2
  allow): the log viewer's refusal text for the "no position" refusal now
  names value 0.

## Ask

- Mission *Example* button.
- Summary cards Core events and Compliance.
- Disabled Reboot and Flash buttons in the SETUP ribbon.

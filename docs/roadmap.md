<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
# OxiDeck roadmap and design notes

State on 2026-11-13, checked against the Oxipilot repository; the inventory
rows that changed since were brought up to date on 2026-11-16 (work packages
`docs/work-packages.md`, ADR-0001..0012, `crates/mavlink`, `core-types`
`event.rs` / `mode.rs` / `state.rs`, firmware `crates/firmware/src/main.rs`).
The contract between the two is MAVLink 2 only (ADR-0011); OxiDeck links no
Oxipilot crate.

**Rule for design views:** a value is shown only if the vehicle (or OxiDeck
itself) produced it. Anything else says "not reported", "not wired" or
"awaiting controller support (Fxx)". No sample data is shown as vehicle
data. The only sample content is the PLAN tab's *Example* plan, which is
a local plan the operator loads on purpose.

## Restructure (2026-11-24)

OxiDeck was reorganised into task-ordered views, **SETUP**, **PLAN**,
**FLY**, **ANALYZE** and **SETTINGS**, and the Crazyflie bench extras
(scripted thrust hop, height take-off sequence, stick-driven hop,
virtual sticks, the Hop panel) were removed; FLY has plain ACTIONS (Take
off to `TKO_ALT_MAX`, Land) and Stop motors instead. What moved where and
why: [restructure-2026-11.md](restructure-2026-11.md). Later items named
there: a Power page (battery settings), a MAVLink inspector or console in
ANALYZE.

## Inventory

Controller: **yes** / **partial** / **no** (Oxipilot package). OxiDeck:
**works** / **design** (drawn, not wired) / **none**.

| Feature | Controller | Sent over MAVLink today | OxiDeck |
|---|---|---|---|
| Attitude | yes (A11 InEKF) | ATTITUDE (SITL, firmware 25 Hz) | works (3D view, HUD, charts) |
| Position / velocity | yes (F5) | GLOBAL_POSITION_INT (SITL only) | works; "not reported" with the firmware |
| Flight modes (Stabilize, AltHold, PositionHold, Mission, Return, Land) | yes | HEARTBEAT custom_mode (SITL and firmware) | works (FLY ribbon MODE; Mission via the PLAN tab) |
| Arm / disarm | yes | COMMAND_LONG + COMMAND_ACK (SITL and firmware) | works; GCS log interlock |
| Arm rejection reason | yes (`ArmRejected{reason}`) | STATUSTEXT `arm refused: ...` (firmware) | works (vehicle message; marks its checklist item) |
| Pre-flight checklist (B7) | yes (B7a: pre-arm answer, `prearm:` line, reset cause in every boot line) | STATUSTEXT lines, RC_CHANNELS, ATTITUDE, SYS_STATUS sensor bits, parameters | works (SETUP → Summary), shows the vehicle's `prearm:` reason; can turn green with B7a firmware; tested against a fake board only (contract.md) |
| Vehicle flight logs (download) | yes (board, `oxi_log::download`) | LOG_* (board only; not in SITL) | works (ANALYZE → Logs on the vehicle); tested against a fake vehicle only |
| Parameters (100 on `main`, ADR-0043 composed table) | yes (SITL + board) | PARAM_* | works (SETUP → Parameters; read on connect) |
| Save parameters to flash | yes (PREFLIGHT_STORAGE) | yes (command) | works (ribbon, Ports, Motors, VTX) |
| Restart into OxiBoot (firmware update) | yes (ADR-0042 OB3) | PREFLIGHT_REBOOT_SHUTDOWN p1=3 | works (SETUP ribbon *OxiBoot*); not tried on a board |
| Restart into the chip's ROM loader | yes (ADR-0042 OB3) | PREFLIGHT_REBOOT_SHUTDOWN p1=97 | works (SETUP ribbon *ROM loader*, asks first); not tried on a board |
| Deliberate reboot (clears reset block) | yes (F15d) | PREFLIGHT_REBOOT_SHUTDOWN p1=1 | design (disabled) |
| Boot check, reset cause, watchdog | yes (F15b, F15d) | STATUSTEXT (firmware) | works, read-only (SETUP: board and firmware) |
| Firmware integrity stamp | yes (F15h) | STATUSTEXT + critical heartbeat | works, read-only |
| Loop timing / overruns | yes (F15b) | STATUSTEXT | works, read-only |
| Baro status | yes (F15f) | STATUSTEXT | works, read-only |
| Firmware version, board identity | partial (board image F15a on the board) | no (no AUTOPILOT_VERSION) | design ("awaiting") |
| Missions (Takeoff, Waypoint, Land, Return; 64 items) | yes (F14b, SITL) | MISSION_* (SITL bridge) | design: local editor, upload not wired |
| Failsafe chain (RC loss: Hold → Return → Land → Descend) | yes (F7, F10) | parameters only; stage not sent | design (SETUP: chain with parameter values) |
| Estimator flags (StateFlags) | yes (A11) | no | design ("awaiting") |
| Sensor health | partial (boot checks) | no | design ("awaiting") |
| Core events (20 kinds, 3 severities) | yes (`event.rs`) | no (mission events as MISSION_ACK/CURRENT) | design (categories card) |
| Geofence (cylinder, prevention, Return on breach) | yes (F13, SITL) | no (FENCE_* open) | placeholder |
| Remote ID gate | yes (F13; no transmitter on the board) | no (OPEN_DRONE_ID_* open) | placeholder |
| İHATTYS | no (plan Phase 3) | no | placeholder |
| RC input | yes (CRSF; arm and mode switches) | RC_CHANNELS | works (SETUP → Radio) |
| Serial ports, motor outputs, frame, VTX | yes (ADR-0014/15/16) | parameters, DO_MOTOR_TEST | works (SETUP → Ports, Motors, VTX) |
| Battery (B1) | yes (battery monitor, `BAT_*`) | SYS_STATUS voltage and battery bit (board; the MAVLink SITL has no battery model) | voltage in the status bar, the properties panel and the checklist's battery item, per cell when `BAT_CELLS` is set; not tried with a real pack |
| Flight phase (landed, take-off) | yes internally | no (no EXTENDED_SYS_STATE) | removed from the status bar |
| Input-complete log (.oxl) and replay | yes (A6, GPL `oxi-log`) | — (a file: ANALYZE → Logs on the vehicle, `logget`, SITL) | viewing works (ANALYZE → Flight log, own decoder, schema 24 to 27); replay stays in Oxipilot's `replay` |
| GCS log (.tlog + events) | — | — | works |
| AI interface (MCP, read-only) | — | — | works |
| Map (lat/lon tiles) | — | GLOBAL_POSITION_INT, HOME_POSITION | works: FLY → Map with provider list, tile cache and offline areas ([map.md](map.md)); terrain elevation: ground heights, AGL, mission clearance check ([map.md](map.md#terrain-elevation)) |
| Calibration | accelerometer (six sides) and gyro: yes; compass and level trim: no | PREFLIGHT_CALIBRATION, STATUSTEXT progress | works (SETUP → Sensors); compass and level: none |
| DShot / motor test | yes (ADR-0015) | DO_MOTOR_TEST, SERVO_OUTPUT_RAW | works (SETUP → Motors, with live outputs) |
| Analog OSD layout (MAX7456) | yes (ADR-0027, E21) | parameters of component 157 | built, host-tested only (SETUP → Video / OSD) |

## Duplicates removed (2026-11-13)

| Removed | Why | Kept |
|---|---|---|
| Browser tree "Modes" folder (double-click = mode command) | Second mode control, only 4 of 6 modes, a command hidden behind a double-click in a browse tree | Ribbon MODE group |
| Properties STATUS group (arm, mode, phase, source) | Same as the status bar | Status bar |
| Mode label on the tree's Vehicle node | Same as the status bar | Status bar |
| Title bar source badge | Same as the Connect button and status bar link | Badge only marks the browser preview |
| Status bar Phase | Always "unknown" over MAVLink | — (awaiting EXTENDED_SYS_STATE) |
| Status bar RC, "RC lost: failsafe active" alert | `rc_ok` is link state; the alert claimed a failsafe that was never reported | Link dot, Connect button |
| "No link" alert | Same as the link indicators | Link dot, Connect button |
| Ribbon Fit | Same as the viewport navbar Fit | Navbar Fit |
| Timeline play/pause, banner "go live" link | Three ways back to live | One LIVE / PAUSED toggle |
| Properties "Vehicle message" | In the event log and the SETUP tab | Event log, SETUP tab |
| Event log: same status line every second | Firmware rotates 7 status lines; the "differs from the previous text" check logged each again | Each kind logged once (`status_key`) |
| Bootloader in FLIGHT / MOTORS | Not a flight action | SETUP / FIRMWARE |

Also fixed: sensor dots were hard-coded green and "healthy", battery 0 %,
and mode "Stabilize" were start-up placeholders. The frame now carries
`reported` flags and the UI shows "not reported" instead.

## Designs drawn (this branch)

Order by value: what the controller already does, and what blocks the
first flight, first.

1. **PLAN tab** (`ui/js/mission.js`). Controller is ready (F14b), the
   GCS side was the noted next step. Local plan on the home-centred NED
   grid: add, drag, delete items; height profile; checks with core-mission
   rules (64 items, height 0..1000 m, take-off > 0, hold 0..3600 s, first
   item take-off on the ground, unreachable items) and the F13 default fence
   (300 m / 120 m / 5 m) drawn dashed. Upload / Download / Start disabled.
   Screenshot (outdated, old MISSION tab): `docs/screenshots/mission.png`.
   *To wire:* MISSION_* in `mavlink_link.rs`; NED → lat/lon needs the
   vehicle's origin (GLOBAL_POSITION_INT at arm, or HOME_POSITION once the
   controller sends it); download fills the editor; MISSION_CURRENT
   highlights the active item; draw the plan in the 3D view.
2. **SETUP tab, board and firmware** (`ui/js/vehicle.js`). Live from the
   firmware's STATUSTEXT rotation: boot status, reset cause (WATCHDOG /
   BROWNOUT flagged with the UnexpectedReset arming consequence), firmware
   CRC stamp, parameter storage, baro, loop timing against the 1 ms period.
   Version and board identity "awaiting". Screenshot:
   `docs/screenshots/vehicle.png` (outdated, old VEHICLE tab).
   *Controller ask:* AUTOPILOT_VERSION (version, board UID), a board-info
   message from the board image; structured status instead of text parsing.
3. **SETUP tab, pre-flight checklist** (replaced the arming checks card,
   2026-11-18). Built in the back end from what the vehicle sends; see
   [contract.md](contract.md#pre-flight-checklist). *Controller ask:*
   SYS_STATUS with the pre-arm, AHRS and battery bits, a rotating
   `prearm: <reason>`, the reset cause in every boot line.
4. **SETUP tab, failsafe chain.** RC loss → Hold → Return → Land →
   Descend → Disarm, plus position/height/attitude loss and geofence rows;
   values come from the vehicle's parameters (FS_HOLD_T, RC_TIMEOUT_T,
   RTL_*, FS_DESCENT_VEL, DISARM_IDLE_T) once read. *Controller ask:* the
   active failsafe stage (custom_mode/sub-mode or STATUSTEXT).
5. **SETUP tab, estimator and sensors / core events / compliance**:
   cards that name the data and say what is missing (StateFlags, sensor
   health, events as STATUSTEXT with severity, FENCE_*, OPEN_DRONE_ID_*,
   İHATTYS in Phase 3).

## Design notes only (not drawn)

- **Log viewer: built** (ANALYZE tab, [log-viewer.md](log-viewer.md)), with
  OxiDeck's own `.oxl` decoder instead of `oxi-log`. Not built: replaying
  OxiDeck's own `.tlog` in the FLY timeline, an attitude setpoint
  (not in the log), spectra and step analyses (Oxipilot's `logdec`).
  Since 2026-11-21 a file captured across a reset is shown as segments
  (each with its own header, the reset an event and a gap, times not
  folded together), and damaged or dropped stretches and time gaps are
  placed in time and break the chart lines (Oxipilot review L2, L3). Next:
  schema 26 (`accel_clipped` in the IMU sample) once its layout is final
  in Oxipilot; until then it is refused.
- **Open item: an MCP read-only tool for the open log.** The ANALYZE tab's
  open log (summary, events, a reduced window, the values at a time) as a
  read-only MCP tool beside `summarize_log`, so an assistant can check
  what the viewer shows without driving the screen. Not built.
- **Parameter editor upgrades.** Units, ranges and descriptions exist in
  the controller table (`oxi-params`) but are not sent; a metadata file
  (like QGC's) generated by the controller would give them to the GCS.
  Save to flash (PREFLIGHT_STORAGE) with a "board resets" warning.
- **Bench profile**: built in the controller (`BENCH_PROFILE`; the vehicle
  says so in a STATUSTEXT, named in the checklist's compliance item).
- **RC and DShot**: built (SETUP → Radio and Motors; the motor test asks
  for confirmation).
- **Flashing from OxiDeck**: firmware + board image + `fwstamp` check
  through OxiBoot's DFU; today dfu-util runs outside the app. What it
  takes: a USB DFU client in the back end (a DFU crate over `nusb`, or
  driving `dfu-util`) that finds OxiBoot by the project's ids
  (`1209:0001`), writes the alt settings `firmware` / `board` (a
  `fwstamp pack` image, checked before writing), then leaves DFU and waits
  for the vehicle's `firmware crc ok; L1 slot A` line; on Windows a WinUSB
  driver binding for that device.
- **Map**: built ([map.md](map.md)), with terrain elevation (ground
  heights, AGL, the plan's clearance check). Since 2026-11-21 the check
  measures the path the vehicle flies (Oxipilot's mission behaviour:
  climb and descent at their own rates, not the line between waypoints),
  fails a leg below the clearance and cautions (amber, not a failure)
  inside clearance + the provider's stated error at home and at the
  point, and takes the highest model pixel under the track (Oxipilot
  review T1-T4). Next: the vehicle's fence values over MAVLink instead of
  defaults (the path model uses the fence ceiling); editing the plan on the
  map; an open aerial source outside the US if one qualifies; vehicle-side
  terrain (MAVLink TERRAIN_*, [map.md](map.md#vehicle-side-terrain-not-built)).

- **Open item: the core reporting its mission path constants.** The
  flown-path model (`flown_path.rs`, [map.md](map.md#the-flown-path-and-the-clearance-check))
  copies `ALT_P`, `ALT_HOLD_MAX_MPS`, `POS_P`, `POS_HOLD_MAX_MPS`, the
  loop gains and the acceptance rules from Oxipilot's core as read on
  2026-11-21; only `RTL_CLIMB_VEL` and `POS_TILT_MAX` come from the
  vehicle. If the core changes them OxiDeck does not know. Needs the core
  to report them over MAVLink (as parameters or a capability message).
- **Open item: the geofence over MAVLink.** The PLAN tab and the path
  model use the controller's default fence (radius, ceiling, margin)
  because the vehicle's `FENCE_*` values are not readable yet; the path's
  target ceiling is the default 115 m. Needs the core to report its fence
  parameters.

## Known gaps found while checking

- `rc_ok` in the frame is link state, not RC; kept for the MCP interface's
  compatibility, no longer shown as RC.
- The firmware heartbeat carries the mode in `custom_mode` (0 Disarmed ..
  8 SafetyOverride), as the SITL does.
- Land: the ribbon's Land button sends mode 7; the core has no Land mode
  for an operator and refuses it. A ground-station disarm in the air needs
  the force code (param2 21196), which OxiDeck cannot send yet.
- STATUSTEXT parsing in the SETUP tab follows the firmware's current
  wording (F15b..h); a wording change there needs a matching change here.

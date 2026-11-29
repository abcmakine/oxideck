<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
# The vehicle contract, as OxiDeck uses it

OxiDeck and Oxipilot share no code; the contract between them is MAVLink 2
(Oxipilot ADR-0011). **The source of truth is the firmware's page**
`docs/book/src/reference/mavlink.md` in the oxipilot repository, and the
parameters are defined in `crates/core-autopilot/src/params.rs` there
(64 core parameters, plus `SER1_ALLOW`..`SER6_ALLOW` added by the board).
This page lists what OxiDeck expects and sends, read from OxiDeck's code,
and at the end where the two [disagree](#disagreements-with-the-firmware-contract).

Code: `src-tauri/src/mavlink_link.rs` (back end), `ui/js/vehicle.js`
(STATUSTEXT and parameter names), `ui/js/app.js`.

## Link

| Item | OxiDeck |
|---|---|
| Protocol | MAVLink 2 out (`mavlink::write_v2_msg`); MAVLink 1 and 2 frames in. `common` dialect only: messages of other dialects are skipped. |
| Our ids | system 255 (`GCS_SYSTEM_ID`), component 190 |
| UDP | listens on `0.0.0.0:14550` by default (`DEFAULT_LISTEN`); sends only to the address the vehicle's own messages come from |
| Serial | 115 200 baud (irrelevant for USB CDC), DTR raised, 1 ms read timeout; reopened by name every second while no data arrives |
| GCS heartbeat | 2 Hz, `MAV_TYPE_GCS`, `MAV_AUTOPILOT_INVALID`, `MAV_STATE_ACTIVE` (a vehicle with `RC_NEED` 0 needs one within 3 s to arm, and lands after 3 s without one) |
| Vehicle | the sender of the first HEARTBEAT that is not `MAV_TYPE_GCS` and not `MAV_AUTOPILOT_INVALID`; from then on only that system id is accepted; commands target its `(system, component)` |

## Messages consumed

| Message | Fields used | Becomes |
|---|---|---|
| `HEARTBEAT` | `base_mode & SAFETY_ARMED`, `custom_mode`, `system_status == CRITICAL`, `mavtype`, `autopilot` | `armed`, `mode` (+ `reported.mode` when the number is known), `vehicle_critical`; vehicle identification; events on change |
| `ATTITUDE` | `roll`, `pitch`, `yaw`, `rollspeed`, `pitchspeed`, `yawspeed` | `roll_rad`, `pitch_rad`, `yaw_rad`, `rate_rps` |
| `LOCAL_POSITION_NED` | `x y z`, `vx vy vz` | `pos_ned_m`, `vel_ned_mps`, `reported.position` |
| `GLOBAL_POSITION_INT` | `lat`, `lon` (1e-7 deg; 0/0 or out of range = no fix), `relative_alt` (mm), `vx vy vz` (cm/s), `time_boot_ms` | only with a fix and no `LOCAL_POSITION_NED` in the last second: `pos_ned_m` (north/east from the session's first fix, equirectangular; down = -height), `vel_ned_mps`, `reported.position`. `time_boot_ms` going back (a restart) takes a new origin. Any fix also sets `lat_1e7`/`lon_1e7` and `reported.global` (the map), and the first fix of a session is the home (`home_lat_1e7`/`home_lon_1e7`, `reported.home`) while no `HOME_POSITION` came |
| `HOME_POSITION` | `latitude`, `longitude` (1e-7 deg) | optional: when sent, the map's home (`reported.home_from_vehicle`); Oxipilot does not send it today, so home is the first fix |
| `SYS_STATUS` | `voltage_battery` (mV, 65535 = none), `battery_remaining` (%, -1 = none), `onboard_control_sensors_present/enabled/health` | `battery_v` + `reported.battery`; `battery_pct` + `reported.battery_pct` only when not -1; the three sensor bit fields as `sensors.present` / `.enabled` / `.health`, `sensors_us` (arrival time) and `reported.sensors` (the title bar's sensor lamps), and for the [pre-flight checklist](#pre-flight-checklist) |
| `GPS_RAW_INT` | `satellites_visible` (255 = unknown → 0) | `gnss_sats`, `reported.gnss` |
| `RC_CHANNELS` | `chan1_raw`..`chan16_raw`, `chancount`, `rssi` (0..254, 255 unknown) | `rc_channels`, `rc_count`, `rc_lq_pct` (rssi × 100 / 254), `reported.rc`, `rc_ok` |
| `SERVO_OUTPUT_RAW` | `servo1_raw`..`servo8_raw` | `motor_out` (0 for an output the board does not drive): the Outputs page's live values and, without metadata, its count of the board's outputs. Outputs 9..16 are in the message's extension fields, which this build of the `mavlink` crate leaves out (feature `mav2-message-extensions` not enabled) |
| `STATUSTEXT` | `severity`, `text` | `status_text` (latest); every line in order as the `status-text` event (VEHICLE cards); an event-log line once per kind (see [STATUSTEXT](#statustext)) |
| `PARAM_VALUE` | `param_id`, `param_value`, `param_type`, `param_index`, `param_count` | the sender's (system, component) table, by index; `updates` count; `params_received` / `params_total` count the autopilot's table only. Component 157 is the OSD ([OSD settings](#osd-settings-component-157)) |
| `LOG_ENTRY` | `id`, `num_logs`, `size`, `time_utc` | the log list (ANALYZE → Logs on the vehicle); `num_logs` 0 = no logs |
| `LOG_DATA` | `id`, `ofs`, `count`, `data` | a downloaded log, kept by offset (90-byte pieces; repeats, other logs and misaligned pieces ignored) |
| `COMMAND_ACK` | `command`, `result` | resolves the oldest pending command with that id; `IN_PROGRESS` restarts its timeout. Within 1 s after an ACCEPTED save or bootloader reboot, a second answer for it is matched to the same ticket: a refusal is logged and handed to the UI |

Ignored from anyone: `COMMAND_LONG`, `COMMAND_INT`, `PARAM_SET`,
`PARAM_REQUEST_LIST`, `PARAM_REQUEST_READ`, `LOG_REQUEST_LIST`,
`LOG_REQUEST_DATA`, `LOG_REQUEST_END`, `LOG_ERASE` (only a GCS sends them).
STATUSTEXT, RC_CHANNELS, ATTITUDE and SYS_STATUS also feed the checklist.
Everything else is decoded, written to the `.tlog` and otherwise ignored.

## Messages sent

| Message | When |
|---|---|
| `HEARTBEAT` | 2 Hz while a peer (UDP), port (serial) or tunnel (Bluetooth; an urgent frame there) exists, whatever else is being sent |
| `PARAM_REQUEST_LIST` | When the vehicle is first seen, and again whenever 1.5 s pass without progress and no index is known to be missing; on *Reload* (`request_params`); after an accelerometer calibration |
| `PARAM_REQUEST_READ` | Up to 16 missing indices (by index, empty `param_id`) after 1.5 s without progress |
| `PARAM_SET` | `set_param`; `param_type` is the one the vehicle reported for that name (`REAL32` if unknown). To component 157: a drop, a checkbox or a selector on SETUP → Video / OSD (`osd_place`, `osd_set`), `param_type` from its table |
| `PARAM_REQUEST_LIST` / `PARAM_REQUEST_READ` to component 157 | when the Video / OSD page opens (`osd_request`) or on its *Reload*; then like the autopilot's list, but a silent component is asked 3 times only |
| `COMMAND_LONG` | The commands below |
| `LOG_REQUEST_LIST` | *List logs* (`start` 0, `end` 0xFFFF), and at the start of every download (same session, fresh sizes); again for the first missing run of ids after 500 ms without a new entry |
| `LOG_REQUEST_DATA` | The first run of chunks not received (`ofs` = chunk × 90, `count` up to the run's end); again after the run's last chunk arrives or 500 ms pass without progress; 20 requests in a row without progress fail the download |
| `LOG_REQUEST_END` | After every list, download, cancel or failure (not after a link loss), so the vehicle logs again |

## Flight modes (`custom_mode`)

Same numbers as the firmware contract (`mode_from_custom`,
`custom_from_mode`):

| Value | OxiDeck `FlightMode` | Label | Ribbon button |
|---|---|---|---|
| 0 | `Disarmed` | Disarmed | - (refused by OxiDeck if asked: disarming is the Disarm command) |
| 1 | `Manual` | Manual | - (mode slot only) |
| 2 | `Stabilize` | Stabilize | Stabilize |
| 3 | `AltHold` | Altitude hold | AltHold |
| 4 | `PositionHold` | Position hold | PosHold |
| 5 | `Mission` | Mission | - |
| 6 | `ReturnToLaunch` | Return | Return |
| 7 | `Land` | Land | Land |
| 8 | `SafetyOverride` | Safety override | - (refused by OxiDeck if asked) |

Any other number: `reported.mode` false, the UI shows no mode.

## Commands sent

All are `COMMAND_LONG` with `target_system` / `target_component` of the
vehicle; unlisted params are 0.

| OxiDeck command | MAVLink | Params | OxiDeck gates |
|---|---|---|---|
| `Arm` | `COMPONENT_ARM_DISARM` (400) | p1 1 | GCS log must be recording; parameter list complete |
| `Disarm` | `COMPONENT_ARM_DISARM` (400) | p1 0, p2 0 | none |
| `ForceDisarm` | `COMPONENT_ARM_DISARM` (400) | p1 0, p2 21196 (forced: the motors stop even in the air) | none; UI: offered only after a Disarm was DENIED, behind a `confirm()` |
| `SetMode(m)` | `DO_SET_MODE` (176) | p1 1 (custom mode enabled), p2 = custom mode | not `SafetyOverride`, not `Disarmed`; parameter list complete; UI: Land only while armed and linked |
| `Takeoff { height_m }` | `NAV_TAKEOFF` (22) | p7 the height above the ground the vehicle stands on, m (FLY's Take off sends the vehicle's `TKO_ALT_MAX`; never NaN, which today's firmware refuses) | a positive number; parameter list complete |
| `Land` | `NAV_LAND` (21) | none | none (never waits for the parameters) |
| `RebootToOxiBoot` | `PREFLIGHT_REBOOT_SHUTDOWN` (246) | p1 3: restart into OxiBoot and stay on USB DFU (ADR-0042; a board on an interim bootloader stays in that one, a board without a layout goes to the ROM loader) | none, never waits for the parameters (UI asks for confirmation) |
| `RebootToRomLoader` | `PREFLIGHT_REBOOT_SHUTDOWN` (246) | p1 97 (an Oxipilot value): the chip's ROM loader, for installing or recovering OxiBoot | none, never waits for the parameters (UI asks for confirmation, saying the ROM loader can overwrite OxiBoot) |
| `SaveParams` | `PREFLIGHT_STORAGE` (245) | p1 1 | parameter list complete; the bridge waits 400 ms after ACCEPTED for a second answer |
| `CalibrateGyro` | `PREFLIGHT_CALIBRATION` (241) | p1 1 | UI: linked and disarmed |
| `CalibrateAccel` | `PREFLIGHT_CALIBRATION` (241) | p5 1 | UI: linked and disarmed |
| `MotorTest` | `DO_MOTOR_TEST` (209) | p1 output (1-based), p2 0 (percent), p3 throttle %, p4 timeout s, p5 1, p6 2 (board order) | percent 0..100, timeout clamped 0.1..3 s; UI: propellers-off box |

Every command needs a known vehicle ("no vehicle HEARTBEAT yet"
otherwise). `RequestParams` and `SetParam` (non-`COMMAND_LONG`) have no
ACK. `SetParam` also waits for the complete parameter list.

ACK results → `AckOutcome`: `ACCEPTED` → Accepted; `TEMPORARILY_REJECTED`;
`DENIED` and `NOT_IN_CONTROL` → Denied; `FAILED`; `CANCELLED`;
`IN_PROGRESS` → keep waiting; anything else → Unsupported. No ACK in time
→ NoAnswer. Only Accepted counts as success in the UI.

## Parameters the UI reads

The parameter editor shows any parameter. These are the ones cards
interpret (a card is shown as "not reported" when its gate parameter is
missing):

| Card | Parameters (gate first) |
|---|---|
| Failsafe chain | `RC_TIMEOUT_T`, `FS_HOLD_T`, `RTL_CLIMB_VEL`, `RTL_RETURN_ALT`, `RTL_LOITER_T`, `FS_DESCENT_VEL`, `DISARM_IDLE_T` |
| Mission (Return leg) | `RTL_RETURN_ALT` |
| Ports | `SERn_ALLOW` (n 1..6, bits 1 MAVLink 2, 2 CRSF, 3 SBUS, 4 UBX, 5 SmartAudio, 6 Tramp), `SERn_FUNC` (-1 board default, 0 none, 1 telemetry, 2 RC, 3 GPS, 4 VTX) |
| Receiver | `RC_PROTO` (0 board default, 1 CRSF / ExpressLRS, 2 SBUS) |
| Switches and modes | `RC_ARM_CH`, `RC_MODE_CH`, `RC_RTL_CH`, `RC_KILL_CH` (0 none, 1..16), `RC_MAP_ROLL`, `RC_MAP_PITCH`, `RC_MAP_THR`, `RC_MAP_YAW` (1..16), `RC_MODE1`..`RC_MODE6` (1..6) |
| Rates | `ACRO_RATE`, `ACRO_EXPO`, `ACRO_YAW_RATE`, `ACRO_EXPO_Y` |
| Accelerometer | `ACC_OFF_X/Y/Z`, `ACC_SCALE_X/Y/Z` |
| Motors | `OUT1_FUNC` .. `OUT8_FUNC` (-1 the board file's motor order, 0 none, 1..8 position), `FRAME_TYPE` (0..5), `MOT_REV` (bit per output; digital ESC outputs only, no effect on brushed ones) |
| Tuning | `RATE_RP_P`, `RATE_RP_I`, `RATE_RP_D`, `RATE_Y_P`, `RATE_Y_I` (the rate loop, live writes), `GYRO_LPF_HZ`, `GYRO_DLPF_HZ` (cut-offs, disarmed only, from the next boot), `THR_HOVER` (hover thrust, 0.1..0.8, default 0.5: still at 0.5 means nothing was learned yet; the vehicle writes the learned value at disarm). The page has no value of its own for any of them |
| VTX | `VTX_POWER`, `VTX_PROTO` (0..2), `VTX_BAND` (0 leave, 1..5 A B E F R), `VTX_CHANNEL`, `VTX_FREQ` (0 = use band/channel), `VTX_LEVEL` (0 = by power), `VTX_LOW_DISARM`, `VTX_PIT` |

Expectations: the vehicle answers every `PARAM_SET` with a `PARAM_VALUE`
holding the value **in effect** (refused writes echo the old value); the
UI detects the answer by the growing `updates` count, not by the value.
`PARAM_VALUE.param_count` is the same in every message. Mode-slot pulse
bands (1230, 1360, 1490, 1620, 1750 µs) and the frame motor tables are
copies of the core's (`core-autopilot` `lib.rs`, `core_vehicle::Frame`).

## OSD settings (component 157)

Oxipilot ADR-0027. The analog OSD's settings are the parameters of
component 157 of the vehicle's system (`MAV_COMP_ID_OSD`): requests must
be addressed to 157 (a broadcast is answered by the autopilot only), the
answers come from 1/157, and 157 sends no HEARTBEAT (so it is never taken
for the vehicle). 18 parameters, all `INT32` C-cast into `param_value`:

| Index | Name | OxiDeck |
|---|---|---|
| 0 | `OSD_VIDEO` (0 auto: the camera's, PAL without one; 1 PAL; 2 NTSC) | Video selector |
| 1 | `OSD_FONT` (0 ASCII; 1 Betaflight horizon and crosshair glyphs) | Font selector |
| 2..16 | `OSD_*_POS` (name, pack and cell voltage, mode, armed, warnings, time, height, climb, throttle, RC link, GNSS, heading, horizon centre, crosshair centre) | one element each on the grid; label, sample and footprint from `osd::info` (a name it does not know: generic) |
| 17 | `OSD_STATUS` read-only (0 no OSD on this board, 1 starting / chip silent, 2 no camera, 3 PAL camera, 4 NTSC camera) | status line; 0: "No OSD on this vehicle", no grid |

Position: `shown * 1024 + row * 32 + column`, column 0..29, row 0..15
(PAL 30 x 16; on NTSC 30 x 13 a row past 12 is drawn on row 12). The
vehicle refuses anything else and answers every `PARAM_SET` with the value
in effect; changes are drawn within 100 ms. Saving is the autopilot's
`MAV_CMD_PREFLIGHT_STORAGE` (param1 1, to component 1): it stores both
tables, refused while armed. There is no reset-to-defaults command.

## STATUSTEXT

The event log takes any STATUSTEXT. The SETUP tab depends on these
prefixes and formats (checked against the oxipilot firmware sources named
in the last column):

| Kind | Text OxiDeck parses | Firmware source |
|---|---|---|
| `boot` | `Oxipilot ready, reset: <power-on\|pin\|software\|WATCHDOG\|BROWNOUT\|unknown>`; problems starting `no board image`, `board image `, `imu ` (`no board image in flash sector 11`, `board image has no imu sensor`, `imu bus could not be configured`, `imu driver not in this firmware`, `imu did not answer (WHO_AM_I)`, `board image has no crystal` (a warning), `board image app_offset mismatch`, `board image loop_hz unsupported`), each ending `; reset: <cause>` (B7a; older firmware: no cause) | `crates/firmware/src/main.rs` (`boot_text`, `status`) |
| `prearm` | `prearm: <reason>`, every 2 s while disarmed and an arm would be refused, none otherwise; `<reason>` as in `arm refused: <reason>` | `notices.rs` (`prearm_text`) |
| `firmware` | `firmware crc ok`, `FIRMWARE CRC MISMATCH: reflash`, `firmware not stamped (dev build)`, each followed by where it runs (ADR-0042 OB3): `; L1 slot A` (OxiBoot), `; slot A, interim`, `; at 0x<address>` | `main.rs` (`firmware_line`) |
| `params` | `params: ...` (`FAILED`, `corrupt` or `newer format in flash, not loaded` = bad: the firmware refuses to arm); every other turn `params: <n> stored values not applied` when there are any (ADR-0043), kept apart from the outcome | `params.rs` (`boot_status`) |
| `baro` | `baro <Pa> Pa ... C imu ... C err <n>`, `baro: ...` | `main.rs` |
| `loop` | `loop us last <n> max <n> overruns <n> imu err <n>` | `main.rs` |
| `est` | `est us imu ...` | `bench.rs` |
| `step` | `step max us baro <n> plain <n>` | `main.rs` |
| `ports` | `ports ...`, or a problem `port <n>: ...` | `ports.rs` |
| `vtx` | `vtx <saX.Y\|tramp> [<A-Z><n> ]<MHz>MHz <mW>mW L<i>/<n>[ pit] q <n> bad <n>`, `vtx: no answer, ...` | `vtx.rs` |
| `vtxlv` | `vtx levels <mW> <mW> ... mW` (or `vtx levels ?`) | `vtx.rs` |
| `refusal` | `arm refused: <reason>`, `refused: <reason>` | `notices.rs` |
| `gyrocal` | `gyro calibration done`, `gyro calibration failed: vehicle moved` | `notices.rs` |
| `accside` | `accel cal <k>/6: <side> done [<6 x/- flags>]`, flags in the order level, upside down, nose up, nose down, left, right | `notices.rs` |
| `acccal` | `accel calibration done: Save to keep it`, `accel calibration failed: nothing changed` | `notices.rs` |
| `hop` | `thrust hop: ...`, `TILT CUT-OFF: <deg> deg, motors stopped` (critical): the vehicle's own thrust hop and tilt cut-off; OxiDeck no longer starts a thrust hop and shows these as event-log lines only | `oxi_report` (`hop_started_text`, `hop_ended_text`, `tilt_cutoff_text`), sent by `notices.rs` and the SITL bridge |

Severity: 0..3 (emergency..error) is logged as `Failsafe`, the rest as
`Link`. A line of a kind already seen (kind = text without digits + an
error flag) is logged again only if that kind was not seen for 2 s
(severity ≤ 4, warning) or 20 s (otherwise); every sighting restarts the
window. The firmware rotates its status lines (the back end's comment says
every 14 s), so the 20 s window must stay above the rotation period.

## Pre-flight checklist

`src-tauri/src/preflight.rs` builds it; the VEHICLE Summary card and the
MCP tool `get_preflight_checklist` show it. The whole list is ready only
when every item is; an item is **unknown** when the vehicle does not
report it or the report is stale, and unknown never counts as ready.
Without a live link (2 s) every vehicle item is unknown, and what the
checklist knew is dropped when the link goes (the vehicle may come back
restarted). An `arm refused: <reason>` STATUSTEXT marks its item not
ready for 10 s (`REFUSAL_HOLD_US`), and the "vehicle's own checks" item
too; a reason without an item marks only the latter. A `prearm: <reason>`
line does the same with "the vehicle would refuse to arm: <reason>", and
the card shows the reason above the items (`Checklist::prearm`), until no
line came for 3 s (`PREARM_FRESH_US`, the firmware repeats it every 2 s) or
a SYS_STATUS reports the pre-arm bit healthy. The table that maps a reason
to its item is the one for refusals, plus `arm switch` (switches) and
`charging` (battery: `charging or on USB power: unplug`).

| Item | Reads | Ready when | Unknown when |
|---|---|---|---|
| Link | vehicle messages | one in the last 2 s | - (not ready otherwise) |
| GCS log | OxiDeck's recorder | recording | - |
| Parameters | PARAM_VALUE | the whole list arrived | - (not ready while loading) |
| Boot and reset cause | `boot` line, HEARTBEAT `CRITICAL` | `Oxipilot ready, reset: <cause>`, or `board image has no crystal; reset: <cause>` (a warning; the vehicle arms), without WATCHDOG / BROWNOUT, and not CRITICAL; any other `<problem>; reset: <cause>` is not ready | no fresh line; a boot line without the cause (older firmware) |
| Firmware integrity | `firmware` line | `firmware crc ok` or `not stamped (dev build)` (the reason adds where it runs, `L1 slot A`) | no fresh line |
| Parameter storage | `params:` line | not `FAILED` / `corrupt` / `newer format` (the reason adds `<n> stored values not applied` when that line is fresh) | no fresh line |
| Control loop load | `load 1s avg P% ... arm limit L%` | P < L | no fresh line, `avg -` |
| Accelerometer calibration | `ACC_OFF_*`, `ACC_SCALE_*` | not all at 0 / 1 | a parameter missing |
| RC receiver | RC_CHANNELS, else SYS_STATUS bit `RC_RECEIVER` | fresh (1 s), `chancount` > 0; without RC_CHANNELS (the radio tunnel sends none) the RC bit healthy (frames, or OxiDeck's `MANUAL_CONTROL`, within 500 ms) | no RC_CHANNELS, or stale, and no RC bit |
| Switches | `RC_MAP_*`, `RC_*_CH`, RC_CHANNELS, else the pre-arm bit | no two functions on one channel; kill switch below 1700 µs; arm switch below 1300 µs; return switch below 1700 µs; without fresh RC_CHANNELS: no clash and the pre-arm bit healthy (it covers the kill switch, not the arm switch's position) | a parameter missing; no fresh RC and no healthy pre-arm bit; a switch channel the receiver does not deliver |
| Throttle low | `RC_MAP_THR`, RC_CHANNELS, else the pre-arm bit | under 1050 µs (the core's `0.5 (stick + 1) < 0.05`); without fresh RC_CHANNELS the pre-arm bit healthy | no fresh RC and no healthy pre-arm bit |
| Level | ATTITUDE | tilt (from roll and pitch) at most 30 deg | no ATTITUDE, stale (1 s), NaN |
| Motor outputs | `FRAME_TYPE`, `OUT1..8_FUNC` (-1 resolved as the vehicle does) | each motor of the frame has exactly one output | a parameter missing |
| Estimator | SYS_STATUS bits `3D_GYRO` / `3D_ACCEL` (an unhealthy one is not ready), `MAV_SYS_STATUS_AHRS`, else the pre-arm bit | AHRS present, enabled, healthy; or the pre-arm bit healthy (the core's checks include it) | neither bit reported |
| Compliance | SYS_STATUS pre-arm bit; `BENCH PROFILE` line (reason only: "the bench profile is on (no Remote ID, motors capped at 50 %, arm timed to 60 s)"; also the thrust hop's bench-cap warning) | pre-arm bit healthy | otherwise |
| Battery | SYS_STATUS bit `MAV_SYS_STATUS_SENSOR_BATTERY`, voltage, remaining; `BAT_CELLS` | battery bit present, enabled, healthy (fresh, 3 s); the reason is the voltage, per cell when `BAT_CELLS` is 1..12 (`16.20 V (4S, 4.05 V/cell)`) | no SYS_STATUS; a voltage without the battery bit |
| Vehicle's own checks | SYS_STATUS bit `MAV_SYS_STATUS_PREARM_CHECK` | present, enabled, healthy | no SYS_STATUS or no pre-arm bit |

Freshness: rotating lines 45 s (`STATUS_LINE_FRESH_US`; the rotation is
20 s, 21 s with a syslink port, 40 / 42 s with the bench profile),
`prearm:` lines 3 s, RC_CHANNELS and ATTITUDE 1 s, SYS_STATUS 3 s.
Thresholds are copies of the core's (1700 / 1300 µs switches,
`THROTTLE_IDLE_MAX` 0.05, `ARM_TILT_MAX_RAD` 30 deg, `rc_channels_valid`,
`motor_outputs_valid` without the board's output count, which is not
reported). `FRAME_TYPE` is the live value; the vehicle uses the one it
booted with until it restarts.

**What the board firmware sends** since its pre-arm report (Oxipilot
B7a, `docs/book/src/reference/mavlink.md` "Board `SYS_STATUS` sensor
bits"): SYS_STATUS with the IMU, RC, AHRS, battery and pre-arm bits, the
`prearm:` line and the cause in every boot line, so every item is
decidable and the card can turn green (host-tested against a fake board
in `tests/preflight_and_logs.rs`; not yet seen against a real board).
Over the radio tunnel the vehicle sends no RC_CHANNELS: RC, switches and
throttle are then read from the SYS_STATUS bits. A firmware older than
B7a makes every item but estimator, compliance, battery and the vehicle's
own checks decidable, so the card is at best "NOT CONFIRMED". The SITL
sends no STATUSTEXT, RC_CHANNELS or sensor bits: against it the card
shows link, parameters, calibration, level and outputs, the rest unknown.

### What the vehicle was asked to send

The proposal, in the `common` dialect (no new messages); points 1 to 3
are what the board firmware now sends (B7a), point 4 is still open:

1. **SYS_STATUS at 1 Hz** (board and SITL) with
   `onboard_control_sensors_present` / `_enabled` / `_health`:
   - `MAV_SYS_STATUS_PREARM_CHECK` (0x10000000): present and enabled
     always; healthy while disarmed exactly when the core's
     `arm_reject_reason` is `None` (the MAVLink definition: always healthy
     when armed). This one bit makes estimator, compliance and the
     vehicle's own checks decidable.
   - `MAV_SYS_STATUS_AHRS` (0x200000): present and enabled; healthy when
     the attitude estimate is valid (`attitude_ok`).
   - `MAV_SYS_STATUS_SENSOR_BATTERY` (0x2000000): present and enabled while
     a pack is detected (the battery monitor's presence rule); healthy
     while the filtered voltage is above `BAT_WARN_V` per cell.
   - `voltage_battery` in mV (filtered; 65535 without a pack),
     `current_battery` -1, `battery_remaining` -1 unless estimated, and
     `load` = the 1 s average step load in per mille (the field the book
     says is empty today).
2. **The pre-arm reason without arming:** while the pre-arm bit is
   unhealthy, a rotating line `prearm: <reason>` in the same wording as
   `arm refused: <reason>` (OxiDeck would map it with the table it already
   uses for refusals).
3. **The reset cause in every boot line**, also with the "no crystal"
   warning (for example `board image has no crystal; reset: pin`).
4. **SITL:** the same SYS_STATUS and the STATUSTEXT rotation, and the log
   server, so both features can be tested without a board.

## Vehicle logs

`src-tauri/src/vehicle_logs.rs`, following Oxipilot's reference client
`tools/logget`: a list request, entries kept by id, a request again for
the first missing run of ids; a download lists again in the same session,
checks the chosen log is unchanged (same id and time, same size, or larger
for the last log, the running boot) and uses the size the vehicle reports
now; then asks for runs of missing 90-byte chunks until all are there,
writes the file and ends the session. Timeouts: 500 ms per wait, 20
requests in a row without progress (the `logget` defaults). Refused by
OxiDeck while the heartbeat says armed; the vehicle's `log download: not
while armed` STATUSTEXT and an armed heartbeat during a transfer stop it
with the same message. `LOG_ERASE` is not sent (Oxipilot does not
support it).

## Timeouts and rates

| What | Value | Where |
|---|---|---|
| Link counts as lost | 2 s without a vehicle message (`LINK_TIMEOUT_US`) | `mavlink_link.rs` |
| On link loss | parameter list dropped and read again; UI clears STATUSTEXT lines, pending and unsaved writes | `step`, `vehicle.js update` |
| GCS heartbeat | 0.5 s (`HEARTBEAT_PERIOD_US`) | `mavlink_link.rs` |
| Stop motors | a forced disarm every 100 ms (`STOP_REPEAT_US`) until accepted or disarmed, 2 s at most (`STOP_WINDOW_US`) | `mavlink_link.rs` |
| COMMAND_ACK wait | 1.5 s (`ACK_TIMEOUT_US`), restarted by `IN_PROGRESS` | `mavlink_link.rs` |
| Bridge gives up on a ticket | 4 s (`ANSWER_WAIT_MS`) | `bridge.js` |
| Second answer after an accepted save / bootloader reboot | matched for 1 s (`SECOND_ACK_WINDOW_US`); the bridge waits 400 ms (`SECOND_ANSWER_MS`) | `mavlink_link.rs`, `bridge.js` |
| `LOCAL_POSITION_NED` wins over `GLOBAL_POSITION_INT` | 1 s since the last one (`LOCAL_POSITION_WINS_US`) | `mavlink_link.rs` |
| Parameter retry | 1.5 s without progress (`PARAM_RETRY_US`), 16 indices per batch | `mavlink_link.rs` |
| Serial reopen | 1 s (`SERIAL_REOPEN_US`) while no data | `mavlink_link.rs` |
| Parameter echo (live write) | 2.5 s (`LIVE_WAIT_MS`), checked every 500 ms | `vehicle.js` |
| UI parameter poll | 500 ms | `app.js` |
| Motor test | repeated every 250 ms with a 0.5 s timeout; throttle 0 on release | `vehicle.js` |
| Gyro calibration result | 5 s | `vehicle.js` |
| Accelerometer calibration | no limit in OxiDeck: waits for the end line, link loss or arming | `vehicle.js` |
| Detect | 15 s, 300 µs movement | `vehicle.js` |
| Telemetry to the UI | ~30 Hz (`TICK`) | `lib.rs` |
| Checklist freshness | STATUSTEXT lines 45 s, `prearm:` line 3 s, RC_CHANNELS / ATTITUDE 1 s, SYS_STATUS 3 s, arm refusal held 10 s | `preflight.rs` |
| Checklist poll / log status poll | 500 ms / 250 ms | `vehicle.js` |
| Log request wait / retries | 500 ms per wait, 20 requests without progress | `vehicle_logs.rs` (`LogSettings`) |

## Disagreements with the firmware contract

Listed, not fixed. "Contract" is oxipilot
`docs/book/src/reference/mavlink.md` as of this writing. Resolved since
the last list: north/east from `GLOBAL_POSITION_INT`, the forced disarm
(param2 21196), the second ACK after save / bootloader reboot, mode 0
refused by OxiDeck; the contract now lists `GLOBAL_POSITION_INT` (SITL),
and the roadmap statements once listed here have been corrected.

1. **Messages OxiDeck decodes that no side sends:** `LOCAL_POSITION_NED`,
   `SYS_STATUS`, `GPS_RAW_INT`. Battery and satellites are therefore
   always "not reported"; the board sends no position at all (the SITL
   sends `GLOBAL_POSITION_INT`).
2. **`PREFLIGHT_REBOOT_SHUTDOWN` param1 1** (deliberate restart that clears
   the unexpected-reset arming block) is named by OxiDeck (disabled Reboot
   button tooltip, [roadmap.md](roadmap.md) "F15d"); the contract lists
   param1 3 (OxiBoot), 97 (ROM loader), 98 (bench USB replug test) and 99
   (bench watchdog test).
3. **Land (mode 7):** resolved with the firmware's "Audit 3" change
   (2026-11-16): Land works from any armed mode, is refused while
   disarmed (`refused: not armed`), and the COMMAND_ACK carries the
   core's answer. The ribbon Land button is enabled only while armed and
   linked. A firmware older than that change refuses Land.
4. **STATUSTEXT format:** the contract describes the rotating board lines
   in prose only; OxiDeck depends on exact prefixes and number layouts
   ([table above](#statustext)), which are defined only by the firmware
   source. Lines in the rotation OxiDeck does not parse: motor outputs /
   DShot frames, RC link counters and receiver name, the bench-profile
   warning, the core's `mode ... -> ...` lines (filed as `other`).
   OxiDeck also matches a `no SmartAudio answer` wording the firmware does
   not send.
5. **Not used by OxiDeck** although in the contract: `SET_MODE`,
   `MISSION_START`, `USER_1` (ESC beep), `USER_3` (the vehicle's thrust
   hop), `MANUAL_CONTROL` (virtual sticks), the mission protocol. Flying
   without RC uses `NAV_TAKEOFF` and `NAV_LAND`.
6. **Unknown parameter names get no answer** (contract). OxiDeck's live
   writes report "no answer" after 2.5 s; the Parameters page and
   *Save and reboot* send without waiting for an echo, so a write to an
   unknown name is not reported there.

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
| GCS heartbeat | 1 Hz, `MAV_TYPE_GCS`, `MAV_AUTOPILOT_INVALID`, `MAV_STATE_ACTIVE` |
| Vehicle | the sender of the first HEARTBEAT that is not `MAV_TYPE_GCS` and not `MAV_AUTOPILOT_INVALID`; from then on only that system id is accepted; commands target its `(system, component)` |

## Messages consumed

| Message | Fields used | Becomes |
|---|---|---|
| `HEARTBEAT` | `base_mode & SAFETY_ARMED`, `custom_mode`, `system_status == CRITICAL`, `mavtype`, `autopilot` | `armed`, `mode` (+ `reported.mode` when the number is known), `vehicle_critical`; vehicle identification; events on change |
| `ATTITUDE` | `roll`, `pitch`, `yaw`, `rollspeed`, `pitchspeed`, `yawspeed` | `roll_rad`, `pitch_rad`, `yaw_rad`, `rate_rps` |
| `LOCAL_POSITION_NED` | `x y z`, `vx vy vz` | `pos_ned_m`, `vel_ned_mps`, `reported.position` |
| `GLOBAL_POSITION_INT` | `relative_alt` (mm), `vx vy vz` (cm/s) | `pos_ned_m[2]` (down = -height), `vel_ned_mps`, `reported.position`; latitude/longitude are ignored |
| `SYS_STATUS` | `voltage_battery` (mV, 65535 = none), `battery_remaining` (%, -1 = none) | `battery_v` + `reported.battery`, `battery_pct` |
| `GPS_RAW_INT` | `satellites_visible` (255 = unknown → 0) | `gnss_sats`, `reported.gnss` |
| `RC_CHANNELS` | `chan1_raw`..`chan16_raw`, `chancount`, `rssi` (0..254, 255 unknown) | `rc_channels`, `rc_count`, `rc_lq_pct` (rssi × 100 / 254), `reported.rc`, `rc_ok` |
| `SERVO_OUTPUT_RAW` | `servo1_raw`..`servo8_raw` | `motor_out` (Motors card bars) |
| `STATUSTEXT` | `severity`, `text` | `status_text` (latest only); an event once per kind (see [STATUSTEXT](#statustext)) |
| `PARAM_VALUE` | `param_id`, `param_value`, `param_type`, `param_index`, `param_count` | parameter table by index; `updates` count; `params_received` / `params_total` |
| `COMMAND_ACK` | `command`, `result` | resolves the oldest pending command with that id; `IN_PROGRESS` restarts its timeout |

Ignored from anyone: `COMMAND_LONG`, `COMMAND_INT`, `PARAM_SET`,
`PARAM_REQUEST_LIST`, `PARAM_REQUEST_READ` (only a GCS sends them).
Everything else is decoded, written to the `.tlog` and otherwise ignored.

## Messages sent

| Message | When |
|---|---|
| `HEARTBEAT` | 1 Hz once a peer (UDP) or port (serial) exists |
| `PARAM_REQUEST_LIST` | When the vehicle is first seen, and again whenever 1.5 s pass without progress and no index is known to be missing; on *Reload* (`request_params`); after an accelerometer calibration |
| `PARAM_REQUEST_READ` | Up to 16 missing indices (by index, empty `param_id`) after 1.5 s without progress |
| `PARAM_SET` | `set_param`; `param_type` is the one the vehicle reported for that name (`REAL32` if unknown) |
| `COMMAND_LONG` | The commands below |

## Flight modes (`custom_mode`)

Same numbers as the firmware contract (`mode_from_custom`,
`custom_from_mode`):

| Value | OxiDeck `FlightMode` | Label | Ribbon button |
|---|---|---|---|
| 0 | `Disarmed` | Disarmed | - |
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
| `Disarm` | `COMPONENT_ARM_DISARM` (400) | p1 0 (p2 0: never forced) | none |
| `SetMode(m)` | `DO_SET_MODE` (176) | p1 1 (custom mode enabled), p2 = custom mode | not `SafetyOverride`; parameter list complete |
| `RebootToBootloader` | `PREFLIGHT_REBOOT_SHUTDOWN` (246) | p1 3 | none (UI asks for confirmation) |
| `SaveParams` | `PREFLIGHT_STORAGE` (245) | p1 1 | parameter list complete |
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
| Motors | `OUT1_FUNC` .. `OUT8_FUNC` (-1 board default, 0 none, 1..8 position), `FRAME_TYPE` (0..5), `MOT_REV` (bit per output) |
| VTX | `VTX_POWER`, `VTX_PROTO` (0..2), `VTX_BAND` (0 leave, 1..5 A B E F R), `VTX_CHANNEL`, `VTX_FREQ` (0 = use band/channel), `VTX_LEVEL` (0 = by power), `VTX_LOW_DISARM`, `VTX_PIT` |

Expectations: the vehicle answers every `PARAM_SET` with a `PARAM_VALUE`
holding the value **in effect** (refused writes echo the old value); the
UI detects the answer by the growing `updates` count, not by the value.
`PARAM_VALUE.param_count` is the same in every message. Mode-slot pulse
bands (1230, 1360, 1490, 1620, 1750 µs) and the frame motor tables are
copies of the core's (`core-autopilot` `lib.rs`, `core_vehicle::Frame`).

## STATUSTEXT

The event log takes any STATUSTEXT. The VEHICLE tab depends on these
prefixes and formats (checked against the oxipilot firmware sources named
in the last column):

| Kind | Text OxiDeck parses | Firmware source |
|---|---|---|
| `boot` | `Oxipilot ready, reset: <power-on\|pin\|software\|WATCHDOG\|BROWNOUT\|unknown>`; failures starting `no board image`, `board image `, `imu ` | `crates/firmware/src/main.rs` |
| `firmware` | `firmware crc ok`, `FIRMWARE CRC MISMATCH: reflash`, `firmware not stamped (dev build)` | `main.rs` |
| `params` | `params: ...` (`FAILED` or `corrupt` = bad) | `params.rs` |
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

Severity: 0..3 (emergency..error) is logged as `Failsafe`, the rest as
`Link`. A line of a kind already seen (kind = text without digits + an
error flag) is logged again only if that kind was not seen for 2 s
(severity ≤ 4, warning) or 20 s (otherwise); every sighting restarts the
window. The firmware rotates its status lines (the back end's comment says
every 14 s), so the 20 s window must stay above the rotation period.

## Timeouts and rates

| What | Value | Where |
|---|---|---|
| Link counts as lost | 2 s without a vehicle message (`LINK_TIMEOUT_US`) | `mavlink_link.rs` |
| On link loss | parameter list dropped and read again; UI clears STATUSTEXT lines, pending and unsaved writes | `step`, `vehicle.js update` |
| GCS heartbeat | 1 s (`HEARTBEAT_PERIOD_US`) | `mavlink_link.rs` |
| COMMAND_ACK wait | 1.5 s (`ACK_TIMEOUT_US`), restarted by `IN_PROGRESS` | `mavlink_link.rs` |
| Bridge gives up on a ticket | 4 s (`ANSWER_WAIT_MS`) | `bridge.js` |
| Parameter retry | 1.5 s without progress (`PARAM_RETRY_US`), 16 indices per batch | `mavlink_link.rs` |
| Serial reopen | 1 s (`SERIAL_REOPEN_US`) while no data | `mavlink_link.rs` |
| Parameter echo (live write) | 2.5 s (`LIVE_WAIT_MS`), checked every 500 ms | `vehicle.js` |
| UI parameter poll | 500 ms | `app.js` |
| Motor test | repeated every 250 ms with a 0.5 s timeout; throttle 0 on release | `vehicle.js` |
| Gyro calibration result | 5 s | `vehicle.js` |
| Accelerometer calibration | no limit in OxiDeck: waits for the end line, link loss or arming | `vehicle.js` |
| Detect | 15 s, 300 µs movement | `vehicle.js` |
| Telemetry to the UI | ~30 Hz (`TICK`) | `lib.rs` |

## Disagreements with the firmware contract

Listed, not fixed. "Contract" is oxipilot
`docs/book/src/reference/mavlink.md` as of this writing.

1. **`GLOBAL_POSITION_INT` is missing from the contract's message table**,
   yet the SITL sends it (10 Hz, `sim/runner/src/mavlink_link.rs`) and
   OxiDeck depends on it for height and velocity with the SITL.
2. **Messages OxiDeck decodes that no side sends:** `LOCAL_POSITION_NED`,
   `SYS_STATUS`, `GPS_RAW_INT`. Battery, satellites and north/east
   position are therefore always "not reported" (or, for north/east, see
   the next item).
3. **Position from `GLOBAL_POSITION_INT` sets only the down axis**, but
   `reported.position` becomes true, so the UI shows north/east 0 m, a
   home distance of 0 and a vertical-only trail as if they were data.
4. **Disarm in the air:** the firmware refuses an unforced disarm while
   flying and accepts param2 21196 as a forced emergency stop. OxiDeck
   always sends param2 0; it has no forced disarm.
5. **Second ACK after save / bootloader reboot:** the board may send a
   second `COMMAND_ACK` (DENIED) about 50 ms after ACCEPTED if the vehicle
   armed meanwhile. OxiDeck resolves the ticket on the first ACK and
   drops the second (no pending command matches), so that DENIED is never
   shown.
6. **`PREFLIGHT_REBOOT_SHUTDOWN` param1 1** (deliberate restart that clears
   the unexpected-reset arming block) is named by OxiDeck (disabled Reboot
   button tooltip, [roadmap.md](roadmap.md) "F15d"); the contract lists
   only param1 3 (bootloader) and 99 (bench watchdog test).
7. **`DO_SET_MODE` 0 and 8:** the board denies both. OxiDeck refuses 8
   itself but its `set_mode` command accepts `Disarmed` (0); no button
   sends it.
8. **STATUSTEXT format:** the contract describes the rotating board lines
   in prose only; OxiDeck depends on exact prefixes and number layouts
   ([table above](#statustext)), which are defined only by the firmware
   source. Lines in the rotation OxiDeck does not parse: motor outputs /
   DShot frames, RC link counters and receiver name, the bench-profile
   warning, the core's `mode ... -> ...` lines (filed as `other`).
   OxiDeck also matches a `no SmartAudio answer` wording the firmware does
   not send.
9. **Outdated statements in OxiDeck's [roadmap.md](roadmap.md):** "the
   firmware heartbeat sends `custom_mode` 0" (the contract: the mode from
   the core); "Parameters (48)" (the core has 64, the board 70 with
   `SERn_ALLOW`); "Calibration (accel, mag, level): no" and "DShot / motor
   test: no" (both are in the contract and wired in OxiDeck); "Battery:
   no SYS_STATUS" still holds.
10. **Not used by OxiDeck** although in the contract: `SET_MODE`,
    `MANUAL_CONTROL`, `NAV_TAKEOFF`, `NAV_LAND`, `MISSION_START`,
    `USER_1` (ESC beep), the mission protocol.
11. **Unknown parameter names get no answer** (contract). OxiDeck's live
    writes report "no answer" after 2.5 s; the Parameters page and
    *Save and reboot* send without waiting for an echo, so a write to an
    unknown name is not reported there.

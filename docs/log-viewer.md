<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
# The flight log viewer (LOG tab)

OxiDeck opens an Oxipilot `.oxl` flight log from a file and shows it: an
overview of the whole flight (modes, the armed part, events), chart groups
over a time window you zoom and pan, the values under the cursor and the
event list. Oxipilot roadmap E6. The log comes from the vehicle
(VEHICLE → Logs, or Oxipilot's `logget`), from a USB stream capture, or
from the SITL (`sim-runner --log`).

![The LOG tab with a SITL flight](screenshots/log-viewer.png)

*The page with the full SITL log of `tests/data/viewer_flight.toml`: the
back end's real answers for that file (summary and a whole-log window),
shown in a browser with a stubbed bridge (the app window itself was not
captured).*

| Part | File |
|---|---|
| Decoder: frames, schema check, records | `src-tauri/src/oxl.rs` |
| Model: series, events, mode spans, windows, cursor | `src-tauri/src/log_view.rs` |
| Tauri commands, the open dialog, `OXIDECK_OPEN_LOG` | `src-tauri/src/lib.rs` (`flight_log_*`, `LogViewer`) |
| Page | `ui/js/logview.js`, `#log-view` in `ui/index.html`, the LOG section of `ui/style.css` |
| Tests | `src-tauri/tests/flight_log.rs`, data in `src-tauri/tests/data/` |

## How the log is decoded

**Not with Oxipilot's code.** Oxipilot's own reader is its `oxi-log`
crate (GPL-3.0-or-later, the same owner and dual licence as OxiDeck), but
it pulls in the core crates (`core-types`, `core-vehicle`,
`core-autopilot`, `oxi-hal`) from the private `oxipilot` repository, which
OxiDeck's build and CI cannot reach, and it would make OxiDeck's build
follow the core's. OxiDeck's contract with the autopilot is the wire and
file formats, not code (README, "Licence"), so `oxl.rs` is a reader
written from the format as Oxipilot documents it (developer book, "Input-
complete log and replay", and the field order of the log schema). No
dependency was added; the licence gate is unchanged. The cost: a schema
change in Oxipilot needs a change here, and the version check below makes
sure a forgotten one shows as a refusal, not as wrong numbers.

**Frames.** `A5 4C | kind u8 | length u16 LE | payload | CRC-32 LE` (CRC
over kind, length and payload; IEEE, reflected). The reader walks the file
byte by byte to the next frame whose CRC matches, so a damaged page,
erased flash (`0xFF`) and the unit heads of a raw flash dump are skipped
and counted, never read as data. Kinds: `HEADER` 0, `STEP` 1, `OUTPUTS` 2,
`BLOCK` 3 (consecutive steps, times as varints, a mask instead of empty
lists), `NOTE` 4 (logger: inputs off, frames dropped).

**Schema versions.** The header payload starts with `OXIL` and the schema
version. `oxl::KNOWN_SCHEMAS` lists what this reader knows: **24 and 25**.
Any other version is refused before a single record is read, with the
version named: *log schema 26 is not supported (this OxiDeck reads schema
24 and 25); it is not shown rather than read wrongly; it is newer than
this OxiDeck reads: use an OxiDeck that knows it* (an older one points to
Oxipilot's `logdec` of the version that wrote it). 24 and 25
differ in one byte: schema 25 adds `gyro_clipped` after `temp_c` in every
IMU sample of a `STEP` record (a `BLOCK` does not carry it; logs from SITL
and the board's ring are mostly blocks).

| Situation | What the viewer does |
|---|---|
| No valid header anywhere | refuses: not an `.oxl` log, or its start is missing |
| Header of an unknown schema | refuses, naming the version |
| Header of a known schema that does not decode | refuses (`the log header does not decode: ...`) |
| Frames before the first header | counted, not read (no schema for them) |
| A second header of the same schema (a USB capture that restarted) | the log continues |
| A header of another schema later in the file | the log ends there, with a warning |
| A frame of a known kind whose payload does not fit the schema (an unknown enum tag, a count over its limit, bytes left over) | that frame is skipped whole and counted; never partly used |
| A frame of an unknown kind | skipped and counted |

Everything skipped is listed under *What was not read* in the left panel.

**Records the viewer uses.** From `OUTPUTS` (timed by the estimator's
`state.t`, like Oxipilot's `logdec`): attitude (Euler angles from the
quaternion, only while the estimator says the attitude is valid), body
rates and the rate loop's setpoint (`rate_sp_rps`), motor commands
(`motor_count` of them), demanded thrust, height above the ground
reference (`height_m`), altitude and vertical speed, the step time, the
flight mode, and the core's events. From the inputs (`STEP`, `BLOCK`): IMU
gyro (the first IMU id), battery voltage and current, RC channels 1-4,
the commands and parameter changes the core received, and the platform's
held / overloaded flags and gyro clipping as transitions. `NOTE` frames
become logger events. Everything else is read (to stay in step with the
schema) and dropped.

**Not in the log: an attitude setpoint.** The core does not log one (its
`Outputs` carry the rate setpoint, the attitude loop's output, but not
the angle it aimed for), so the rate groups show target against
measured and the attitude group shows the estimator's attitude alone.
The viewer does not rebuild the angle setpoint from the sticks, the mode
and the parameters the way `logdec --steps` does: that would copy the
core's setpoint logic into OxiDeck and could quietly disagree with it.
The later way is a replay: Oxipilot's `replay` re-runs the core on the
logged inputs, so the setpoint it computes is the core's own; showing
that in the viewer waits for such a replay output. No firmware change is
planned for it.

**Events.** Core events in words (`Arm refused: estimator not ready`,
`Mode AltHold -> Land`, `Battery critical: 3.05 V`, `Thrust hop ended:
link lost`, ...), a mode change from or to Disarmed as `Armed in X` /
`Disarmed (was X)`, commands (`Command from ground station: Arm`),
parameter changes, logger notes. Kinds (the event log's colours): Arming,
ModeChange, Failsafe, Rejected (pre-arm reasons and refused commands),
Warning, Info, Command, Param, Logger. Identical events less than 1 s
apart are merged into one line with a count (a saturated allocator raises
one every step); at most 5000 lines are kept.

## Large logs

The page never holds the samples. `FlightLog::from_bytes` decodes the file
once in the back end (off the UI thread, `spawn_blocking`) into one time
column per rate (outputs, IMU, battery, RC, step time) and value columns.
For a window the page asks `flight_log_window(ids, t0, t1, buckets)` with
`buckets` = the chart's width in pixels; each series comes back as the
smallest and the largest value of every pixel column in time order
(`log_view::reduce`), so a one-sample spike stays visible and the page
gets at most two points per pixel whatever the log's length. A window
with few samples comes back as it is. The cursor read-out asks
`flight_log_at(ids, t)`: each series' last sample at or before the cursor,
exactly. Only one window and one read-out request are in flight; newer
ones replace those waiting. The viewer reads files up to 512 MB
(`MAX_LOG_BYTES`).

## The page

| Area | What it shows |
|---|---|
| Ribbon | FILE: *Open* (native dialog, `.oxl`; starts in `Documents/OxiDeck/vehicle-logs`), *Close*. TIME WINDOW: *Whole log*, *Armed part* (first arm to last disarm, the window a log opens with), *Zoom in*, *Zoom out* |
| Left | The header and content (schema, length, start since boot, file size, `LOG_MODE`, loop rate, frame and mass, reset cause, bench profile, platform fault, steps, output records, events); *What was not read*; the CHARTS list (a check box per group with data; remembered in `localStorage` `oxideck.log.groups`) |
| Centre, top | The overview of the whole log: modes as coloured stretches (legend in the head), the armed part, event ticks (arming, modes, failsafes, refusals, warnings), the visible window as a box and the cursor. Drag to choose a window, click to centre it |
| Centre | A time axis, then one lane per chosen group on the shared window: y range from the data in view (motors always 0..1), setpoints dashed, dotted lines at arming, mode changes and failsafes, the armed part lightly shaded, the cursor |
| Right | CURSOR: mode, armed, time since boot and every shown series' value (a sample older than 1 s says so in its tooltip); EVENTS: filtered (*Arming, modes, failsafes, refusals* by default, *All*, *Commands and parameters*, *Warnings and information*); a click centres the window on the event and puts the cursor there; the event at or before the cursor is highlighted |

Mouse: wheel zooms around the pointer, drag pans, double click shows the
whole log, the cursor follows the pointer. Keys (with the LOG tab shown):
`+` / `-` zoom, arrows pan by a tenth, `Home` the whole log.

Chart groups, in order (`log_view::GROUPS`; only those with data are
offered): Attitude (deg), Roll / Pitch / Yaw rate (deg/s, measured and
setpoint), Raw gyro (deg/s), Motors (command), Thrust demand (N), Height
(m: above ground, and the estimator's altitude dashed), Vertical speed
(m/s), Battery voltage (V), Battery current (A, when measured), RC
channels 1-4 (us), Step time (us). Series ids are `<group>.<column>`.

VEHICLE → Logs offers *Open in LOG tab* after a download
(`flight_log_open_downloaded`, the path comes from the back end).

**Start-up and previews:** `OXIDECK_OPEN_LOG=<file.oxl>` opens a log when
the app starts (noted in the event log, or the refusal); `index.html#log`
opens the tab. In a plain browser the tab says the decoder needs the app.

## Commands

| Command | Args | Returns |
|---|---|---|
| `flight_log_open` | - | `Result<Option<Summary>, String>`: the "Open" dialog, then the decode; `null` when the dialog was closed |
| `flight_log_open_downloaded` | - | `Result<Summary, String>`: the last log VEHICLE → Logs saved |
| `flight_log_summary` | - | `Option<Summary>`: the open log (`null`: none) |
| `flight_log_window` | `ids: string[], t0, t1: f64, buckets: usize` | `Result<Vec<WindowSeries>, String>`: `{id, t[], v[], reduced}` (a NaN value is `null`) |
| `flight_log_at` | `ids: string[], t: f64` | `Result<Cursor, String>`: `{t, mode, armed, values: [{id, t, v}]}` |
| `flight_log_close` | - | - |

`Summary`: `file`, `bytes`, `header` (`schema`, `loop_rate_hz`,
`rng_seed`, `frame`, `mass_kg`, `max_thrust_n`, `bench_profile`,
`geofence`, `reset_cause`, `board_outputs`, `platform_fault`, `params`
as `[name, value]`), `log_mode`, `stats` (frame counts, `undecodable_frames`,
`before_header`, `skipped_bytes`, `steps`), `warnings`, `t0_us`,
`duration_s`, `groups`, `series` (`id`, `group`, `label`, `dashed`,
`samples`), `modes` (`t0`, `t1`, `mode`, `armed`), `events` (`t`, `t_end`,
`kind`, `text`, `count`), `events_total`. Times are seconds since the
log's first record.

## Adding a schema version

When Oxipilot raises its `SCHEMA_VERSION`:

1. Read the version's line in the book's schema history and the diff of
   Oxipilot's `crates/log/src/wire.rs` and `block.rs`.
2. Change the reader where the layout changed, keyed on the version (as
   `imu_full` does for `gyro_clipped`); a new event, reason, command or
   mode tag goes into its table or `match` in `oxl.rs`.
3. Add the version to `KNOWN_SCHEMAS`, a frame-by-frame test of the
   difference in `tests/flight_log.rs`, and, when it is the newest, a new
   real fixture (below).
4. Update this page.

**The fixture** `tests/data/viewer_flight_thin.oxl` is a real schema-25
SITL log of `tests/data/viewer_flight.toml` (a refused arm, arm, take-off,
hover, the battery failsafe's landing, disarm), thinned by copying whole
frames unchanged (the header, every 20th `BLOCK` and `OUTPUTS`, every
`OUTPUTS` with events, every `BLOCK` with commands, parameters or battery)
to 189 KB; `tests/data/schema24_thin.oxl` is a real schema-24 normal-mode
SITL log (blocks of ten steps) thinned the same way to 93 KB. The
expected values in the tests are what Oxipilot's `logdec`
reads from the same file. Any other log can be checked with
`OXIDECK_TEST_OXL=<file> bash derle.sh test --test flight_log -- --ignored --nocapture`
(prints what was read and the decode time; fails on frames that do not
match the schema).

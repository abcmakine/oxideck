<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
# The flight log viewer (ANALYZE → Flight log)

OxiDeck opens an Oxipilot `.oxl` flight log from a file and shows it: an
overview of the whole flight (modes, the armed part, events), chart groups
over a time window you zoom and pan, the values under the cursor and the
event list. Oxipilot roadmap E6. The log comes from the vehicle
(ANALYZE → Logs on the vehicle, or Oxipilot's `logget`), from a USB stream capture, or
from the SITL (`sim-runner --log`).

![The log viewer with a SITL flight (outdated: shows the old LOG tab, now ANALYZE → Flight log)](screenshots/log-viewer.png)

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
version. `oxl::LAYOUTS` holds one row per version this reader knows
(`oxl::KNOWN_SCHEMAS` is made from it): **24, 25, 26, 27, 28 and 29**.
Any other version is refused before a single record is read, with the
version named: *log schema 30 is not supported (this OxiDeck reads schema
24, 25, 26, 27, 28 and 29); it is not shown rather than read wrongly; it is newer than
this OxiDeck reads: use an OxiDeck that knows it* (an older one points to
Oxipilot's `logdec` of the version that wrote it). What differs:

| Schema | Change (Oxipilot's book, "Input-complete log and replay") | `Layout` field |
|---|---|---|
| 25 | `gyro_clipped u8` after `temp_c` in every IMU sample of a `STEP` record (a `BLOCK` item does not carry it) | `step_imu_gyro_clipped` |
| 26 | `accel_clipped u8` after `gyro_clipped` in a `STEP` IMU sample | `step_imu_accel_clipped` |
| 26 | a flags byte after `temp_c` in a `BLOCK` IMU item: bit 0 `gyro_clipped`, bit 1 `accel_clipped`, other bits zero (an item with another bit set is refused) | `block_imu_flags` |
| 26 | events `ArmedWithoutPosition` (34, *Armed without a position: horizontal fence and Return off*) and `HomeSetInAir` (35, *Home set in the air, not at the take-off point*), both warnings; reject reason `NoPosition` (28, *no position (ARM_POS_REQ 0)*). Older schemas refuse these tags (the frame is undecodable, never misnamed) | `last_event`, `last_reason` |
| 26 | `ARM_POS_REQ` at the end of the header's parameter table | none: the table is read by name |
| 27 | events `GeofenceEscalated` (36: zone, then whether the descent is level; *Geofence escalated (zone 0): forced landing*) and `ReturnStalled` (37: whether the climb stalled; *Return stalled (no progress toward home): landing here*), both failsafe events. Nothing else changes | `last_event` |
| 28 | the header ends with `board_functions: [u16; 16]` (the board file's default function of each output, ADR-0048 AO2, Oxipilot DL340) in place of `board_positions: [u8; 8]`; `OUT1_FUNC`..`OUT16_FUNC` in the parameter table. Nothing else changes | `header_board_functions` |
| 29 | the crash guards (Oxipilot DL355): events `RunawayTakeoff` (38: the axis, 0 roll, 1 pitch, 2 yaw; *Runaway take-off (roll): disarmed*, failsafe), `NoTakeoff` (39, *No take-off after arming: disarmed*, information), `Impact` (40: `jerk_gps u16`, then whether it disarmed; *Impact (300 g/s): landed*, warning) and `UpsideDown` (41, *Upside down: disarmed*, warning); `CRASH_AIR` and `CRASH_GND` in the parameter table. Nothing else changes | `last_event` |

A flag a record does not carry is unknown, not "not clipped": schema-25
`BLOCK` items have no gyro flag, so such a log shows no clipping series.

**Live link.** The vehicle does not send these as codes: Oxipilot's
firmware turns the two events into STATUSTEXT warnings (*no position:
horizontal fence and Return off*, *home set in the air, not the take-off
point*) and the refusal into its `prearm:` line (*no position (ARM_POS_REQ
0)*), and OxiDeck shows STATUSTEXT as text without a code table. The
pre-arm checklist files that refusal under *Vehicle's own arming checks*
(it has no position item).

| Situation | What the viewer does |
|---|---|
| No valid header anywhere | refuses: not an `.oxl` log, or its start is missing |
| Header of an unknown schema | refuses, naming the version |
| Header of a known schema that does not decode | refuses (`the log header does not decode: ...`) |
| Frames before the first header | counted, not read (no schema for them) |
| A second header (a capture across a processor reset, or a USB capture that restarted) | a new **segment** with its own header (below) |
| A later header of a known schema other than the first | a segment read in its own schema |
| A later header of an unknown schema, or one that does not decode | not guessed: its frames up to the next readable header are counted as unread, with a warning |
| A frame of a known kind whose payload does not fit the schema (an unknown enum tag, a count over its limit, bytes left over) | that frame is skipped whole and counted; never partly used |
| A frame of an unknown kind | skipped and counted |

Everything skipped is listed under *What was not read* in the left panel,
and placed in time (below).

**Segments (a log across a reset).** Every header starts a segment
(`log_view::Segment`: its header with reset cause, schema and start-up
parameters, the parameters that differ from the previous segment, its
steps, where it lies on the viewer's axis). How a segment follows the one
before it is read from its first record's time:

| First record's time | Meaning | On the time axis |
|---|---|---|
| lower than or equal to the previous segment's last | the clock started again: **a processor reset** | laid out 1 s (`RESET_GAP_S`) after the previous segment, never on top of it; the real time without a log is not known and the gap says so. A `Reset` event (*Processor reset (watchdog): log segment 2, times since this boot*) and a red line on the overview and in every chart |
| higher | the clock went on: a capture that restarted | on the same axis as the previous segment; a logger event and a gap for the stretch with nothing logged |

Mode spans end at their segment's end; the cursor names the segment and
gives the time since that segment's boot; the left panel lists the
segments (cause, start and end, schema, steps, changed parameters) and
shows the first segment's header in full.

**Gaps.** `log_view::Gap` places in time what is missing, as grey bands on
the overview and in the charts: `reset` (between segments), `damaged`
(bytes outside valid frames and frames that did not decode, between the
records before and after them), `dropped` (the logger's *frames lost*
note) and `time` (records further apart than 3 times their median
interval, as Oxipilot's `logdec --summary` counts gaps). The chart lines
break at all of them: `flight_log_window` puts a `null` point between the
two samples on either side of a break (each series also breaks where its
own interval jumps past 3 medians), so a chart never draws a line across
missing data. A thinned log whose interval is regular has no time gaps.

**Records the viewer uses.** From `OUTPUTS` (timed by the estimator's
`state.t`, like Oxipilot's `logdec`): attitude (Euler angles from the
quaternion, only while the estimator says the attitude is valid), body
rates and the rate loop's setpoint (`rate_sp_rps`), motor commands
(`motor_count` of them), demanded thrust, height above the ground
reference (`height_m`), altitude and vertical speed, the step time, the
flight mode, and the core's events. From the inputs (`STEP`, `BLOCK`): IMU
gyro (the first IMU id), battery voltage and current, RC channels 1-4,
the commands and parameter changes the core received, and the platform's
held / overloaded flags and gyro and accelerometer clipping as
transitions (and as the IMU clipping chart). `NOTE` frames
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
| Left | The header and content (schema, length, segments, gaps by kind, start since boot, file size, `LOG_MODE`, loop rate, frame and mass, reset cause, bench profile, platform fault, steps, output records, events; with several segments, the first segment's); SEGMENTS (with more than one: each one's cause, span, schema, steps and changed parameters); *What was not read*; the CHARTS list (a check box per group with data; remembered in `localStorage` `oxideck.log.groups`) |
| Centre, top | The overview of the whole log: modes as coloured stretches (legend in the head), the armed part, event ticks (arming, modes, failsafes, refusals, warnings), resets as red lines, gaps as grey bands, the visible window as a box and the cursor. Drag to choose a window, click to centre it |
| Centre | A time axis, then one lane per chosen group on the shared window: y range from the data in view (motors always 0..1), setpoints dashed, dotted lines at arming, mode changes and failsafes, a solid red line at a reset, gaps as grey bands with the lines broken there, the armed part lightly shaded, the cursor |
| Right | CURSOR: mode, armed, segment (with several), time since that segment's boot and every shown series' value (a sample older than 1 s says so in its tooltip); EVENTS: filtered (*Arming, modes, failsafes, refusals* by default, resets included, *All*, *Commands and parameters*, *Warnings and information*); a click centres the window on the event and puts the cursor there; the event at or before the cursor is highlighted |

Mouse: wheel zooms around the pointer, drag pans, double click shows the
whole log, the cursor follows the pointer. Keys (with the log viewer shown):
`+` / `-` zoom, arrows pan by a tenth, `Home` the whole log.

Chart groups, in order (`log_view::GROUPS`; only those with data are
offered): Attitude (deg), Roll / Pitch / Yaw rate (deg/s, measured and
setpoint), Raw gyro (deg/s), IMU clipping (flag: gyro and accelerometer
full scale, only where the log carries the flags), Motors (command), Thrust demand (N), Height
(m: above ground, and the estimator's altitude dashed), Vertical speed
(m/s), Battery voltage (V), Battery current (A, when measured), RC
channels 1-4 (us), Step time (us). Series ids are `<group>.<column>`.

ANALYZE → Logs on the vehicle offers *Open in the viewer* after a download
(`flight_log_open_downloaded`, the path comes from the back end).

**Start-up and previews:** `OXIDECK_OPEN_LOG=<file.oxl>` opens a log when
the app starts (noted in the event log, or the refusal); `index.html#log`
opens the tab. In a plain browser the tab says the decoder needs the app.

## Commands

| Command | Args | Returns |
|---|---|---|
| `flight_log_open` | - | `Result<Option<Summary>, String>`: the "Open" dialog, then the decode; `null` when the dialog was closed |
| `flight_log_open_downloaded` | - | `Result<Summary, String>`: the last log ANALYZE → Logs on the vehicle saved |
| `flight_log_summary` | - | `Option<Summary>`: the open log (`null`: none) |
| `flight_log_window` | `ids: string[], t0, t1: f64, buckets: usize` | `Result<Vec<WindowSeries>, String>`: `{id, t[], v[], reduced}` (a NaN value is `null`) |
| `flight_log_at` | `ids: string[], t: f64` | `Result<Cursor, String>`: `{t, mode, armed, segment, since_boot_s, values: [{id, t, v}]}` |
| `flight_log_close` | - | - |

`Summary`: `file`, `bytes`, `header` (the first segment's: `schema`, `loop_rate_hz`,
`rng_seed`, `frame`, `mass_kg`, `max_thrust_n`, `bench_profile`,
`geofence`, `reset_cause`, `board_outputs`, `platform_fault`, `params`
as `[name, value]`), `log_mode`, `stats` (frame counts, `undecodable_frames`,
`before_header`, `unread_frames`, `segments`, `skipped_bytes`, `steps`),
`warnings`, `t0_us`, `duration_s`, `segments` (`header`, `restart`:
`first` / `reset` / `continued`, `t0`, `t1`, `boot_us`, `steps`,
`params_changed` as `[name, before, now]`), `gaps` (`t0`, `t1`, `kind`:
`reset` / `damaged` / `dropped` / `time`, `text`; at most 2000),
`gaps_total`, `groups`, `series` (`id`, `group`, `label`, `dashed`,
`samples`), `modes` (`t0`, `t1`, `mode`, `armed`), `events` (`t`, `t_end`,
`kind`, including `Reset`, `text`, `count`), `events_total`. Times are
seconds on the viewer's axis: since the log's first record, segments one
after the other.

## Adding a schema version

When Oxipilot raises its `SCHEMA_VERSION`:

1. Read the version's line in the book's schema history and the diff of
   Oxipilot's `crates/log/src/wire.rs` and `block.rs`.
2. Add a field to `oxl::Layout` named after what changed (as
   `step_imu_gyro_clipped` for schema 25), a row to `oxl::LAYOUTS` for the
   new version with every field set, and the read keyed on that field
   (as `imu_full` reads `gyro_clipped`), never on a version number; a new
   event, reason, command or mode tag goes into its table or `match` in
   `oxl.rs`. `KNOWN_SCHEMAS`, the refusal text and the per-segment schema
   follow from the row.
3. Add a frame-by-frame test of the difference in `tests/flight_log.rs`
   (extend the `step` builder there), update
   `every_known_schema_has_a_layout_row`, and, when it is the newest, a new
   real fixture (below).
4. Update this page.

**The fixture** `tests/data/viewer_flight_thin.oxl` is a real schema-25
SITL log of `tests/data/viewer_flight.toml` (a refused arm, arm, take-off,
hover, the battery failsafe's landing, disarm), thinned by copying whole
frames unchanged (the header, every 20th `BLOCK` and `OUTPUTS`, every
`OUTPUTS` with events, every `BLOCK` with commands, parameters or battery)
to 189 KB; `tests/data/viewer_flight_v26_thin.oxl` is the same scenario
written by Oxipilot e8ac74c (schema 26, `sim-runner --scenario ...
--log`), thinned the same way to 189 KB (it holds a real event 34: SITL
arms without a GNSS position); `tests/data/schema24_thin.oxl` is a real schema-24 normal-mode
SITL log (blocks of ten steps) thinned the same way to 93 KB. The
expected values in the tests are what Oxipilot's `logdec`
reads from the same file. The segment and gap tests build their files
from the same fixture by whole frames: the fixture followed by itself
with the header's reset cause and `THR_HOVER` changed (a log across a
watchdog reset), and the fixture with a run of frames left out (a dropped
stretch). Any other log can be checked with
`OXIDECK_TEST_OXL=<file> bash derle.sh test --test flight_log -- --ignored --nocapture`
(prints what was read and the decode time; fails on frames that do not
match the schema).

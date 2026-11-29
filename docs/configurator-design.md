<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
# Configurator-style SETUP: design

Status: **approved by the owner** (2026-11-29), with the decisions in
section 7. Implementation follows the phases in section 6, one PR each. Mockups: [`mockups/`](mockups/index.html).

Goal: a beginner who has used a hobby flight-controller configurator finds
OxiDeck familiar. That means a rich page menu on the left, one task per
page, live readouts, and the connect button and sensor status always in
view. OxiDeck keeps its own look, its own names and the rules in
[ui-mil-std-1472.md](ui-mil-std-1472.md) (FAA AC 25-11B where 1472H is
silent).

**Clean room.** Only the generic pattern is used: sidebar navigation, a
page per setup task, wizards and live gauges. No source, icon, image,
colour, page name or visual look was taken from Betaflight or INAV
Configurator, and none of their source was read. Page names are OxiDeck's
own (table in section 2). Colours and type come from OxiDeck's
`ui/style.css` tokens.

## 1. Information architecture

### 1.1 Top level (unchanged tabs)

| Tab | Role | Change |
|---|---|---|
| **SETUP** | the configurator: left page menu, one page per task | rebuilt as described below |
| **PLAN** | ground-station function: the mission plan | unchanged |
| **FLY** | ground-station function: fly and watch | unchanged; still the start view when no vehicle is connected |
| **ANALYZE** | ground-station function: logs | unchanged |
| **SETTINGS** | the application itself | gains "Start view on connect" |

FLY, PLAN and ANALYZE stay as they are. The configurator lives entirely in
SETUP, so the ground-station functions keep their place (1472H 5.1.2.2.1.5:
recurring groups stay in the same place).

### 1.2 Always visible: the link strip

The link strip is new and sits in the title bar, between the tabs and the
alert area, on every tab:

`● USB COM5 · 57 Hz  [Disconnect]   GYRO ✓  ACC ✓  MAG –  BARO ✓  GNSS –  RC ✓  BATT !   DISARMED`

- **Connect / Disconnect** moves here from the FLY ribbon. The source
  popup goes with it.
- **Sensor lamps** come from the `SYS_STATUS` present, enabled and health
  bits (B7a). Each lamp uses three codes: a word, a mark and a frame
  (1472H 5.1.3.1.16):
  - `✓` on a solid frame: present and healthy;
  - `!` on amber: present but not healthy (or not enabled); red is kept
    for warnings that need action now;
  - `–` on a dashed frame: not present;
  - `?` on a dim dashed frame: no `SYS_STATUS` in the last 3 s (or none
    yet: one lamp "SENSORS ?").
- **Disconnect** while the vehicle is (or was last seen) armed asks first.
- **Arm state** is the same word as in the status bar (5.7.19.4: duplicated).

### 1.3 What opens when a vehicle connects

| Vehicle state on connect | Opens | Why |
|---|---|---|
| Setup flow not finished for this vehicle | **SETUP → Setup flow**, at the first step not yet done (from P5; until then the next row applies) | beginners start with setup |
| Setup flow finished, checklist NOT READY | **SETUP → Overview** | it shows what blocks arming |
| Setup flow finished, checklist READY | stays on the current tab | does not take the view from a pilot |
| Armed (or last seen armed) | never switches | a tab change in flight would surprise (5.12.3.4.12.1) |

SETTINGS → "Start view on connect" offers three choices: Automatic (the
table above, the default), SETUP, and Stay. When the Setup flow opens by
itself it offers "Do not show again" for this vehicle; that choice is
remembered and turns the automatic opening off for it (owner's decision 1;
SETTINGS can turn it back on). The "finished" state is kept
per vehicle in `localStorage`, keyed by the board identity: the board image
name and the firmware stamp today, the `AUTOPILOT_VERSION` UID once it
exists (gap F-2).

### 1.4 SETUP layout

```
┌ title bar: OxiDeck │ SETUP PLAN FLY ANALYZE SETTINGS │ link strip │ alerts ┐
├ ribbon: FIRMWARE · PARAMETERS (Save, Reload) · VEHICLE (Reboot) · SETUP FLOW ┤
├ page menu (grouped) ┬ page head: title, one-line purpose, chip (data source) ┤
│ START               │ cards (live readouts, fields)                          │
│ HARDWARE            │                                                        │
│ CONTROL             │ card bar: Save (n) / Revert, per card (as today)       │
│ TUNE / VIDEO / ADV. │                                                        │
├ status bar (unchanged) ─────────────────────────────────────────────────────┤
```

Each menu entry carries a mark: `✓` done, `!` needs attention (amber),
`(later)` disabled. The mark is a word or symbol, never colour alone.

## 2. Page list

Names are OxiDeck's own. Where the old SETUP entry differs, it is in
brackets.

| Group | Page | Shows / does | Mockup |
|---|---|---|---|
| START | **Overview** [Summary] | 3D attitude, sensor tiles, pre-flight checklist, board and firmware, setup-flow progress | [overview](mockups/overview.html) |
| START | **Setup flow** (new) | guided steps: board, frame, motor order and direction, radio, flight modes, calibrations, failsafe, review | [setup-flow](mockups/setup-flow.html) |
| HARDWARE | **Firmware update** (new) | one-button update through OxiBoot DFU, with the image identity check | [firmware](mockups/firmware.html) |
| HARDWARE | **Frame and outputs** [Actuators] | frame select, output map, reversal (today's card, without the motor test) | (today's card) |
| HARDWARE | **Motor check** (new, split from Actuators) | propellers-off acknowledgement, per-motor level, hold to run, live outputs | [motor-check](mockups/motor-check.html) |
| HARDWARE | **Sensors and calibration** [Sensors] | live graphs; gyro, accelerometer and compass calibration; board alignment | [sensors](mockups/sensors.html) |
| HARDWARE | **Serial ports** [Ports] | port roles (today's card) | (today's card) |
| HARDWARE | **Battery** [Power] | later: needs current and capacity parameters (gap F-8) | (later) |
| CONTROL | **Radio** | receiver protocol, 16 live channel bars, stick view, stick mapping with Detect | [radio](mockups/radio.html) |
| CONTROL | **Flight modes** | switches and mode slots (today's card) | (today's card) |
| CONTROL | **Safety** | failsafe chain, crash guards (`CRASH_AIR`, `CRASH_GND`), launch and airmode (`LAUNCH_CTL`, `AIRMODE`) | [safety](mockups/safety.html) |
| TUNE | **Frame presets** (new) | presets by frame size; a diff before anything is applied | [presets](mockups/presets.html) |
| TUNE | **Tuning** | gains, rates and expo (moved from Radio), the hint table | (today's card) |
| VIDEO | **VTX** | today's card | (today's card) |
| VIDEO | **OSD layout** [Video / OSD] | the drag editor, an element palette and a video-standard preview | [osd-layout](mockups/osd-layout.html) |
| ADVANCED | **Parameters** | the full list (today's) | (today's card) |
| ADVANCED | **Terminal** (new) | typed commands; parameter dump, diff and restore | [terminal](mockups/terminal.html) |

`AIRMODE` and `LAUNCH_CTL` go on Safety, not Tuning, because they decide
whether motors spin on the ground when a stick moves. The book warns:
"keep clear of the propellers".

## 3. Pages in detail

"Have" means the firmware provides it today (book state 2026-11-29). A gap
`F-n` refers to section 4.

### 3.1 Overview

- **3D attitude:** a quad model turned by roll, pitch and yaw, with the
  three values in digits. *Zero yaw* sets the view only, never the vehicle.
  The props on the model show the expected spin from the frame.
- **Sensor tiles:** gyro, accelerometer, compass, baro, GNSS, receiver and
  battery, each with its present and healthy state and one value.
- **Pre-flight checklist:** today's card, condensed, with *Open* for the
  full card.
- **Board and firmware**, and **setup-flow progress** (n of 8, with
  *Continue*).

| Needs | Have? |
|---|---|
| `ATTITUDE` (~25 Hz) | have |
| `SYS_STATUS` sensor bits | have |
| `GPS_RAW_INT`, `RC_CHANNELS` | have |
| STATUSTEXT boot and firmware lines | have |
| Version, board and UID | **gap F-2** (`AUTOPILOT_VERSION`) |

### 3.2 Setup flow (wizard)

The steps run in this order. Each one reuses an existing card renderer, so
nothing is drawn twice.

| # | Step | Content | Writes | Needs (have?) |
|---|---|---|---|---|
| 1 | Board | board identity, firmware stamp, board image name; "Update firmware" link if older than the bundled one | none | STATUSTEXT (have); version (F-2) |
| 2 | Frame | frame pictures from `mixer_v1` or OxiDeck's `FRAMES` | `FRAME_TYPE` (reboot) | `COMPONENT_METADATA` (have), files by hand (F-3) |
| 3 | Motor order and direction | each motor spun alone, held; "Which position spun?" (click the picture) and "Which way?" (as shown / opposite); results staged | `OUTn_FUNC`, `MOT_REV` (reboot) | `DO_MOTOR_TEST` one output (have) |
| 4 | Radio | protocol, channels moving, Detect for the four sticks | `RC_PROTO`, `RC_MAP_*` | `RC_CHANNELS` (have) |
| 5 | Flight modes | arm switch, mode switch, slots, kill | `RC_ARM_CH`, `RC_MODE_CH`, `RC_MODE1..6`, `RC_KILL_CH` | have |
| 6 | Calibrations | gyro, accelerometer (6 sides), compass if present, level | `ACC_*`, `MAG_*`, `BRD_*` | have (STATUSTEXT contract) |
| 7 | Failsafe | RC loss action, timeouts, Return height, battery thresholds, crash guards (recommended values shown) | `RC_TIMEOUT_T`, `FS_*`, `RTL_*`, `BAT_*`, `CRASH_*` | have |
| 8 | Review | every staged change and its result; *Save and reboot* | `PREFLIGHT_STORAGE` | have |

**Rules:**

- *Next* is disabled until the step is done, with the reason written beside
  it (5.1.3.11.4.5).
- *Skip* marks the step `!` in the menu.
- *Back* never loses staged values.
- Leaving the flow with staged values asks Stay, Discard or Save, as the
  cards do today (5.16.4.2 a).
- The vehicle must be disarmed. The flow is refused while it is armed:
  "Disarm first" (5.7.19.5.4.1).

### 3.3 Radio

- **Live channel bars:** 16 horizontal bars, 1000 to 2000 µs.
  - Each bar carries the channel number, the function mapped to it (Roll,
    Pitch, Throttle, Yaw, ARM, MODE, AUX n), its µs value in digits and
    its switch position (low, mid, high).
  - Ticks at 1000, 1500 and 2000. The marks at 1300 and 1700 are the
    switch thresholds.
- **Stick view:** two square gimbals with a dot each, from the mapped
  channels.
- **Link:** protocol, channel count and link quality in %. "No frames" is
  shown in red with the word.
- **Cards:** Receiver (today's) and stick mapping with *Detect* (today's).

| Needs | Have? |
|---|---|
| `RC_CHANNELS` (~8 Hz, `rssi` as link quality) | have |
| `RC_MAP_*`, `RC_*_CH`, `RC_PROTO` | have |
| An RC failsafe flag per frame | gap F-9 (today only "frames within 500 ms") |

### 3.4 Motor check

| Element | Behaviour |
|---|---|
| **Propellers-off acknowledgement** | The page stays locked until it is ticked. The first tick in a session opens the "PROPELLERS OFF?" dialog: the confirm button is set apart and Enter never confirms (today's rule). Leaving the page, arming or losing the link clears it. |
| **Test limit** | 8, 15 or 25 % (today's `#m-cap`). Every slider is clamped to it. |
| **Per-motor slider** (M1..Mn) | Vertical, 0 to the limit, step 1 %, up means more (5.1.2.3.2). A slider only *sets* the level and never runs a motor by itself. |
| **HOLD TO RUN Mn** | Under each slider. While it is held, `DO_MOTOR_TEST` (output, %, 0.5 s) repeats every 250 ms. Release, pointer leave, window blur, Escape, Space, arming or link loss sends 0 % (5.7.19.2.1). Only one button can be held at a time. |
| **Live output** | A bar per output from `SERVO_OUTPUT_RAW` (µs) and the rpm from `ESC_STATUS` when bidirectional DShot runs. |
| **Direction** | After a run: "Spin as shown / Opposite", which stages `MOT_REV`. |
| **STOP** | A permanent button, always enabled while the page is unlocked. It sends 0 % to every output. |
| **All motors** | Disabled, with the reason: "the vehicle tests one output at a time" (gap F-5). |

| Needs | Have? |
|---|---|
| `DO_MOTOR_TEST` (209), one output while disarmed, 3 s at most | have |
| `SERVO_OUTPUT_RAW` | have |
| `ESC_STATUS` | code only, not run on a board |
| Several outputs at once (MAVLink param5 motor count) | gap F-5 |

### 3.5 Sensors and calibration

- **Live graphs** (10 s window, pause, autoscale off by default): gyro x, y
  and z in deg/s; accelerometer x, y and z in m/s²; compass in mG; baro
  altitude in m.
- **Calibration:**
  - Gyro: as today.
  - Accelerometer: 6 sides, as today.
  - Compass: the STATUSTEXT contract, an octant map of 8 boxes and the
    120 s countdown.
  - Board alignment: as today.

| Needs | Have? |
|---|---|
| Gyro rates (`ATTITUDE` roll, pitch and yaw speed) | have |
| Accelerometer and compass raw values | **gap F-1** (`SCALED_IMU`) |
| Baro pressure and temperature | **gap F-1** (`SCALED_PRESSURE`) |
| Rate control for graphs | gap F-6 (`SET_MESSAGE_INTERVAL`) |
| Compass calibration texts | have |

The graphs without data say "not sent by this firmware" instead of a flat
line (5.12.3.4.15.1).

### 3.6 Firmware update (OxiBoot)

1. **Choose an image** with *Open file*. OxiDeck reads the `fwstamp`
   header and the identity preview before anything else.
   - It shows the kind (firmware, board image or OxiBoot), the device id,
     the layout id, the minimum OxiBoot, the board, the size and the
     SHA-256.
   - The kind sets the DFU alt: 0 `firmware`, 1 `board`, 2 `oxiboot`. The
     `oxiboot` alt is available only with Developer tools.
2. **Identity check.** The image identity is compared with the board's.
   The board's comes from the vehicle's STATUSTEXT while it is connected,
   then from OxiBoot's product string
   (`OxiBoot 0.1.0 dev=413 layout=L1-570b8902 board=…`).
   - Every row shows ✓ or ✗.
   - A ✗ disables *Update*, with the reason (5.7.19.5.4.2).
3. **Update** (one button). The confirmation dialog states the vehicle
   state and "the board restarts; do not unplug". Then:
   - restart into OxiBoot (`PREFLIGHT_REBOOT_SHUTDOWN` 3, refused while
     armed);
   - find `1209:0001` with the DFU class;
   - recheck the product string;
   - download the image to the alt;
   - detach.
4. **Progress:** erase and write, a bar, bytes, and the time left after 2 s
   (5.1.2.1.6.8.2). *Cancel* is offered. OxiBoot's write path leaves the
   old image or no valid image, never a mixed one, so the dialog says that
   a cancel needs a new download.
5. **Result:** OxiDeck waits for the `firmware crc ok; L1 slot A` line
   after reconnecting.
   - It shows "Updated: version, CRC" or the DFU status in words
     (`errTARGET` "the board refused an image for another chip or
     layout", `errVERIFY` …).
   - It offers *Reconnect*, and *Reapply parameters* when the table was
     reset.

| Needs | Have? |
|---|---|
| OxiBoot DFU 1.1 with alts 0, 1 and 2, and the product-string identity | have (firmware) |
| WinUSB binding through MS OS 2.0 descriptors | have |
| A DFU client in the OxiDeck back end | **OxiDeck work** (P8), not a firmware gap |
| Version in the image readable over MAVLink afterwards | gap F-2 |

### 3.7 Terminal

- **Prompt:** a mono prompt (`oxideck>`) that runs locally in OxiDeck over
  MAVLink. It is not a firmware shell.
- **Commands:**
  - `help`;
  - `status`;
  - `get <name|prefix*>`;
  - `set <name> <value>` (range-checked, then the vehicle's echo is
    reported as on the Parameters page);
  - `diff` (values against the defaults);
  - `dump [all|changed]`;
  - `save` (`PREFLIGHT_STORAGE`);
  - `reboot`;
  - `restore`.
- **Restore** opens a file. It shows a diff table (name, vehicle, file,
  range check) and *Apply (n)*, which follows the card-save write and
  answer flow, then offers *Save*. It is refused while armed.
- **Dump and diff** write a text file in a `NAME value` line format, with
  the board and the firmware stamp in a header comment.
- **Typing aids:** an unknown command gives "unknown command 'sett'; did
  you mean 'set'?". History is on the arrow keys, completion on Tab. One
  command per line: no stacking, and `;` is refused with a reason.

| Needs | Have? |
|---|---|
| `PARAM_*` and `PREFLIGHT_STORAGE` | have |
| Defaults for `diff` | from `parammeta.js` today; gap F-4 (metadata over the link) |
| A firmware shell (`SERIAL_CONTROL`) | not proposed |

### 3.8 Frame presets

- **Cards** by frame size, each with the values and their source from the
  Oxipilot book (first-flight-tuning, "Known values"):
  - **Nano 65–100 mm (brushed):** Crazyflie 2.1 values;
  - **5-inch freestyle:** the simulated 5-inch plant;
  - **10-inch, 2 kg class:** the defaults.
- **Not ready:** 3-inch and 7-inch show "no values yet" until Oxipilot
  publishes them.
- **Label:** every preset is titled "starting point" (owner's decision).
- **Chips:** SIMULATED, FLOWN or NOT YET, so a beginner sees how far each
  preset has been tested.
- **Apply flow:** *Show changes* gives a diff of current against preset.
  *Apply (n)* stages the values into the card save, then the user saves.
  Nothing is written without the diff.

| Needs | Have? |
|---|---|
| `RATE_*`, `GYRO_*`, `THR_HOVER`, `AIRMODE`, `EKF_DRAG` | have |
| Preset values maintained with the firmware | gap F-7 |

### 3.9 OSD layout

Today's editor (30 × 16 grid, drag, arrows, card save), with three
additions:

- an **element palette** grouped by kind (flight, battery, link, time);
- a **PAL/NTSC preview** toggle that hatches the NTSC-hidden rows (today's
  rule);
- a **sample background** behind the grid, so contrast is judged as in the
  goggles.

| Needs | Have? |
|---|---|
| Component 157 `PARAM_*`, `OSD_*_POS`, `OSD_VIDEO`, `OSD_FONT` | have |
| A "reset layout to defaults" command | gap F-10 |

### 3.10 Safety: crash guards, launch and airmode

- **Failsafe chain:** today's card.
- **Crash guards:**
  - `CRASH_AIR` 0..3: Off; launch window only (from arming to 4 s after
    take-off, self-levelling modes); whole flight, self-levelling; as 2
    plus Manual in the launch window.
  - `CRASH_GND` 0..3: Off; disarm 10 s after arming without a take-off;
    as 1 plus impact latches landed and upside-down 1 s disarms; as 2 but
    an impact disarms.
  - Each choice is a radio row with a one-line consequence. The vehicle
    default is marked "vehicle default". A "PX4-like" hint is given for
    1/1.
- **Launch and airmode:**
  - `LAUNCH_CTL` (on/off). Under it, a caution box: "On: a stick move on
    the ground can spin the motors up. Keep clear of the propellers."
  - `AIRMODE` 0..2: thrust only lowered; roll/pitch may raise thrust; yaw
    too.
  - Changing `LAUNCH_CTL` to on, or `AIRMODE` to 2, asks first, because
    motors can spin at zero throttle (5.7.19.3.1).

| Needs | Have? |
|---|---|
| `CRASH_AIR`, `CRASH_GND`, `AIRMODE`, `LAUNCH_CTL` (schema 29) | have |
| `parammeta.js` snapshot with these four | OxiDeck work (P4) |
| Crash-guard events reported live (which guard disarmed) | gap F-11 |

## 4. Firmware gaps (Oxipilot follow-ups)

| Id | Gap | Wanted | Used by |
|---|---|---|---|
| F-1 | No raw sensor stream | `SCALED_IMU` (#26: accelerometer, gyro and compass) and `SCALED_PRESSURE` (#29), 10–25 Hz on USB, only when asked | Sensors graphs, Overview tiles |
| F-2 | No identity message | `AUTOPILOT_VERSION` (#148): version, board, UID, capabilities; answer to `REQUEST_MESSAGE` 148 | Overview, Setup flow step 1, Firmware result, per-vehicle memory. **OxiDeck side built** (status bar, Overview, Vehicle details, Firmware page; `identity.rs`); closes with Oxipilot 0.1.0, which sends it and the version line. Per-vehicle memory still keys on the firmware line |
| F-3 | Metadata files are not served | MAVLink FTP (`FILE_TRANSFER_PROTOCOL` #110) for `general.json` and `actuators.json` | Frame and outputs, Setup flow step 2 |
| F-4 | No parameter metadata over the link | parameter metadata in `COMPONENT_METADATA` (units, ranges, defaults) | Terminal `diff`, Parameters, every card's range check |
| F-5 | Motor test runs one output only | `DO_MOTOR_TEST` param5 (motor count), or a documented "no" | Motor check "All motors" |
| F-6 | `REQUEST_MESSAGE` takes only 397 | `SET_MESSAGE_INTERVAL` (511) for `ATTITUDE` and `SCALED_*` while a page needs them | 3D attitude rate, graphs |
| F-7 | Presets live nowhere | frame-size presets as a versioned file in the Oxipilot repo, checked in SITL | Frame presets |
| F-8 | Battery page has no inputs | `BATTERY_STATUS` (#147), current scale and capacity parameters | Battery (later) |
| F-9 | RC failsafe is not flagged per frame | the receiver's failsafe flag (CRSF link loss, SBUS failsafe bit) | Radio, Setup flow step 4 |
| F-10 | No reset to defaults | `PREFLIGHT_STORAGE` param1 2 (reset to defaults), per component | Presets, OSD layout, Terminal |
| F-11 | Crash-guard trigger not structured | the disarm reason as STATUSTEXT with a fixed wording (or an event id) | Safety, alerts |
| F-14 | No servo functions or per-output limits | the servo codes of `OUTn_FUNC` (33..) and `OUTn_DIS/MIN/MAX/FAIL`, `OUT_REV` (ADR-0048 AO4) | Outputs (servo rows: min / trim / max, reverse) |
| F-15 | No test command for a non-motor output | `DO_SET_SERVO` (183), or a servo mode of `DO_MOTOR_TEST` | Outputs (servo slider) |
| F-16 | The Cube's MAIN outputs are not driven | the IO co-processor driven, MAIN 1..8 as OUT7..OUT14 (ADR-0048 AO8) | Outputs on a Cube Orange |
| F-17 | No dynamic idle | an idle held by motor rpm (bidirectional DShot rpm in the idle rule) | Outputs (Motor idle) |
| F-13 | Estimator state is not sent | `ESTIMATOR_STATUS` (#230) flags, or the state flags as a STATUSTEXT | Vehicle details (estimator flags) |
| F-12 | Book disagreement (**resolved**) | `AIRMODE` default is 2 (Oxipilot PR 125); the coordinator fixes `first-flight-tuning.md` | Safety ("vehicle default" mark) |

## 5. MIL-STD-1472H check per page

These rows apply to every page and are not repeated below:

- **Text size (5.4.7.1).** Labels are 16 px (5.0 mrad at 600 mm). Notes
  are 14 px at the minimum, and live values are 24 px or more (preferred
  5.8 mrad).
- **Contrast (5.2.2.7).** Only `style.css` tokens are used, so every pair
  is 6:1 or better, and High contrast also works (5.2.2.7 c).
- **Consistency (5.1.2.2.1.5, 5.1.3.12.2.4).** The same page head, card
  bar, link strip and status bar are on every page.
- **Errors (5.1.2.1.6.11, 5.1.2.1.7.13).** Every error says why and what
  to do, and it stays until it is dismissed or corrected.
- **Feedback (5.12.4.4).** Every write shows "sent, waiting", then the
  vehicle's answer.

| Page | Text size and contrast | Hazardous action and confirmation | Consistency | Error messages |
|---|---|---|---|---|
| Link strip | lamps at 14 px caps with the word: 5.4.7.1 minimum; word + mark + frame (5.1.3.1.16) | Disconnect while armed asks first (5.7.19.3.1) | same place on all tabs (5.1.2.2.1.5) | "Port busy: close the other program" (5.1.2.1.6.11) |
| Overview | values 24 px; 3D colours from tokens (`--sky`, `--earth`) | *Zero yaw* changes only the view (no confirm needed, labelled "view") | menu marks ✓ ! as words (5.1.3.1.16) | stale data greyed with "no data n s" (5.12.3.4.15.1) |
| Setup flow | step title 24 px, body 16 px | each writing step ends in a Save with per-parameter result (5.1.3.11.1.2, 5.1.3.11.1.4); motor step = Motor check rules | stepper always at top, Back/Skip/Next in one place (5.1.3.12.2.14) | *Next* disabled with reason (5.1.3.11.4.5); armed → refused with "Disarm first" (5.7.19.5.4.1) |
| Radio | µs digits 16 px mono; bars with word, not colour alone | none | channel order fixed 1–16 | "No frames for 2 s: check the receiver wiring and SERn_FUNC" |
| Motor check | slider values 24 px; caution box at `--fs-alert` | two distinct actions: acknowledgement + hold (5.7.19.3.1, 5.1.1); hold-to-run is a dead-man control, release = stop (5.7.19.2.1); test limit and repeat timing fixed in code (5.7.19.7); STOP always reachable (5.1.2.2.3.11); 60 px targets (5.1.3.1.17) | same layout per motor; one held at a time | "refused by the vehicle: armed" sticky toast; release on error |
| Sensors | graph labels 14 px, axes with units; series colours `--c-*` plus legend words | calibrations: Start asks nothing (harmless), but refused while armed | same graph frame for every sensor | missing stream says "not sent by this firmware" (5.12.3.4.15.1); compass fail text verbatim from vehicle + what to do |
| Firmware update | identity table 16 px mono | one button + confirmation dialog with vehicle state (5.7.19.3.1, 5.1.2.1.6.10); refused while armed (5.7.19.5.4.1); announced size/time before start (5.1.2.1.6.6); cancel (5.1.2.1.6.7) | same dialog as other critical actions (`OxiDialog`) | mismatch ✗ rows with the reason; DFU status in words (5.1.2.1.6.14); outcome + next step (5.1.2.1.6.13) |
| Terminal | 16 px mono, I/1 O/0 distinct (5.2.2.10.3.2) | `restore` shows a diff and needs *Apply (n)* (5.1.2.1.7.6); `reboot`/`save` refused while armed | output format = Parameters page wording | 5.1.2.1.7.11 (misspelled: suggestion), 5.1.2.1.7.12 (no stacking, reason given) now apply: rows to add |
| Frame presets | diff table 16 px | nothing written without diff + Apply + Save (5.1.3.11.1.11 old value shown) | card save as everywhere | out-of-range preset value blocks Apply with the name (5.1.3.11.1.5) |
| OSD layout | grid labels 14 px mono | none (layout only) | today's card save | today's per-element answers |
| Safety | radio rows 16 px, consequence line 14 px | `LAUNCH_CTL` on / `AIRMODE` 2 ask first (5.7.19.3.1); default marked | same radio-row form for all four | refused values: "vehicle keeps x" (5.1.3.11.1.2) |

The rows to add to `ui-mil-std-1472.md` once each page is built are
5.1.2.1.7.11 and 5.1.2.1.7.12 (the Terminal; today they are n/a) and the
hold-to-run row for Motor check.

## 6. Phased implementation plan

| Phase | Content | Touches |
|---|---|---|
| P1 (built) | Shell: grouped page menu with marks, page head, link strip (Connect moves, sensor lamps), start-view rule, SETTINGS choice | `ui/index.html`, `ui/style.css`, `ui/js/app.js` (connect, lamps from `SYS_STATUS`), `ui/js/vehicle.js` (`showSection`, menu), `src-tauri` frame: expose `SYS_STATUS` bits if not yet; `docs/ui.md`, 1472 rows |
| P2 (built) | Overview with 3D attitude and sensor tiles; Radio channel bars and stick view; Sensors gyro graph; the start-view notice moved into the Overview's page head; the Overview reordered after the owner's review (six cards; full checklist and board / estimator detail on pages of their own; rows that only said "not reported" grouped into one gap line) | new `ui/js/live.js` (3D attitude with `viewport.js`'s `buildQuad`, gyro graph), `vehicle.js` (`sensorTiles`, `sticksCard`, `rcInput`), `app.js`, `index.html`, `style.css` |
| P3 (built) | Motor check page (per-motor slider, hold to run, STOP ALL, direction answer, picture to assign) split from Actuators | `vehicle.js` (`motorCheck`, levels, keys), `index.html`, `style.css`; back end `motor_test` unchanged |
| P4 (built) | Safety cards: crash guards, launch and airmode, with the confirm for launch control on / airmode 2 | `vehicle.js` (`crashGuards`, `launchAirmode`, `.liveradio` / `.liveswitch`), `index.html`, `style.css`; `parammeta.js` already had the four entries |
| P5 | Setup flow wizard | new `ui/js/setupflow.js` (drives existing card renderers), `localStorage` per vehicle |
| P6 | Terminal with dump, diff, restore | new `ui/js/terminal.js`; `src-tauri/src/lib.rs` file save/open commands for text files |
| P7 | Frame presets | new `ui/js/presets.js`, `ui/presets/*.json` (from Oxipilot, F-7) |
| P8 (built) | Firmware update through OxiBoot | new `src-tauri/src/dfu.rs` (DFU 1.1 client over `nusb`), `src-tauri/src/fwstamp.rs` (header + identity preview reader, from the book's layout), commands `dfu_find`, `dfu_inspect`, `dfu_write`, `dfu_status`, `dfu_cancel`; `ui/js/firmware.js`; tests in `src-tauri/tests/` |
| P9 | OSD layout additions (palette, preview background) | `ui/js/osd.js`, `ui/style.css` |
| each | 1472 rows, `docs/ui.md`, screenshots | `docs/` |

Phases P1–P4 need no firmware change. P2 graphs beyond gyro wait for F-1.
P5 is complete without gaps (version shown as "awaiting" until F-2).

## 7. Owner's decisions (2026-11-29)

| # | Question | Decision |
|---|---|---|
| 1 | Start view on connect | Setup flow opens automatically while setup is not finished, with a "Do not show again" choice remembered per vehicle (section 1.3: Automatic stays the default) |
| 2 | Connect | moves to the title-bar link strip |
| 3 | Motor check | its own page, split from Frame and outputs |
| 4 | Presets | ship the book's three known sets now (nano / Crazyflie 2.1, 5-inch, 10-inch defaults), labelled "starting point" |
| 5 | OxiBoot self-update (alt 2) | only under Developer tools |
| 6 | Terminal | local OxiDeck commands only; a firmware shell (`SERIAL_CONTROL`) is a later Oxipilot follow-up |
| 7 | `AIRMODE` default | 2 (Oxipilot PR 125); F-12 resolved |

**Kill and return switches: channel ranges** (owner's decision,
2026-11-29, replacing the earlier hold; **built** on the Flight modes card
once the firmware landed, Oxipilot PR 129). Kill and return get channel
ranges like a hobby configurator's. The UI is its own phase, started when
the coordinator says the firmware is merged; until then the Flight modes
card stays as it is.

- **Firmware** (being written): `RC_KILL_LO`, `RC_KILL_HI`, `RC_RTL_LO`,
  `RC_RTL_HI`, in µs, range 900..2100, defaults 1700..2100. A function is
  active when LO <= value < HI; HI = 2100 also covers values at and above
  2100. LO >= HI refuses arming. On RC loss both are inactive.
- **OxiDeck** (Radio or Flight modes card): for each function a
  horizontal 900..2100 µs bar with the live channel value as a cursor, the
  active band shaded, and the state "ACTIVE" or "inactive" in words and a
  mark (not colour alone, 5.1.3.1.16). The band's two ends are dragged in
  25 µs steps (staged, card Save as everywhere). Channel Detect stays;
  after a detection the band is proposed around the position the switch
  is in.

**Motor check becomes Outputs** (owner's decision after the GEPRC bench,
2026-11-29). Once a board has servo or other non-motor outputs (the Cube
Orange: six motor outputs plus AUX), the Motor check page grows into an
**Outputs** control page: one row per output (OUT1..OUT16, as many as the
board reports) with its function (`OUTn_FUNC`) and timer group
(`OUT_TIMn`); motor outputs keep the hold-to-run test; non-motor
functions get a test where the firmware has one (a servo slider, min /
trim / max, reverse); what the firmware lacks is a GAP line. Every Motor
check safety rule stays: the propellers-off acknowledgement, release
stops, controls disabled while armed. Built as its own PR after this
one.

Pages that depend on a firmware gap (F-1..F-11) ship without that part
and show `GAP F-n` in its place, as the mockups do.

## 8. Redesign after the bench (2026-11-29)

The owner, after the GEPRC bench: the firmware pages and the output pages
look harder than PX4's; a hobby user must find them as easy as Betaflight's.
Two pages are redone. Mockups: [firmware](mockups/firmware.html),
[actuators](mockups/actuators.html) (PNG renders in `mockups/png/`).

### 8.1 Firmware (replaces "Firmware update" and the ribbon's firmware buttons) — built

- **One menu item, "Firmware"** (HARDWARE, first). The SETUP ribbon loses
  *Flash*, *OxiBoot* and *ROM loader*; *Reboot* becomes **Restart board**
  in a BOARD group (now wired: `PREFLIGHT_REBOOT_SHUTDOWN` 1, asks first,
  refused while armed).
- **Board** (top): what is connected, in plain words ("Oxipilot firmware,
  running", the firmware check). The board's name comes from its
  bootloader during Flash (gap F-2 until the firmware sends it).
- **1 · Load firmware**: *Load firmware file…*, then one line: "Oxipilot
  0.9.2 for STM32F405 boards · 412 KB" and "✓ file OK" (stamp CRC and
  SHA-256 both checked). Layout, CRC, SHA-256 and the minimum bootloader
  sit under a collapsed **Details**.
- **2 · Flash**: one **Flash firmware** button (60 px, critical dialog),
  then **one progress bar** over the whole run, the current step in plain
  words above it ("Restarting the board…", "Waiting for the bootloader…",
  "Checking the file fits this board…", "Writing the firmware… 63 % ·
  about 9 s left", "Starting the new firmware…", "Done: the new firmware
  runs, your settings are kept"), and the five steps as one line of small
  marks under it. The bar's share per step: restart 5 %, find 10 %,
  check 5 %, write 75 %, reconnect 5 %.
- **Errors** in plain words with what to do ("This file is for a different
  board (STM32H743). Nothing was changed. Load the file made for your
  board."); the identity table under *Details*.
- **Recovery** (collapsed, at the bottom): "Board won't start or won't
  connect?" with a guided path: 1 flash again (a bootloader left waiting
  is found by itself); 2 unplug and plug in; 3 the chip's built-in loader
  (restart into it, or hold BOOT while plugging in; reinstalling the
  bootloader from OxiDeck is later). A nested **For developers** holds the
  board image, the bootloader update and the Cube's `.apj`, as text with
  the command used today.
- **Words**: "bootloader", not "OxiBoot DFU"; no "alt", "DFU", "fwstamp" or
  "layout" outside *Details*, *Recovery* and *For developers*.
- **Unchanged under the hood**: `fwimage.rs`, `dfu.rs`, `dfu_usb.rs`,
  `flash.rs` (bench-proven); the page and the ribbon change.

### 8.2 Actuators (replaces "Frame and outputs" and "Outputs") — built

Modelled on the layout and behaviour of PX4's Actuators page. **Read log:**
PX4 Guide (main), "Actuator Configuration and Testing",
`https://docs.px4.io/main/en/config/actuators.html`, read 2026-11-29
through a fetch summary (no code, text or images taken). What we take:
three sections top to bottom (geometry, outputs by group, testing), the
"Identify & assign motors" flow (one motor spins, click it on the
picture), a function dropdown per output, protocol per output group,
advanced per-output values collapsed, testing behind an enable switch,
spin direction set next to the test. What we keep of ours: every P3 rule
(propellers-off acknowledgement, a motor turns only while held, release
stops, STOP ALL, disabled while armed), the card save, MIL-STD-1472H.

- **(a) Geometry**: frame type; the picture with each motor's number,
  position and spin (CW/CCW arrows); **Identify & assign motors…**: with
  the propellers-off switch on, *Hold to spin* runs the next output, the
  user clicks the motor that turned; repeated for every output, then the
  mapping is staged (Save and reboot). A motor turns only while held.
- **(b) Actuator outputs**: one tab per timer group (from the board's
  metadata; one tab "Outputs" without it); the group's **protocol**
  (`OUT_TIMk`: board default, DShot150/300/600, OneShot125, PWM Hz), then
  one row per output: OUTn and its pin label, **Function** dropdown
  (`OUTn_FUNC`: none, motor 1..n, board default), and its position and
  spin as a reminder. **Advanced** (collapsed): disarmed / min / max, a
  gap line until the firmware has them.
- **(c) Actuator testing**: the **PROPELLERS ARE OFF** switch enables it;
  one column per motor (a servo column once servos exist): level slider,
  **Hold to spin**, and **Spin: Normal / Reversed** right there
  (`MOT_REV`, staged); **Motor idle** (`MOT_IDLE` in %, with its caution)
  and **Hold: spin a motor at idle**; **STOP ALL**.
- **Bottom: "Not in this firmware yet"**, short lines with their gaps:
  F-5 (all motors together), F-14 (servo functions, min / max /
  disarmed), F-15 (servo test), F-16 (Cube MAIN outputs), F-17 (dynamic
  idle), F-3 (group members without metadata).
- **One Save** for the page: *Save and reboot (n)* when an output, frame,
  protocol or direction changed (they apply at boot), *Save (n)* when only
  the idle changed.
- PR 57 (Outputs) is reworked into this page.

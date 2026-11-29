<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
# The user interface

The front end is plain HTML/CSS/JS in `ui/`, with no build step and no
framework (the reason is in the README, "Front-end technology decision").
This page explains how it is organised and the rules every piece follows.
The data that reaches it is described in [architecture.md](architecture.md);
how to add to it, in [howto.md](howto.md).

## Files and load order

`ui/index.html` holds all markup (every tab, panel and card shell exists
in the page from the start; only card bodies are generated). The scripts
load in this order at the end of `<body>`, without modules:

| Order | File | Exposes | Role |
|---|---|---|---|
| 1 | `vendor/three/three.min.js` | `window.THREE` | three.js r160, UMD build |
| 1b | `vendor/leaflet/leaflet.js` | `window.L` | Leaflet 1.9.4, UMD build (its CSS is linked in `<head>`) |
| 1c | `js/parammeta.js` | `window.OxiParamMeta` | Parameter ranges, units and meanings (a snapshot of the Oxipilot definitions, the OSD table's too) |
| 1d | `js/cardsave.js` | `window.OxiCardSave` | The card save's shared parts: range check, "changed" mark, Save / Revert bar, store row, the leave-dialog registry ([card save](#card-save-in-detail)) |
| 1e | `js/actuators.js` | `window.OxiActuators` | Actuator metadata (Oxipilot ADR-0048): CRC-32, the files cached by CRC, `actuators.json` checked and turned into the Actuators card's model |
| 2 | `js/bridge.js` | `window.OxiBridge` | The only door to the back end |
| 3 | `js/viewport.js` | `window.OxiViewport.create(canvas, cubeCanvas, ui)` | 3D scene |
| 3a | `js/live.js` | `window.OxiLive.create(isShown)` | SETUP live views: 3D attitude (Overview), gyro graph (Sensors) |
| 4 | `js/charts.js` | `window.OxiCharts.create(canvas)` | Strip charts |
| 5 | `js/mission.js` | `window.OxiMission.create()` | PLAN tab |
| 6 | `js/vehicle.js` | `window.OxiVehicle.create()` | SETUP tab, and the vehicle-logs card in ANALYZE |
| 7 | `js/osd.js` | `window.OxiOsd.create()` | SETUP → Video / OSD |
| 6a | `js/boardalign.js` | `window.OxiBoardAlign.create()` | SETUP → Sensors → Board alignment |
| 7a | `js/terrain.js` | `window.OxiTerrain.create()` | Terrain for the HUD, the map and the mission profile ([map.md](map.md#terrain-elevation)) |
| 7b | `js/map.js` | `window.OxiMap.create(mapDiv, offlinePanel)` | FLY → Map and the offline area panel ([map.md](map.md)) |
| 7c | `js/mapsettings.js` | `window.OxiMapSettings.create(mapView)` | SETTINGS → MAP and the providers dialog |
| 7d | `js/traffic.js` | `window.OxiTraffic.create(mapView, listDiv)` | Air traffic (ADS-B) on the map, the FLY traffic list, SETTINGS → TRAFFIC |
| 8 | `js/logview.js` | `window.OxiLogView.create()` | ANALYZE → Flight log (a log from a file, [log-viewer.md](log-viewer.md)) |
| 9 | `js/app.js` | nothing (IIFE) | Creates the objects above, wires the page, calls `OxiBridge.init` |

Each module is an IIFE in `"use strict"` mode that puts one object on
`window`; `create()` returns the module's small API. `app.js` is the only
script that calls `create()` and the only one that receives frames from
the bridge; it forwards them:

| API | Called by `app.js` | When |
|---|---|---|
| `view.update(frame, live)`, `clearTrail()`, `setCamera(m)`, `zoom(f)`, `fit()`, `home()`, `show(opts)`, `setMission(points)`, `setAccent(hex)`, `follow`, `onFollowChange`, `onCameraChange` | redraw, buttons, keys | |
| `mapView.update(frame, live)`, `show(on)`, `setMission(points)`, `layers({trail, mission})`, `clearTrail()`, `setFollow(on)`, `zoom(f)`, `fit()`, `home()`, `loadProviders()`, `setProvider(id)`, `offlinePanel()`, `follow`, `visible`, `onFollowChange` | redraw (draws only while shown; the track grows from live frames), the navbar Map button and key 4, Follow / Clear trail, Layers | |
| `mapSettings.refresh()` | entering SETTINGS | |
| `traffic.update(snapshot)`, `redraw()`, `shown`, `setShown(on)` | every `traffic` event (`OxiBridge.onTraffic`), Map shown, the Layers checkbox | |
| `charts.draw(history, cursorUs)` | once per animation frame | |
| `mission.update(frame)`, `mission.params(list)`, `mission.shown()`, `mission.route()`, `mission.example()` | each frame (redraws the plan only when the vehicle's shown position or heading changed), on parameter change, on tab change | |
| `vehicle.update(frame)`, `vehicle.status(list)`, `vehicle.params(list)`, `vehicle.shown()` | each frame, every `status-text` event (passed as the third callback of `OxiBridge.init`), on parameter change, on tab change | |
| `osd.update(frame)`, `osd.shown()` | each frame, on entering SETUP | |
| `logview.shown()`, `logview.hidden()`, `logview.onWantShow` | on entering / leaving ANALYZE (Flight log); `onWantShow` is set by `app.js` to `selectTab("log")` (VEHICLE → Logs *Open in LOG tab*) | |

`style.css` is one file: the colour, type and spacing tokens on `:root`
(dark, "Glass cockpit") and `:root[data-theme="light"]` ("Sunlight"), then a
section per area, then the layout rules of the 2026-11 themes (last, so
they win). Event log rows get the class `k-<EventKind>` (for example
`k-Rejected`), which colours their marker.

### Themes and colour rules

`js/theme.js` (loaded first, in `<head>`) sets `data-theme="dark" | "light"`
and `data-accent` on `<html>` from the choice *System / Dark / Light*
(SETTINGS → THEME, and the toggle at the right of the title bar), stored in
`localStorage` (`oxideck.theme`, `oxideck.accent`); System follows
`prefers-color-scheme` and its changes. `OxiTheme.onChange(f)` tells the
views that keep colours to repaint: the 3D scene (`view.setTheme()`), the
map lines (`mapView.themeChanged()`), the PLAN canvases
(`mission.themeChanged()`) and the log viewer (`logview.themeChanged()`).
The live charts read the tokens on every frame. No code holds a colour of
its own: canvases, three.js materials and Leaflet lines read the custom
properties with `getComputedStyle`.

Each colour has one meaning (glass-cockpit practice, FAA AC 25-11B):

| Token | Meaning |
|---|---|
| `--bad` (`--warning`), red | warning, immediate action |
| `--warn` (`--caution`), amber | caution |
| `--ok`, green | normal or engaged (the active flight mode, a live switch position) |
| `--accent`, cyan (blue in Sunlight) | what the operator selected or set: the selected row, a changed parameter, a focused field, a set value |
| `--route`, magenta | the mission route |
| `--text` | measured data and labels |
| `--c-1` .. `--c-8` | chart series and log modes (categorical, clear of the hues above) |

Chrome and decoration use the greys only. Dark cockpit: a normal state is
grey (the tree's health dots, the link dot when connected, a loaded
parameter count, bars); only an abnormal one is coloured. Every text pair
meets 4.5:1 (checked for both themes). Type: five sizes (`--fs-1` 14 px,
`--fs-2` 16 px, `--fs-3` 18 px, `--fs-4` 24 px, `--fs-5` 32 px); everything
read in flight (labels, ribbon, event log, alert text, traffic list, status
bar) is 16 px or more, 14 px only for set-up notes; the HUD values, arm and
mode included, are 24 px; labels in capitals with tracking; numbers
in the monospace (`--mono`, a system stack: JetBrains Mono if installed,
then Cascadia Mono, Consolas) with tabular figures. Every control is at
least `--touch` (44 px) high.

### Alerts

`js/alerts.js` is the one alert area, in the title bar: a steady summary
("No alerts", or the most severe alert and how many more), the list on a
press (by severity, then newest first), and **MASTER WARNING** / **MASTER
CAUTION**, lit while an alert of that level is unacknowledged (a press
acknowledges the level). `OxiAlerts.set(source, list)` reports the
conditions a source sees now (`app.js`: the frame; the traffic table);
`OxiAlerts.raise()` adds an event (a failsafe from the event log). A
warning stays, marked *cleared*, until it is acknowledged; cautions and
advisories leave with their condition. The level is in the word and the
shape (triangle, diamond, circle) as well as the colour.

| Alert | Level |
|---|---|
| Vehicle CRITICAL | warning |
| Failsafe (event log) | warning, until acknowledged |
| TRAFFIC WARNING (ADS-B level *warning*) | warning |
| LINK LOST mm:ss while the vehicle was last seen armed | warning |
| BATTERY CRITICAL: cell voltage under `BAT_CRIT_V` (or SETTINGS → BATTERY) for 2 s | warning |
| GCS log not recording (arming blocked) | caution |
| Battery low: cell voltage under `BAT_WARN_V` (or SETTINGS → BATTERY) for 2 s; below 30 % only when no cell voltage is known | caution |
| A source is chosen but no vehicle data flows (vehicle not seen armed) | caution |
| TRAFFIC CAUTION (ADS-B level *advisory*) | caution |
| Parameters still loading (commands wait) | advisory |

Traffic alerts name distance, bearing and relative height, and say that
the aircraft come from ADS-B and the alert is computed by the ground
station. With more than one warning, the summary names every warning and
a strip over the FLY view lists them (`#warn-strip`).

**Sound** (`js/sound.js`, Web Audio, no files): the warning tone (a fast
high-low pair, three times, every 2 s) repeats while any warning is
unacknowledged; a new caution chimes once; advisories are silent. MASTER
WARNING / MASTER CAUTION acknowledge and silence. Vibration
(`navigator.vibrate`) where the platform has it; spoken callouts
(`speechSynthesis`) when *Voice* is on. SETTINGS → ALERTS: Sound (default
on), Volume, Voice (default off), Test; stored as `oxideck.sound`.
Browsers start audio only after a first press in the window.

**Battery limits.** Per cell: the vehicle's `BAT_WARN_V` and `BAT_CRIT_V`
when it has them, else SETTINGS → BATTERY (*Cell caution* 3.5 V, *Cell
warning* 3.3 V; `oxideck.battery`). The cell count is the frame's, else
`BAT_CELLS`; with neither, only the percentage rule applies.

**Failsafes the vehicle lacks** are said in the PFD block while a source
is open (`#pfd-fs`): "NO GCS-LOSS FAILSAFE" (Oxipilot has no ground-link
failsafe parameter today), and "NO LOW-BATTERY FAILSAFE" when
`BAT_CRIT_ACT` is 0 ("UNKNOWN" until it is read).

### Primary flight data

`#pfd`, top left of the 3D view and the map: mode, arm state, battery
(voltage, per cell, percentage) and link (LINK LOST mm:ss since the last
data), then ALT (HOME), V/S, G/S, HDG, HOME, AGL in a three-column grid
(`.hud-grid`, label over value), and beside them the attitude: its size
follows the window height (`--adi`, 100 px to 150 px), with a roll scale
(0, 10, 20, 30, 45, 60°) and a pitch ladder (every 5°, numbers at 10 and
20°), and the vertical-speed scale (`#vs-scale`, `vsScale()`: zero in the
middle, climb up, 5 m/s full scale, a mark per 1 m/s, a pointer on the
right and a bar from zero; clamped at 5 m/s, the digits carry the value). The frame has no MSL altitude, so ALT is always
above home; AGL (terrain) is the only other datum and is labelled.
**ARMED** is a solid amber block with black text, in the PFD block and the
status bar: a hazard that needs attention, not a warning (red stays for
MASTER WARNING and STOP MOTORS) and never green. Without a live link the
state last seen is shown as "ARMED?" (dashed). LIVE, Follow and Connected
are neutral in their normal state. The layer
switches *Numbers* and *Horizon* still hide its parts. The status bar keeps
the same state at the bottom.

## Tabs and views

```
#titlebar  .tab[data-tab]          SETUP | PLAN | FLY | ANALYZE | SETTINGS
           (data-tab values)       vehicle | mission | flight | log | settings
           #linkstrip              source, Connect, sensor lamps, arm state (every tab)
#ribbon    .ribbon-page[data-page] one ribbon per tab
main.view[data-view]               #vehicle-view | #mission-view | #workspace (flight) | #log-view
main.view[data-view]               ... | #settings-view (settings)
#timeline                          event log + charts (FLY only, while #app.tl-open)
#emerg                             LAND, RETURN, STOP MOTORS (fixed, every tab)
#statusbar                         always visible
```

The tabs follow the order a pilot works in (set the vehicle up, plan,
fly, look back); FLY is the start view. The internal names (`data-tab`,
`data-view`, element ids, `localStorage` keys) kept their pre-2026-11
values so stored settings and code paths did not change; only the labels
and the arrangement did ([restructure-2026-11.md](restructure-2026-11.md)).

`selectTab(name)` in `app.js` marks the tab and ribbon page, sets
`#app[data-view]`, shows the matching `main.view` and hides the others.
SETTINGS has its own page (`#settings-view`, one card per group; its
ribbon only says what the page is). Entering FLY passes `mission.route()` to the 3D
view; entering PLAN or SETUP calls that module's `shown()`.

### Link strip

`#linkstrip` in the title bar, on every tab
([configurator-design.md](configurator-design.md) 1.2; moved from the FLY
ribbon's CONNECTION group): `#btn-source` with its `#source-pop` and
`#btn-connect` (the ids and handlers did not change), `#lamps` and
`#ls-arm`.

- **Sensor lamps** (`lamps(f)` in `app.js`, `LAMPS`): GYRO 0x1, ACC 0x2,
  MAG 0x4, BARO 0x8, GNSS 0x20, RC 0x10000, BATT 0x2000000 of the frame's
  `sensors` (SYS_STATUS, [contract.md](contract.md)). `✓` (`.lamp.ok`):
  present, enabled and healthy; `!` (`.lamp.warn`, amber): present but not
  healthy or not enabled; `–` (`.lamp.none`, dashed): not present; `?`
  (`.lamp.old`): no SYS_STATUS for `LAMP_OLD_US` (3 s), or a single
  "SENSORS ?" before the first one. Hidden with no source. The tooltip
  names the sensor and the state.
- **Arm state** (`#ls-arm`): the status bar's word and class, repeated.
- **Disconnect** while the vehicle is (or was last seen) armed opens the
  critical dialog ("DISCONNECT WHILE ARMED") first.
- At 1600 px and narrower the brand name and the theme button (also in
  SETTINGS → THEME) give way, so the bar stays one line at 1440 px. The
  title bar sits above the ribbon (`z-index` 35), so the source pop-up and
  the messages (`#toasts`) are drawn over it.

### Start view on connect

`startView(f)` in `app.js` ([configurator-design.md](configurator-design.md)
1.3). The first live frame of a source arms it once (`startArmed`); a link
that drops and comes back (a restart after a Save) does not. It waits for
the full parameter list and the vehicle's firmware line
(`vehicle.identity()`, at most `START_WAIT_MS` = 25 s). Then, by SETTINGS →
START VIEW (`#opt-startview`, `localStorage` `oxideck.startView`):

- *Automatic* (default): asks `preflight`; when the checklist is not
  ready, opens SETUP → Overview (unless SETUP is already shown) and shows
  the notice in the Overview's page head (`#startview-note`, since P2; as a
  message over the ribbon it covered the Reboot button) with *Dismiss* and
  *Do not show again*, which adds the vehicle's key
  (its firmware stamp line, or "unknown vehicle") to
  `oxideck.startView.hidden` (last 50 kept). *Show again for every vehicle*
  (`#startview-reset`) empties that list.
- *Always SETUP*: opens SETUP → Overview without asking.
- *Stay*: never.

Never while the vehicle is or was last seen armed, and never once the
operator has pressed a tab since the link came up (`startToken`). The
Setup flow takes the Overview's place when it exists (P5).

Deep links: `index.html#setup`, `#setup/<page>` (for example
`#setup/osd` or `#setup/safety`; `vehicle.show(name)`), `#plan`,
`#plan/example` (loads the example plan), `#fly`, `#analyze`,
`#analyze/vehicle-logs`, `#settings`. The old names (`#vehicle`,
`#vehicle/<section>`, `#mission`, `#flight`, `#log`) still work, and
`#vehicle/logs` opens ANALYZE → Logs on the vehicle. Used for previews
and screenshots.

### Layout

The owner's rule (2026-11-27): the flight view is the map or the 3D view,
wide; everything else opens on demand. Every tab fits the window from the
minimum size (`minWidth` 1024 px in `tauri.conf.json`) up, with no
sideways scrolling:

- **Header:** the brand text gives way below 1500 px (*prototype*) and
  1366 px (the name; the theme toggle too, SETTINGS has it). When the lit
  alerts (MASTER WARNING, MASTER CAUTION, the alert summary, all at the
  28 px alert size) do not fit beside the tabs, `.title-right` wraps to a
  line of its own; the header row is `auto`.
- **Ribbon:** `.ribbon-page` wraps a group to a second line rather than
  scrolling. FLY keeps one line from 1024 px: the source fields open from
  *Source* (`#btn-source`, a pop-up `#source-pop`; the button shows the
  choice, `sourceSummary()`), Follow went to the control bar and Clear
  trail to Layers, and below 1366 px and 1100 px the critical buttons and
  `#fly-why` get narrower.
- **FLY:** `#workspace` is the view plus an optional side panel. In the
  view: the PFD block top left; the view tools top right (`#viewtools`:
  *Layers*, *Details*, *Timeline*, beside *Home view*); the control bar
  bottom (camera, zoom, fit, *Follow*); the emergency group bottom right.
  `#viewport` is a size container: below 1400 px of view width the
  compass tape moves from the top centre to above the control bar, below
  1450 px the control bar moves to the left, so neither runs under the PFD
  block or the emergency group.
- **Details** (`#details`, closed by default, `oxideck.view.details`): the
  browser tree over the properties, 300 px, beside the view (the view
  narrows; the 3D renderer and the map follow their size).
- **Timeline** (closed by default, `oxideck.view.timeline`): `#app.tl-open`
  adds its 240 px row. Closing it while paused returns to live.
- **Emergency group** (`#emerg`, `emergency()` in `app.js`): fixed above
  the status bar, bottom right (above the timeline when open). LAND and
  RETURN show while a source is open and the vehicle is or was last seen
  armed (or Stop motors is repeating), on every tab; STOP MOTORS shows
  always on FLY and on the other tabs under the same condition. LAND and
  RETURN send the same commands as the ribbon's (`send`, with their own
  answers on the button).
- **Removed:** the view cube (top right of the 3D view), at the owner's
  request; *Home view*, the camera buttons and keys 1 to 3 remain.

### FLY

- **Ribbon:** (the source and Connect are in the [link strip](#link-strip)
  since P1: `#source-select` `mavlink` / `serial` / `ble`,
  which follow the link in use: `syncLink()` asks the back end
  (`link_info`, `Hub::link_choice`) whenever the frame's source changes,
  so a connection made at start-up with `OXIDECK_SOURCE` shows its kind
  and target in the pickers and in the status bar ("Connected · serial
  COM7") like one made by hand;
  `#source-port`, `#source-addr` or `#source-ble` (Bluetooth LE: the
  Device list; there is no Scan button), all in the `#source-pop` pop-up
  of `#btn-source`, and `#btn-connect`); MOTORS (`#btn-arm`
  behind the critical dialog, `#btn-disarm`), ACTIONS
  (`#btn-takeoff`, `#btn-land`), MODE (`#mode-buttons .rbtn[data-mode]`,
  the value is the FlightMode serde name: `Stabilize`, `AltHold`,
  `PositionHold`, `ReturnToLaunch`). `#btn-follow` is in the view's
  control bar, `#btn-clear-trail` in Layers.
- **ACTIONS and Stop motors.** *Take off* is enabled with a live link and
  the vehicle armed. *Land* and *Stop motors* stay enabled whenever a
  source is open and the vehicle was last seen armed, also while the link
  is degraded or lost (that is when they are needed); *Return* (MODE) is
  never greyed out. Why a button is not available is written beside the
  ribbon (`#fly-why`), not only in its tooltip. *Arm*, *Take off* and the
  forced disarm go through the critical dialog (`js/dialog.js`): it shows
  link, mode, battery, GNSS and the failsafes, Enter does not confirm,
  Escape cancels, focus starts on Cancel, and the confirm button is named
  after the action and set apart. *Take off* sends one `NAV_TAKEOFF` to the
  vehicle's `TKO_ALT_MAX` (`{kind: "takeoff", heightM}` through
  `OxiBridge.command`, Tauri `takeoff`); without `TKO_ALT_MAX` read yet it
  says so and sends nothing. *Land* sends `NAV_LAND` (Tauri `land`).
  *Land* and *Return* are sent again when no answer comes (the back end's
  1.5 s), up to 8 times, while the vehicle was last seen armed; each try
  says "sending (n), no acknowledgement yet".
  Every command result shows without hovering: a message under the title
  bar (`#toasts`: accepted, refused with the reason, no answer; one per
  command, a newer one replacing it; a refusal or no answer stays with a
  *Dismiss* button until dismissed, `toast(text, level, {key, sticky})`)
  and the button's state; the vehicle's answers are in the event log (the
  back end logs them), and a refusal made before sending is logged by the
  UI. A refusal by the vehicle (Denied, TemporarilyRejected, Failed)
  carries the vehicle's reason: `bridge.js` keeps the STATUSTEXT lines of
  severity warning or worse (MAV_SEVERITY 0..4) with their arrival time,
  holds such an answer 250 ms for a line that follows the ACK, and
  `OxiBridge.refusalReason(err)` returns the last one within 1 s of the
  answer ("the vehicle says: ..."), else "the vehicle gave no reason; see
  the event log and the pre-flight checklist (SETUP → Overview)".
  **STOP MOTORS** (`#btn-stop`, in the emergency group `#emerg`, bottom
  right, away from Arm and Disarm; solid red, white text) is guarded but fast:
  press and hold 0.6 s, a fill shows the progress, and releasing earlier
  does nothing; Space or Enter held on the focused button do the same.
  It then calls `OxiBridge.stopMotors` (Tauri `stop_motors`): the back end
  sends a forced disarm every 100 ms for 2 s, then every 500 ms, until the
  vehicle accepts one or reports disarmed, for at most 30 s; it goes on
  over a degraded link (it needs only the transport and the last known
  target). While it repeats, the button says "sending, no acknowledgement
  yet". A flying vehicle falls.
  `flyTick()` reads `OxiBridge.flyStatus()` (Tauri `fly_status`) every
  500 ms: `TKO_ALT_MAX` for Take off, whether Stop motors is still
  repeating, and on Bluetooth LE the link quality the status bar shows
  (`#sb-quality`, answers per packet sent over the last second).
  The scripted hops, the Hop panel and virtual sticks were removed on
  2026-11-24 ([restructure-2026-11.md](restructure-2026-11.md)). Nothing
  here has been tried on a real vehicle.
- **Device list** (`scanBle`, `#source-ble`): Bluetooth LE is one more
  entry of the Source list and its second field is the Device list, the
  way serial's is the Port list. A scan (about 2.5 s) starts when
  Bluetooth LE is chosen and when the list is opened or focused; never in
  the background, never while another source is chosen or a link is open,
  and not again within one scan time of the last. While it runs the list
  reads "scanning..."; then each device shows its name (or id), the
  display name of the profile it matched (from `ble-profiles/`) and the
  signal strength, or the list reads "no device found". The value of an
  entry is the scan's `choice` (profile id and device id), which
  `selectSource("ble", choice)` takes. The last device used is chosen
  again when it shows up (`localStorage` `oxideck.ble`). Events: "Bluetooth
  scan: N device(s) found".
- **`hidden` attribute:** `style.css` has one rule,
  `[hidden] { display: none !important; }`, so an element with `hidden`
  is hidden whatever `display` its class sets (`.rbtn` and `.rfield` are
  `display: flex`). Use the attribute, not `style.display`.
- **Answers on the buttons:** Arm, Disarm, the mode buttons and the
  emergency LAND / RETURN show the vehicle's answer (`send(cmd, btn,
  label)`, `showAnswers()`): `answer-ok` for 5 s, `answer-bad` until the
  button's next press, with the tooltip "Land: refused: denied by the
  vehicle; ...". Otherwise the tooltip is the button's `data-tip`.
- **Forced disarm:** when a Disarm comes back "denied by the vehicle"
  (`OxiBridge.denied`; Oxipilot refuses an unforced disarm in the air),
  a `confirm()` says the vehicle reports being in the air and that a forced
  disarm stops the motors at once and a flying vehicle falls; OK sends
  `force_disarm` (param2 21196). There is no other way to send it.
- **Land** is disabled, with the reason as its tooltip, without a live
  link or while the vehicle is disarmed (the vehicle refuses it then);
  `redraw()` updates it from the newest frame.
- **Connect** (`#btn-connect`): when the latest frame's source is not
  `"none"` it disconnects (`selectSource("none")`), otherwise it connects
  to the chosen source. `showLink(f)` colours it: `link-ok` (Connected),
  `link-wait` (source open, no data).
- **Port list** (`refreshPorts`): every 1.5 s while the serial source is
  selected, and when the list is opened. Keeps the current choice if it is
  still present, else the last used port (`localStorage` `oxideck.port`),
  else a newly appeared one.
- **Browser tree** (`.tree .node[data-sel]`): `vehicle`, `imu`, `baro`,
  `gnss`, `mag`, `wp:home`; the selection picks what `renderProps(f)`
  writes into `#props-body`.
- **Properties panel** (`renderProps`): built with `group(title, rows)`;
  a row value of `null` is shown as "not reported". BATTERY shows the
  voltage when `reported.battery`, the voltage per cell when
  `battery_cells` (the vehicle's `BAT_CELLS`) is set, the percentage and bar only when
  `reported.battery_pct` (else "not reported"). Alerts (`alerts(f)`):
  GCS log not recording, vehicle CRITICAL (with the last STATUSTEXT),
  battery under 30 % (only when the percentage is reported).
- **Timeline:** `history` holds the frames (`HISTORY_MAX` = 10 min at
  30 Hz); `live` / `cursor` select the frame shown (`shown()`); the
  slider, `#btn-live` and clicking an event (`seekTo`) move the cursor.
  The timeline is closed by default (Layout above).
  The history is cleared when the source changes or time goes back.
- **Status bar:** always from the newest frame, never from the cursor:
  link + source, mode (only if live and `reported.mode`), ARMED /
  DISARMED (`ARM ?` without a live link), battery (SYS_STATUS voltage if
  reported, with the percentage in front only if that is reported too,
  and `4S 3.95 V/cell` after it when `BAT_CELLS` sets the count; with
  `BAT_CELLS` 0 the vehicle counts the cells itself and does not report
  the count, so none is shown),
  parameter download (`params_received` / `params_total`, with ", about
  N s left" once it has run 2 s: `paramsLeft()`, also in the advisory),
  source time,
  frames per second.
- **3D view, HUD, compass, horizon:** `redraw()`; values are blanked
  (`--`) and the instruments greyed (`stale` class) without a live link;
  position-derived numbers need `reported.position`.
- **Keys** (FLY only, not while typing): 1 / 2 / 3 camera, 4 map, F fit,
  H home.
- **Camera moves** (`animateTo` in `viewport.js`): time-based, the larger
  of the two angle changes sets the duration at a 60°/s peak (smoothstep,
  40°/s mean), at least 0.6 s; the Chase follow turn is limited to 60°/s
  (MIL-STD-1472H 5.2.1.1.3). The default camera is Free (owner's choice).
- **Map scale and north** (`map.js`): a metric Leaflet scale bar bottom
  left and a fixed "N ↑" mark (`.map-north`) under the view tools.
- **Air traffic** (`ui/js/traffic.js`, back end `src-tauri/src/traffic.rs`):
  aircraft the vehicle forwards as MAVLink `ADSB_VEHICLE` (246), from its
  own ADS-B receiver. The back end keeps a table by ICAO address (fields
  used only when the message's validity flags say so; age = time since
  received + the report's `tslc`; dimmed after 5 s, removed after 20 s,
  at most 100 aircraft) and emits `traffic` at 2 Hz while there is any
  (once more, empty, when the last has gone): a snapshot with
  `own_position`, `own_altitude` and `entries` (most urgent first, then
  nearest), each with `icao`, `callsign`, `lat`/`lon`, `alt_m` and its
  `datum` (`qnh` or `gnss`), `heading_deg`, `speed_mps`, `climb_mps`,
  `squawk`, `simulated`, `age_s`, `stale`, `distance_m`, `bearing_deg`,
  `rel_alt_m` (its altitude minus ours, `GLOBAL_POSITION_INT.alt` MSL),
  `cpa_s`/`cpa_m` (straight-line closest approach while closing) and
  `level` (`none`, `advisory`, `warning`). On the map (`.map-traffic`, a
  Leaflet layer group on `mapView.leaflet()`): an arrow turned to the
  course (a dot without one), coloured by level (`lvl-advisory` yellow,
  `lvl-warning` red), dimmed when stale, with a label: callsign (else the
  ICAO address), relative altitude with a climb/descent arrow, absolute
  altitude with its datum, speed; the tooltip has the ICAO address,
  squawk, age and closest approach. The list (`#traffic-list`, right of
  the view, 3D or map) shows up to 12 rows (name, distance, bearing,
  relative altitude); a row click centres the map on it. Layers →
  *Air traffic (ADS-B)* hides both (`oxideck.traffic.show`). A rise in
  level is logged once as a `Traffic` event ("Traffic TCABC (4BA9C1):
  warning, 420 m at 053°, +80 m relative"). The levels go to the alert
  area as TRAFFIC WARNING / TRAFFIC CAUTION (with their sound); the map
  label and the list name them in words. Nothing is sent to the vehicle,
  and the 3D scene does not draw traffic. Nothing here has
  been tried with a real receiver; the tests use synthesised frames
  (`src-tauri/tests/traffic.rs`).

"Live" in `app.js` means `isLive(f)`: source not `"none"` and link
`Connected`. Without it the last values are not presented as current.

### PLAN

`mission.js`: a local plan (Takeoff, Waypoint, Land, Return) on a
home-centred NED grid, kept in `localStorage` `oxideck.mission.v1`, with
the core-mission checks (64 items, height 0..1000 m, take-off above 0,
hold 0..3600 s, first item take-off, unreachable items) and the default
fence drawn dashed. The Return leg uses `RTL_RETURN_ALT` once read
(`mission.params`). Upload, Download and Start are disabled: there is no
MISSION_* protocol in the back end.

### ANALYZE

A menu (`#anav button[data-asec]`, `showAnalyze(name)` in `app.js`,
remembered in `localStorage` `oxideck.analyze.section`) shows either
**Flight log** (`#lv-main`, the log viewer) or **Logs on the vehicle**
(`.asec[data-asec="vehicle-logs"]`, the `vh-logs` card that `vehicle.js`
renders while it is shown; see [Logs on the vehicle](#logs-on-the-vehicle)).
There is no MAVLink inspector or console yet.

`logview.js`: an Oxipilot `.oxl` flight log from a file, decoded in the
back end. Everything about it (the decoder, the schema policy, the page,
the commands) is in [log-viewer.md](log-viewer.md). Its ids start with
`lv-`; it has its own listeners on its stable elements (`#lv-charts`,
`#lv-overview`, `#lv-groups`, `#lv-events`, ribbon buttons) and one
delegated `document` click for `#lv-open-saved` in Logs on the vehicle.

### SETTINGS

A page of its own (`#settings-view`): one card per group, the fields of
each in a wrapping row (`.setfields`); the ids did not change. START VIEW: what opens when a vehicle connects
([start view](#start-view-on-connect)). THEME: *System / Dark / Light* (`#opt-theme`) and the accent (`#opt-accent`:
standard or blue; orange went with the 2026-11 themes because amber means
caution), both stored by `js/theme.js`; the MAP group
(`ui/js/mapsettings.js`): cache limit, refresh age and *Use the network*
(stored by the back end in `map.json`, written on change), cache usage,
*Clear cache*, *Providers* (a dialog: the bundled providers with what their
terms allow, and the user's own, added and edited there; [map.md](map.md)).
Scene layers live in the FLY view's Layers menu (`#layers`, stored in
`oxideck.view.layers`), which also holds the map's provider list and
*Offline area…*. The map stores `oxideck.map.provider`, `oxideck.map.view`
and `oxideck.view.map` (shown or not).

TRAFFIC (ADS-B) (`ui/js/traffic.js`): the alert thresholds
(`#tr-warn_h_m`, `#tr-warn_v_m`, `#tr-advise_h_m`, `#tr-advise_v_m`,
`#tr-cpa_time_s`), sent on change to the back end
(`traffic_set_settings`, checked by `AlertSettings::validate`; a refusal
shows in `#tr-error`) and stored in `oxideck.traffic.settings`, which is
sent again at start. *Warning*: within 500 m and 150 m of height.
*Advisory*: within 2000 m and 300 m, or a closest approach within 60 s
that passes within the warning distance (and the advisory height). An
unknown relative altitude counts as close. Why each default is what it is
is written beside it in `traffic.rs` (`AlertSettings`).

### SETUP

A grouped menu (`#vnav button[data-sec]`, group heads `.vnav-head` at
20 px over the 16 px entries; [configurator-design.md](configurator-design.md) 2):
START Overview (`summary`), Pre-flight checklist (`checklist`) · HARDWARE Frame and outputs (`motors`), Sensors
and calibration (`sensors`), Serial ports (`ports`), Battery (`power`,
disabled, later) · CONTROL Radio, Flight modes (`modes`), Safety · TUNE
Tuning · VIDEO VTX, OSD layout (`osd`) · ADVANCED Parameters (`params`), Vehicle details (`details`).
The section ids kept their old values. A mark after an entry
(`.mk[data-mk]`, `marks()` in `vehicle.js`, redrawn with the cards) says
`✓` done or `! check` where the state is known: Overview from the
pre-flight checklist (now polled every 500 ms on any SETUP page, not
only on Overview), Sensors and calibration from `ACC_OFF_*` / `ACC_SCALE_*`
(all at 0 / 1: not calibrated), Radio from RC frames; no mark when not
known. Each section starts with a page head (`.phead`: its name and one
line on what it is for). It shows one
`.vsec[data-sec]` at a time
(`showSection`, remembered in `localStorage` `oxideck.vehicle.section`).
Each section holds cards: `<section class="card">` with a header (a chip
says where the data comes from) and a `.card-body` whose id starts with
`vh-`. Card bodies are generated by `vehicle.js`, one function per card.

The SETUP ribbon: `#btn-oxiboot` (*OxiBoot*: restart into OxiBoot for a
firmware update, `PREFLIGHT_REBOOT_SHUTDOWN` param1 3, with a `confirm()`),
the smaller `#btn-romloader` beside it (*ROM loader*: param1 97, only to
install or recover OxiBoot itself, behind its own `confirm()` that says
the ROM loader can overwrite OxiBoot; Oxipilot ADR-0042),
`#btn-save-params` (same as *Save to the vehicle* on the Parameters page),
and two disabled buttons (Reboot, Flash).

## SETUP cards

"Lines" below are the latest STATUSTEXT of each kind, kept in `lines`
(see [STATUSTEXT kinds](#statustext-kinds)). "Card save" is the write
flow of every editing card, described in
[Parameter writes from the cards](#live-parameter-writes).

### Overview (section `summary`)

Six cards in two rows, following the mockup (owner's review of P1, "too
crowded"): attitude and sensors, then arming, board and firmware, and the
setup steps. The long lists have pages of their own (Pre-flight checklist,
Vehicle details); a button in each card opens them (`data-goto`, handled
in `vehicle.js` through `leaveOk`).

| Card (body id, function) | Shows | Uses |
|---|---|---|
| ATTITUDE (`card-attitude`, `js/live.js` `attitude`) | The FLY view's quad model (`OxiViewport.buildQuad`) turned by roll, pitch and yaw (three.js Euler order YXZ), seen from behind and above, over a level ring; roll, pitch and yaw as 24 px digits; *Zero yaw (view only)* turns the drawing so the nose points away now (the vehicle is not changed). Dimmed with a sentence when ATTITUDE is older than 1 s; without WebGL only the digits | `frame.roll_rad`, `pitch_rad`, `yaw_rad`, `attitude_us`; drawn only while Overview is shown |
| SENSORS (`vh-sensortiles`, `sensorTiles()`) | Gyro, accelerometer, compass, barometer, GNSS (+ satellites), receiver (+ channels, link quality), battery (+ volts): "✓ healthy", "! not healthy" / "! not enabled" or "– not present", the title bar lamps' codes in words; "not reported" before the first SYS_STATUS or when it is older than 3 s | `frame.sensors`, `sensors_us`, `reported`, `gnss_sats`, `rc_count`, `rc_lq_pct`, `battery_v` |
| ARMING (`vh-ovcheck`, `ovCheck()`) | The verdict (READY / NOT READY / NOT CONFIRMED), the vehicle's own pre-arm reason, only the items not ready with their reason, then "n ready · m not confirmed" and *Open full checklist* | the same `checklist` as the full card |
| BOARD AND FIRMWARE (`vh-ovboard`, `ovBoard()`) | Four rows: boot status, reset cause (WATCHDOG / BROWNOUT flagged, with the arming note), firmware stamp and where it runs, "Version: not sent by the firmware" with `GAP F-2`; *Vehicle details* | lines `boot`, `firmware` |
| SETUP STEPS (`vh-ovsteps`, `ovSteps()`) | Sensors and calibration, Radio, Pre-flight checklist: "✓ done", "! check" or "not known yet", each with *Open*; the guided Setup flow replaces it (P5) | `markState()` (the menu marks) |

### Pre-flight checklist (section `checklist`)

| Card (body id, function) | Shows | Uses |
|---|---|---|
| PRE-FLIGHT CHECKLIST (`vh-preflight`, `preflightCard()`) | A summary bar (READY green / NOT READY red / NOT CONFIRMED amber, with counts), under it the vehicle's own refusal reason while its `prearm:` lines arrive ("Vehicle would refuse to arm: ...", `Checklist::prearm`), and one row per item: dot, label, state (ready / not ready / unknown), the reason under it; the card border turns green only when the list is ready. The items and how each is derived: [contract.md](contract.md#pre-flight-checklist) | Tauri `preflight` (the back end's `preflight::Checklist`), polled every 500 ms while any SETUP page is shown (the menu marks and the Overview use it); `checklist` is in the render key |

### Vehicle details (section `details`, ADVANCED)

| Card (body id, function) | Shows | Uses |
|---|---|---|
| BOARD AND FIRMWARE (`vh-board`, `board()`) | Boot status, reset cause (WATCHDOG / BROWNOUT flagged: arming refused until a deliberate restart), heartbeat state, firmware integrity stamp, where the firmware runs (*Runs from*: `L1 slot A` under OxiBoot; `slot A, interim` or `at 0x...` flagged), one "Version, board, UID: not sent by the firmware" line with `GAP F-2` (it was two "awaiting" rows), baro, serial ports result, parameter storage result (and *Stored values not applied* when the firmware says some were), control loop timing (last / worst step against the 1000 µs period, overruns, IMU errors, a bar), estimator and worst-step bench lines | Lines `boot`, `firmware`, `baro`, `ports`, `params`, `loop`, `est`, `step`; `frame.vehicle_critical`, link |
| ESTIMATOR AND SENSORS (`vh-est`, `estimator()`) | One "Estimator flags: not reported by the firmware" line with `GAP F-13` (it was six "not reported" rows), IMU ("answered at boot" if the boot line starts with `Oxipilot `), baro line, GNSS satellites, compass from SYS_STATUS | Lines `boot`, `baro`; `frame.reported.gnss`, `frame.gnss_sats`, `frame.sensors` |
| CORE EVENTS (`vh-events`, `coreEvents()`) | Static: the core's event categories | nothing |
| COMPLIANCE (`vh-compliance`, `compliance()`) | Static placeholder: geofence defaults, Remote ID, national UAS compliance (planned, plan Phase 3) | nothing |

### Flight modes

| Card | Shows | Uses |
|---|---|---|
| SWITCHES AND FLIGHT MODES (`vh-modes`, `modes()`) | Switch rows (`SWITCHES`: `RC_ARM_CH`, `RC_MODE_CH`, `RC_RTL_CH`, `RC_KILL_CH`; 0 = not used) with live position (low < 1300, high ≥ 1700), six mode slots `RC_MODE1..6` (options `MODES`: 1 Manual .. 6 Return) with pulse bands from `SLOT_EDGES` (1230, 1360, 1490, 1620, 1750) and the live slot highlighted, stick rows (`STICKS`: `RC_MAP_ROLL`, `RC_MAP_PITCH`, `RC_MAP_THR`, `RC_MAP_YAW`), a clash warning when two functions share a channel; *Detect* buttons | Parameters above; `frame.rc_channels`, `frame.rc_count`, `frame.armed`; **card save** (`.livesel`, `.detect`) |

**Kill and return bands** (the "KILL AND RETURN BANDS" group of the same
card; Oxipilot PR 129, DL357; [configurator-design.md](configurator-design.md)
7). Shown when the vehicle reports `RC_KILL_LO` / `RC_RTL_LO`. For each
function (`bandRow`):

- A bar over 900..2100 µs (`.bandbar`), ticks at 1000 / 1500 / 2000 and
  dashed ones at the 1300 / 1700 switch thresholds, the band from LO to HI
  shaded and hatched, the live pulse of the function's channel as a
  cursor (`.bcur`).
- The state in words and a mark: "■ ACTIVE · n µs" (amber), "□ inactive ·
  n µs", "inactive · no signal (on RC loss both are inactive)" or "no
  channel: set one above". The switch rows above say ACTIVE / inactive for
  these two as well. Active means LO <= pulse < HI, and HI 2100 also takes
  pulses at and above 2100 (`bandOn`), as the vehicle decides.
- Two grips (`.bh`, 24 x 40 px) for the ends: dragged in 25 µs steps
  (`bandFromX`), each kept 25 µs inside the other (`bandMove`); the card is
  not redrawn under the pointer (`bandDrag`), the values are staged on
  release. Arrow keys on a focused grip move it by 25 µs. Two number
  fields (`.livenum`, step 25) take typed values.
- LO >= HI (only possible by typing) is listed under the bars and blocks
  the card's Save (`bandErrors`, part of `cardErrors("vh-modes")`): the
  vehicle refuses arming with it. The grips are disabled while armed; the
  vehicle takes these values only disarmed.
- **Detect** on the Return or Kill row: once the channel is found, the
  band of the position the switch was moved to is proposed and staged
  (high: 1700..2100, middle: 1300..1700, low: 900..1300), with a line
  saying so.

`CARD_PARAMS["vh-modes"]` takes `RC_(KILL|RTL)_(LO|HI)` too, so the
card's Save writes them with the switches and slots.

### Safety

Configurator P4 added the first two cards
([configurator-design.md](configurator-design.md) 3.10). Their choices are
radio rows (`.sfrow`: the number and name, a "vehicle default" chip from
`js/parammeta.js`'s default, the consequence in one line under it),
staged and written by the card's Save (card save; the bar says "Disarm
first" while the vehicle is armed, because it takes these disarmed). A
parameter the firmware does not have shows "not on this vehicle's
firmware". Turning launch control on, or airmode to 2, opens a critical
dialog first (`OxiDialog.confirm`; Cancel puts the choice back); going
back to the vehicle's own value asks nothing.

| Card | Shows | Uses |
|---|---|---|
| CRASH GUARDS (`vh-crash`, `crashGuards()`) | `CRASH_AIR` 0..3 (off; launch window; whole flight; whole flight and Manual in the launch window) and `CRASH_GND` 0..3 (off; no take-off within 10 s; impact latches landed and upside down disarms; impact disarms), each with its consequence; a note that PX4 behaves as 1 / 1 and that which guard disarmed is not reported in a fixed form (gap F-11) | parameters `CRASH_AIR`, `CRASH_GND` (`.liveradio`); card save |
| LAUNCH AND AIRMODE (`vh-launch`, `launchAirmode()`) | `LAUNCH_CTL` as a switch (`.liveswitch`) with what on and off do, and while on a caution box "a stick move on the ground can spin the motors up. Keep clear of the propellers."; `AIRMODE` 0..2 (thrust only lowered; roll and pitch may raise thrust; yaw too) | parameters `LAUNCH_CTL`, `AIRMODE`; card save; the confirm dialog |
| FAILSAFE CHAIN (`vh-failsafe`, `failsafe()`) | RC loss → Hold → Return → Land → Descend → Disarm with the vehicle's values, other triggers (static text) | Parameters `RC_TIMEOUT_T`, `FS_HOLD_T`, `RTL_CLIMB_VEL`, `RTL_RETURN_ALT`, `RTL_LOITER_T`, `FS_DESCENT_VEL`, `DISARM_IDLE_T` through `pv(name, unit)` (a missing one shows `NAME ?`) |

### Ports

| Card | Shows | Uses |
|---|---|---|
| PORTS (`vh-ports`, `ports()`) | One select per UART whose `SERn_ALLOW` > 0 (n = 1..6): *Board default* (-1) and the roles whose protocol bits fit the port (`ROLES`: 0 none, 1 telemetry, 2 RC receiver, 3 GPS, 4 VTX control), then *Save and reboot* | Parameters `SERn_ALLOW` (read-only, board), `SERn_FUNC`; **card save** with *Save and reboot* (`.portsel`) |

`SERn_ALLOW` bits: 1 MAVLink 2, 2 CRSF, 3 SBUS, 4 UBX, 5 SmartAudio,
6 Tramp (`RC_BITS` = bits 2 and 3).

### Radio

| Card | Shows | Uses |
|---|---|---|
| RECEIVER (`vh-rcproto`, `rcProtocol()`) | `RC_PROTO`: board default, then the protocols (`RC_PROTOS`: 1 CRSF / ExpressLRS, 2 SBUS) the RC-role port can carry (all ports' bits while no port has the RC role), plus the current value | Parameters `RC_PROTO`, `SERn_ALLOW`, `SERn_FUNC` (staged values count); **card save** with *Save and reboot* |
| RATES AND EXPO (`vh-rates`, `rates()`) | Roll/pitch and yaw curves `rate = max * ((1 - e) x + e x^3)` with the live stick as a dot, number fields | Parameters `ACRO_RATE`, `ACRO_EXPO`, `ACRO_YAW_RATE`, `ACRO_EXPO_Y`, `RC_MAP_ROLL`, `RC_MAP_YAW`; `frame.rc_channels`; **card save** (`.livenum`) |
| RC INPUT (`vh-rc`, `rcInput()`) | Channel count, link quality, 16 bars in one column over 900..2100 µs with the value as a marker, ticks at 1000 / 1500 / 2000 and dashed switch thresholds at 1300 / 1700; the value in µs; for a channel that is not a stick its position in words (low < 1300, mid, high ≥ 1700; the mode switch: "slot n"); each channel named by the function mapped to it (`rcName`) or `AUXn` | `frame.reported.rc`, `rc_count`, `rc_lq_pct`, `rc_channels`; parameters `RC_MAP_*`, `RC_*_CH` |

**Detect** (`detectStep`, run on every frame): pressing *Detect* stores a
copy of the channels; the first channel that then moves more than 300 µs
from that copy is staged for the parameter (card save: sent by *Save*). It stops after
15 s, when the link drops, or when the vehicle arms; it is refused while
armed.

### Actuators

Oxipilot ADR-0048 stage AO7. The section keeps its id `motors` and the
card body `vh-motors`.

| Card | Shows | Uses |
|---|---|---|
| ACTUATORS (`vh-motors`, `motors()`) | Metadata line (`metaBlock`): on the user page one neutral note (outputs from the vehicle, or from OxiDeck's own tables); with SETTINGS → DEVELOPER → *Developer tools* (`#opt-dev`, `localStorage` `oxideck.developer`, off by default) which `actuators.json` is in use or why none, *Load metadata files* `#m-meta-load` / `#m-meta-file`, *Ask the vehicle again* `#m-meta-ask`; propeller warning with the safety checkbox (`#m-props`), an armed warning, frame select (`#m-frame`), the frame picture (`frameSvg`: each position with its output(s), expected spin; clickable after a test), a warning when a position has not exactly one output, live output bars, test throttle slider (`#m-thr`, 1 .. limit, default 8 %) with its limit (`#m-cap`: 8, 15 or 25 %, default 8), then per timer group (with metadata) or flat (without): one row per output (`outRow`): OUTn and its board label, *Hold to spin* (`.spinbtn[data-out]`), function select (`.mselect[data-out]`), *reversed* (`.revbox[data-bit]`, OUT1..OUT8), a duplicate-motor note | Tauri `component_metadata`, `request_component_metadata`, `motor_test`; parameters `FRAME_TYPE`, `OUT1_FUNC..OUT16_FUNC`, `MOT_REV`; `frame.motor_out`; **card save** (*Save and reboot*) |

- **Metadata.** While the section is shown and the link is up,
  `pollMeta()` reads the vehicle's last `COMPONENT_METADATA` once a second
  and, when there is none, asks once per link (`MAV_CMD_REQUEST_MESSAGE`
  param1 397). The vehicle does not serve the files (ADR-0048 section 4):
  the build writes `general.json` and `actuators.json` beside the
  firmware, the user loads them once, and `OxiActuators` keeps them in
  `localStorage` (`oxideck.metadata.v1`) by CRC-32. The general file is
  found by the CRC the vehicle sent, `actuators.json` by the CRC the
  general file names; a file whose CRC does not match is never used.
  **MAVLink FTP hook:** when the files for the vehicle's CRC are not
  cached, `pollMeta()` calls `OxiActuators.fetchFromVehicle(ref)` once per
  CRC; it returns null today. When the firmware serves the files over
  MAVLink FTP (as PX4 does), that function fetches them and the card
  needs nothing else. Loading by hand is a developer tool only.
  Without a match the card works as before ADR-0048: OxiDeck's own
  `FRAMES`, outputs OUT1..OUT8, functions -1, 0 and the frame's motors.
- With the metadata: the outputs and their labels come from `outputs_v1`
  (one block per timer group with its protocol and what the timer can
  run; the protocol is shown, not set: `OUT_TIMk` is ADR-0048 AO3), the
  function list from `functions_v1`, the frames from `mixer_v1` (a rotor
  in the same place as in `FRAMES` keeps that table's name). `FRAMES`
  stays as the fallback, with its self-check (`frameErrors`).
- `OUTn_FUNC` = -1 means the board file's motor order; the metadata does
  not carry the board file's `positions`, so `defaultOut(k)` is a guess
  for the picture (quad X: the k-th motor pin follows Betaflight's
  numbering; other frames: motor pin n -> motor n; a servo pin: no motor)
  and the card says so while any output is -1. `assignMotor(k, pos)`
  gives output k the function and gives the output that had that motor
  k's old one, writing both explicitly.
- **Save.** `OUTn_FUNC` and `FRAME_TYPE` apply at the next boot (ADR-0048
  3.3 rule 2), so the card is a reboot card: *Save and reboot* writes each
  value, waits for its answer, then stores (`PREFLIGHT_STORAGE`) and the
  vehicle restarts. Disabled while armed ("Disarm first").
- **Motor test:** on its own page since P3, [Motor check](#motor-check).
  Frame and outputs keeps the frame, the picture, each output's function
  and *reversed*; its steps point to Motor check (`data-goto`).

### Outputs (was Motor check)

Section `motorcheck` (HARDWARE, after Frame and outputs; menu and head
"Outputs" since the owner's decision of 2026-11-29; configurator
P3, [configurator-design.md](configurator-design.md) 3.4). Card body
`vh-motorcheck`, `motorCheck()` in `vehicle.js`; a reboot card
(`CARD_PARAMS`: `MOT_REV`, `OUTn_FUNC`, shared with Frame and outputs).

- **Acknowledgement** (`#m-props`, `.mprops`, at the alert size in a red
  frame): everything below is disabled until it is ticked. The first tick
  in an OxiDeck session opens "PROPELLERS OFF?" (`OxiDialog.confirm`, the
  confirm button set apart, Enter never confirms); later ticks in the same
  session do not ask again. Leaving the section, unticking, the vehicle
  arming or the link dropping clears it.
- **Test limit** (`#m-cap`): 8, 15 or 25 %, the top of every slider.
- **One column per motor output** (`.mcol`, in motor order M1, M2 ...):
  the motor and its output and position, the level in digits, a vertical
  level slider (`.mlevel`, up is more; it only sets `levels[k]`, never
  runs a motor; not redrawn while dragged, `levelDrag`), the output's live
  bar and µs from `SERVO_OUTPUT_RAW`, and **HOLD TO RUN Mn**
  (`.spinbtn.mhold`, 60 px high; amber and "RUNNING Mn" while held).
- **Hold to run:** `startSpin(k)` sends `motorTest(k, levels[k], 0.5)`
  (`MAV_CMD_DO_MOTOR_TEST`: param1 output 1-based, param2 0, param3
  percent, param4 0.5 s) at once and every 250 ms; `stopSpin()` sends 0 %
  on pointer up or cancel, Escape or Space, window blur, leaving the
  section, unticking the box, an error, the vehicle arming or the link
  dropping. One output at a time (`spinning`). The back end refuses a
  non-zero test of an armed vehicle (the stop always goes out).
- **STOP ALL** (`#m-stopall`, red, 60 px): stops the held motor and sends
  0 % to every motor output; enabled whenever the box is ticked and the
  link is up.
- **Run all motors:** disabled, "the vehicle tests one output at a time",
  `GAP F-5`.
- **After a run** (`lastSpun`): "OUTn just ran. Did it turn as the arrow
  shows?" *As drawn* (no change) or *Opposite* (flips the output's
  `MOT_REV` bit, staged), and the frame picture, whose motors are buttons:
  clicking the one that turned assigns the output to it (`assignMotor`).
  *Save and reboot* writes, stores and restarts, as on Frame and outputs.
- **All outputs** (`outputsTable()`, under the motor test): every output
  the board drives (`boardOutputs()`: the metadata's channels when it is
  loaded, else OUT1 up to the highest output whose `SERVO_OUTPUT_RAW`
  value is not 0, outputs 1..8 only (the frame does not carry the
  message's extension fields), else the frame's motor outputs), with a sentence saying
  which source was used.
  - The timer groups (`.otg`): the protocol set by `OUT_TIMk` (0 the board
    file's, -5/-4/-3 DShot150/300/600, -1 OneShot125, 50..490 PWM Hz) and
    the one in use from the vehicle's `OUT_TIM D600 P400` line (kind
    `outtim`; `!` refused, the board protocol kept), the members from the
    metadata. Without metadata, which output is in which group is a
    `GAP F-3` line and the group column shows "?".
  - One row per output (`.otrow`): OUTn and its metadata label, the
    function from `OUTn_FUNC` (`funcText`: board default with the motor it
    resolves to, or "servo" for a metadata servo pin; None; Motor n; a
    code the metadata names), the group, the live µs, and the test: a
    motor points to its HOLD TO RUN column above, none says "no function",
    a non-motor function shows `GAP F-15`. Functions are changed on Frame
    and outputs (a `data-goto` button).
  - What the firmware lacks, one line each: servo functions, min / trim /
    max, fail value and reverse (`GAP F-14`, ADR-0048 AO4), a servo test
    (`GAP F-15`), and on a Cube (metadata board name) the MAIN 1..8 outputs
    of the IO co-processor (`GAP F-16`, AO8). Nothing is faked: no slider
    is drawn for a command the vehicle lacks.
  - Every Motor check safety rule stays as it was.
- **Motor idle** (card `vh-idle`, `motorIdle()`; owner's request): `MOT_IDLE`
  as a percent of full command (0.055 = 5.5 %, field `.idlepct`, 2..20 %,
  step 0.5), staged as the fraction and written by the card's own Save
  (not a reboot card; refused while armed). A caution line: too low and a
  motor can stop in a fast descent, too high and the vehicle will not come
  down at low throttle. **HOLD: SPIN AT IDLE** (`.idlebtn`, a `.spinbtn` with
  `data-idle`) runs the chosen motor (`#idle-out`) through the same motor
  test at the staged idle (`startSpin(k, pct)`, `spinPct`), with every rule
  above: disabled until the acknowledgement is ticked, while armed or
  without a link, and when the idle is above the test limit (with the
  reason); release, Escape, Space or blur stop it. Dynamic (rpm-based)
  idle is a `GAP F-17` line.

### Tuning

| Card | Shows | Uses |
|---|---|---|
| TUNING (`vh-tuning`, `tuning()`) | Number fields for the rate gains (`RATE_RP_P/I/D`, `RATE_Y_P/I`), the two gyro cut-offs (`GYRO_LPF_HZ`, `GYRO_DLPF_HZ`) and the hover thrust (`THR_HOVER`), introduced as "parameters to look at if the base values do not hold"; a line saying whether the hover thrust is still at the base value 0.5 (nothing learned yet) or has been set or learned; a symptom / parameter / direction table (`TUNING_HINTS`), as the autopilot's first flight and tuning page | Parameters above through `numField` (card save, `.livenum`), `cardBar()` and `liveSave()`; a missing parameter drops its field, none at all shows "not reported" |

The hints are generic: no vehicle, preset or per-vehicle value is in the
page or the code. The same `hoverUnlearned()` check adds a note to the
pre-flight checklist card: a new vehicle's first flight should be in
Stabilize, a few seconds of hover above 1 m, so the hover thrust is
learned before height hold or a commanded take-off. The note disappears once `THR_HOVER` differs from 0.5.

### Sensors

| Card | Shows | Uses |
|---|---|---|
| ACCELEROMETER CALIBRATION (`vh-accel`, `accel()`) | Six side tiles (`ACC_SIDES`: level, upside down, nose up, nose down, left, right) ticked from the vehicle's flags, *Start calibration* (`.accelcal`), offsets and scales, a "not calibrated" note when they are 0 / 1 | Parameters `ACC_OFF_X/Y/Z`, `ACC_SCALE_X/Y/Z`; lines `accside`, `acccal`; Tauri `calibrate_accel`, then `request_params` |
| LIVE READINGS (`card-livegyro`, `js/live.js` `gyroGraph`) | Gyro roll, pitch and yaw rates (deg/s) over the last 10 s, roll solid, pitch dotted, yaw dashed (line style as well as colour), the latest values as digits, *Scale* ±10 / ±100 / ±1000 deg/s (fixed, default ±100), *Pause* / *Resume*; dimmed with a sentence when ATTITUDE is older than 1 s or there is no link. Accelerometer and barometer rows say "Not sent by this firmware" with `GAP F-1` | `frame.rate_rps`, `frame.attitude_us` (one point per new ATTITUDE); drawn only while the section is shown |
| GYRO CALIBRATION (`vh-gyro`, `gyro()`) | Live body rates (±5 deg/s bars), *Calibrate gyro* (`.gyrocal`), the vehicle's answer | `frame.rate_rps`; line `gyrocal`; Tauri `calibrate_gyro` |
| BOARD ALIGNMENT (`vh-align`, `boardalign.js`, its own render and key) | By hand: `BRD_ROT` as a named list, the three offsets (-180..180 deg), each staged with its mark, then the card bar *Save and restart (n)* / *Revert*. Two poses: *Start* (level), progress of the still second, *Measure pose 2* (nose up) or *Level only*, the found values beside the current ones, a nose-direction checkbox when the forward moves over 45 degrees, *Use these values* (behind that checkbox) stages them in the form. Then the write: Save, each answer per parameter, store only when all are confirmed, *Restart now* / *Later*, the level check and the "repeat the calibrations" reminder after a change of `BRD_ROT` | Parameters `BRD_*`, `MAG_ROT`; `frame.roll_rad`, `pitch_rad`; Tauri `board_mounting_check`, `align_start`, `align_pose2`, `align_level_only`, `align_cancel`, `align_status` (polled every 200 ms while shown), `set_param`, `save_params`, `reboot`; **card save** with *Save and restart* |

Board alignment: the arithmetic and the stillness test are in the back
end (`src-tauri/src/board_align.rs`, the session in `align_session.rs`,
fed by the hub every tick; tests in `tests/board_align.rs`), following
Oxipilot's book contract ("The ground station's alignment tool",
ADR-0045). The page only drives the steps and writes the result.

Board alignment's card save (`boardalign.js` `stage`, `save`, `revert`):
a field is staged as it is typed (an empty one as "not a number") and
the card is drawn again when the field is left. *Save and restart* is
disabled with nothing staged, while a value is out of the
`js/parammeta.js` range, without a link, while armed ("Disarm first") and
before the four `BRD_*` are reported. It then asks the back end's
`board_mounting_check` (a refusal is "not sent: reason", nothing is
written), writes each staged value (and any the check normalised) with
`set_param`, waits up to 2.5 s for its `PARAM_VALUE` answer and marks it
confirmed, refused or no answer. Only when all are confirmed does it call
`save_params` and show *Restart now* / *Later* (the restart step, as
Ports and Receiver's *Save and reboot*); otherwise "n of m confirmed by
the vehicle; nothing stored, no restart". A confirmed or refused value
is dropped from the staged ones, an unanswered one stays.

Accelerometer: after an accepted start, a 200 ms timer waits until an
`acccal` line arrives, the link drops or the vehicle arms. A line
containing `done` sets `accelDone`: the six `ACC_*` parameters are marked
unsaved and the list is read again, so *Store and restart* appears.
Gyro: a 200 ms timer waits up to 5 s for a `gyrocal` line.

### VTX

| Card | Shows | Uses |
|---|---|---|
| VIDEO TRANSMITTER (`vh-vtx`, `vtx()`) | TRANSMITTER: protocol, channel, power (or pit mode) parsed from the `vtx` line, or "no answer". SETTINGS: protocol (`VTX_PROTO`), band (`#vtx-band`) and channel (`#vtx-chan`), power level (`VTX_LEVEL`, labels from the `vtx levels` line and the table), power limit (`VTX_POWER`, disabled while a level is chosen), `VTX_LOW_DISARM`, `VTX_PIT` (`.livebox`). VTX TABLE: name, import (`#vtx-import` → `#vtx-file`), back to standard (`#vtx-std`) | Parameters `VTX_POWER` (presence gate), `VTX_PROTO`, `VTX_BAND`, `VTX_CHANNEL`, `VTX_FREQ`, `VTX_LEVEL`, `VTX_LOW_DISARM`, `VTX_PIT`; lines `vtx`, `vtxlv`; **card save** |

The VTX table lives in OxiDeck (`localStorage` `oxideck.vtx.table`),
default `STANDARD_TABLE` (bands A, B, E, F, R). `importVtxTable` reads a
Betaflight VTX table JSON (`vtx_table.bands_list`,
`powerlevels_list`). `setVtxChannel(bi, ci)`: a band equal to a standard
factory band (`stdBand`) is written as `VTX_FREQ` 0 + `VTX_BAND` +
`VTX_CHANNEL`; any other as `VTX_BAND` 0 + `VTX_FREQ`.

### Video / OSD

| Card | Shows | Uses |
|---|---|---|
| VIDEO / OSD (`vh-osd`, `osd.js` `bodyHtml()`) | Tools row: Video (`.osd-set[data-name=OSD_VIDEO]`: Auto / PAL / NTSC), Font (`OSD_FONT`: ASCII only / Betaflight font symbols), *Reload* (`#osd-reload`); the card bar (*Save (n)* / *Revert*, `vh-osd`); the store row (*Store and restart*, `#osd-save`) with the unsaved count; a status line (`OSD_STATUS` in words, PAL or NTSC screen, a forced standard that differs from the camera, a request error); the screen (`#osd-grid`, 30 x 16 cells of 20 x 28 px; rows 13..15 hatched "not on an NTSC screen" when the screen is NTSC) with one `.osd-el[data-name]` per element drawn as its sample text at its footprint (horizon and crosshair around their centre, horizon in a dashed 9 x 9 box), and the list (`.osd-lrow`: shown checkbox `.osd-show`, label with its mark (`*` unsaved, `changed`, the range error, "waiting for the vehicle...", the answer), column and row, `→ 12` when drawn on another row) | Tauri `osd_layout` (`osd::Layout`, polled every 250 ms while the section is shown), `osd_request`, `osd_place`, `osd_set`, `save_params`; **card save** |

States before the grid, each one sentence instead of an empty grid:
browser page (needs the app and a link), no link, asking (also sent by
the page: `osd_request` when the layout says `NotRequested`, at most every
2 s), `NoAnswer` ("does not answer as an OSD (component 157)", with *Ask
again*), `Loading` (received / total), `OSD_STATUS` 0 ("No OSD on this
vehicle"), no `OSD_*_POS` names.

**Elements** are the `OSD_*_POS` names the vehicle reports, in index
order; label, sample text and footprint come from the back end
(`osd::info`): the names of Oxipilot ADR-0027 have their own, any other
gets its middle word as sample (`OSD_RSSI_POS` → `RSSI`) and "(not known
to this OxiDeck)". Hidden elements stay on the grid, faded, so they can
still be moved. An element whose row is past the NTSC screen is drawn on
row 12 with an amber underline (the vehicle's rule).

**Write model:** the [card save](#card-save-in-detail) of the other SETUP
cards. A change is staged in `pending` (name -> value; an element as its
packed `shown * 1024 + row * 32 + col`) and drawn at once, marked
`changed` (a dashed accent box on the grid, the word in the list);
nothing is sent until the card's *Save*, so the goggles show a change
only after Save (the vehicle draws a saved value within 100 ms). The help
text under the grid says so.

- **Drag** (`pointerdown` on `.osd-el`, pointer capture, `pointermove`
  snaps to cells and clamps with `clamp()`, the same rule as `osd::clamp`;
  nothing is re-rendered while dragging): on release the new cell is
  staged.
- **Arrow keys** on the focused grid move the selected element one cell
  (clamped) and stage it. Escape drops the selection.
- **Checkbox** stages the same position with the shown bit changed; the
  **selectors** stage `OSD_VIDEO` / `OSD_FONT`. A value equal to the
  vehicle's is no change.
- **Save** (`save()`): disabled with nothing staged, while a staged value
  is outside its `js/parammeta.js` range (the OSD table's entries:
  `OSD_VIDEO` 0..2, `OSD_FONT` 0..1, `OSD_*_POS` 0..1533) and without a
  link. Each element goes through `osd_place(name, col, row, shown)`
  (which clamps again in the back end, packs and sends), each setting
  through `osd_set`; `req[name] = { want, base, at }` waits until its
  `updates` grows (`settle()`, also run by the Save itself, which reads
  `osd_layout` while it waits). The mark says "confirmed by the vehicle",
  "refused by the vehicle: it keeps column c, row r", "no answer from the
  vehicle; still pending" (after 2.5 s; the value stays staged) or "not
  sent: reason"; the bar "n of m confirmed by the vehicle". **Revert**
  drops the staged values.
- **Unsaved** (`*`) is the back end's (`ComponentParams.unsaved`: differs
  from the values when the list was first complete on this link, or at
  the last accepted save), so changes made over MCP count too. *Store and
  restart* (`#osd-save`, enabled with unsaved values, a link and the
  vehicle disarmed) is `saveParams()`: the autopilot's
  `PREFLIGHT_STORAGE`, which stores the OSD table with the core's;
  Oxipilot restarts, the link comes back and the page reads the list
  again by itself.
- **Leaving** the section with staged values asks first (the leave
  dialog of [card save](#card-save-in-detail), rows "column c, row r ->
  column c', row r'").
- There is **no reset to defaults**: the vehicle has no command for it.

When the link drops, unanswered writes and staged values are dropped
(the vehicle may restart).

### Firmware update

Section `firmware` (HARDWARE, first; `js/firmware.js`; back end
`src-tauri/src/fwimage.rs`, `dfu.rs`, `flash.rs`). The ribbon's *Flash*
opens it. The owner's bench path it replaces: *OxiBoot*, then
`dfu-util -d 1209:0001 -a firmware -D file.img`.

- **1 · Image:** *Choose image…* (`firmware_open`: the native dialog on
  Windows, filter `.img`) reads the file in the back end and shows its
  header (`fwimage::parse`): kind (a packed image, or a bare stamped
  firmware that OxiBoot does not take), version, chip (from the device
  id: `0x413` STM32F405/407, `0x450` STM32H743/753 ...), flash layout id,
  board class (0: any board with this chip), vehicles, minimum OxiBoot,
  size, the inner `OXFWSTMP` stamp's CRC-32 with "matches" or "does NOT
  match" (recomputed here), and the SHA-256 TLV, recomputed with `sha2`
  over the header, firmware and protected TLVs ("matches" or not; a
  mismatch is a row of the identity check, and OxiBoot checks it again
  after writing). USB through `nusb` (`dfu_usb.rs`). A file that is not an image says why.
- **2 · Flash:** one button (60 px), disabled with the reason in words
  while no image is chosen, the file is not an image or its CRC fails,
  or the vehicle is (or was last seen) armed. A critical dialog first
  (image, file, vehicle state; Enter never confirms). Then
  `firmware_flash` starts `flash::Session` on its own thread and the page
  polls `firmware_status` every 300 ms. Five steps, each marked "✓ done",
  "● now", "✗ failed", "■ stopped" or "–":
  1. *Restart into OxiBoot* (`PREFLIGHT_REBOOT_SHUTDOWN` param1 3; skipped
     when OxiBoot is already on USB; refused while armed, also in the back
     end);
  2. *Find OxiBoot on USB* (`1209:0001`, up to 20 s, the time left shown);
  3. *Check the image against the board* (`fwimage::check` against
     OxiBoot's product string `OxiBoot 0.1.0 dev=413 layout=L1-570b8902
     board=geprc-f405-hd`: kind, chip, layout, minimum OxiBoot, stamp; a
     table with "✓ fits" / "✗ does not fit"; any misfit stops here and
     nothing is written);
  4. *Write the image* (DFU 1.1 to the alternate setting named
     `firmware`, its `wTransferSize` per block; a bar with bytes, percent
     and, after 2 s, the time left; *Cancel* sends `DFU_ABORT`, after
     which OxiBoot stays on USB for a new write);
  5. *Board restarts, link comes back* (up to 40 s; OxiBoot resets after
     the last block, which `dfu.rs` takes as the expected end, as dfu-util's
     exit 74 after "Download done").
  A failure says why and what to do (a sticky box); OxiBoot's DFU status
  codes are in words (`dfu::status_text`, e.g. `errTARGET`: the board
  refused an image for another chip; nothing was erased).
- **Show USB devices** (`firmware_usb_list`, `dfu_usb::report`): every
  device `nusb` lists (VID:PID, product string, driver, the interfaces
  the platform lists) and, for each `1209:0001`, whether it is OxiBoot
  (its DFU interface) or why not. When OxiBoot is not found in step 2,
  the error lists the `1209:0001` devices seen the same way. On Windows
  `nusb` 0.1 lists interfaces only for composite devices; OxiBoot (one
  interface, bound straight to WinUSB) is recognised from its
  configuration descriptor (`dfu_usb::dfu_interface`), and a composite
  device (the firmware's CDC, a Cube on the same VID:PID) is never
  opened for this.
- **Not on this page yet** (LATER lines): the board image (DFU alt 1), OxiBoot
  itself (alt 2, Developer tools only when it comes), the Cube Orange's
  shipped bootloader (`.apj` through `tools/bench/cube-flash.sh`).

### Logs on the vehicle

Shown in ANALYZE → Logs on the vehicle (moved from the vehicle menu on
2026-11-24); rendered by `vehicle.js` like the SETUP cards.

| Card | Shows | Uses |
|---|---|---|
| FLIGHT LOGS ON THE VEHICLE (`vh-logs`, `logsCard()`) | A red note when the vehicle is armed (or refused because it was), *List logs* (`#lg-list`), *Cancel* (`#lg-cancel`) while a transfer runs, the client's message, one row per log (id, "this boot" for the last, size, recording time or "-", *Download* `.lg-get[data-id]`), for the log being or last downloaded a progress bar, received / size, speed with the time left, requests (and how many asked again for missing pieces, repeated pieces ignored), and after a save the path with *Show in folder* (`#lg-reveal`) | Tauri `log_status` (`vehicle_logs::LogStatus`), polled every 250 ms while the Logs section is shown; `log_list`, `log_download` (opens the "Save as" dialog first; `false` when the user closed it), `log_cancel`, `log_reveal` (reveals only the path the back end saved to) |

Buttons are disabled without a link, while a transfer runs and while the
vehicle is armed. The transfer itself runs in the back end
(`src-tauri/src/vehicle_logs.rs`), so leaving the section or the tab does
not stop it.

### Parameters

| Card | Shows | Uses |
|---|---|---|
| PARAMETERS (`vh-params`, `renderParams()`) | Search (`#vh-pfilter`), Reload (`#vh-preload` → `request_params`), Save (`#vh-psave`), Discard (`#vh-pdiscard`), a note (`#vh-pnote`), one text field per parameter (`input.pval[data-name]`) | The whole list (`plist`); Tauri `set_param`, `save_params` |

This card does not go through `render()` / `put`; it has its own key
(`pkey` = list + filter + edits) and is not redrawn while a field has
focus.

Each row shows the unit, the range, the default and a one-line meaning
from `js/parammeta.js`, and FAILSAFE on the parameters a failsafe uses
(`RC_TIMEOUT_T`, `FS_*`, `RTL_*`, `BAT_WARN_V`, `BAT_CRIT_V`,
`BAT_CRIT_ACT`, `BAT_CELLS`, `DISARM_IDLE_T`). MAVLink carries only names
and values, so `parammeta.js` is a snapshot of the Oxipilot parameter
definitions (its header names the commit); a parameter it does not know
has no metadata and is not range-checked. A value outside the range, or
a fraction for a whole-number parameter, is refused before anything is
sent (the edited table); in a card it blocks *Save*, with the reason next
to the field.

## STATUSTEXT kinds

`vehicle.status(list)` gets every STATUSTEXT in order (the `status-text`
event; ignored unless live) and files each under the first matching kind
of `KINDS`; later lines of a kind replace earlier ones, so a burst (an
accelerometer side and the result) leaves both `accside` and `acccal`
set. The frame's `status_text` is not read here. `lines` is emptied when the link drops or the source
changes. Order matters: `vtxlv` before `vtx`, `accside` before `acccal`.

| Kind | Pattern (start of the text) | Read by | Further parsing |
|---|---|---|---|
| `boot` | `^(Oxipilot \|no board image\|board image \|imu )` | board, arm checks, estimator | `reset: ([A-Za-z-]+)` = reset cause; `WATCHDOG\|BROWNOUT` = bad; `, reset: .*` or `; reset: .*` (a boot problem line, B7a) stripped for the status row; `^Oxipilot ` = IMU answered |
| `firmware` | `^(firmware \|FIRMWARE )` | board | `MISMATCH` bad, `not stamped` warn, else good; after `; ` where it runs (`L1 slot A`; `interim` or `^at ` warn) |
| `paramskip` | `^params: \d+ stored values not applied` | board | the number; alternates with the `params` line (ADR-0043), so kept apart |
| `params` | `^params: ` | board | `FAILED\|corrupt\|newer format` bad |
| `baro` | `^baro` | board, estimator | `^baro:? ?` stripped |
| `loop` | `^loop us ` | board | `last (\d+) max (\d+) overruns (\d+)(?: imu err (\d+))?`; worst > 1000 µs bad, > 800 warn |
| `est` | `^est us ` | board | prefix stripped |
| `step` | `^step max us ` | board | prefix stripped |
| `ports` | `^(ports\|port \d)` | board | `^port \d` = a problem (bad) |
| `vtxlv` | `^vtx levels` | VTX | `^vtx levels ((?:\d+ )+)mW` = level list |
| `vtx` | `^vtx` | VTX | `^vtx (sa[\d.]+\|tramp) (?:([A-Z]\d) )?(\d+)MHz (\S+)mW L(\S+)\/(\d+)( pit)?`; `no answer\|no SmartAudio answer` |
| `refusal` | `^(arm refused\|refused): ` | nothing since the checklist (the back end reads arm refusals) | |
| `gyrocal` | `^gyro calibration` | gyro | any line ends the wait |
| `accside` | `^accel cal \d\/6` | accel | `\[([x-]{6})\]` = side flags in `ACC_SIDES` order |
| `acccal` | `^accel calibration` | accel | `done` = finished well |
| `other` | anything else | nothing | |

The exact firmware strings are listed in [contract.md](contract.md#statustext).
A wording change in the firmware needs a matching change here.

## The render scheme in vehicle.js

The SETUP tab is regenerated from state, not patched element by
element. Two levels of caching keep that cheap and, more importantly,
keep the DOM stable under the user's hands:

1. **The key.** `render()` first builds `k = JSON.stringify([...])` over
   everything any card shows: `lines`, `params`, `pending`, messages and
   busy flags, Detect, VTX table state, motor test state, `liveReq` names,
   `unsaved`, and the frame fields cards use (`link`, `source`, `armed`,
   `logging`, `vehicle_critical`, `gnss_sats`, `reported`, `rc_channels`,
   `rc_count`, `rc_lq_pct`, `motor_out`, `rate_rps` rounded to 3
   decimals). If `k === key`, it returns: a frame that changes nothing
   shown costs one `JSON.stringify`.
2. **`put(id, html)`.** Otherwise every card function runs and `put`
   writes a card's `innerHTML` only if its HTML differs from the last one
   written (`shownHtml[id]`). This is the reason for the scheme: RC bars
   change at the receiver's rate, and rewriting every card would close a
   `<select>` the user has open in another card and lose focus and
   caret. Only the card that changed is touched.

   `put` also replaces every `<b></b>` (the empty-value placeholder from
   `row`) with "not reported".

Forcing a redraw:

- `key = ""; render();` recomputes everything (used after every state
  change made by a handler).
- `shownHtml[id] = null` forces one card to be rewritten even if its HTML
  is the same, for example to reset an `<input type="number">` the user
  typed into (`vh-rates`) or to reflect a state the HTML string does not
  capture (`vh-motors` when a spin starts, `vh-vtx` after an import).
  `showSection` does it for `vh-vtx` and `vh-motors`.

`vehicle.update(f)` calls `render()` only while `#vehicle-view` or
ANALYZE → Logs on the vehicle is visible (`pageShown()`); `vehicle.shown()` (tab entered) and `showSection` reset `key` and
render. `vehicle.params(list)` rebuilds `params` (name → number) from the
vehicle's list, files the answers to a card's Save (`settleLive`) and renders.

## Live parameter writes

(Anchor kept for old links; the section is "parameter writes from the
cards".) There are two ways the SETUP tab writes parameters: the card
save of every editing card (Board alignment in `boardalign.js` and
Video / OSD in `osd.js` included), and the edits of the Parameters page.

```
                 card save (stage / saveCard)               edits (Parameters page)
on change        pending[name] = value (nothing sent)       pedits[name] = text (nothing sent)
shown as         the staged value, "changed" tag, the       the typed text, row marked "changed"
                 range error under the label                and "*", range error under it
Save             card's Save (n): range check, PARAM_SET    #vh-psave / ribbon Save params:
                 each, wait for each PARAM_VALUE echo,      range check, setParam each, saveParams
                 per-parameter result under the label
confirmed by     PARAM_VALUE echo (updates grows)           - (not awaited)
stored by        .vsave "Store and restart" -> saveParams   the same Save (saveParams)
                 (Ports, Receiver: Save and reboot stores
                 by itself once every value is confirmed;
                 Board alignment: Save and restart stores
                 then offers the restart; Video / OSD:
                 #osd-save Store and restart)
```

Every path ends in `MAV_CMD_PREFLIGHT_STORAGE` (`saveParams`), after
which Oxipilot restarts to store and the link comes back by itself.

### Card save in detail

The rule (MIL-STD-1472H 5.1.3.11.1.1, 5.1.3.11.1.4): a card control never
writes. In the spirit of QGroundControl's setup pages, edits are pending
until the user presses the card's *Save*.

The markup and the range check are shared (`js/cardsave.js`,
`window.OxiCardSave`): `rangeError` (from `js/parammeta.js`), `same`
(f32 compare), `markHtml`, `barHtml` (the `.csave` / `.crevert` bar,
label per card), `storeHtml` (the *Store and restart* row) and
`register(id, { rows, blocked, label, save, revert })`. The state and the
flow below are described for `vehicle.js`; `boardalign.js` (`vh-align`,
see [Sensors](#sensors)) and `osd.js` (`vh-osd`, see
[Video / OSD](#video--osd)) keep their own `pending` and results, handle
their own bar's clicks and register with `OxiCardSave` for the leave
dialog.

- **Stage** (`stage(name, v)`): the card's controls (`.livesel`,
  `.livenum`, `.livebox`, `.portsel`, `#m-frame`, `.mselect`, the motor
  picture, `.revbox`, `#vtx-band`, `#vtx-chan`, *Detect*) put the value in
  `pending`. A value equal to the vehicle's removes the entry. `params`
  always holds the vehicle's values; the cards read `val(name)` (staged,
  else the vehicle's), so the rate curves and the motor picture show a
  change before it is saved.
- **Which card owns what:** `CARD_PARAMS` maps each card body to its
  parameters: `vh-modes` (`RC_*_CH`, `RC_MAP_*`, `RC_MODEn`), `vh-rates`
  (`ACRO_*`), `vh-tuning` (`TUNING_FIELDS`), `vh-motors` (`FRAME_TYPE`,
  `OUTn_FUNC`, `MOT_REV`), `vh-vtx` (`VTX_*`), `vh-ports` (`SERn_FUNC`),
  `vh-rcproto` (`RC_PROTO`). Save and Revert act on the card's own names
  only.
- **Marks** (`mark(name)`, after the label): a `changed` tag in words
  (not only colour, 5.1.3.1.16), the range error from `paramRangeError`
  (`js/parammeta.js`), "waiting for the vehicle...", then the answer:
  "confirmed by the vehicle" (with a check mark), "refused by the vehicle:
  it keeps x", "no answer from the vehicle; still pending" or "not sent:
  reason" (with a cross). `*` still marks a value live on the vehicle but
  not stored (`unsaved`).
- **The bar** (`cardBar(id)`): *Save (n)* (*Save and reboot (n)* on Ports
  and Receiver), *Revert*, and the line "n changes pending, not sent",
  with why Save is disabled (an invalid value, no link, a save running)
  and the outcome of the last Save ("2 of 3 confirmed by the vehicle").
  Both buttons are disabled with nothing pending (5.1.3.11.4.5); Save also
  while a staged value is out of range or not a number (5.1.3.11.1.5),
  without a link, and while it runs.
- **Save** (`saveCard(id)`): stops a motor test (Motors), then for each
  staged name records `liveReq[name] = { want, base, at }` (`base` is the
  entry's `updates` count) and calls `OxiBridge.setParam`; a refusal by
  the back end is filed at once as "not sent". It then waits until every
  name is answered. `settleLive()` runs on every new parameter list and
  every 500 ms: when `updates - base >= 1` the vehicle answered (even an
  answer that repeats the old value counts); a value equal to the asked
  one (compared as f32) is **confirmed** and goes into `unsaved`, another
  is **refused**; both drop the staged value, so the field shows the
  vehicle's value again. No answer within `LIVE_WAIT_MS` (2.5 s): **no
  answer**, and the value stays staged for another Save or a Revert.
  On Ports and Receiver (`REBOOT_CARDS`, values applied at boot), Save
  then calls `saveParams` only if every value was confirmed ("nothing
  stored, no restart" otherwise).
- **Revert** (`revertCard(id)`, 5.1.3.11.1.9): drops the card's staged
  values and results; nothing is sent.
- **Store** (`liveSave()`, `.vsave` "Store and restart"): enabled while
  `unsaved` is not empty; stops a motor test, calls `saveParams()` and,
  if accepted, clears `unsaved`. Staged values are not part of it.
- **Leaving** (`leaveOk()`, 5.16.4.2 a): a click on another section of the
  SETUP menu, or on another tab while SETUP is shown, first checks the
  shown section's cards, its own and those registered with
  `OxiCardSave` (Board alignment, Video / OSD). With staged values a dialog
  (`OxiDialog.choose`) lists each as "vehicle value -> changed value" and
  offers *Stay* (focus, Escape, a click outside), *Discard changes* and
  *Save* (*Save and reboot* when Ports or Receiver is among them, *Save
  and restart* for Board alignment; not offered while a value is invalid,
  the link is down or a registered card says it cannot save now, e.g.
  "Disarm first"). Save leaves only
  if every value was confirmed; otherwise the user stays and sees the
  results. Enter chooses nothing.

When the link drops or the source changes, `vehicle.update` empties
`lines`, `pending`, `liveReq`, the results and `unsaved`: the vehicle may
restart and lose what was not stored, and staged values were relative to
values that may no longer hold.

Because the parameter list is polled every 500 ms (`app.js`), an echo is
seen up to half a second after it arrives.

### Edits (Parameters page)

`pedits`, `saveParamEdits()`: every field is text until Save. A field
equal to the vehicle's value is not an edit. Save checks all are numbers
in range, sends them with `setParam`, then `saveParams`; success clears
the edits and `unsaved`. Escape drops one field's edit, Enter ends
editing, Discard drops all. A refused value shows the vehicle's value
again after the restart, when the list is read again. This page does not
wait for the `PARAM_VALUE` echoes before `PREFLIGHT_STORAGE`, and leaving
it with edits does not ask (its edits are kept while OxiDeck runs).

## Conventions

- **Escape all text.** `esc(t)` (in `vehicle.js` and `app.js`) escapes
  `& < > "`. Anything that comes from the vehicle (STATUSTEXT, parameter
  names), from a file (VTX table) or from the user must go through it
  before it is put into HTML. Trusted HTML travels as an object
  `{ html }`.
- **`row(label, value, cls)`** (`vehicle.js`) is the one row builder:
  - `label` is inserted as HTML (it is a fixed string in the code; never
    pass vehicle text as the label);
  - `value` a string or number: escaped, wrapped in `<b class="cls">`;
  - `value` `{ html }` (for example from `NA()`): inserted as is;
  - `value` `""`: an empty `<b></b>`, which `put` turns into "not
    reported". Callers that know why can replace it first:
    `row(...).replace("<b></b>", naHtml("no link"))`.
  - Do not pass `null` or `undefined`: they are printed as text.
  - Classes in use: `good`, `warn`, `bad`.
- **`NA(why)`** returns `{ html }` for "not reported" or a reason;
  `naHtml(why)` the same as a string. A value the vehicle did not send is
  shown this way, never as a blank or a zero (rule in
  [roadmap.md](roadmap.md)).
- **`head(t)`** a group heading, **`src(t)`** a small "where this comes
  from" note, `<div class="pnote">` a paragraph note.
- **Presence gates.** A card whose parameters the vehicle does not have
  returns a single `row(..., NA("no X from the vehicle (yet)"))`, keyed on
  one parameter (`SERn_ALLOW`, `RC_PROTO`, `RC_ARM_CH`, `ACRO_RATE`,
  `ACC_OFF_X`, `OUT1_FUNC`, `VTX_POWER`). Older firmware therefore shows
  the card as "not reported" rather than broken controls.
- **Delegated handlers.** Card bodies are replaced through `innerHTML`, so
  listeners on their elements would be lost. All card controls are handled
  by listeners on `document` (`click`, `change`, `input`, `pointerdown`,
  `pointerup`, `pointercancel`) that test a class or id on `e.target`:
  `.livesel`, `.livenum`, `.livebox`, `.portsel`, `.csave`, `.crevert`, `.vsave`,
  `.accelcal`, `.gyrocal`, `.detect`, `.spinbtn`, `.mselect`, `.revbox`,
  `.mpos.pick`, `#m-props`, `#m-frame`, `#m-thr`, `#vtx-band`, `#vtx-chan`,
  `#vtx-import`, `#vtx-file`, `#vtx-std`, `#lg-list`, `#lg-cancel`,
  `#lg-reveal`, `.lg-get`. A control's parameter name is in
  `data-name`. The Parameters page uses listeners on its stable container
  `#vh-params`, the Video / OSD page on `#vh-osd` (`osd.js` renders that
  card itself, with its own key, not through `vehicle.js`'s `render()`). Elements that are part of `index.html` (ribbon, tree,
  tabs) get direct listeners in `app.js` and `vehicle.js`.
- **After a state change** a handler sets `key = ""` and calls `render()`.
- **`localStorage`** is optional: every access is in `try`/`catch` and the
  page works without it. Keys: `oxideck.port`, `oxideck.view.layers`,
  `oxideck.view.camera`, `oxideck.vehicle.section`, `oxideck.analyze.section`, `oxideck.vtx.table`,
  `oxideck.mission.v1`, `oxideck.log.groups`.
- **Linked** in `vehicle.js` is `linked()`: frame source not `"none"` and
  link `Connected`; controls that talk to the vehicle are disabled or
  refused without it, and while armed where the vehicle would refuse.
- **No sample data.** A design card names the data it waits for; it never
  shows invented values as vehicle data.

## Adding a BLE device profile

Everything specific to a family of Bluetooth LE devices is data, not code.
To support another family that carries MAVLink over Bluetooth LE with an
already implemented framing (today `crtp`):

1. Copy `ble-profiles/crazyflie-2.toml` to `ble-profiles/<id>.toml` (the
   file name without `.toml` is the profile's id; keep the SPDX header
   comment, `Apache-2.0`) and change the values. Keys: `display_name`
   (shown next to each device), `name_prefixes` (advertised names taken for
   this family when the advertisement lists no service), `service_uuid`,
   `up_uuid` (written to), `down_uuid` (notified on), `value_max` (largest
   BLE value, bytes); table `[framing]` (`kind = "crtp"`, `tunnel_port`,
   `tunnel_channel`, `piece`, `null_header`, `length_rule`); table
   `[timing]` (`poll_period_us`, `uplink_spacing_us`, `uplink_burst`,
   `silent_us`, `reconnect_silence_us`, `reconnect_period_us`,
   `quality_window_us`). Keep what is unverified as comments.
2. Add the file to `BUNDLED` in `src-tauri/src/ble_profile.rs` (an
   `include_str!` line). A test compares that list with the directory, so
   a forgotten file fails `derle.sh test`.
3. `derle.sh test` parses every profile; a bad UUID, a zero size or time,
   an unknown key, an unknown framing kind or a piece that does not fit two
   values is refused with a message that names the file.

A device is matched by the service it advertises (first) or by a name
prefix; a device that matches no profile is not listed. A new *framing*
(a different way to cut packets) is code: add a variant to `Framing` in
`ble_profile.rs` and its implementation next to `crtp_tunnel.rs`.
Profiles are bundled only: there is no user profile directory yet.

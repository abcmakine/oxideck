<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
# How to extend OxiDeck

Step guides for the common changes. Each names every file to touch, in
order. Read [architecture.md](architecture.md) and [ui.md](ui.md) first;
the vehicle side is in [contract.md](contract.md).

General rules that apply to every guide:

- Everything public is English: identifiers, comments, UI strings, docs.
- Every new file starts with the SPDX line
  (`// SPDX-License-Identifier: GPL-3.0-or-later`).
- Units and frames go in field names (`_rad`, `_m`, `_mps`, `_us`, `_pct`,
  `_ned`).
- A value the vehicle did not send is shown as "not reported", never as a
  zero or a blank.
- Before a PR: `bash tools/lisans-kapisi.sh`,
  `cd src-tauri && cargo fmt --all --check`,
  `bash derle.sh clippy --all-targets -- -D warnings`, `bash derle.sh test`
  (the same steps as `.github/workflows/ci.yml`).

Contents:

1. [Add a telemetry field](#add-a-telemetry-field)
2. [Add a command](#add-a-command)
3. [Add a SETUP card](#add-a-setup-card)
4. [Add a parameter-backed setting](#add-a-parameter-backed-setting)
5. [Parse a new STATUSTEXT](#parse-a-new-statustext)
6. [Add a test](#add-a-test)
7. [Test the UI in a browser with a stubbed bridge](#test-the-ui-in-a-browser-with-a-stubbed-bridge)

## Add a telemetry field

A value the vehicle sends in a MAVLink message, shown in the UI.

1. **`src-tauri/src/telemetry.rs`**
   1. Add the field to `TelemetryFrame` with a doc comment (meaning, unit,
      what it holds before the vehicle reports it). The frame is `Copy`
      and sent at 30 Hz: use fixed-size types (numbers, arrays; text as a
      `[u8; N]` with a `serialize_with` helper like `text50`).
   2. Give it its start-up value in `TelemetryFrame::grounded`.
   3. If the value is meaningless until a message arrives, add a flag to
      `Reported` (and set it in step 2's decoder). The UI must check it.
2. **`src-tauri/src/mavlink_link.rs`**
   1. Import the message's `*_DATA` type from `mavlink::dialects::common`
      if needed (only the `common` dialect is compiled in).
   2. In `MavlinkState::apply`, add or extend the `MavMessage::...` arm:
      write into `f` (the frame) and set the `reported` flag. Convert
      units here so the frame field is in SI with its suffix.
   3. If the value is computed by the source rather than decoded (like
      `link`, `logging`, `rc_ok`), set it where `MavlinkSource::step`
      builds the frame instead.
   4. Add the message to the list in the module doc at the top of the
      file.
3. **UI**
   - FLY: read `f.your_field` in `ui/js/app.js` (`redraw()` for HUD and
     status bar, `renderProps()` for the properties panel, using
     `group()`; `null` as a row value shows "not reported").
   - SETUP: read `frame.your_field` in a card function in
     `ui/js/vehicle.js` **and add it to the key array at the top of
     `render()`**. A field not in the key never causes a redraw.
4. **Tests** (`src-tauri/tests/birim.rs`, module `mavlink_link`): encode
   the message with `vehicle_frame(&MavMessage::...)`, apply it with
   `MavlinkState::apply_datagram`, assert the frame field and the
   `reported` flag. If the UI depends on the JSON name, add it to the list
   in `frame_serializes_with_the_field_names_the_front_end_expects`.
5. **Docs:** the message tables in [contract.md](contract.md) and the
   field list in [architecture.md](architecture.md#events-to-the-webview);
   the README MAVLink list.

The MCP tool `get_vehicle_status` serialises the whole frame, so it gets
the field without changes. (The MCP tools and their 2026-11 changes,
the hop commands removed and `takeoff` defaulting to `TKO_ALT_MAX`, are
listed in [architecture.md](architecture.md#mcp-server).)

## Add a command

A button that makes the vehicle do something with a `COMMAND_LONG`. Example
name: `do_thing`.

1. **`src-tauri/src/telemetry.rs`**: add a variant to `enum Command` with
   a doc comment naming the MAVLink command and its parameters and what
   the vehicle answers.
2. **`src-tauri/src/mavlink_link.rs`**
   1. Add a builder next to the others (`save_params`,
      `calibrate_gyro`, `motor_test`...):
      ```rust
      /// COMMAND_LONG that ... (param1 ...).
      pub fn do_thing(target: (u8, u8)) -> MavMessage {
          MavMessage::COMMAND_LONG(COMMAND_LONG_DATA {
              param1: 1.0,
              command: MavCmd::MAV_CMD_...,
              target_system: target.0,
              target_component: target.1,
              ..COMMAND_LONG_DATA::DEFAULT
          })
      }
      ```
   2. Add a label in `command_label` (shown in the event log and carried
      in `CommandResult.command`).
   3. In `MavlinkSource::command`, add a match arm:
      `Command::DoThing => need().map(do_thing),`. Decide the gates above
      it: add the variant to the "parameters still loading" arm if the
      command must wait for the full parameter list; add a refusal arm if
      OxiDeck itself must block it (as `Arm` without a log). Any
      `COMMAND_LONG` gets a ticket and an ACK wait automatically; nothing
      else does.
   4. If the command is repeated quickly (like the motor test), consider
      the quiet paths in `resolve` and the "Command sent" event.
3. **`src-tauri/src/lib.rs`**
   1. Add the handler; validate arguments here (as `motor_test` and
      `set_param` do):
      ```rust
      #[tauri::command]
      fn do_thing(state: tauri::State<'_, AppState>) -> Result<Option<u32>, String> {
          state.hub().command_tracked(Command::DoThing)
      }
      ```
   2. Register it in `tauri::generate_handler![...]` in `run()`. A command
      that is not listed there fails at `invoke` time with a "not found"
      error. No capability change is needed:
      `src-tauri/capabilities/default.json` grants `core:default`, and
      `build.rs` defines no app manifest, so the app's own commands are not
      gated.
   `hub.rs` needs no change (`IdleSource` refuses every command).
4. **`ui/js/bridge.js`**: add a method to the returned object:
   ```js
   async doThing() {
     if (!hasTauri) return "Needs the OxiDeck app and MAVLink";
     return tracked("do_thing");            // args: tracked("do_thing", { fooBar })
   },
   ```
   `tracked` resolves with `null` when the vehicle ACCEPTED, otherwise
   with a reason. Argument keys are camelCase in JS (`fooBar` reaches the
   Rust parameter `foo_bar`). A command without arguments can also go
   through the generic `command({ kind: "do_thing" })`.
5. **UI**
   - A ribbon button: markup in `ui/index.html` (a `.rbtn` with an id), a
     listener in `ui/js/app.js` (see `#btn-oxiboot`: `confirm()` first for
     anything risky).
   - A card button: markup from the card function in `ui/js/vehicle.js`
     with a class, handled by a delegated `document` listener (see
     `.gyrocal`); show the returned reason in the card.
   - If the vehicle's real answer follows as STATUSTEXT, parse it
     ([below](#parse-a-new-statustext)).
6. **Tests** (`birim.rs`): assert the builder's command id and params (see
   `motor_test_names_the_output_in_board_order_and_a_percent_throttle`);
   if you added a gate, assert the refusal.
7. **Docs:** [contract.md](contract.md#commands-sent), the Tauri command
   table in [architecture.md](architecture.md#tauri-commands).

## Add a SETUP card

1. **`ui/index.html`**: inside the right `.vsec[data-sec="..."]`, add
   ```html
   <section class="card" id="card-thing">
     <div class="panel-head">THING <span class="chip live">WHERE IT COMES FROM</span></div>
     <div class="card-body" id="vh-thing"></div>
   </section>
   ```
   Chip classes: `live` (wired), `part` (partial), `plan` (design /
   awaiting the controller). For a new section add a
   `<button data-sec="name">` to `#vnav` and a
   `<div class="vsec" data-sec="name" hidden><div class="cards single">...`.
2. **`ui/js/vehicle.js`**
   1. Write `function thing() { ... return h; }` inside `create()`, built
      from `head()`, `row()`, `NA()`, `src()` and `pnote` divs. Start with
      a presence gate if it depends on parameters:
      `if (!("THING_X" in params)) return row("Thing", NA("no THING_X from the vehicle (yet)"));`
   2. Escape every text that does not come from the code with `esc()`.
   3. Add `put("vh-thing", thing());` to `render()`.
   4. Add every new piece of state the card reads (module variables,
      frame fields) to the key array in `render()`.
   5. Controls: give them a class or id and handle them in a delegated
      `document` listener; after a change set `key = ""` and call
      `render()`.
3. **`ui/style.css`**: only if the card needs a new component; reuse
   `.prow`, `.ports`, `.porthead`, `.rcbars`, `.mwarn`, `.mbad`, `.pnote`.
4. **Try it** with the stubbed bridge ([below](#test-the-ui-in-a-browser-with-a-stubbed-bridge))
   using `index.html#setup`.
5. **Docs:** the card tables in [ui.md](ui.md#setup-cards), the README
   feature list, [roadmap.md](roadmap.md) if it changes a feature's state.

## Add a parameter-backed setting

A control that changes a vehicle parameter. No Rust change is needed:
`set_param` is generic and the parameter type is taken from the vehicle's
own `PARAM_VALUE`. The parameter must exist in the firmware
(oxipilot `crates/core-autopilot/src/params.rs`).

1. **Choose the card** ([ui.md](ui.md#live-parameter-writes)): every
   card control only stages its value; the card's *Save* writes it. Add
   the parameter to the card's entry in `CARD_PARAMS`; a card whose
   values apply only at the next boot (`SERn_FUNC`, `RC_PROTO` style) is
   also in `REBOOT_CARDS` (*Save and reboot*).
2. **Emit the control** from a card function in `ui/js/vehicle.js` with
   the parameter name in `data-name`. The existing delegated handlers then
   stage the value, so markup is all you need:

   | Control | Class | Handler stages |
   |---|---|---|
   | `<select>` | `livesel` | `stage(name, Number(value))` |
   | `<input type="number">` | `livenum` | `stage(name, Number(value))`, an empty field as not a number (see `numField`) |
   | `<input type="checkbox">` | `livebox` | `stage(name, checked ? 1 : 0)` |
   | `<select>` | `portsel` | `stage(name, Number(value))` |

3. **Show the state:** read the value with `val(name)` (staged, else the
   vehicle's; `params[name]` is always the vehicle's) and put
   `mark(name)` after the label: the "changed" tag, the range error and
   the vehicle's answer to Save.
4. **Add the bar** once per card: `cardBar(id)` (Save, Revert, pending
   count), then `liveSave()` (Store and restart) unless the card is in
   `REBOOT_CARDS`.
5. **Gate the card** on the parameter's presence (see the card guide).
6. For a control that writes more than one parameter, or computes the
   value, call `stage()` from your own handler (see `setVtxChannel`,
   `assignMotor`).

## Parse a new STATUSTEXT

1. **Find the exact string** in the firmware (oxipilot
   `crates/firmware/src/`, for example `notices.rs`, `main.rs`, `vtx.rs`,
   `ports.rs`, `params.rs`). Match on a stable prefix, not on numbers.
2. **`ui/js/vehicle.js`, `KINDS`**: add `["mykind", /^my prefix/]`
   before any broader pattern that would also match it (the first match
   wins; `vtxlv` sits before `vtx` for that reason).
3. **Read it** in a card: `lines.mykind` is the latest line of that kind
   (`undefined` before one, cleared when the link drops). `lines` is
   already in the render key. Parse details with a local regex and escape
   what you show.
4. **Back end:** nothing is needed. The event log shows the line once per
   kind (`status_key` drops digits; a kind is logged again only after it
   was not seen for 2 s, warnings and errors, or 20 s, info:
   `STATUS_REPEAT_ALERT_US`, `STATUS_REPEAT_INFO_US`).
   Severity 0..3 is logged as `Failsafe`, the rest as `Link`.
5. **Order:** every STATUSTEXT reaches `vehicle.status(list)` in order
   (the `status-text` event), so a burst (a calibration side followed by
   the result) files each line; the frame's `status_text` is only the
   latest.
6. **Docs:** the kinds table in [ui.md](ui.md#statustext-kinds) and the
   string table in [contract.md](contract.md#statustext).
7. **Try it** with the stub: `__TAURI__.status(["my prefix 42"])` from the
   console (while connected).

## Add a test

Tests live in `src-tauri/tests/`. The library has `test = false` in
`src-tauri/Cargo.toml`, so a `#[cfg(test)]` module inside `src/` would
never be built or run: do not add one (there are none). Every test binary must link the
Common-Controls v6 manifest (`build.rs` passes it with
`rustc-link-arg-tests`), which Cargo does only for `tests/` targets.

| File | Put here | Needs |
|---|---|---|
| `tests/birim.rs` | Unit tests of `telemetry`, `mavlink_link` (decode, encode, `FrameBuffer`, ACKs, parameter gating, position, STATUSTEXT queue), `hub` and `webview_dir`, in the matching `mod` | Nothing external; UDP tests bind `127.0.0.1:0` |
| `tests/log_and_mcp.rs` | `recorder` and `mcp` | Nothing external. Tests that set `OXIDECK_LOG_DIR` take `ENV_LOCK` (the environment is process-wide) |
| `tests/preflight_and_logs.rs` | The checklist (`preflight`) and the vehicle log client (`vehicle_logs`, its `FakeVehicle`) | Nothing external |
| `tests/sitl.rs` | Parameter, STATUSTEXT and `reported` behaviour; end-to-end tests | Offline tests need nothing. The `#[ignore]` ones need Oxipilot's `sim-runner --mavlink 127.0.0.1:14560` or a board on `OXIDECK_TEST_PORT` |

Patterns:

- **Decoder test:** build bytes with `mavlink::write_v2_msg` and a vehicle
  header (system 1, component 1; helper `vehicle_frame` in `birim.rs`,
  `frame` in `sitl.rs`), feed `MavlinkState::new().apply_datagram(t, &bytes)`
  or `apply_stream_with` (serial), then check `frame()`, `params()`,
  `drain_results()`, `drain_events_for_test()`. Time is the first argument:
  advance it yourself to test windows and timeouts.
- **Source test over UDP:** `MavlinkUdpSource::bind("127.0.0.1:0")`, a
  second `UdpSocket` as the vehicle sending to `src.local_addr()`, a short
  sleep, then `src.step(dt)`; read what the source sent from the vehicle
  socket. Remember commands wait for a HEARTBEAT and (for arm, mode,
  parameters, save) for the full parameter list.
- **A test that needs hardware or the SITL:** mark it
  `#[ignore = "needs ..."]` and say how to run it in its doc comment.
- Any test that creates a `MavlinkSource` opens a real GCS log in
  `recorder::log_dir()` (your `Documents/OxiDeck/logs` unless
  `OXIDECK_LOG_DIR` is set).
- Test names describe behaviour ("a command without ack is reported as no
  answer"), in English for new tests.

Run:

```
bash derle.sh test                                   # all, ignored ones skipped
bash derle.sh test --test birim                      # one file
bash derle.sh test --test sitl -- --ignored          # with the SITL running
OXIDECK_TEST_PORT=COM7 bash derle.sh test --test sitl -- --ignored board
```

There are no automated UI tests; use the stub below.

## Test the UI in a browser with a stubbed bridge

The UI talks to the back end only through `window.OxiBridge`
(`ui/js/bridge.js`). When `bridge.js` is evaluated it decides once:

```js
const tauri = window.__TAURI__;
const hasTauri = !!(tauri && tauri.core && tauri.event);
```

So the stub is a fake **`window.__TAURI__`** with two functions, defined
**before** `js/bridge.js` loads. The bridge then reports
`kind: "tauri"` and uses it exactly like the real app:

| Fake | Used by `bridge.js` for |
|---|---|
| `__TAURI__.event.listen(name, cb)` | `"telemetry"`, `"gcs-events"`, `"status-text"`, `"command-result"`; `cb` receives `{ payload }` |
| `__TAURI__.core.invoke(cmd, args)` | Every command. Ticketed ones (`arm`, `disarm`, `force_disarm`, `set_mode`, `takeoff`, `reboot_oxiboot`, `reboot_rom_loader`, `save_params`, `calibrate_gyro`, `calibrate_accel`, `motor_test`) must return a number, then emit a `command-result` with that `id` (or the bridge says "no answer" after 4 s). `event_backlog` → array, `params` → `ParamEntry[]`, `serial_ports` → string array, `select_source`, `request_params`, `set_param` → anything. A thrown value is the refusal text. |

To simulate the vehicle's echo of a `set_param`, change the value **and
increment `updates`** of that entry; the live-write flow waits for the
`updates` count ([ui.md](ui.md#live-parameter-writes)).

The stub below was run against the current UI: it connects, fills the
Radio cards, and a mode-slot change goes through pending → echo →
unsaved; with `__TAURI__.vehicle.armed = true` and
`__TAURI__.outcomes.disarm = "Denied"` the Disarm button offers a forced
disarm, and `__TAURI__.status([...])` delivers a STATUSTEXT burst
(`__TAURI__.status(["PreArm: no position"], 4)` at severity warning, sent
within 1 s of a refused command, becomes that refusal's reason). It also
answers the SETUP pages PR 39 gave a card Save: **Video / OSD** (`osd_layout`
returns a complete component 157 with three elements, `osd_place` packs and
returns the value, `osd_request` and `osd_set` accept; the elements are
`__TAURI__.osd`) and **Board alignment** (`BRD_*` parameters,
`board_mounting_check` echoes the four values, `align_start` waits for
pose 2, `align_pose2` / `align_level_only` give a small solution at once,
`align_cancel`, `align_status`). `vehicle.vz` sets the vertical speed (NED,
negative is a climb) for the V/S scale. Save it as `stub-bridge.js`:

```js
// Fake Tauri for OxiDeck UI tests: load before js/bridge.js.
"use strict";
window.__TAURI__ = (function () {
  const listeners = {};
  const emit = (name, payload) => (listeners[name] || []).forEach((cb) => cb({ payload }));
  let ticket = 0;
  let source = "none";
  // Change these from the console to put the UI into a state.
  const vehicle = { armed: false, battery_v: 15.8, battery_pct: 0, battery_cells: 4, battery: true, battery_known: false, vz: 0 };
  const outcomes = {}; // command -> outcome, e.g. { disarm: "Denied" }; default Accepted
  const P = (name, value) => ({ name, value, index: 0, count: 0, updates: 1 });
  const params = [
    P("RC_TIMEOUT_T", 0.5), P("FS_HOLD_T", 5), P("RTL_RETURN_ALT", 10),
    P("RC_ARM_CH", 5), P("RC_MODE_CH", 6), P("RC_RTL_CH", 7), P("RC_KILL_CH", 11), P("RC_KILL_LO", 1700), P("RC_KILL_HI", 2100), P("RC_RTL_LO", 1700), P("RC_RTL_HI", 2100),
    P("RC_MAP_ROLL", 1), P("RC_MAP_PITCH", 2), P("RC_MAP_THR", 3), P("RC_MAP_YAW", 4),
    P("RC_MODE1", 2), P("RC_MODE2", 3), P("RC_MODE3", 4), P("RC_MODE4", 1), P("RC_MODE5", 5), P("RC_MODE6", 6),
    P("ACRO_RATE", 200), P("ACRO_EXPO", 0.3), P("FRAME_TYPE", 0), P("MOT_REV", 0),
    P("OUT1_FUNC", -1), P("OUT2_FUNC", -1), P("OUT3_FUNC", -1), P("OUT4_FUNC", -1),
    P("RATE_RP_P", 0.15), P("RATE_RP_I", 0.2), P("RATE_RP_D", 0.003), P("RATE_Y_P", 0.2), P("RATE_Y_I", 0.1),
    P("GYRO_LPF_HZ", 60), P("GYRO_DLPF_HZ", 30), P("THR_HOVER", 0.5), // the Tuning section
    P("BRD_ROT", 0), P("BRD_ROLL_OFF", 0), P("BRD_PITCH_OFF", 0), P("BRD_YAW_OFF", 0), // SETUP -> Board alignment
  ];
  let linkTarget = "";
  params.forEach((p, i) => { p.index = i; p.count = params.length; });
  const frame = () => ({
    time_us: Math.round(performance.now() * 1000), source, link: source === "none" ? "Disconnected" : "Connected",
    armed: vehicle.armed, mode: "Stabilize", phase: "Unknown",
    roll_rad: 0.1 * Math.sin(performance.now() / 1000), pitch_rad: 0, yaw_rad: 0,
    pos_ned_m: [0, 0, -2], vel_ned_mps: [0, 0, vehicle.vz], battery_v: vehicle.battery_v, battery_pct: vehicle.battery_pct, battery_cells: vehicle.battery_cells,
    rc_ok: true, rc_channels: Array(16).fill(1500), rc_count: 16, rate_rps: [0, 0, 0],
    motor_out: [1000, 1000, 1000, 1000, 0, 0, 0, 0], rc_lq_pct: 100, gnss_sats: 0,
    vehicle_critical: false, logging: true, params_received: params.length, params_total: params.length,
    status_text: "Oxipilot ready, reset: power-on",
    reported: { mode: true, battery: vehicle.battery, battery_pct: vehicle.battery_known, position: true, gnss: false, rc: true },
  });
  setInterval(() => emit("telemetry", frame()), 33);
  // STATUSTEXT goes out as its own event, every line in order.
  const status = (texts, severity) => emit("status-text", texts.map((text) => ({ time_us: 0, severity: severity === undefined ? 6 : severity, text })));
  setInterval(() => { if (source !== "none") status(["Oxipilot ready, reset: power-on"]); }, 1000);
  const ticketed = ["arm", "disarm", "force_disarm", "set_mode", "takeoff", "reboot_oxiboot", "reboot_rom_loader", "save_params",
    "calibrate_gyro", "calibrate_accel", "motor_test"];
  // SETUP -> Video / OSD: MAVLink component 157. Position = shown (1 << 10) | row << 5 | col.
  const pos = (shown, col, row) => (shown ? 1024 : 0) | (row << 5) | col;
  const fp = (width) => ({ anchor: "Left", width, above: 0, below: 0 });
  const osdEl = (name, label, sample, width, value) => ({ name, label, sample, width, value, stored: value });
  const osd = [
    osdEl("OSD_NAME_POS", "Craft name", "OXIPILOT", 8, pos(true, 11, 1)),
    osdEl("OSD_BATV_POS", "Pack voltage", "16.4V", 5, pos(true, 1, 14)),
    osdEl("OSD_RSSI_POS", "Link quality", "LQ 100", 6, pos(true, 23, 14)),
  ];
  const decode = (v) => ({ shown: (v & 1024) !== 0, col: v & 31, row: (v >> 5) & 31 });
  const osdLayout = () => ({
    component: 157, state: source === "none" ? "NotRequested" : "Complete", received: osd.length + 3, total: osd.length + 3,
    status: 2, status_text: "running", video: 0, font: 0, rows: 16, mismatch: null,
    elements: osd.map((e, index) => ({ name: e.name, index, value: e.value, updates: 1, position: decode(e.value), drawn_row: decode(e.value).row,
      info: { label: e.label, sample: e.sample, footprint: fp(e.width), known: true }, unsaved: e.value !== e.stored })),
    unsaved: osd.filter((e) => e.value !== e.stored).map((e) => e.name),
    params: [{ name: "OSD_STATUS", value: 2 }, { name: "OSD_VIDEO", value: 0 }, { name: "OSD_FONT", value: 0 }].concat(osd.map((e) => ({ name: e.name, value: e.value }))),
  });
  // SETUP -> Board alignment: the two-pose tool, answered at once.
  let align = { stage: "Idle", message: "", progress: 0, seconds_left: 0, old: null, pose1_deg: null, solution: null };
  const mounting = () => ({ rot: params.find((p) => p.name === "BRD_ROT").value, roll_deg: 0, pitch_deg: 0, yaw_deg: 0 });
  async function invoke(cmd, args) {
    console.log("invoke", cmd, args);
    if (ticketed.includes(cmd)) {
      const id = ++ticket;
      const outcome = outcomes[cmd] || "Accepted";
      setTimeout(() => emit("command-result", [{ id, command: cmd, outcome }]), 100);
      return id;
    }
    switch (cmd) {
      case "event_backlog": return [];
      case "serial_ports": return ["COM7"];
      case "params": return params.map((p) => ({ ...p }));
      case "request_params": return null;
      case "select_source":
        source = args.kind === "none" ? "none" : args.kind === "serial" ? "mavlink-serial" : "mavlink-udp";
        linkTarget = { kind: args.kind, target: args.addr || "" }; return null;
      case "link_info": return linkTarget || { kind: "none", target: "" }; // the connection bar's kind and target
      case "set_param": {
        const p = params.find((x) => x.name === args.name);
        if (!p) throw "unknown parameter " + args.name;
        p.value = args.value; p.updates += 1; // the vehicle's echo
        return null;
      }
      case "osd_layout": return osdLayout();
      case "osd_request": return null;
      case "osd_place": { // returns the packed value sent
        const e = osd.find((x) => x.name === args.name);
        if (!e) throw "unknown OSD element " + args.name;
        e.value = pos(args.shown, Math.max(0, Math.min(29, args.col)), Math.max(0, Math.min(15, args.row)));
        return e.value;
      }
      case "osd_set": return null;
      case "board_mounting_check": return { rot: args.rot, roll_deg: args.roll, pitch_deg: args.pitch, yaw_deg: args.yaw };
      case "align_start": align = { ...align, stage: "WaitPose2", message: "Raise the nose about 30 degrees and hold it", old: mounting(), pose1_deg: [0.4, -0.2] }; return null;
      case "align_pose2":
      case "align_level_only":
        align = { ...align, stage: "Solved", message: "", solution: { mounting: { rot: 0, roll_deg: 0.4, pitch_deg: -0.2, yaw_deg: 0 },
          forward_change_deg: 0, confirm_forward: false, pose_angle_deg: cmd === "align_pose2" ? 31 : 0 } }; return null;
      case "align_cancel": align = { ...align, stage: "Idle", message: "", solution: null }; return null;
      case "align_status": return align;
      default: throw "stub: no command " + cmd;
    }
  }
  return { core: { invoke }, event: { listen: async (name, cb) => { (listeners[name] = listeners[name] || []).push(cb); return () => {}; } }, emit, status, vehicle, outcomes, osd };
})();
```

The stub does not answer `fly_status`, `traffic_settings`, `map_*`, the
log commands or `ble_scan`: they come back as "stub: no command ..." (the
map then has no tiles, Take off says `TKO_ALT_MAX` is not read). Open
`index.html#setup/osd` or `index.html#setup/sensors` (Board alignment) and
press *Connect* first (title bar). Turn the sound off
in a test page (`OxiSound.set({ on: false, voice: false })`); a raised
warning still sounds until it is acknowledged.

The checklist card and the Logs section poll `preflight` and `log_status`:
add `case "preflight": return { state, ready, items: [...] };` and
`case "log_status": return { phase, entries, id, size, received, ... };`
(the shapes of `preflight::Checklist` and `vehicle_logs::LogStatus`) to
show them; `#analyze/vehicle-logs` opens ANALYZE → Logs on the vehicle directly.

The stub's frame has no vehicle class, so the UI shows the multirotor
default; add `vehicle: "FixedWing", mav_type: 1, modes: ["Manual", "Stabilize"]`
to the frame to see a plane (the map and 3D symbol, the PFD's TYPE row,
the ribbon, the SETUP pages).

Change the frame (`armed`, `rc_channels`, `reported`...) or the parameter
list to put a card into the state you want; set `outcomes` (or never
emit) to test refusals and timeouts. SETUP cards read STATUSTEXT from
the `status-text` event, not from the frame's `status_text`. From
the console, `__TAURI__.emit("gcs-events", [{ time_us: 0, kind: "Rejected", text: "test" }])`
adds an event-log line.

Loading it without touching the repository:

1. Copy `ui/` to a folder outside the repository and put
   `stub-bridge.js` in it.
2. In the copy's `index.html`, add `<script src="stub-bridge.js"></script>`
   directly before `<script src="js/bridge.js"></script>`.
3. Serve the folder (`python -m http.server 8799 --bind 127.0.0.1` in it)
   and open `http://127.0.0.1:8799/index.html#setup`. Opening the file
   directly also works in a normal browser.
4. Press *Connect* (title bar) so the stub reports a source.

With a browser driver, inject the same code as an init script instead
(Playwright `page.addInitScript`), which runs before the page's scripts.

The real app has a Content-Security-Policy (`tauri.conf.json`:
`script-src 'self'`) that a plain browser page does not; an inline
`<script>` that works in the stub page would be blocked in the app.
Ticket answers that arrive before `invoke` returns are handled by the
bridge's `early` map, so a stub may emit `command-result` immediately.

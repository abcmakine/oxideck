<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
# Architecture

How OxiDeck is put together: the processes and threads, the objects that
own state, and the two paths that matter most, a byte from the vehicle to
a pixel and a button click to the vehicle. Everything here is checked
against the code; file and function names are the real ones.

Related pages: [ui.md](ui.md) (the front end in detail),
[contract.md](contract.md) (what the vehicle must send),
[howto.md](howto.md) (step guides).

## Process model

OxiDeck is one Windows process: a Rust back end (`src-tauri/`, crate
`oxideck`) and a WebView2 window that loads `ui/` (Tauri v2,
`frontendDist: ../ui` in `src-tauri/tauri.conf.json`). The two halves talk
only through Tauri events (back end → UI) and Tauri commands (`invoke`,
UI → back end).

```
+--------------------------------- oxideck.exe ----------------------------------+
|                                                                                 |
|  main thread (Tauri event loop)          "telemetri" thread (pump, 30 Hz)       |
|  - window, webview                       - Hub::tick(dt), Hub::drain_results    |
|  - #[tauri::command] handlers  --lock--> - app.emit("telemetry" | "gcs-events"  |
|    (arm, set_param, ...)          |      |   | "status-text" | "command-result")  |
|                                   v      v                                      |
|                        AppState(Arc<Mutex<Hub>>)                                |
|                          Hub { source: Box<dyn TelemetrySource>,                |
|                                backlog: Vec<Event> (500), last: TelemetryFrame } |
|                                   ^                                             |
|  "mcp" thread (127.0.0.1:7845) ---+  (read-only: status, events, params, logs)  |
|                                                                                 |
|  WebView2: ui/index.html + js/*.js  <== events ==   ==> invoke ==>  main thread |
+---------------------------------------------------------------------------------+
         | UDP socket or serial port (owned by the active source)
         v
     vehicle (Oxipilot SITL or firmware)
```

Threads, all created in `run()` (`src-tauri/src/lib.rs`):

| Thread | Created by | Does |
|---|---|---|
| main | Tauri | Event loop, window, runs every `#[tauri::command]` handler (they lock the hub, act and return at once). |
| `telemetri` | `spawn_pump` | Every `TICK` (33 333 µs, ~30 Hz): locks the hub, `tick(dt)` + `drain_status()` + `drain_results()`, releases it, emits the four events. Stops when `emit` fails (app closing). If it falls behind it does not try to catch up. |
| `mcp` | `mcp::spawn` | Blocking `TcpListener` on `127.0.0.1`; serves one HTTP request at a time; reads the hub through the `mcp::Context` trait implemented by `AppState`. |

| `map-tiles-0..5` | `tile_workers` | Answer the map view's `tile:` requests (`register_asynchronous_uri_scheme_protocol`): cache read, or an HTTPS fetch within the provider's connection limit ([map.md](map.md#how-tiles-reach-the-map)). Never touch the hub. |
| `map-download` | `MapService::start_download` | One offline area download at a time, paced at the provider's rate; ends by itself or on cancel. |

The map threads talk to tile servers only, never to the vehicle; the
MAVLink source has no reader thread of its
own. Its sockets are non-blocking (UDP) or have a 1 ms read timeout
(serial), and it reads whatever has arrived inside `step()`, on the pump
thread.

`AppState` is `Arc<Mutex<Hub>>`. `AppState::hub()` ignores lock poisoning
(`unwrap_or_else(|e| e.into_inner())`): the data is display data, so a
panic in one holder must not take the app down.

### Start-up

`run()` (in order): create `AppState`, `manage` it, then in `setup`:
`spawn_pump`, start MCP (`OXIDECK_MCP_PORT` or `mcp::DEFAULT_PORT` 7845;
the result is written to the hub backlog with `Hub::note`), and
`open_main_window`. The window is declared in `tauri.conf.json` with
`create: false`; `open_main_window` builds it itself with a WebView2 data
folder from `webview_dir::candidates`, trying each candidate that passes
`webview_dir::writable` until one works (`OXIDECK_WEBVIEW_DIR` is tried
first).

The hub starts with `IdleSource`: no vehicle, every command refused. The
app never simulates a vehicle.

## The hub and the source contract

`src-tauri/src/hub.rs`, `Hub`:

| Method | Called from | Does |
|---|---|---|
| `tick(dt_s)` | pump | `source.step(dt)`, stores the frame in `last`; takes the notes queued by `note` since the last tick and hands them to `source.record_events` (the `.events.txt`); `source.drain_events()`, appends those to `backlog` (at most `BACKLOG_MAX` = 500). Returns `(frame, notes + source events)`. |
| `drain_status()` | pump | `source.drain_status()`: every STATUSTEXT since the last call, in order. |
| `drain_results()` | pump | `source.drain_results()`: COMMAND_ACK answers and timeouts since the last call. |
| `command(cmd)` | Tauri commands without a ticket (`request_params`, `set_param`) | `source.command(cmd)`. |
| `command_tracked(cmd)` | Tauri commands that send a `COMMAND_LONG` | `source.command(cmd)?` then `source.take_ticket()`; returns `Option<u32>`. |
| `select(kind, addr)` | `select_source` | Builds the new source first; on error the old one stays. `SourceKind::parse`: `"mavlink"` → UDP, `"serial"` → serial, `"ble"` → Bluetooth (CRTP tunnel), `"none"` → idle. Dropping the old source closes its socket/port and its log files. |
| `params()`, `backlog()`, `last_frame()` | Tauri commands, MCP | Copies. |
| `note(kind, text)`, `note_rejected(text)` | `run()`, `select_source` | Add a GCS-side event (time = the last frame's) to the backlog at once and queue it for the next `tick`. |

Events written with `note` / `note_rejected` therefore go the same way as
the source's own: the next `tick` returns them, the pump emits them as
`gcs-events`, and the active source writes them to its `.events.txt` (the
MCP start-up line is noted while no source is open, so it reaches the UI
and the backlog but no file). A failed source change is shown this way;
`app.js` adds the returned error text itself only in a plain browser page.

`src-tauri/src/telemetry.rs`, `TelemetrySource` (the trait every source
implements; `Send` so it can live in the mutex):

```rust
fn step(&mut self, dt_s: f32) -> TelemetryFrame;   // advance, return the frame
fn drain_events(&mut self) -> Vec<Event>;          // log lines since the last call
fn command(&mut self, cmd: Command) -> Result<(), String>;
fn params(&self) -> Vec<ParamEntry>                // default: empty
fn take_ticket(&mut self) -> Option<u32>           // default: None
fn drain_results(&mut self) -> Vec<CommandResult>  // default: empty
fn drain_status(&mut self) -> Vec<StatusText>      // default: empty; every STATUSTEXT in order
fn record_events(&mut self, events: &[Event])      // default: nothing; GCS notes into the source's log
```

Time is an argument: the pump measures `dt` with `Instant` and passes it
in; sources add it to their own `time_us` (`MavlinkSource::step` clamps a
step to 0.5 s and ignores non-finite or negative `dt`). The wall clock is
read only for log time stamps (`recorder::wall_us`).

Implementations today: `IdleSource` (hub.rs) and `MavlinkSource`
(mavlink_link.rs; `MavlinkUdpSource` is a type alias of it).

## The MAVLink link

`src-tauri/src/mavlink_link.rs` has two layers:

- `MavlinkState`: the vehicle model built from messages. No I/O, so tests
  feed it bytes directly (`apply_datagram`, `apply_stream_with`). Holds the
  frame, the target `(system, component)`, the parameter tables
  (`BTreeMap<(u8, u8), ParamTable>`: one per sending (system, component),
  each by index, so the OSD's index 3 never overwrites the autopilot's;
  see [Parameter tables per component](#parameter-tables-per-component)), the STATUSTEXT
  repeat filter (`status_seen`), every STATUSTEXT not handed out yet
  (`status_queue`, at most 64), pending ACKs (`acks`), saves and
  bootloader reboots already ACCEPTED (`settled`, for a second answer),
  their answers (`results`), the position origin (`origin`, the first
  GLOBAL_POSITION_INT fix; `global_boot_ms`, `local_pos_us`), queued
  events, the pre-flight tracker (`preflight`: the checklist's STATUSTEXT
  lines, last arm refusal, RC, attitude and SYS_STATUS with their times)
  and the vehicle log client (`logs`, `vehicle_logs::LogClient`).
- `MavlinkSource`: the `TelemetrySource`. Owns a `Transport`
  (`Udp { socket, peer }`, `Serial { port, name, tried_us, rx }` or
  `Tunnel { link, rx, silent }`: MAVLink in a CRTP tunnel
  over a `GattCarrier`, see below), the
  `MavlinkState`, the `Recorder` (GCS log), the GCS sequence number, the
  parameter-download state (`param_sync`) and the ticket counter.

Constructors: `MavlinkSource::bind(addr)` (UDP, non-blocking;
`DEFAULT_LISTEN` = `0.0.0.0:14550`) and `MavlinkSource::open_serial(port)`
(115 200 baud, 1 ms read timeout, DTR raised because USB CDC devices often
send only after the host raises it). Both go through `with()`, which also
starts the `Recorder` in `recorder::log_dir()`; if that fails the source
still opens, `rec` is `None` and arming is refused. `log_dir()` probes its
candidates once per run (`log_dir_candidates`: `Documents/OxiDeck/logs`,
then `logs` next to the executable) and takes the first one a file can be
written in: some Windows setups refuse an unsigned program every write
under Documents, AppData and Temp, and without the fallback the interlock
blocked Arm for good. The error text names the step and the path.

### The CRTP tunnel transport (Bluetooth LE, framed by a profile)

Everything specific to a device family is a profile, parsed from
`ble-profiles/*.toml` by `ble_profile` (`BleProfile`: UUIDs, value size,
a `Framing`, `Timing`; bundled with `include_str!`, bad files refused with
the file named). `ble_link::scan` matches each peripheral against every
profile (advertised service first, then name prefix) and returns the
device with the profile's display name and a `choice` (profile id and
device id); an unmatched device is not listed. The UI hands the `choice`
back to `select_source("ble", choice)`, and the hub looks the profile up.

`MavlinkSource::open_ble(profile, id)` starts a `ble_link::BleCarrier` (a
thread with a small tokio runtime that holds the `btleplug` connection,
reconnects and forwards BLE values over channels) and wraps it with
`open_tunnel(carrier, profile, text)`, which tests call with a fake
carrier.
`crtp_tunnel::CarrierLink` sits between: received notifications are put
back together into CRTP packets (`crtp_tunnel::Reassembler`), the tunnel
port's bytes go into the same `FrameBuffer` / `apply_stream_with` as a
serial port; encoded frames are queued (`MANUAL_CONTROL` and
`COMMAND_LONG` as urgent) and cut into pieces of the profile's size (18
bytes in the bundled profile), and when nothing waits a CRTP null packet
polls the vehicle at least every poll period (20 ms there), because
the vehicle sends one packet only per packet received. A change of the
carrier's connection state empties the queue, so nothing queued for a
lost link is sent later. No device-specific number is in code: ports,
sizes, UUIDs and times come from the profile (`ble_profile.rs`). The design and what is still unverified:
[plan-ble-crazyflie.md](plan-ble-crazyflie.md#implementation-status).

### `MavlinkSource::step` (once per pump tick)

```
time_us += dt
receive()                  drain the socket / port into MavlinkState (and the .tlog)
state.expire_acks(now)     commands older than ACK_TIMEOUT_US -> NoAnswer
link = state.link_state()  Connected if a vehicle message came in the last 2 s
reopen_serial(link)        serial only: while not Connected, close + reopen the
                           port by name every SERIAL_REOPEN_US (1 s)
on link change             event; if not Connected: forget_params(), link_lost()
                           (checklist tracker cleared, log transfer failed), param_sync = None
GCS HEARTBEAT              every HEARTBEAT_PERIOD_US (0.5 s) while a peer/port/tunnel
                           is open; urgent on the tunnel (see below)
sync_params()              while Connected, until the list is complete
pump_logs()                send what the log client asks for (LOG_REQUEST_*), write a
                           finished download to its file, log the end of an operation
run_hop()                  the hop state machine (hop.rs) reads the frame, the height
                           age, unhanded command answers and refusal lines; sends
                           Arm / AltHold / Land / forced disarm through command()
run_sticks()               MANUAL_CONTROL when due (25 Hz) if the hop or the Sticks
                           switch wants one, the transport is up and the page pinged
                           within 300 ms; otherwise the stream stops
run_flight()               the commanded flight (flight.rs) reads the same
                           observations (and the vehicle's latest thrust hop /
                           TILT CUT-OFF line); sends Arm / thrust hop (31012) /
                           NAV_TAKEOFF / NAV_LAND / forced disarm through
                           command(), repeated until answered
flush()                    tunnel only: write the pieces and null packets now due
build the frame            copy of state.frame + time_us, link, phase Unknown,
                           rc_ok, logging (rec.is_some()), params_received/total
```

### The GCS heartbeat and the commanded flight

A vehicle with `RC_NEED` 0 (Oxipilot ADR-0024 D2 option B) refuses to arm
without a ground-station HEARTBEAT in the last 3 s and, armed, takes 3 s
without one as its link-loss failsafe: it lands by itself. OxiDeck's
heartbeat therefore comes from `step` alone, every `HEARTBEAT_PERIOD_US`
(500 ms: with a 1 s period the 30 Hz pump sent it every 1.03 s, just
under 1 Hz), on every transport while it is open (UDP once the vehicle's
address is known), whatever else is going on: a parameter download, a
log download, the stick hop or the flight. On the tunnel it is an urgent
frame like `COMMAND_LONG` and `MANUAL_CONTROL`, so it waits at most for
the frame being cut, and an urgent frame that finds the 1 kB uplink queue
full makes room by dropping the oldest waiting ordinary frames (parameter
and log requests, which are asked again). Tests:
`the_gcs_heartbeat_goes_out_twice_a_second_on_the_30_hz_pump_whatever_else_is_sent`
(UDP, `birim.rs`) and
`the_gcs_heartbeat_reaches_the_vehicle_at_least_once_a_second_through_a_parameter_download`
(tunnel, `ble_and_hop.rs`).

`flight.rs` is the Hop panel's Take off: a pure state machine (`Flight`,
time and observations as `hop::HopInput`, sends as `FlightSend`), with
two ways off the ground (`FlightSettings::method`): the **thrust hop**
(`HopMethod::Thrust`, the default) and the **height take-off**
(`HopMethod::Height`). Phases Idle, Arming, then HopStarting and Hopping
(thrust hop) or TakingOff, Climbing, Holding (height take-off), Landing,
LinkLost, StoppingMotors, and the ends Landed, Aborted (never took off),
MotorsStopped. The thrust hop: after the arm, Oxipilot's thrust hop
(`Command::ThrustHop`, `COMMAND_LONG` `MAV_CMD_USER_3` 31012, param1 the
ceiling (the level motor command, a fraction of the motor range), param2 ramp, param3 hold) until answered; its ACK,
the vehicle's `thrust hop: to` line or a repeat refused `already so`
counts as started. In Hopping no height is read: the vehicle's own
disarm (the end of its ramp down) ends it Landed, with the vehicle's
latest `thrust hop ...` / `TILT CUT-OFF ...` line as the reason unless it
was the planned end or Land; a tilt over 20 deg, lost telemetry, a silent
page or the vehicle leaving Stabilize sends Land (the vehicle ramps down
from where it is); still armed 5 s after the planned end is a warning.
The gate for the thrust hop waives the accelerometer-calibration item
(`flight_gate(HopMethod::Thrust)`: the waived items come back as the
flight's warning and as `HopPanel::start_warnings`); the bench-cap
warning (`flight::bench_cap_warning`, `BENCH_CAP_PCT` 50, a mirror of the
vehicle's `BENCH_MOTOR_MAX`) is set when the ceiling is over it and the
vehicle's `BENCH PROFILE` status line is fresh
(`Preflight::bench_profile`). Each command goes through `MavlinkSource::command` (the
same ticket and `COMMAND_ACK` path as a button) and is sent again when
its answer is `NoAnswer` (the 1.5 s ACK timeout), `SEND_TRIES` (3) times
in all; the heartbeat showing the asked state (armed, AltHold, Land,
disarmed) counts as the answer, and a repeated take-off refused
`already so` counts as accepted. A disarmed heartbeat is read as a disarm
only after one showed armed in this flight (it comes at 1 Hz, the ACK
sooner). Gate (`flight_gate`): no stick hop running and virtual sticks
off (the vehicle would take them as its transmitter; their throttle at
the bottom is a descent in AltHold), the gate both take-offs share
(`takeoff_gate`: live link, transport up, disarmed, page alive, no
`prearm:` reason, the vehicle's checks passed, no pre-flight item not
ready) and the whole parameter list. While armed every fault sends Land;
with the transport down nothing is sent (`LinkLost`) and the vehicle
lands by itself; when the link comes back with the vehicle still armed,
Land is sent. `HopCommand::Land` and `HopCommand::Kill` go to the stick
hop while it runs, else to the flight (Land also lands an armed vehicle
when no flight runs). `hop.rs`, the stick-driven hop, is kept with its
wiring and tests but has no control in the page; the two never run at
once. The pre-flight card's RC item is ready without RC frames when the
vehicle's `RC_NEED` is 0.

### Vehicle identification

`MavlinkState::apply` drops, before anything else:

- a HEARTBEAT from a GCS (`MAV_TYPE_GCS`) or a non-autopilot
  (`MAV_AUTOPILOT_INVALID`);
- any message only a GCS sends (`gcs_only`: `COMMAND_LONG`,
  `COMMAND_INT`, `PARAM_SET`, `PARAM_REQUEST_LIST`, `PARAM_REQUEST_READ`);
- once a target is known, anything from another system id.

The first remaining HEARTBEAT sets the target. Only after that does a
message count as a vehicle message (`vehicle_messages()`); on UDP the
reply address `peer` is set to the sender of a datagram that raised that
count, so commands never go to another ground station. Before the first
HEARTBEAT, telemetry is still applied to the frame (and keeps the link
"Connected"), but commands fail with "no vehicle HEARTBEAT yet".

### Parameter download

`sync_params` (called each step while Connected): the first call sends
`PARAM_REQUEST_LIST`; when `PARAM_RETRY_US` (1.5 s) passes without a new
parameter it asks again: up to `PARAM_READ_BATCH` (16) missing indices
with `PARAM_REQUEST_READ` (`param_read`), or the whole list again when
nothing is known to be missing. `param_progress()` is `(received, total)`
with total = the largest `param_count` seen. The list is dropped when the
link stops (the vehicle may come back with other values).

### GCS log

`src-tauri/src/recorder.rs`. `Recorder::start(dir)` creates
`<YYYY-MM-DD_HH-MM-SS UTC>.tlog` and `.events.txt`. `message()` is called
for every decoded message received (the `sink` closure in `receive()`) and
every message sent (`MavlinkSource::send`), and writes an 8-byte
big-endian wall-clock µs stamp + the re-encoded MAVLink 2 packet.
`events()` is called from `drain_events()`. Buffers are flushed at least
once a second (`maybe_flush`) and on drop. `list_logs` and `summarize`
serve the MCP tools.

### MCP server

`src-tauri/src/mcp.rs`. A minimal HTTP/1.1 server (one request per
connection, `Connection: close`) for MCP "Streamable HTTP" with JSON
replies, protocol `PROTOCOL_VERSION` 2025-06-18. `handle()` is the
network-free JSON-RPC part (`initialize`, `ping`, `tools/list`,
`tools/call`; notifications get no body, HTTP 202). `origin_ok` refuses a
non-loopback `Origin` (403); only `POST /mcp` is served. The seven tools
(`get_vehicle_status`, `get_events`, `get_parameters`,
`get_preflight_checklist`, `get_flight_status`, `list_logs`,
`summarize_log`) are read-only by design; `get_flight_status` is the Hop
panel (`HopPanel`: the commanded flight's phase, step, reason, warning
and tries, why Take off is blocked, height, `RC_NEED`, `TKO_ALT_MAX`, the
link, the stick hop's state); `log_summary` in `lib.rs` accepts only a bare `.tlog` file name.
`get_parameters` takes an optional `component`: without it the
autopilot's list, with it that component's table
(`Context::component_params`; for 157 the decoded `osd::Layout`).

An eighth tool, `send_command`, exists only when the operator started the
app with `OXIDECK_MCP_COMMANDS=1` (`Context::commands_enabled`), for bench
work with the propellers off. Its `command` argument, all of them:

| `command` | Arguments | What goes out |
|---|---|---|
| `arm` | - | `COMPONENT_ARM_DISARM` param1 1 |
| `disarm` | - | param1 0 (refused by the vehicle in the air) |
| `force_disarm` | - | param1 0, param2 21196, once: the motors stop even in the air |
| `set_mode` | `mode` (`Manual`, `Stabilize`, `AltHold`, `PositionHold`, `Mission`, `Return`, `Land`) | `DO_SET_MODE` |
| `takeoff` | `height_m` (> 0) | `NAV_TAKEOFF` once, param7 the height; the vehicle must be armed and on the ground, it clamps to `TKO_ALT_MAX` |
| `land` | - | `NAV_LAND` once |
| `hop` | `height_m` (0.05..1.0, default 0.1), `hold_s` (1..10, default 3) | the Hop panel's Take off with the height take-off: the whole commanded flight, gate and retries included (`HopCommand::Takeoff`) |
| `thrust_hop` | `thrust_pct` (1..100, default 20; the level motor command in percent of the motor range, not a thrust fraction and not relative to `THR_HOVER`), `ramp_s` (0.2..5, default 1.5), `hold_s` (0..10, default 1) | the Hop panel's Take off with the thrust hop: gate (an uncalibrated accelerometer a warning), arm, the thrust hop until answered, watch until the vehicle disarms by itself (`HopCommand::Takeoff` with `FlightSettings::thrust`) |
| `thrust_hop_command` | `thrust_pct` (required), `ramp_s` (default 1.5), `hold_s` (default 1) | the single 31012 command once (`Command::ThrustHop`), no gate, no arm, no watching; the vehicle must already be armed, landed, in Stabilize |
| `stop_motors` | - | the Hop panel's Stop motors (`HopCommand::Kill`): forced disarm repeated every 100 ms until disarmed, 2 s at most |
| `set_param` | `name`, `value`; with `component` that component's parameter; for 157 `column`, `row`, `shown` instead of `value` (packed by `mcp_component_value`, not clamped) | `PARAM_SET` |
| `save_params` | - | `PREFLIGHT_STORAGE` (the board restarts) |
| `request_params` | optional `component` (e.g. 157) | `PARAM_REQUEST_LIST` |
| `calibrate_gyro`, `calibrate_accel` | - | `PREFLIGHT_CALIBRATION` |

The vehicle commands go through `Hub::command_tracked` like a click,
`hop` and `stop_motors` through `Hub::hop` like the panel's buttons, so
the same refusals apply, and each use is noted in the event log as
"AI (MCP): ...". There is no motor test
and no mission upload. `OXIDECK_SOURCE=<kind>[:<address>]` (`serial:COM7`,
`mavlink:0.0.0.0:14550`) selects the source at start-up so such a run
needs no click.

## Parameter tables per component

Oxipilot serves two parameter tables over MAVLink: the autopilot's
(component 1, the one its HEARTBEAT names) and the analog OSD's
(component 157, `MAV_COMP_ID_OSD`, Oxipilot ADR-0027; it sends no
HEARTBEAT and answers only requests addressed to 157). Indices are per
component, so `MavlinkState` keeps a `ParamTable` per (system, component)
of the sender:

- **The autopilot's table** is the target's (before the first HEARTBEAT:
  system 1, component 1). Everything that existed before uses only it:
  `params()`, `param_progress()` (the status bar's counter),
  `params_complete()` (the gate on Arm, mode, `set_param`, Save),
  `params_by_name()` (the checklist), `missing_params()`, the `params`
  Tauri command, MCP `get_parameters` without `component`. A
  `PARAM_VALUE` from any other component cannot change any of these.
- **Another component's table** (`component_table(c)`) is read only when
  asked: `Command::RequestComponentParams(c)` sends `PARAM_REQUEST_LIST`
  to it and puts it in `MavlinkSource::followed`; from then on
  `sync_params` keeps it complete like the autopilot's (missing indices
  by `PARAM_REQUEST_READ` to that component). A component that never
  answers is asked `COMPONENT_LIST_TRIES` (3) times, 1.5 s apart, then
  counts as `NoAnswer`; asking again starts over. On a lost link every
  table is dropped and the followed components are read again on return.
  `TelemetrySource::component_params(c)` hands out a `ComponentParams`
  (`state` NotRequested / Waiting / NoAnswer / Loading / Complete,
  received, total, the entries, `unsaved`).
- **Writes** to another component, `Command::SetComponentParam`, need its
  complete table: the type comes from it, and an integer type takes whole
  numbers only.
- **Values** stay the `param_value` float as received. For `INT32`
  Oxipilot C-casts the integer into the float (`n as f32`, ArduPilot
  style, not the integer's bytes), so `1066` travels as `1066.0` both
  ways; positions (at most 1535) are exact in an `f32`. Tested in
  `tests/osd_and_components.rs`.
- **Unsaved:** each table remembers its values when it was first complete
  on this link (what the vehicle loaded from flash) and again when a
  `PREFLIGHT_STORAGE` is ACCEPTED; `unsaved()` lists the names that
  differ. Oxipilot restarts to store, so after a Save the list is read
  again anyway.

`src-tauri/src/osd.rs` decodes the OSD table for the Video / OSD page and
MCP: packing (`pack`, `unpack`), the NTSC row rule (`drawn_row`,
`rows_for`), footprints (`info`, with a generic one for an `OSD_*_POS`
name it does not know) and `clamp`; `place` is what a drop sends
(`Hub::osd_place`). Tauri commands: `osd_layout`, `osd_request`,
`osd_place`, `osd_set`.

## From a serial byte to a pixel

```
 USB CDC / UART bytes
        |
        v
 MavlinkSource::receive()          (pump thread, inside step)
   p.read(&mut buf[2048])          until a read times out (1 ms) or returns 0
        |
        v
 MavlinkState::apply_stream_with(now, &mut rx, bytes, sink)
        |
        v
 FrameBuffer::feed(bytes, |frame| ...)
   - append to buf; find STX 0xFD (v2) or 0xFE (v1)
   - frame_len(): v2 = 10 + len + 2 (+13 if signed); v1 = 6 + len + 2
   - incomplete -> keep the tail for the next read, unless a complete
     CRC-valid frame later proves this start byte was noise
   - complete candidate -> MavlinkReader::read_any_message
       Ok            -> sink (Recorder::message) + apply(); consumed
       Io error      -> not a frame (CRC fails): skip one byte
       other error   -> valid frame of another dialect: skip it whole
   - more than 4096 bytes kept -> cleared
        |
        v
 MavlinkState::apply(now, header, msg)
   filters (above), last_rx_us = now, then per message:
   HEARTBEAT  armed, vehicle_critical, mode (+ events)   ATTITUDE  roll/pitch/yaw, rate_rps
   LOCAL_POSITION_NED  pos/vel                            GLOBAL_POSITION_INT  pos/vel (see below)
   SYS_STATUS  battery, battery_pct                       GPS_RAW_INT  gnss_sats
   RC_CHANNELS  rc_channels, rc_count, rc_lq_pct          SERVO_OUTPUT_RAW  motor_out
   STATUSTEXT  status_text, status_queue (+ event once per kind)
   PARAM_VALUE  params[(system, component)][index], updates += 1
   COMMAND_ACK  resolve the pending ticket (or a second answer, see below)
        |
        v
 step() returns a TelemetryFrame (Copy)  -> Hub::tick -> pump
        |
        v
 app.emit("telemetry", frame)  serde JSON (status_text as a string, enums as names)
 app.emit("gcs-events", [Event])        only when there are new ones
 app.emit("status-text", [StatusText])  only when there are new ones
 app.emit("command-result", [CommandResult])  only when there are answers
        |
        v
 bridge.js: tauri.event.listen("telemetry", e => onFrame(e.payload))
            ("status-text" -> app.js -> vehicle.status(list))
        |
        v
 app.js onFrame(f)
   - source changed or time went back -> clear history and trail, go live
   - showLink(f)       Connect button colour/label
   - history.push(f)   (10 min at 30 Hz)
   - vehicle.update(f) vehicle.js: link-drop reset, Detect, render() if the tab is visible
   - mission.update(f)
   - once per animation frame: redraw() + charts.draw(history, cursor)
        |
        v
 redraw(): view.update(f, live) (three.js scene; viewport.js runs its own
           requestAnimationFrame loop for the camera), HUD numbers, compass,
           horizon, renderProps(f), mode buttons, status bar (always the
           newest frame)
        |
        v
 vehicle.js render(): one key over everything shown; if unchanged, nothing;
           else put(cardId, html) rewrites only cards whose html changed
```

UDP is the same from `apply` on; `receive()` reads whole datagrams and
uses `apply_datagram_with` (a fresh `MavlinkReader` per datagram, no
carry-over buffer, a frame split across datagrams is lost).

Parameters take a separate, polled path: `app.js` calls
`OxiBridge.params()` (Tauri command `params`) every 500 ms, compares the
JSON with the previous list and, when it changed, passes it to
`vehicle.params(list)` and `mission.params(list)`.

Only the **latest** STATUSTEXT is in the frame (`status_text`, 50 bytes;
the CRITICAL alert and MCP use it). Every STATUSTEXT, in order, also goes
to the UI as the `status-text` event (`StatusText { time_us, severity,
text }`), so two lines within one pump tick (a calibration side followed
by the result) both reach `vehicle.status(list)`.

**Position from `GLOBAL_POSITION_INT`:** a message with a fix (lat/lon not
0/0 and in range, `fix_deg`) gives north/east relative to the first fix
of the session (`north_east_m`: equirectangular, 111 320 m per degree, in
`f64`) and down = -`relative_alt`; `reported.position` stays false until
a fix arrives. The origin is taken again when `time_boot_ms` goes back by
more than 1 s (the vehicle restarted; position "not reported" until its
next fix) and with every new source (a new `MavlinkState`). A
`LOCAL_POSITION_NED` from the last second (`LOCAL_POSITION_WINS_US`) wins:
`GLOBAL_POSITION_INT` is then ignored.

**Second ACK:** after the vehicle ACCEPTED a `PREFLIGHT_STORAGE` or a
`PREFLIGHT_REBOOT_SHUTDOWN`, the ticket is kept in `settled` for
`SECOND_ACK_WINDOW_US` (1 s). A `COMMAND_ACK` for that command with no
pending ticket is matched there: a refusal is logged ("Vehicle denied
after accepting: ...") and handed out as a second `CommandResult` with the
same id, which the bridge waits for (`SECOND_ANSWER_MS`, 400 ms).

## From a button click to the vehicle

```
 click "Land" (ribbon MODE, data-mode="Land")
        |
        v
 app.js send({kind: "mode", mode: "Land"})
        |
        v
 bridge.js command(cmd) -> tracked("set_mode", {mode: "Land"})
   id = await tauri.core.invoke("set_mode", {mode})
        |
        v
 lib.rs #[tauri::command] set_mode(state, mode)        (main thread)
   FlightMode::parse("Land") -> Command::SetMode(Land)
   state.hub().command_tracked(cmd)
        |
        v
 Hub::command_tracked -> MavlinkSource::command(cmd)
   ticket = None
   refusals: Arm without a log; SetMode(SafetyOverride); SetMode(Disarmed) (use Disarm);
             Arm/SetMode/SetParam/SaveParams while the parameter list is incomplete;
             no target yet ("no vehicle HEARTBEAT yet")
   build the message: mode_command(target, m)  -> COMMAND_LONG DO_SET_MODE
                                                  param1 1, param2 custom mode
   send(): Recorder::message + encode(seq) + UDP send_to(peer) / serial write_all
   COMMAND_LONG -> ticket id = next_ticket; state.expect_ack(now, id, MavCmd, label)
   event "Command sent: ..."  (not for the motor test)
   -> Ok(()) ; Hub returns take_ticket() = Some(id)
   (on any error: event "Command refused: ...", Err(text) back to the UI)
        |
        v
 bridge.js: id known; if the answer already arrived (early map) resolve now,
            else wait in `waiting` (gives up after ANSWER_WAIT_MS = 4 s)
        |
        :   vehicle answers COMMAND_ACK { command: DO_SET_MODE, result }
        v
 MavlinkState::apply: ack_outcome(result)
   IN_PROGRESS -> restart that ticket's clock, keep waiting
   otherwise   -> the oldest pending ack with the same MavCmd: resolve()
                  event ("Vehicle accepted: ..." / "Vehicle denied: ..."),
                  results.push(CommandResult { id, command: label, outcome })
   no ACK within ACK_TIMEOUT_US (1.5 s) -> expire_acks -> outcome NoAnswer
        |
        v
 pump: Hub::drain_results -> app.emit("command-result", [..])
        |
        v
 bridge.js onResults: resolve the promise with null (Accepted) or a reason
 (WHY table) -> the caller (app.js send logs a warning; vehicle.js shows it)
```

Commands without a `COMMAND_LONG` (`request_params` → `PARAM_REQUEST_LIST`,
`set_param` → `PARAM_SET`) get no ticket; the Tauri command returns `()`
and the bridge resolves with `null` as soon as the bytes are written. A
`PARAM_SET` is confirmed by the vehicle's `PARAM_VALUE` echo, which the UI
detects through `ParamEntry.updates` (see [ui.md](ui.md#live-parameter-writes)).

ACKs are matched by command id (`MavCmd`) only, oldest first, because
`COMMAND_ACK` carries no sequence. Two outstanding commands of the same
kind (the motor test, repeated every 250 ms) are answered in order.

## Tauri commands

All registered in `tauri::generate_handler!` in `run()`. Argument names in
JS are camelCase (Tauri converts them: `timeoutS` → `timeout_s`).

| Command | Args | Returns | Back end |
|---|---|---|---|
| `arm` | - | `Result<Option<u32>, String>` | `Command::Arm` |
| `disarm` | - | ticket | `Command::Disarm` |
| `force_disarm` | - | ticket | `Command::ForceDisarm` (param2 21196; the UI asks first) |
| `set_mode` | `mode` (FlightMode serde name) | ticket | `Command::SetMode`; `Disarmed` and `SafetyOverride` are refused by the source |
| `reboot_bootloader` | - | ticket | `Command::RebootToBootloader` |
| `save_params` | - | ticket | `Command::SaveParams` |
| `calibrate_gyro` | - | ticket | `Command::CalibrateGyro` |
| `calibrate_accel` | - | ticket | `Command::CalibrateAccel` |
| `motor_test` | `output: u8, percent: f32, timeout_s: f32` | ticket | `Command::MotorTest`; percent must be 0..100, timeout clamped to 0.1..3 s |
| `request_params` | - | `Result<(), String>` | `Command::RequestParams` |
| `set_param` | `name: String, value: f32` | `Result<(), String>` | `Command::SetParam`; value must be finite |
| `select_source` | `kind: "mavlink" \| "serial" \| "ble" \| "none"`, `addr: Option<String>` (`ble`: device id from `ble_scan`) | `Result<(), String>` | `Hub::select` |
| `ble_scan` | - | `Result<Vec<BleDevice>, String>` | async: `ble_link::scan` off the UI thread (about 2.5 s; connects nothing) |
| `hop_ping` | - | `Option<hop::HopPanel>` | marks the page alive (a running flight lands without it; virtual sticks need a ping within 300 ms) and returns the Hop panel (`null` without a MAVLink source) |
| `flight_takeoff` | `method: String` ("thrust" / "height"), `height_m: f32, hold_s: f32, thrust_pct: f32, ramp_s: f32, thrust_hold_s: f32` | `Result<(), String>` | `HopCommand::Takeoff`: the panel's Take off (the commanded flight) in the chosen way; the chosen way's settings range-checked (height 0.05..1.0 m, 1..10 s; thrust 1..100 %, 0.2..5 s, 0..10 s), refused unless `flight_gate(method)` passes |
| `hop_land` | - | `Result<(), String>` | `HopCommand::Land`: ends the stick hop or the flight, or lands an armed vehicle (`NAV_LAND`, repeated until answered) |
| `hop_kill` | - | `Result<(), String>` | `HopCommand::Kill` (Stop motors): forced disarm every 100 ms until disarmed (2 s at most), any phase |
| `hop_start` | `height_m: f32, hover_s: f32, climb_s: f32` | `Result<(), String>` | `HopCommand::Start`: the kept stick hop (no control in the page) |
| `sticks_enable` | `on: bool` | `Result<(), String>` | `HopCommand::Sticks` (no control in the page; switching on is refused while a flight runs) |
| `serial_ports` | - | `Vec<String>` | `mavlink_link::serial_ports` (natural order) |
| `params` | - | `Vec<ParamEntry>` | `Hub::params` |
| `event_backlog` | - | `Vec<Event>` | `Hub::backlog` |
| `preflight` | - | `preflight::Checklist` | `Hub::preflight` → `TelemetrySource::preflight` (idle source: everything but link and log unknown) |
| `log_list` | - | `Result<(), String>` | `LogCommand::List`; refused without a link, while armed or busy |
| `log_download` | `id: u16, size: u32, time_utc: u32` | `Result<bool, String>` | async: the "Save as" dialog (`rfd`, `.oxl` added when missing), then `LogCommand::Download`; `false` when the dialog was closed |
| `log_cancel` | - | `Result<(), String>` | `LogCommand::Cancel` (sends `LOG_REQUEST_END`) |
| `log_status` | - | `Option<vehicle_logs::LogStatus>` | `Hub::log_status` (`null` without a MAVLink source) |
| `log_reveal` | - | `Result<(), String>` | Explorer `/select,` on the path of the last saved log (never a path from the page) |
| `map_providers` | - | `Vec<map_provider::Provider>` | bundled, then the user's (no URL or key in the JSON) |
| `map_settings` | - | `map_service::SettingsView` | cache limit, expiry, network, the user's providers without their keys (`has_key`) |
| `map_set_options` | `limit: u32, expiry: u32, network: bool` | `Result<(), String>` | stored in `map.json` (brought into range), evicts at once |
| `map_save_provider` / `map_delete_provider` | `provider: UserProvider` / `id` | `Result<(), String>` | the same checks as a bundled file; `key: null` keeps a stored key, `""` removes it |
| `map_cache_stats` / `map_cache_clear` | - / `all: bool` | `CacheStats` / count | `all` false keeps offline areas |
| `map_offline_plan` / `map_offline_start` | `area: {provider, south, west, north, east, min_zoom, max_zoom}` | `Result<tile_download::Plan, String>` | count, size, time, refusal with the reason; start refuses what the plan refuses |
| `map_offline_status` / `map_offline_cancel` | - | `JobStatus` / - | progress of the current or last download |
| `map_offline_areas` / `map_offline_delete` | - / `id: u64` | `Vec<OfflineArea>` / `Result` | forgetting an area keeps its tiles as ordinary cache tiles |
| `map_open_attribution` | `id` | `Result<(), String>` | opens a known provider's attribution link (http/https only) in the system browser |
| `map_offline_plan_terrain` | `area` (with `terrain: <provider id>`) | `Result<Plan, String>` | the area's terrain at the provider's sample zoom; `map_offline_start` with `terrain` downloads it after the map area |
| `map_set_terrain` | `provider: String` (`""` first, `off`), `clearance: f32` | `Result<(), String>` | stored in `map.json` |
| `map_terrain_ground` / `map_terrain_vehicle` / `map_terrain_profile` | `points: [{lat, lon}]` / `vehicle: VehicleInput` / `home: {lat, lon}, route: [{n, e, alt, item}]` | `GroundAnswer` / `AglAnswer` / `ProfileAnswer` | async, on the blocking pool (a tile may be fetched); unknown values come back as `null` with the reason ([map.md](map.md#terrain-elevation)) |
| `flight_log_open`, `flight_log_open_downloaded`, `flight_log_summary`, `flight_log_window`, `flight_log_at`, `flight_log_close` | see [log-viewer.md](log-viewer.md#commands) | | The LOG tab: `LogViewer` state (apart from the hub), `oxl` + `log_view`; decoding runs in `spawn_blocking` |

## Events to the webview

| Event | Payload | When |
|---|---|---|
| `telemetry` | `TelemetryFrame` | Every pump tick (~30 Hz), even with no source (`source: "none"`, `link: "Disconnected"`). |
| `gcs-events` | `Vec<Event>` (`time_us`, `kind`, `text`) | When the source queued new events or the hub has new notes. `kind`: `Arming`, `ModeChange`, `Failsafe`, `Link`, `Rejected`. |
| `status-text` | `Vec<StatusText>` (`time_us`, `severity`, `text`) | When STATUSTEXT arrived: every one, in order. |
| `command-result` | `Vec<CommandResult>` (`id`, `command`, `outcome`) | When ticketed commands were answered or timed out. |

`TelemetryFrame` JSON fields (see `telemetry.rs` for the docs of each):
`time_us`, `source` (`"none"`, `"mavlink-udp"`, `"mavlink-serial"`),
`link` (`Connected` / `Waiting` / `Disconnected`), `armed`, `mode`
(FlightMode name), `phase` (always `Unknown` over MAVLink), `roll_rad`,
`pitch_rad`, `yaw_rad`, `pos_ned_m[3]`, `vel_ned_mps[3]`, `battery_v`,
`battery_pct`, `rc_ok`, `rc_channels[16]` (65535 = unused), `rc_count`,
`rate_rps[3]`, `motor_out[8]`, `rc_lq_pct` (255 = unknown), `gnss_sats`,
`vehicle_critical`, `logging`, `params_received`, `params_total`,
`status_text` (string), `lat_1e7`, `lon_1e7`, `home_lat_1e7`,
`home_lon_1e7` (the map), `reported { mode, battery, battery_pct, position,
horizontal, gnss, rc, global, home, home_from_vehicle }`. `battery_pct` is meaningful only with `reported.battery_pct`
(the vehicle may send a voltage with -1 "unknown" for the percentage).

A field whose `reported` flag is false holds a start-up placeholder and the
UI must show "not reported", never the value.

## Tests

| File | Needs | Covers |
|---|---|---|
| `src-tauri/tests/birim.rs` | nothing (loopback UDP sockets) | telemetry types, decoding, `FrameBuffer`, ACK matching and timeout, STATUSTEXT repeat window, other GCS ignored, parameter gating and retries, battery percentage, position from latitude/longitude, forced disarm, STATUSTEXT queue, second ACK, mode 0 refusal, hub notes, `webview_dir` |
| `src-tauri/tests/flight.rs` | nothing | the commanded flight against a fake vehicle: a full flight, refusals with the vehicle's reason, a lost ACK sent again, never answered, the heartbeat standing for a lost ACK, `already so`, the idle disarm, a dropped link and its return, lost telemetry, a silent page, tilt, overshoot, stale height, leaving AltHold, Land and Stop motors in every phase, a send error; the thrust hop: a full hop ended by the vehicle, its line standing for a lost ACK, a repeat and `already so`, a refusal, Land, the vehicle's own end and its reason, tilt, lost telemetry, another mode, a lost link, Stop motors, the overrun warning, settings and the bench-cap warning |
| `src-tauri/tests/ble_and_hop.rs` | nothing | BLE framing and profiles, the tunnel (urgent frames, a full queue), sticks timing, the stick hop, and end to end through a fake carrier and vehicle: the stick hop and the commanded flight (heartbeat gaps during a download, take-off, lost ACK, link loss, Stop motors, Land, `RC_NEED`; the thrust hop ended by the vehicle, Land in it, a lost link in it, the uncalibrated accelerometer a warning for it and a block for the height take-off) |
| `src-tauri/tests/log_and_mcp.rs` | nothing; one `#[ignore]` test needs a board (`OXIDECK_TEST_PORT`) | recorder files, arming interlock without a log, MCP over a real socket |
| `src-tauri/tests/preflight_and_logs.rs` | nothing (one loopback UDP test) | every checklist item from present, missing, stale and refused data; the log client against a fake vehicle that drops and reorders entries and chunks: list, download, frozen size of the running boot, changed list, armed refusal, arming mid-download, cancel, silence, foreign chunks; the whole path through `MavlinkUdpSource` to a file |
| `src-tauri/tests/flight_log.rs` | nothing (a fixture in `tests/data/`); one `#[ignore]` test reads `OXIDECK_TEST_OXL` | the `.oxl` decoder and the viewer model: a real schema-25 log against `logdec`'s values, schema 24 / 25 layouts, unknown schemas refused, damage, headers, reduction, cursor |
| `src-tauri/tests/sitl.rs` | nothing, except two `#[ignore]` tests: Oxipilot `sim-runner --mavlink 127.0.0.1:14560`, or a board on `OXIDECK_TEST_PORT` | parameters, STATUSTEXT, `reported` flags, end to end |

The library has `test = false` (`src-tauri/Cargo.toml`): a `#[cfg(test)]`
module inside `src/` would never be compiled or run, so there are none;
put tests in `tests/` (see [howto.md](howto.md#add-a-test)).

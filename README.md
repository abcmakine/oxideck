<p align="center"><img src="ui/img/logo.svg" width="112" alt="Oxipilot logo"></p>

<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
# OxiDeck — yer kontrol istasyonu prototipi

Tauri v2 masaüstü uygulaması; Autodesk Fusion 360 tarzı koyu bir çalışma
alanında aracın yönelimini, konumunu, modunu ve olaylarını canlı gösterir.

[Oxipilot](https://github.com/abcmakine/oxipilot) otopilotunun yer
istasyonu. Ayrı depodadır: otopilotla sözleşme yalnızca **MAVLink 2**'dir
(ağ protokolü), kod düzeyinde bağ yoktur; böylece Oxipilot'un katı
bağımlılık politikası masaüstü yığınına (Tauri, WebView2) uygulanmaz.
Lisans: GPL-3.0-or-later + ticari ([Lisans](#lisans)). Geçmiş, Oxipilot deposundaki `gcs/` dizininden
`git subtree split` ile taşındı.

**This is a prototype**; not for flight. It starts **disconnected** (no
simulated vehicle) and shows data only from a MAVLink source: Oxipilot
firmware over USB/serial, or Oxipilot's SITL over UDP.

![Ekran görüntüsü](docs/ekran-goruntusu.png)

## Screen layout

| Area | Content |
|---|---|
| Title bar | Tabs: **FLIGHT**, **MISSION**, **VEHICLE**, **SETTINGS** (grid / trail / height line, accent orange/blue) |
| Ribbon (FLIGHT) | CONNECTION: source (MAVLink USB/serial, MAVLink UDP), address, Connect · MOTORS: Arm, Disarm · MODE: Stabilize, AltHold, PosHold, Return, Land · VIEW: Follow, Clear trail |
| Left: BROWSER | Vehicle → Sensors (IMU, Baro, GNSS, Mag), Mission (Home) |
| Centre: 3D view (`ui/js/viewport.js`) | One bar at the bottom holds the controls. **Camera:** *Chase* (behind the vehicle, turns with it, key 1), *Top* (map view, north up, drag moves, key 2), *Free* (left drag turns, right drag moves, key 3); wheel zooms, double click returns to the vehicle, F fits, H is the home view. **Layers** (remembered): grid, range rings from home (10 m .. 1 km), trail, height line, mission plan (route and numbered items from the MISSION tab), and the instruments: numbers (ALT, V/S, G/S, HDG, distance and bearing to home), compass tape, horizon. The grid follows the view and its cell grows with the distance (1, 10, 100 m, shown bottom right); the model keeps a minimum size; an arrow at the edge points to a vehicle outside the view. View cube top right. No map tiles yet: the frame carries no latitude/longitude and the app's CSP allows no external images. |
| Right: PROPERTIES | Values of the selected tree item: attitude, position, velocity, battery, alerts; "not reported" where the vehicle sends nothing |
| Bottom: timeline | Slider over the last 10 min; one **LIVE / PAUSED** toggle · **Event log** (click = go to that moment) · **Charts** (height, climb, roll/pitch, last 30 s) |
| MISSION tab (design) | Local plan on the NED grid, height profile, core-mission checks; upload not wired. `docs/screenshots/mission.png` |
| VEHICLE tab | A menu on the left, one section at a time (`ui/js/vehicle.js`, remembered between runs): **Summary** (board and firmware from STATUSTEXT, arming checks, failsafe chain, estimator, core events, compliance), **Ports**, **Radio**, **Motors**, **VTX**, **Parameters**; Sensors is planned. `docs/screenshots/vehicle.png` |
| Status bar | The one place for always-on state: link + source, mode, ARMED/DISARMED, battery, source time, frame rate |

What is wired, what is a design and what waits for the controller:
[`docs/roadmap.md`](docs/roadmap.md).

Fare: sol sürükle = döndür, sağ/orta sürükle (veya Shift + sol) = kaydır,
tekerlek = yakınlaştır. Kaydırma yapınca "Takip" kapanır.

## Çalıştırma

### A) In a browser (UI only)

The front end is plain HTML/CSS/JS and can be opened from `ui/` with any
static server to look at the layout; without the app it has no data source
(MAVLink needs the desktop app).

### B) Masaüstü uygulaması (Tauri, Windows `x86_64-pc-windows-gnu`)

```
bash derle.sh build                 # hata ayıklama derlemesi
src-tauri/target/debug/oxideck.exe  # çalıştır (WebView2Loader.dll yanında olmalı; derleme koyar)
bash derle.sh test                  # birim testleri
bash derle.sh clippy --all-targets -- -D warnings
bash derle.sh build --release --features custom-protocol   # dağıtım derlemesi
```

Tauri CLI ve Node.js **gerekmez**; `cargo` + `tauri-build` yeterlidir. Linux /
macOS / MSVC hedeflerinde `derle.sh` yalnızca `cargo`'yu çağırır.

#### Neden `derle.sh`? (MSVC'siz Windows derlemesinin iki engeli)

Bu makinede MSVC Build Tools yok; araç zinciri `windows-gnu`. Rustup'ın
getirdiği MinGW parçaları yalnızca *bağlayıcıdır*; iki araç eksik:

1. **`dlltool` → `as` yok.** Tauri'nin bağımlılıkları (windows-link →
   windows-sys, parking_lot) `raw-dylib` kullanır; rustc bunun için GNU
   `dlltool` çağırır, o da GNU assembler'ı (`as`) ister. Çözüm:
   araç zincirindeki `llvm-ar.exe`'nin `llvm-dlltool` kişiliği.
   Ancak llvm-dlltool aynı DLL için her crate'te aynı
   `__IMPORT_DESCRIPTOR_<dll>` sembolünü üretir ve GNU `ld` yalnızca birini
   bağlar; diğer crate'in içe aktarmaları tanımlayıcısız kalır ve program
   `main`'den önce `STATUS_ACCESS_VIOLATION` ile çöker (Tauri'nin derleme
   betiğinde görüldü). `tools/dlltool_shim.rs` DLL adının harf büyüklüğünü
   kütüphane başına deterministik olarak değiştirir (`kernel32.dll` →
   `KerNel32.dll`); Windows DLL adlarını büyük/küçük harf duyarsız çözer,
   semboller ise ayrışır.
2. **`windres` yok.** tauri-build her zaman bir `.rc` derler (simge +
   Common-Controls v6 manifesti + sürüm bilgisi). `tools/windres_shim.rs`
   tauri-build'in ürettiği alt kümeyi (ICON, RT_MANIFEST) doğrudan bir COFF
   `.rsrc` nesnesine yazan asgari yer tutucudur. **VERSIONINFO atlanır**
   (exe Özellikler > Ayrıntılar boş). Manifest test ikililerine de bağlanır
   (`build.rs`), yoksa test süreci `STATUS_ENTRYPOINT_NOT_FOUND` ile ölür;
   bu yüzden birim testleri `tests/birim.rs`'tedir.

Her iki yardımcı da `src-tauri/target/llvm-tools/` altına derlenir;
sistemde hiçbir şey kurulmaz/değiştirilmez. Gerçek MinGW binutils (`as`,
`windres`) veya MSVC kurulursa sarmalayıcılara gerek kalmaz (`derle.sh`
PATH'te `windres` bulursa onu kullanır).

## Architecture

Data flow: the pump thread (30 Hz, `lib.rs`) calls `Hub::tick(dt)` →
`TelemetrySource::step` and emits `telemetry` (the frame), `gcs-events`
(new log lines) and `command-result` (the vehicle's answers to commands)
→ `bridge.js` → `app.js`, `vehicle.js`, `mission.js`. Commands go the other
way as Tauri `invoke` calls (`arm`, `disarm`, `set_mode`, `motor_test`,
`save_params`, `set_param`, `select_source`, ...).

Time is an argument (the same discipline as the Oxipilot core): sources
never read the wall clock, they get `step(dt)`. The GCS is not the core;
the `f64` and allocation rules do not apply here.

### MAVLink source

`src-tauri/src/mavlink_link.rs` speaks MAVLink 2 (the `mavlink` crate,
MIT/Apache-2.0, `common` dialect only) over UDP (`0.0.0.0:14550` by
default, SITL) or a serial / USB port (Oxipilot firmware on a board). It:

- turns HEARTBEAT (arm state, mode, critical state), ATTITUDE,
  LOCAL_POSITION_NED, GLOBAL_POSITION_INT, SYS_STATUS, GPS_RAW_INT,
  RC_CHANNELS, SERVO_OUTPUT_RAW, STATUSTEXT and PARAM_VALUE into the frame;
- takes the vehicle from the first **autopilot** HEARTBEAT (not a GCS, not
  `MAV_AUTOPILOT_INVALID`) and from then on only accepts its system id; on
  UDP, replies go to the address that vehicle sends from, never to another
  ground station on the network;
- reassembles frames split across serial reads (`FrameBuffer`);
- sends a 1 Hz GCS HEARTBEAT and reports "waiting" after 2 s without data;
- gives every `COMMAND_LONG` (arm, disarm, mode, motor test, save,
  bootloader reboot) a ticket and waits 1.5 s for its `COMMAND_ACK`. The
  answer (accepted, denied, failed, unsupported, or no answer) goes to the
  event log and to the UI, which reports a command as done only when the
  vehicle accepted it;
- logs repeated STATUSTEXT once: warnings and errors within 2 s, the
  informational lines the firmware rotates within 20 s.

Moving to the project's own `oxi-mavlink` crate (Oxipilot `crates/mavlink`,
Apache-2.0) would only change this module; `TelemetrySource` and the front
end stay as they are.

## Source map

| File | What it does, and what it talks to |
|---|---|
| `src-tauri/src/main.rs` | Entry point of the desktop app; calls `oxideck::run()` (no console window in release builds). |
| `src-tauri/src/lib.rs` | Tauri commands the UI invokes, the 30 Hz pump thread that emits `telemetry` / `gcs-events` / `command-result`, the MCP server start-up and the main window. |
| `src-tauri/src/telemetry.rs` | Source-independent types the UI sees as JSON (frame, events, flight modes, parameters, command answers) and the `TelemetrySource` contract. |
| `src-tauri/src/hub.rs` | Holds the active source (none, MAVLink UDP, MAVLink serial), switches it, forwards commands and keeps the event backlog for a reloaded UI. |
| `src-tauri/src/mavlink_link.rs` | The MAVLink 2 source over UDP or serial: decoding into the frame, parameter download, commands and their `COMMAND_ACK`, serial reconnect after a board restart. Talks to the vehicle. |
| `src-tauri/src/recorder.rs` | The GCS log of each connection: `.tlog` (every MAVLink message received or sent) and `.events.txt`, under `Documents/OxiDeck/logs`. Arming is refused without it. |
| `src-tauri/src/mcp.rs` | Read-only AI interface (MCP over HTTP on `127.0.0.1`): status, events, parameters, logs. It cannot command the vehicle. |
| `src-tauri/src/webview_dir.rs` | Chooses a writable WebView2 data folder (probing candidates) so a locked default folder does not stop the window from opening. |
| `src-tauri/tests/birim.rs` | Unit tests: telemetry types, MAVLink decoding, frames split across reads, COMMAND_ACK matching and timeouts, STATUSTEXT repeats, other GCS ignored, hub. |
| `src-tauri/tests/log_and_mcp.rs` | The GCS log files, the arming interlock without a log, and the MCP server over a real socket. |
| `src-tauri/tests/sitl.rs` | Parameters, status lines and mode reporting; ignored end-to-end tests against Oxipilot's SITL and against a board on a serial port. |
| `ui/index.html` | The page: title bar and tabs, ribbon, browser tree, 3D view and instruments, properties panel, timeline, VEHICLE sections, status bar. |
| `ui/style.css` | The dark workspace theme and every component's style (accent colours, ribbon, cards, motor and RC bars). |
| `ui/js/bridge.js` | The only link to the back end: Tauri events and `invoke` commands, waiting for the vehicle's answer to ticketed commands; in a plain browser it has no data source. |
| `ui/js/app.js` | UI glue: history buffer, HUD and instruments, properties panel, event log, timeline, status bar, ribbon buttons (Arm asks for confirmation), connection picker, parameter polling. |
| `ui/js/vehicle.js` | VEHICLE tab: board and firmware status from STATUSTEXT, arming checks, failsafe chain, ports, radio and switches (Detect), rates, accelerometer and gyro calibration, motors and motor test, VTX, parameter editor. Talks to the vehicle through `bridge.js`. |
| `ui/js/mission.js` | MISSION tab: a local mission plan on the NED grid with checks and a height profile; nothing is uploaded yet. |
| `ui/js/viewport.js` | The three.js 3D scene: grid, model, trail, range rings, mission route, camera modes and view cube. |
| `ui/js/charts.js` | Canvas strip charts (height, climb, roll/pitch) over the last 30 s. |
| `ui/vendor/three/` | three.js r160 (MIT), unmodified: `three.min.js`, its `LICENSE`, and `KAYNAK.txt`, the source note (download URL, version, date, why the UMD build). |
| `derle.sh` | `cargo` wrapper for `x86_64-pc-windows-gnu` without MSVC: builds the `dlltool` and `windres` shims from `tools/` under `src-tauri/target/llvm-tools` and runs `cargo` in `src-tauri/`. |

## Lisans

OxiDeck, Oxipilot çekirdeğiyle aynı modelle dağıtılır: **GPL-3.0-or-later**
(`LICENSE`, her dosyada SPDX başlığı) **+ ticari lisans**. Ticari lisans
açık lisansın yerine değil yanına satılır (Oxipilot `docs/lisanslama.md` §8);
kapsamı ve metni hazırlanıyor, sorular için proje sahibi.

Çift lisans ancak telif tek elde toplandığı sürece mümkündür. Bu yüzden:

- **Katkılar CLA ister** ([CONTRIBUTING.md](CONTRIBUTING.md)); CLA metni
  hazır olana kadar dış katkı kabul edilmez.
- **Temiz oda:** başka yer istasyonlarının (QGroundControl, Mission Planner…)
  veya otopilotların kodu alınmaz; yalnızca yayımlanmış spesifikasyonlardan
  (MAVLink) yazılır.
- **Üçüncü taraf bağımlılıklar** hem GPL hem kapalı (ticari) dağıtıma uygun
  olmalıdır: MIT, Apache-2.0, BSD, ISC, Zlib, Unicode, Unlicense, CC0, 0BSD.
  GPL/LGPL/AGPL bir bağımlılık ticari sürümü imkânsız kılar ve reddedilir.
  MPL-2.0 yalnızca **derleme anında** ve değiştirilmeden kullanılan, adıyla
  listelenmiş crate'ler için kabul edilir (aşağıda); sevk edilen ikiliye
  copyleft üçüncü taraf kodu girmez. Kural CI'da `tools/lisans-kapisi.sh`
  ile denetlenir.

Bileşenler:

- three.js r160 — MIT (`ui/vendor/three/LICENSE`, kaynak:
  `https://cdn.jsdelivr.net/npm/three@0.160.0/build/three.min.js`).
  r160'ın UMD derlemesi açılışta konsola bir "deprecated" uyarısı basar;
  ES modülü sürümü `file://` ile açılamadığı için bilinçli seçildi.
- `mavlink` 0.19 (+ mavlink-core, mavlink-bindgen) — MIT/Apache-2.0.
- Tauri 2.x ve bağımlılık ağacı — MIT/Apache-2.0/BSD/ISC/Zlib, icu_* —
  Unicode-3.0.
- **`option-ext` yerine kendi crate'imiz:** Tauri → dirs → dirs-sys zinciri
  çalışma anında MPL-2.0 `option-ext` 0.2 getiriyordu. Yerine
  `src-tauri/patches/option-ext` (GPL-3.0-or-later, bizim telifimiz) konur
  (`[patch.crates-io]`); özgün kaynağa bakılmadan, yalnızca dirs-sys'in
  kullandığı API'den (`OptionExt::contains`) yazılmıştır.
- **Yalnızca derleme anında MPL-2.0:** `selectors`, `cssparser`,
  `cssparser-macros`, `dtoa-short` (tauri-build / tauri-codegen /
  tauri-macros → tauri-utils → dom_query). Proc-macro ve build betiğinde
  çalışırlar, exe'ye girmezler ve dağıtılmazlar; değiştirilmezler.
- `WebView2Loader.dll` (Microsoft WebView2 SDK, webview2-com-sys'in getirdiği
  yeniden dağıtılabilir ikili) exe'nin yanına kopyalanır. **Açık iş:** GPLv3
  ikilinin bu kapalı bileşenle birlikte dağıtımı için §7 ek izni
  (sistem kütüphanesi istisnası belirsiz). Metni fikri mülkiyet avukatı
  yazar; ilk açık dağıtımdan önce eklenmelidir.

### Ön yüz teknolojisi kararı

Makinede Node.js/npm yok ve kurulmaması istendi; bu yüzden React/Vite gibi
derleme adımı isteyen bir yığın yerine **derlemesiz düz HTML/CSS/JS**
seçildi. Kazanımlar: Tauri olmadan dosyayı açıp değerlendirebilmek, sıfır JS
araç zinciri, çevrimdışı çalışma (tek üçüncü taraf kütüphane three.js,
`vendor/` altında). Bedeli: tip denetimi yok, bileşen sistemi yok; arayüz
büyürse (görev planlayıcı, parametre editörü) TypeScript + paketleyiciye
geçmek mantıklı olur.

### Girdi-tam `.oxl` log görüntüleme — henüz YOK

`.oxl` biçimini çözen `oxi-log` GPL-3.0'dır. OxiDeck de GPL-3.0-or-later ve
aynı sahibin çift lisansında olduğu için lisans artık engel değildir; kalan
iş, private `oxipilot` deposuna derleme ve CI erişimidir.

## Parameters and modes (MAVLink)

- **Modes** use the Oxipilot `custom_mode` contract (ADR-0011 in the
  Oxipilot repository): 0 Disarmed, 1 Manual, 2 Stabilize, 3 AltHold,
  4 PositionHold, 5 Mission, 6 Return, 7 Land, 8 Safety override (entered
  by the vehicle, never commanded). Mode buttons send `MAV_CMD_DO_SET_MODE`
  with the number; a mode the vehicle refuses (for example Land, while the
  firmware does not take mode 7 from the ground) comes back as a
  `COMMAND_ACK` that is not ACCEPTED and is shown in the event log.
- **Parameters are read on connect** (`src-tauri/src/mavlink_link.rs`,
  `sync_params`): the first vehicle HEARTBEAT starts `PARAM_REQUEST_LIST`;
  indices still missing after 1.5 s are asked one by one
  (`PARAM_REQUEST_READ`). Arm, mode, parameter and save commands are
  refused until the list is complete (disarm and the bootloader reboot
  never wait). The list is dropped when the link times out and read again
  when the vehicle is back, so a reboot never leaves stale values. Progress
  is in the status bar.
- **Editing parameters:** VEHICLE → *Parameters*: search, change one or
  more values (changed rows are marked), then *Save to the vehicle*: each
  change is written (`PARAM_SET`) and the table is stored
  (`MAV_CMD_PREFLIGHT_STORAGE`; Oxipilot restarts to store, the link comes
  back by itself). *Discard* or Escape drops edits. The vehicle answers
  with the value in effect, so a refused change shows the old value again.
  *Save params* in the ribbon does the same.
- **Serial ports** (ADR-0014 in the Oxipilot repository), two questions in
  two places. VEHICLE → *Ports*: what is plugged into each UART, a role
  (`SERn_FUNC`: board default, none, telemetry, RC receiver, GPS, VTX).
  VEHICLE → *Radio*: which protocol the receiver speaks (`RC_PROTO`: board
  default, CRSF / ExpressLRS, SBUS) and the live channels. The vehicle
  says what each port can carry (`SERn_ALLOW`, a bit per protocol), so only
  roles and protocols that fit are offered; OxiDeck has no copy of the
  board file. *Save and reboot* sends the changes and stores them; they
  apply at the vehicle's next boot.
- **Motors** (Oxipilot ADR-0015, ADR-0016), VEHICLE → *Motors*:
  1. choose the **frame** (`FRAME_TYPE`: quad X/+, hexa X/+, octo X/+);
     the picture and the output list follow it;
  2. tick the "propellers removed" safety switch (it resets when the
     section is left);
  3. hold an output's *Hold to spin* button (`MAV_CMD_DO_MOTOR_TEST`,
     repeated every 250 ms with a 0.5 s timeout, so a lost link stops the
     motor) and click the motor that turned in the picture: that output
     gets that motor (`OUTn_FUNC`), swapping with the output that had it;
  4. tick *reversed* (`MOT_REV`) when it turned against the arrow.

  Changes go to the vehicle at once; *Save to the vehicle* stores them.
  The frame tables are a copy of the vehicle's
  (`core_vehicle::Frame::geometry`); a self-check at start disables the
  section if a table is not a balanced frame.
- **Switches and flight modes** (Oxipilot ADR-0015, ADR-0017), VEHICLE →
  *Radio*, as in QGroundControl: each function (Arm, Flight mode, Return,
  Kill) and each stick has a channel; press *Detect* and move the switch
  or stick on the transmitter and the channel that moved is taken
  (`detectStep` in `ui/js/vehicle.js`: the first channel that changes by
  more than 300 us). The flight-mode switch has six slots (`RC_MODE1..6`)
  with their pulse ranges; the slot the switch is in is highlighted. Two
  functions on one channel are flagged: the vehicle refuses to arm.
  Changes are live; *Save to the vehicle* stores them.
- **Rates and expo**, VEHICLE → *Radio* → RATES AND EXPO: Manual (rate)
  mode turns the sticks into rotation rates; the curve shows the rate for
  every stick position (the dot is the stick now), from `ACRO_RATE`,
  `ACRO_YAW_RATE`, `ACRO_EXPO`, `ACRO_EXPO_Y` (PX4's curve
  `(1 - e) x + e x^3`). Manual is mode 1 in the mode slots.
- **Accelerometer calibration**, VEHICLE → *Sensors*: the six-side
  calibration (`MAV_CMD_PREFLIGHT_CALIBRATION`, param5 1). Six tiles show
  the sides (level, upside down, nose up, nose down, left, right); hold
  the vehicle still on each, in any order, and the vehicle ticks it off
  (STATUSTEXT "accel cal 3/6: nose up done [x-x--x]"). At the end the
  vehicle has written `ACC_OFF_*` / `ACC_SCALE_*`; the card reads them
  back and offers *Save to the vehicle*.
- **Gyro calibration**, VEHICLE → *Sensors*: the live body rates
  (`ATTITUDE` roll/pitch/yaw speed) and a *Calibrate gyro* button
  (`MAV_CMD_PREFLIGHT_CALIBRATION`, param1 1). Oxipilot measures the gyro
  offset by itself at every start, so this is not a setup step: it repeats
  the measurement (disarmed, still, two seconds) and shows the vehicle's
  answer ("gyro calibration done" / "failed: vehicle moved"). Nothing is
  stored.
- **Live motor outputs**, VEHICLE → *Motors*: what each output gets
  (`SERVO_OUTPUT_RAW`), also while armed, so stick tests show which motor
  answers.
- **Video transmitter** (ADR-0017), VEHICLE → *VTX*: what the transmitter
  reports (protocol, channel, frequency, power level, pit mode) and its
  settings: protocol (`VTX_PROTO`: SmartAudio or IRC Tramp), band and
  channel, power level (`VTX_LEVEL`, the levels the transmitter itself
  reports) or a power limit (`VTX_POWER`), lowest power and pit mode while
  disarmed. The **VTX table** (band names, frequencies, power labels) lives
  in OxiDeck (`localStorage`), not in the vehicle: the standard five bands,
  or *Import a Betaflight VTX table* (the `.json` files published for
  nearly every transmitter). A band of the standard table is sent as band
  and channel number, any other as a frequency (`VTX_FREQ`).
- **Ports** lists every UART the board has, used or free.
- **Arm, Disarm and the mode buttons** work with the board firmware as
  well as SITL. Arm asks for a confirmation first. The vehicle's
  `COMMAND_ACK` says whether the command was taken; whether the core then
  armed (or refused, and why) arrives as HEARTBEAT and STATUSTEXT
  ("arm refused: ...").
- **Board over USB:** choose *MAVLink USB / serial* and pick the COM port
  from the list (refreshed while disconnected). Oxipilot firmware reports its boot status as STATUSTEXT
  (shown under *Vehicle message*; a failed boot check also raises a
  CRITICAL alert). *Bootloader* reboots the board into USB DFU for
  flashing (`MAV_CMD_PREFLIGHT_REBOOT_SHUTDOWN`, param1 = 3). Serial I/O
  uses `serial2` (BSD-2-Clause OR Apache-2.0).
- **GCS log:** every connection writes `Documents/OxiDeck/logs/<UTC time>.tlog`
  (each MAVLink message received or sent, 8-byte big-endian microsecond
  timestamp + packet; opens in MAVExplorer/QGroundControl) and a matching
  `.events.txt` (connection, commands, refusals, vehicle messages), flushed
  every second. If the vehicle is lost with its own log, the ground side
  remains. **Arming is refused while the GCS log is not recording**
  (disarm is never blocked); a red alert shows it.
- **Connect button** shows the link: grey *Connect* (no source), amber
  *Waiting* (port open, no vehicle data), green *Connected*. A board that
  restarts (saving parameters, new firmware) drops off USB and comes back
  as a new device: while there is no data the serial source closes and
  reopens the port by name once a second (`reopen_serial`), so the link
  returns by itself within a few seconds. Pressing it
  while a source is open disconnects.
- **AI interface (MCP, read-only):** `http://127.0.0.1:7845/mcp`
  (Streamable HTTP, JSON responses; `OXIDECK_MCP_PORT` overrides). Tools:
  `get_vehicle_status`, `get_events`, `get_parameters`, `list_logs`,
  `summarize_log`. No tool commands the vehicle; only loopback origins are
  accepted. Example client config: `{"type": "http", "url":
  "http://127.0.0.1:7845/mcp"}`.
- **End-to-end test** against Oxipilot's SITL (other repository):

```
# oxipilot repository
cargo run --release -p sim-runner -- --mavlink 127.0.0.1:14560 --duration 120
# here
bash derle.sh test --test sitl -- --ignored
```

## Sınırlar

- MAVLink tested against Oxipilot's SITL (end-to-end test) and against
  Oxipilot firmware on a GEPRC F405 over USB (attitude, boot status).
- Harita yok (yerel NED ızgarası); enlem/boylam gösterilmiyor.
- MISSION tab is a local design: plans are not uploaded yet; parameters are editable.
- Windows dışı platformlarda ve MSVC hedefinde derlenmedi.
- VERSIONINFO kaynağı yok (windres yer tutucusu nedeniyle).

## Sonraki adımlar

1. **MAVLink:** move to the project's `oxi-mavlink` crate; wire the
   MISSION_* protocol for mission upload (PARAM_* and commands with
   COMMAND_ACK are done).
2. **Pre-arm status:** show each arming check once the firmware sends a
   per-check status (today only the first refusal, as STATUSTEXT).
3. **Harita:** çevrimdışı karo önbelleği ile 2B harita sekmesi (lisansı uygun
   karo kaynağı seçilmeli), 3B sahnede enlem/boylam ↔ NED dönüşümü.
4. MPL-2.0 bağımlılıkları için ADR kararı (yukarıdaki uyarı).
5. Gerçek `windres`/`as` veya MSVC ile sarmalayıcıları kaldırma, VERSIONINFO.

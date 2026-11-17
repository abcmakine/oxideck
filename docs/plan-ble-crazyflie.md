<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
# Plan: OxiDeck over Bluetooth LE to a Crazyflie 2.1+ running Oxipilot

Status: **proposal, nothing built** (2026-11-18). A plan document for the
owner and for reconciliation with the vehicle-side study in the Oxipilot
repository (branch `feat/crazyflie`, ADR "Crazyflie as the first-flight
vehicle"), which this document has not seen. Every statement about the
vehicle side is therefore marked as an **assumption (Ax)**; every statement
about Bitcraze hardware or firmware either cites a public Bitcraze page or
is marked **not confirmed**. No code from Bitcraze's clients (GPL) was read
or copied; only their published protocol descriptions.

## Goal and order

The first goal is a **commanded take-off, a short hover and a landing
started from OxiDeck**, with a kill control that always works and a vehicle
that lands by itself when OxiDeck goes silent. Manual flight with a gamepad
is a later, optional stage (Stage 5) with its own risks.

The take-off / land control is designed as ordinary OxiDeck UI that works
for any Oxipilot vehicle (the GEPRC F405 quad as well), not as a Crazyflie
special. Only the transport (Bluetooth LE + CRTP) is Crazyflie-specific.

## 1. What the stock nRF51 firmware offers over BLE

The Crazyflie 2.x has two MCUs: the STM32F405 (here: Oxipilot) and an
nRF51822 that owns the 2.4 GHz radio (Crazyradio, "ESB") and Bluetooth LE
and talks to the STM32 over a UART protocol, **syslink**. The BLE side is
"basically a CRTP bridge": CRTP packets go between a BLE client and the
STM32 unchanged ([BLE protocol][ble]).

| Item | What is published | Source |
|---|---|---|
| Service | `00000201-1C7F-4F9E-947B-43B7C00A9A08` | [ble] |
| Characteristic CRTP | `00000202-...`, read / write / notify, length 32 but "limited to 20 bytes" by the BLE stack | [ble] |
| Characteristic CRTPUP (to the Crazyflie) | `00000203-...`, 20 bytes, write / write without response | [ble] |
| Characteristic CRTPDOWN (from the Crazyflie) | `00000204-...`, 20 bytes, read / notify | [ble] |
| Fragmentation (UP and DOWN) | Each 20-byte write or notification starts with a control byte: bit 7 start, bits 6..5 a packet id (incremented per CRTP packet, to detect a lost fragment), bits 4..0 length. First fragment: start = 1, length = CRTP packet length - 1; if the packet is longer than 19 bytes a second fragment follows with start = 0, length = 0, the same id and the rest. **Not confirmed:** the page's own example encodes a 21-byte packet with control byte `0x95` (length 21, not 20), contradicting the rule; this must be checked on the hardware in Stage 1. | [ble] |
| CRTP packet | port 0..15 (4 bits), channel 0..3 (2 bits), payload up to 30 bytes; ordering guaranteed within a port; port 15 channel 3 is the null packet, ignored, used to poll the radio link | [crtp] |
| CRTP ports used by Bitcraze's firmware | 0 console, 2 parameters, 3 commander, 4 memory, 5 log, 6 localization, 7 generic setpoint, 9 supervisor, 13 platform, 14 client debug, 15 link layer (the page's list); port 8 is the high-level commander in Bitcraze's firmware (**from memory, not confirmed**) | [crtp] |
| Syslink | `0xBC 0xCF`, type, length (u8), data, 2-byte Fletcher checksum; 1 MBaud; no hardware flow control; `SYSLINK_RADIO_RAW` (0x00) carries CRTP, and the STM32 may send one only after it received one. **Not confirmed:** whether that rule also applies while the packets come from BLE, and whether the nRF tells the STM32 which link a packet came from (the page says neither). | [syslink] |
| MTU, connection interval, throughput, latency | **Not published.** The 2024.2 release moved the nRF51 from SoftDevice S110 to S130 and says the new stack "should be at least 6 times faster", without absolute figures; it needs the nRF firmware from that release. | [rel2024] |
| Pairing / security | **None published.** The service is reached without pairing (the BLE page mentions none): anyone in range can connect and send CRTP. Treat the link as unauthenticated. | [ble] (absence) |
| Range | **Not published for BLE.** Bitcraze's ">1 km" is the Crazyradio PA with the 20 dBm amplifier. BLE from a PC's internal adapter: expect tens of metres line of sight (estimate, to be measured). | [ds21] |
| BLE and Crazyradio at once | **No.** Any non-BLE traffic (a Crazyradio packet, a radio address scan, a 1-wire write) disables BLE until the Crazyflie restarts. BLE and ESB cannot run at the same time. | [ble], [cvb] |
| Desktop support | Bitcraze's own PC client does not use BLE; their BLE clients are the phone apps. | [cvb], [ds21] |

Consequences for the plan:

- One link at a time: if the owner later borrows a Crazyradio, a single
  scan with it kills BLE until a power cycle. OxiDeck must say so when a
  BLE connection fails ("was a Crazyradio used since power-on?").
- With one CRTP packet per 20-byte write, a CRTP packet of up to **18
  payload bytes** (1 control byte + 1 CRTP header + 18) fits a single
  write or notification; larger ones always cost two. The tunnel below
  uses 18-byte pieces for that reason.
- The nRF firmware must be the 2024.2 release or newer (S130) for the
  faster stack; which version the borrowed Crazyflie has is unknown
  (owner question Q2).

## 2. What goes over the link

### Vehicle-side assumptions

- **A1.** Oxipilot on the STM32 implements syslink and a CRTP port demux,
  and carries a MAVLink 2 byte stream on one CRTP port reserved for it
  (**proposal:** port 10, channel 0; any port the nRF firmware does not
  handle itself, so not 15, and not 13 to stay clear of platform packets).
- **A2.** The MAVLink contract (Oxipilot ADR-0011) is unchanged: the same
  HEARTBEAT, STATUSTEXT, COMMAND_LONG / COMMAND_ACK, PARAM_* messages as
  over USB.
- **A3.** The Crazyflie's micro-USB port reaches the STM32 (USB device),
  so the existing *MAVLink USB / serial* source works on the bench for
  parameters, calibration and log download. **Not confirmed** for the 2.1+
  board revision; to be checked by the vehicle study.
- **A4.** Oxipilot adds a commanded take-off: `COMMAND_LONG`
  `MAV_CMD_NAV_TAKEOFF` (22) with param7 = height above the take-off point
  in metres (today it exists only as a mission item), entering a hold
  (AltHold-like, or PositionHold with a flow deck) at that height.
- **A5.** Oxipilot adds a **GCS-loss failsafe** (the core has none today:
  OxiDeck's failsafe card says "GCS link: none in the core yet"): while
  armed in a flight that no RC controls, no GCS HEARTBEAT for
  `FS_GCS_T` (proposal 2.0 s) starts Land; without a height estimate the
  SafetyOverride descent. Land and the forced disarm (`COMPONENT_ARM_DISARM`
  param2 21196) already exist.
- **A6.** There is no RC on this vehicle (no receiver), so the RC arming
  checks (`RcMissing`, throttle) need a vehicle-side rule for GCS-only
  flight (for example a parameter "no RC expected"). Owner and vehicle
  study decide; OxiDeck's checklist then shows RC as not applicable
  instead of not ready.

### (a) Commands and the keep-alive (Stages 2..4)

| Direction | What | Rate | Notes |
|---|---|---|---|
| OxiDeck -> vehicle | GCS `HEARTBEAT` (the keep-alive) | **2 Hz** over BLE (1 Hz today over USB/UDP) | Three in a row may be lost inside the proposed 2.0 s `FS_GCS_T`. Sent only while the UI is alive (below). |
| OxiDeck -> vehicle | Arm, Take off (height), Land, forced disarm (kill) | on demand | `COMMAND_LONG`; ACK awaited as today (1.5 s) |
| OxiDeck -> vehicle | CRTP null packet (15:3) | only if Stage 1 shows that downlink waits for uplink (the syslink rule); then whenever nothing else was sent for 50 ms | costs one write each |

**What the vehicle does when OxiDeck goes silent:** it lands by itself
(A5). OxiDeck's part is to stop the keep-alive when the operator is no
longer in control, so the vehicle lands rather than hovering on a GCS that
only looks alive:

- the back end sends the HEARTBEAT only while the page has pinged it in
  the last 1 s (a frozen or crashed UI stops the keep-alive);
- closing the window or switching the source stops it at once.

**Kill:** a forced disarm, repeated every 100 ms until the heartbeat shows
disarmed or 2 s pass, so a single lost write does not matter. Without a
link nothing can kill the vehicle: the GCS-loss landing and a low test
height are the only protection there (see Risks).

**What the link must still guarantee** (latency matters little for
commanded flight): commands arrive in order and complete while connected
(BLE's link layer acknowledges and retransmits; loss shows as a
disconnection, not as silent drops); a disconnection is detected within the
BLE supervision timeout and reported at once; the keep-alive's worst gap
stays well under `FS_GCS_T`; round trip for a command under about 500 ms
(the ACK wait is 1.5 s).

### (b) Telemetry, and MAVLink-in-CRTP against native CRTP

**Tunnel (recommended):** the MAVLink 2 byte stream is cut into pieces of
at most 18 bytes, each sent as one CRTP packet on the MAVLink port (A1),
each therefore one BLE write or notification. The receiver concatenates
the pieces of the port in order and parses MAVLink as from a serial port;
OxiDeck already does exactly that for serial (`FrameBuffer`,
`MavlinkState::apply_stream_with` in `src-tauri/src/mavlink_link.rs`), so
CRC failures after a lost piece resynchronise by themselves.

Budget. MAVLink 2 costs 12 bytes per frame plus the payload (trailing zero
bytes trimmed); the tunnel carries 18 MAVLink bytes per 20-byte BLE PDU.
BLE throughput is not published, so two figures bracket it until Stage 1
measures it: **conservative** 50 notifications/s (one per 20 ms connection
event: 900 B/s of MAVLink) and **optimistic** 400/s (7.2 KB/s).

| Stream (down) | Frame bytes | Rate | B/s |
|---|---|---|---|
| HEARTBEAT | 21 | 1 Hz | 21 |
| ATTITUDE | 40 | 10 Hz | 400 |
| LOCAL_POSITION_NED (only with a position estimate) | 40 | 4 Hz | 160 |
| SYS_STATUS (the checklist proposal in [contract.md](contract.md#what-the-vehicle-would-have-to-send)) | 43 | 1 Hz | 43 |
| STATUSTEXT (rotation and notices, typical text) | ~48 | ~1 Hz | 48 |
| COMMAND_ACK | ~15 | rare | - |
| **Total** | | | **~670 B/s**: fits the conservative figure |

Up: HEARTBEAT 2 Hz (42 B/s) plus commands: negligible. Parameter download
(~70 × PARAM_VALUE of 37 bytes, 2.6 KB) takes about 3 s even at the
conservative rate. **Log download over BLE is impractical** (a 1 MB log
is ~19 minutes at 900 B/s): logs go over USB (A3). RC_CHANNELS and
SERVO_OUTPUT_RAW are not needed on this vehicle's link; the vehicle should
send a reduced set on the BLE port (vehicle study to decide).

**Native CRTP subset (not recommended):** telemetry through CRTP log blocks
(port 5) needs a table-of-contents download and a log-configuration
protocol on both sides; parameters through port 2 the same; commands have
no ACK convention like COMMAND_ACK. It would be a second contract next to
MAVLink, against ADR-0011, for a gain of the 12-byte frame overhead. The
only place it could matter is the manual stage (Stage 5): a native
commander setpoint is 15 bytes (one write) against ~23 for MAVLink
`MANUAL_CONTROL` (two writes). Decide there, with measurements.

## 3. BLE in OxiDeck on Windows 11

### Library

| Candidate | License (crates.io, checked 2026-11-18) | Fit |
|---|---|---|
| `btleplug` 0.13.5 | MIT / Apache-2.0 / BSD-3-Clause | Cross-platform (WinRT on Windows), async on tokio, which Tauri already runs; widely used; scanning, connect, notify, write without response. **Recommended.** |
| `bluest` 0.6.9 | BSD-2-Clause OR Apache-2.0 | Smaller, async, also WinRT; less used. Fallback if btleplug's tree fails the license gate or the build. |
| `windows` 0.62 (WinRT `Windows.Devices.Bluetooth` directly) | MIT OR Apache-2.0 | No extra abstraction, Windows only, most code to write. |

All suit the GPL + commercial rule (README "Licence"); the whole tree must
still pass `tools/lisans-kapisi.sh` before it is merged. The WebView's Web
Bluetooth API is not an option: the BLE link must live in the back end next
to the other transports, and the GCS log must see its bytes.

### Where it plugs in

- `src-tauri/src/mavlink_link.rs`, `enum Transport`: a third variant
  `Ble { link: BleLink, rx: FrameBuffer }` next to `Udp` and `Serial`.
  `BleLink` (a new module `ble_link.rs`) owns a tokio task that holds the
  btleplug connection, subscribes to CRTPDOWN, reassembles CRTP packets
  from fragments (control byte), keeps the MAVLink port's bytes and hands
  them over a channel; and the reverse for writes. `MavlinkSource::receive`
  drains the channel into `apply_stream_with` exactly as for serial;
  `send` cuts the encoded frame into 18-byte CRTP pieces. The recorder
  (`.tlog`) and everything above the transport stay unchanged.
- The CRTP / BLE framing (fragment, reassemble, packet id check, piece the
  stream) as pure functions, unit-tested like `FrameBuffer`.
- `src-tauri/src/hub.rs`: `SourceKind::MavlinkBle` (`"ble"`), address =
  the device id from the scan.
- `src-tauri/src/lib.rs`: a command `ble_scan` (devices advertising the
  service `00000201-...`, with name and signal strength), used like
  `serial_ports`.
- UI (`ui/js/app.js`, `#source-select`): a third source *MAVLink Bluetooth
  (Crazyflie)* with a device list refreshed while it is selected (as the
  COM port list), the last device remembered.

**Reconnect:** like `reopen_serial`: while no data for 2 s, drop the
connection and try again every 2 s; the event log says why ("Bluetooth
connection lost", "device not found: powered off, out of range, or a
Crazyradio disabled its BLE").

### Testing without a drone

1. **Transport-level fake** (first and main): a `BleLink` trait with an
   in-memory fake that delivers notifications with delays, drops a
   fragment now and then and disconnects on demand; plus Oxipilot's SITL
   behind it (a CRTP-piecing shim around the SITL's MAVLink bytes), so the
   checklist, take-off and land run end to end in `cargo test` style.
2. **A fake BLE peripheral** for the real Windows stack: a phone or an
   nRF52 development board advertising the service and the three
   characteristics (for example a GATT server configured in a generic BLE
   app), echoing CRTP packets. Proves scanning, connect, notify and write
   on the owner's PC without the Crazyflie.
3. The Crazyflie itself on the bench, propellers off (Stage 1).

## 4. Take-off / land UI (any vehicle), and later the gamepad

### Commanded flight panel (Stages 3..4)

A FLIGHT ribbon group **AUTO**, the same for every Oxipilot vehicle:

- **Take off**: height (m, default 0.5, capped by a vehicle parameter if
  one exists) and hover time (s, default 5); a confirmation that names
  both. Enabled only while linked and disarmed. On confirmation it arms,
  sends `NAV_TAKEOFF` (A4), counts the hover time from when the vehicle
  reports the height reached (or from the ACK, if it does not), then
  sends Land. The hover
  timer runs in OxiDeck; the vehicle's GCS-loss landing (A5) covers
  OxiDeck failing during it.
- **Land**: the existing button (mode 7).
- **KILL**: a large red control, always visible while armed, in every tab,
  plus a keyboard key (proposal: Space while the OxiDeck window has focus).
  One action, no confirmation dialog (an emergency), sends the repeated
  forced disarm (section 2a). Today's forced disarm is offered only after a
  denied disarm and behind a `confirm()`; the commanded-flight panel is
  where a one-press kill belongs.
- Gate: Take off is enabled only when the pre-flight checklist has no
  *not ready* item; its *unknown* items are listed in the confirmation
  and must be acknowledged once per connection.

### Gamepad manual flight (Stage 5, optional)

- **Today:** OxiDeck has no gamepad or `MANUAL_CONTROL` code.
- **Input:** the WebView's Gamepad API (`navigator.getGamepads`, no new
  dependency); the page forwards axes at 25 Hz to the back end, which
  sends `MANUAL_CONTROL` only while the page's samples are fresh (under
  100 ms). `gilrs` (Apache-2.0 / MIT) in the back end is the alternative if
  the WebView stops delivering in the background, which here is wanted.
- **Mapping:** a VEHICLE → Radio-like page for the gamepad: axes to roll,
  pitch, yaw, throttle with inversion and dead band, shown live.
- **Arming without a switch:** hold a two-button chord for 1 s with the
  throttle at the bottom (proposal), plus the window's Arm.
- **Dead-man:** a held button (proposal: the right shoulder); releasing it
  stops `MANUAL_CONTROL`, and the vehicle (proposal) switches to Land after
  300 ms without one.
- **Safety rules (proposals):** no setpoints while the window is not
  focused; the vehicle treats `MANUAL_CONTROL` older than 300 ms as lost;
  the GCS keep-alive rule above still applies; KILL on a gamepad button too.
- **Risk:** BLE latency and jitter for a human-in-the-loop attitude loop are
  unknown (section 5); Stage 5 starts only after Stage 1's measurement
  shows a round trip under about 50 ms at the 95th percentile.

## 5. Risks, unknowns, stages, decisions

### Risks and unknowns

| Risk | Effect | Mitigation |
|---|---|---|
| BLE throughput and latency unknown (Windows chooses the connection interval) | telemetry rate, manual flight feasibility | measure in Stage 1; commanded flight needs little |
| Windows BLE stack quirks (connection drops, slow reconnects, adapter-specific behaviour) | link loss mid-flight | GCS-loss landing (A5); reconnect logic; test with the owner's adapter |
| nRF firmware older than 2024.2 (S110) | slower BLE | flash the 2024.2+ nRF firmware with Bitcraze's tool (owner decision Q2) |
| Fragmentation rule ambiguity on Bitcraze's page | corrupt packets | check both encodings in Stage 1 |
| BLE disabled by any Crazyradio traffic until reboot | no link | UI message; power-cycle procedure |
| No authentication on the BLE service | anyone nearby could command the vehicle | fly only where no one else is; long-term a vehicle-side check (not available on stock nRF firmware) |
| No kill without a link | a fly-away when the link is gone | GCS-loss landing, low height (0.5 m), net or tether, indoor, small area |
| Downlink only after uplink (syslink rule) applied to BLE | stalled telemetry | null-packet poll (section 2a) |
| Vehicle side (A1..A6) different from these assumptions | rework | reconcile with the Oxipilot ADR before Stage 2 |

### Stages

| Stage | Work | Done when |
|---|---|---|
| 1 | BLE transport (scan, connect, CRTP framing, MAVLink tunnel), with a fake `BleLink` and a fake peripheral | OxiDeck connects to the Crazyflie over BLE and shows HEARTBEAT, ATTITUDE, STATUSTEXT and the parameters; measured: notifications per second, command round trip (median, 95th percentile), reconnect time after a power cycle; written into this document |
| 2 | Checklist and commands over BLE: arm / disarm, kill, keep-alive at 2 Hz with the UI-liveness rule; vehicle side A5 | props off: arm and kill from OxiDeck work; cutting the BLE link (adapter off) makes the vehicle disarm or land within `FS_GCS_T` as the vehicle log shows |
| 3 | AUTO panel (take off, hover, land, KILL) for any vehicle; vehicle side A4 | SITL: take off to 0.5 m, hover 5 s, land, disarm, driven from OxiDeck; a test with a fake transport that loses the link mid-hover shows the vehicle landing |
| 4 | First commanded flight on the Crazyflie (net or tether, 0.3..0.5 m) | take off, hover, land and auto-disarm from OxiDeck; one KILL test from hover at low height; the vehicle's log downloaded over USB |
| 5 (optional) | Gamepad manual flight | Stage 1 latency criterion met; dead-man and timeouts tested on the bench; a manual hover |

### Questions for the owner

- Q1. Is a Crazyradio PA available at all, now or later? (BLE and the
  radio exclude each other until a reboot.)
- Q2. May the borrowed Crazyflie's nRF firmware be updated to 2024.2 or
  newer if it is older?
- Q3. Which adapter is in the PC (built-in or a USB dongle)? Its behaviour
  decides Stage 1's figures.
- Q4. Is there a Flow deck (position hold) or only the barometer (height
  hold with drift)?
- Q5. Kill on Space, or another key? One press, or a press-and-hold of
  0.3 s?
- Q6. Should Take off require a fully green checklist, or is "no item not
  ready" with acknowledged unknowns enough for the first tests?
- Q7. Take-off height and hover time limits for the first flights
  (proposal 0.5 m, 5 s)?

## Sources

- [ble]: Bitcraze, "Crazyflie 2.X BLE Protocol",
  https://www.bitcraze.io/documentation/repository/crazyflie2-nrf-firmware/master/protocols/ble/
- [crtp]: Bitcraze, "CRTP - Communication with the Crazyflie",
  https://www.bitcraze.io/documentation/repository/crazyflie-firmware/master/functional-areas/crtp/
- [syslink]: Bitcraze, "Syslink protocol",
  https://www.bitcraze.io/documentation/repository/crazyflie2-nrf-firmware/master/protocols/syslink/
- [rel2024]: Bitcraze blog, "2024.2 Firmware release with new Bluetooth
  stack", https://bitcraze.io/?p=12814
- [cvb]: Bitcraze blog, "Crazyradio VS BLE" (2020-02-17),
  https://bitcraze.io/?p=8579
- [ds21]: Bitcraze, Crazyflie 2.1 datasheet,
  https://www.bitcraze.io/documentation/hardware/crazyflie_2_1/crazyflie_2_1-datasheet.pdf
  (via search results; the PDF itself was not opened)
- Crate licenses: crates.io API, `btleplug`, `bluest`, `gilrs`, `windows`
  (2026-11-18).

[ble]: https://www.bitcraze.io/documentation/repository/crazyflie2-nrf-firmware/master/protocols/ble/
[crtp]: https://www.bitcraze.io/documentation/repository/crazyflie-firmware/master/functional-areas/crtp/
[syslink]: https://www.bitcraze.io/documentation/repository/crazyflie2-nrf-firmware/master/protocols/syslink/
[rel2024]: https://bitcraze.io/?p=12814
[cvb]: https://bitcraze.io/?p=8579
[ds21]: https://www.bitcraze.io/documentation/hardware/crazyflie_2_1/crazyflie_2_1-datasheet.pdf

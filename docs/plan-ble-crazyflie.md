<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
# Plan: OxiDeck over Bluetooth LE to a Crazyflie 2.1+ running Oxipilot

Status: **Stages 1 to 3 built in OxiDeck and host-tested against fakes;
nothing tried with a real Crazyflie, adapter or flight** (2026-11-18,
branch `feat/preflight-and-logs`). What is built and what is still
planned: [Implementation status](#implementation-status). A plan
document for the owner. First written before the vehicle-side study was
seen; **reconciled on 2026-11-18** with the vehicle side as decided and
built in the Oxipilot repository (branch `feat/crazyflie-board`):
ADR-0024 "Crazyflie as the first-flight vehicle" (owner decisions D1..D8,
all taken as recommended) and the developer book. Vehicle-side facts below
cite their place there as **[V:...]** (sources list at the end); where a
number is known only once the real vehicle is on the desk, it says
**unknown until the desk**. Every statement about Bitcraze hardware or
firmware either cites a public Bitcraze page or is marked **not
confirmed**. No code from Bitcraze's clients (GPL) was read or copied;
only their published protocol descriptions.

> **Note (2026-11-24): history.** The hop work this plan describes (the
> Hop panel, the stick-driven hop, virtual sticks, the thrust hop and the
> take-off/hold/land sequence, `hop.rs`, `sticks.rs`, `flight.rs`) was
> removed from OxiDeck in the 2026-11 restructure
> ([restructure-2026-11.md](restructure-2026-11.md)). The Bluetooth LE
> link, the profiles and the CRTP tunnel stay as described; flying
> without RC is now FLY's Take off, Land and Stop motors.

> **Note (2026-11-19):** the device's numbers (UUIDs, advertised names,
> CRTP port and channel, piece size, poll and uplink timing, the
> UNVERIFIED notes) moved out of code into the profile file
> `ble-profiles/crazyflie-2.toml`; code that this plan places in
> `crazyflie.rs` is now generic (`ble_profile.rs`, `crtp_tunnel.rs`). This
> plan keeps its subject; the numbers it quotes are the file's.

> **Note (2026-11-19, later): the take-off moved on board.** The vehicle
> side changed its decision D2 from virtual sticks (option A) to the
> commanded flight (option B; Oxipilot ADR-0024 section 6.6, book
> `reference/mavlink.md` "Commanded flight without RC"): with `RC_NEED` 0
> the vehicle arms without RC, takes off itself on `NAV_TAKEOFF` (param7
> the height, clamped to `TKO_ALT_MAX`), holds in AltHold and lands on
> `NAV_LAND`; the ground-station heartbeat supervises it (none within 3 s:
> no arming; 3 s without one while armed: it lands by itself). OxiDeck
> followed on branch `feat/commanded-flight`: the Hop panel's Take off is
> now that sequence (`src-tauri/src/flight.rs`: arm, take-off, hold for
> the chosen time, Land, each command repeated until answered), no sticks
> are streamed, the GCS heartbeat goes out at 2 Hz on every link (urgent
> on the tunnel), and the panel says when `RC_NEED` is 1. The
> virtual-stick sequence below (sections 2a and 4) is kept in code
> (`hop.rs`, `sticks.rs`) and tests, without a control in the page. Where
> this plan describes the take-off as a stick sequence, read it as the
> history of option A; the book's commanded-flight section is the
> contract.

## Goal and order

The first goal is a **take-off, a short hover and a landing started from
OxiDeck**, with a kill control that always works and a vehicle that lands
by itself when OxiDeck goes silent. The vehicle side chose how: **virtual
sticks** (ADR-0024 D2). OxiDeck streams MANUAL_CONTROL and the take-off is
a ground-station sequence (Arm, AltHold, throttle up, centre, Land); there
is no on-board take-off command. Manual flight with a gamepad is a later,
optional stage (Stage 5): it is the same stick stream with a human on it.

The take-off / land control is designed as ordinary OxiDeck UI that works
for any Oxipilot vehicle that takes ground-station sticks (a board with no
receiver port [V:mavlink]), not as a Crazyflie special. Only the transport
(Bluetooth LE + CRTP) is Crazyflie-specific.

## Implementation status

**Desk check, 2026-11-19 (Crazyflie 2.1+ running Oxipilot, USB power,
propellers off, read-only):** `examples/ble_scan.rs` found the vehicle
(-53 dBm); with `OXIDECK_SOURCE=ble:<choice>` the link connected at the
first try, the vehicle was found, status texts and telemetry arrived, the
93 parameters listed completely in about 135 s and the link stayed up for
the 140 s watched. So the UUIDs, the fragmenting and the tunnel marked
UNVERIFIED in the profile hold for the read direction. Measured from the
`.tlog`: about 1.4 kB/s down, `ATTITUDE` 6.4 Hz, `LOCAL_POSITION_NED`
3.0 Hz, many sequence gaps: the vehicle sends more than the tunnel
carries. Not tried: commands, virtual sticks, the hop, reconnecting.

Built on 2026-11-18 (OxiDeck, host only). **Nothing below has talked to a
real Crazyflie or a real Bluetooth adapter, and no hop has flown.** The
tests run against a fake BLE carrier and a fake vehicle that answer like
the firmware's `crtp::link` session and MAVLink handling.

| Part | Where | State |
|---|---|---|
| Crazyflie profile: GATT UUIDs, BLE control-byte fragmentation and reassembly, tunnel port 10 channel 0, 18-byte pieces, null packet, poll pacing, reconnect timings | `src-tauri/src/crazyflie.rs` (the only place with Crazyflie numbers) | built, unit-tested; items below marked UNVERIFIED |
| CRTP tunnel: pieces up, reassembly down into the serial-style `FrameBuffer`, a null packet whenever no packet went up for 20 ms, uplink budget (10 ms spacing, bursts of at most 4: the vehicle keeps 4 answer credits), urgent queue so sticks and commands never wait behind parameter traffic (a frame is never cut by another), link quality (answers per packet sent over 1 s) and silence (1 s) | `src-tauri/src/crtp_tunnel.rs` (`CrtpTunnel`, `GattCarrier`, `CarrierLink`) | built, unit-tested |
| Transport | `mavlink_link.rs`: `Transport::Tunnel`, `MavlinkSource::open_ble` / `open_tunnel`; `hub.rs`: source kind `"ble"` | built; serviced on the 30 Hz pump (packets go out in bursts of 1..4 per tick, averaging the 50 polls/s) |
| Bluetooth carrier on `btleplug` 0.13 (licence gate passed; builds on Windows GNU): scan (`ble_scan`), connect by device id, subscribe CRTPDOWN, write CRTPUP (without response when the characteristic offers it), reconnect every 2 s after a drop or 2 s without data, writes queued while disconnected are dropped | `src-tauri/src/ble_link.rs` | built, **never run against hardware** |
| Virtual sticks: `MANUAL_CONTROL` at 25 Hz (`x = y = r = 0`, `z = 0` unless the hop says otherwise), on by default for the Bluetooth source (Sticks switch), only while the page pinged within 300 ms; stop at once on disconnect, source change or page silence | `src-tauri/src/sticks.rs`, `MavlinkSource::run_sticks` | built, tested (rate, worst gap, page silence, switch off, link loss) |
| Hop state machine (section 4 procedure), started only by the Take off press; Kill in every phase | `src-tauri/src/hop.rs`, `MavlinkSource::run_hop` | built, every abort path tested, end to end through the fake carrier |
| UI: *MAVLink Bluetooth (Crazyflie)* source with Scan, HOP ribbon group (Sticks, Take off with a confirmation, Land, KILL), Hop panel in the 3D view, KILL also in the status bar | `ui/index.html`, `ui/js/app.js`, `ui/js/bridge.js` | built, checked in a browser with a stubbed bridge |
| Stage 1 measurements (writes and notifications per second, worst gap, ATTITUDE rate, command round trip, reconnect time) | - | **planned: needs the vehicle on the desk** |
| Stage 4 first flight, Stage 5 gamepad | - | planned |

**Hop limits** (named constants in `hop.rs`, each with its source there):
target height 0.3 m (0.1..0.5), hover 3 s (1..10), climb time 0.3 s
(0.1..1.0; the cap with a height, the whole climb without); confirm
timeout 1.5 s for the ACK and then the heartbeat; a refusal's
`arm refused:` text waited for 0.5 s; telemetry lost after 1 s; height
stale after 0.6 s once used; climb stopped one 5 Hz sample early; tilt
limit 20 deg; Land: still armed after 20 s is reported with a KILL hint
(no automatic kill); Kill: forced disarm every 100 ms until the
heartbeat shows disarmed or 2 s. Sticks: 25 Hz, `z` 0 / 700 / 500.

**Abort rules as built.** Kill is honoured in every phase, idle
included. From Arming to Hover: a refusal or no answer, lost telemetry,
a dropped link, a silent page, a stale height once the climb used it, a
tilt over 20 deg, the vehicle leaving AltHold or disarming by itself,
or a timeout go to Land (before the vehicle armed: to Aborted, nothing
to land). In Land the sticks stay centred while telemetry is fresh;
without it, or when Land is refused, not answered or not confirmed by the
heartbeat, the sticks stop and the vehicle's own RC-loss landing
(`FS_HOLD_T` 0) takes over. Nothing is retried; every new hop needs a
fresh press, and the gate requires the vehicle's own arming checks passed and no
pre-flight item not ready (unknown items do not block, see Q6), no
`prearm:` reason, streaming sticks, a live page and a disarmed vehicle.

**UNVERIFIED assumptions (check on the desk first):**

1. The characteristic UUIDs `00000203-…` (CRTPUP) and `00000204-…`
   (CRTPDOWN) are taken to share the service's suffix
   `-1C7F-4F9E-947B-43B7C00A9A08`; Bitcraze's page abbreviates them.
2. The length field of a first fragment is written as "packet length −
   1" (the page's rule, `crazyflie::LENGTH_RULE`); the page's own
   example reads as "packet length". The reader accepts both for packets
   that fit one fragment, but if the nRF51 reads the other rule it will
   drop the last byte of every piece OxiDeck sends: parameters would
   never load (every frame fails its CRC). Switching is one constant.
3. Whether the stock nRF51 advertises the service UUID: the scan also
   takes devices named `Crazyflie…` / `Bitcraze…`.
4. Rates: this was planned as 10 ms uplink spacing and a 20 ms poll; the
   desk check showed the nRF51 drops most of that, and the profile now
   sets 45 ms for both, one value at a time
   (`ble-profiles/crazyflie-2.toml`, `[timing]`).
5. The climb throttle 700 (≈1 m/s in the SITL nano plant), the hover
   throttle at centre and the barometer's offset near the floor are SITL
   values (ADR-0024 CF8, CF9).

**Desk checks before a first hop (props off, USB cable out, battery
in):** scan finds the Crazyflie; connect shows HEARTBEAT, ATTITUDE,
SYS_STATUS and the status lines; the parameter list loads completely
(proves fragment rule and UUIDs); the Hop panel shows link quality near
100 % and sticks at 25 Hz; the pre-flight card goes green (RC from the
stick stream); arm and KILL from OxiDeck; switching Sticks off (or
closing the window) shows RC lost and the vehicle disarming on the ground
within about a second; plugging USB in refuses arming with `charging or
on USB power: unplug`; a power cycle reconnects by itself. Measure and
write here the Stage 1 numbers. Only then a tethered or netted hop at
0.3 m.

**Firmware notes (Oxipilot, read only, not changed):** the simulated hop
(`sim/runner/src/tests_nano.rs`) lands with `NAV_LAND` and streams sticks
at 50 Hz, while this plan and OxiDeck use `DO_SET_MODE` 7 and 25 Hz; the
book says the board answers both, but the 25 Hz stream is not simulated.
Arm answers DENIED with the reason as a separate STATUSTEXT after the
ACK, so OxiDeck waits briefly for that text.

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
| Syslink | `0xBC 0xCF`, type, length (u8), data, 2-byte Fletcher checksum; 1 MBaud; no hardware flow control; `SYSLINK_RADIO_RAW` (0x00) carries CRTP, and the STM32 may send one only after it received one. **Not confirmed** by Bitcraze's page: whether the nRF tells the STM32 which link a packet came from. The vehicle side read the nRF firmware for facts: BLE and Crazyradio packets take "the same forwarding path", and there is no "connected" state for either [V:adr §4]. Oxipilot keeps the one-answer-per-packet rule on every link (section 2). | [syslink] |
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
  write or notification; larger ones always cost two. The tunnel uses
  18-byte pieces for that reason, and the vehicle does the same
  [V:mavlink].
- The nRF firmware must be the 2024.2 release or newer (S130) for the
  faster stack; which version the borrowed Crazyflie has is unknown
  (owner question Q2).

## 2. What goes over the link

### The vehicle side as decided (was: assumptions A1..A6)

The first version of this plan listed six assumptions about the vehicle.
ADR-0024 and the firmware settled them:

- **A1, tunnel: as assumed.** The vehicle runs syslink on USART6 and
  carries a plain MAVLink 2 byte stream on **CRTP port 10, channel 0**,
  cut into pieces of **at most 18 bytes**, one CRTP packet each, in order,
  no header of its own; pieces of up to 30 bytes are accepted upward
  [V:mavlink "Radio transport"]. The receiver concatenates and parses as
  from a serial line.
- **A2, contract: unchanged, reduced telemetry.** Commands, parameters and
  `MANUAL_CONTROL` work as over USB. Down, the radio carries `HEARTBEAT`
  1 Hz, `ATTITUDE` about 8 Hz, `SYS_STATUS` 1 Hz and the STATUSTEXT
  rotation and notices; **no** `RC_CHANNELS`, `SERVO_OUTPUT_RAW`,
  `GPS_RAW_INT`; `LOCAL_POSITION_NED` 5 Hz on USB and on the radio, only
  while the board's height estimate is valid (`z` is height down, so the
  height above the take-off point is `-z`; `x`, `y` are NaN without a
  horizontal fix, which a Crazyflie with only a barometer never has);
  log download is USB only [V:mavlink].
- **A3, USB: reaches the STM32** (PA11/PA12, USB device [V:adr §2.2]),
  so the *MAVLink USB / serial* source works on the bench for parameters,
  calibration and log download. But **the vehicle refuses to arm while
  charging or on USB power** (`arm refused: charging or on USB power:
  unplug`, from the nRF's `PM_BATTERY_STATE` flags [V:failsafe],
  [V:adr §8]): USB is bench only, every flight is on BLE with the cable
  out.
- **A4, take-off command: dropped.** No `NAV_TAKEOFF` command: the board
  answers it UNSUPPORTED outside a mission [V:mavlink "Commands"], and the
  owner chose ground-station virtual sticks over an on-board take-off
  (ADR-0024 D2; no core change). The take-off is a stick sequence
  ([section 4](#take-off-and-land-procedure)).
- **A5, GCS-loss failsafe: not needed.** No new parameter (no
  `FS_GCS_T`). The sticks *are* the RC: `MANUAL_CONTROL` frames are
  published as the RC input, and frames that stop for `RC_TIMEOUT_T`
  (default **0.5 s**) run the existing RC-loss chain [V:mavlink],
  [V:params]. With `FS_HOLD_T` set to **0** there is no hold: the vehicle
  lands in place at once, or descends without a height estimate, and
  disarms on the ground [V:failsafe], [V:sitl]. Null packets and
  telemetry polls do not count as sticks [V:adr §4].
- **A6, no receiver: solved by the same stream.** Arming needs a fresh RC
  frame and the throttle low (`RcMissing`, `ThrottleNotLow`); the stick
  stream gives both. The SYS_STATUS `RC_RECEIVER` bit is present when
  ground-station sticks arrived on a board without a receiver and healthy
  with frames within 500 ms [V:mavlink "Board SYS_STATUS sensor bits"];
  OxiDeck's checklist reads it (no RC_CHANNELS on this link).

**Values to set on the vehicle** (the nano class, [V:control] "Values to
set on a nano vehicle"; the SITL hop sets exactly these [V:sitl]):

| Parameter | Value | Why |
|---|---|---|
| `THR_HOVER` | learned | since ADR-0030 (PX4's rate loop) there is no vehicle model to set: the hover thrust is learned in a first Stabilize flight above 1 m and stored at disarm (`VEH_PROP_IN` is gone) |
| `FS_HOLD_T` | **0** | on a link loss land at once: no hold over a small indoor area |

`RC_TIMEOUT_T` keeps its default 0.5 s; the loop rate (500 Hz) comes from
the board file, not a parameter.

### (a) Commands, sticks and the keep-alive (Stages 2..4)

**The vehicle answers each received radio packet with exactly one packet**
(a tunnel piece, or the CRTP null packet when it has nothing to send)
[V:mavlink], [V:adr §2.3]. Telemetry therefore comes down only as fast as
OxiDeck sends packets up: OxiDeck must keep sending, stick frames when
they stream, CRTP null packets otherwise.

| Direction | What | Rate | Pieces (18 B) | Notes |
|---|---|---|---|---|
| OxiDeck -> vehicle | `MANUAL_CONTROL` virtual sticks (23-byte frame) | **25 Hz** (40 ms), from connect until disconnect while the UI is alive | 2 per frame: **50 packets/s** | the keep-alive and the RC input in one; derivation below |
| OxiDeck -> vehicle | GCS `HEARTBEAT` (21 bytes) | 1 Hz, as today | 2 | not a failsafe input on this vehicle |
| OxiDeck -> vehicle | Arm, AltHold, Land, forced disarm (kill) | on demand | 3 (`COMMAND_LONG`, 45 bytes) | ACK awaited as today (1.5 s) |
| OxiDeck -> vehicle | CRTP null packet (port 15, channel 3; a 2-byte BLE write) | whenever no piece went up for 20 ms (sticks stopped, or before they start) | 1 | pulls one downlink piece each |

**Why 25 Hz.** The vehicle declares RC lost after `RC_TIMEOUT_T` = 0.5 s
without a frame [V:params]; its `RC_RECEIVER` bit needs a frame within
500 ms [V:mavlink]. At 25 Hz, 12 frames in a row can be lost (or one
stall of up to 460 ms can pass) before a landing starts; a frame is lost
when either of its two pieces is lost, and BLE shows loss mostly as
stalls of whole connection events. 10 Hz (4 frames of margin) is the
floor; the SITL hop streams 50 Hz [V:sitl], which is the upper choice if
Stage 1 shows the writes are available. 25 Hz also gives 50 uplink packets
per second, so 50 downlink slots: twice the telemetry need (part b).
Not simulated at 25 Hz yet: the SITL tests use 50 Hz.

**Why pieces of 18 bytes upward too.** The vehicle accepts up to 30, but
the downlink slots are counted per received radio packet: a 23-byte
`MANUAL_CONTROL` in one CRTP packet still costs two BLE writes (24-byte
CRTP packet) and earns one slot; in two 18-byte pieces it costs two writes
and earns two.

**What the vehicle does when OxiDeck goes silent:** the sticks stop, RC is
lost after 0.5 s, it lands in place (`FS_HOLD_T` 0) and disarms on the
ground; the SITL test sees `RcLost` within 1.5 s of the last stick and a
touchdown under 1 m/s [V:sitl]. OxiDeck's part is to stop the sticks when
the operator is no longer in control, so the vehicle lands rather than
hovering on a ground station that only looks alive:

- the back end sends sticks only while the page has pinged it in the last
  300 ms (a frozen or crashed UI stops them, and the vehicle lands 0.5 s
  later);
- closing the window, switching the source or losing the BLE connection
  stops them at once (a dropped connection ends the uplink by itself).

**Kill:** a forced disarm (`COMPONENT_ARM_DISARM` param1 0, param2 21196,
the core's confirmed emergency stop, accepted always [V:mavlink]),
repeated every 100 ms until the heartbeat shows disarmed or 2 s pass, so
a single lost write does not matter. The sticks keep streaming (throttle
low) during the kill: they carry the commands' downlink answers. There is
no kill switch on virtual sticks (`MANUAL_CONTROL` gives four channels,
AETR [V:mavlink]). Without a link nothing can kill the vehicle: the
RC-loss landing and a low test height are the only protection there (see
Risks).

**What the link must still guarantee** (latency matters little for this
flight): commands arrive in order and complete while connected (BLE's
link layer acknowledges and retransmits; loss shows as a disconnection or
a stall, not as silent drops); a disconnection is detected within the BLE
supervision timeout and reported at once; the stick stream's worst gap
stays well under 0.5 s; round trip for a command under about 500 ms (the
ACK wait is 1.5 s).

### (b) Telemetry, and MAVLink-in-CRTP against native CRTP

**Tunnel (as built on the vehicle):** the MAVLink 2 byte stream is cut
into pieces of at most 18 bytes, each sent as one CRTP packet on port 10
channel 0, each therefore one BLE write or notification. The receiver
concatenates the pieces of the port in order and parses MAVLink as from a
serial port; OxiDeck already does exactly that for serial (`FrameBuffer`,
`MavlinkState::apply_stream_with` in `src-tauri/src/mavlink_link.rs`), so
CRC failures after a lost piece resynchronise by themselves (the vehicle
side the same [V:drivers]).

Budget. MAVLink 2 costs 12 bytes per frame plus the payload (trailing zero
bytes trimmed); a piece carries 18 MAVLink bytes. The downlink capacity is
**18 B × uplink packets per second**, and at most what BLE delivers in
notifications, which is not published: **unknown until Stage 1**. With the
25 Hz sticks: 52 packets/s up, so **~936 B/s** down at most.

| Stream (down), as the vehicle sends it on the radio [V:mavlink] | Frame bytes | Rate | B/s |
|---|---|---|---|
| HEARTBEAT | 21 | 1 Hz | 21 |
| ATTITUDE | 40 | about 8 Hz | 320 |
| SYS_STATUS (sensor bits, battery, load) | 43 | 1 Hz | 43 |
| LOCAL_POSITION_NED (only while the height is valid) | 40 | 5 Hz | 200 |
| STATUSTEXT rotation (one line per second, 21 slots with syslink; text 30..49 characters) | 43..62 | 1 Hz | ~55 |
| STATUSTEXT `prearm: <reason>` (disarmed and refusing only) | ~30 | 0.5 Hz | ~15 |
| COMMAND_ACK, notices | 15..62 | on events | - |
| **Total** | | | **~655 B/s ≈ 37 pieces/s** (455 B/s ≈ 26 before the height message) |

So the telemetry needs about 37 uplink packets per second [V:mavlink]
(Oxipilot `docs/book/src/reference/mavlink.md`, radio telemetry budget),
of the 52 the 25 Hz sticks and 1 Hz heartbeat open: a margin of about 15
pieces per second (~280 B/s, about 30 %), enough for notices and a few
acks, thinner than before the height message. Below that the
vehicle's 512-byte radio queue fills and a frame that finds no room within
60 ms is dropped whole [V:mavlink]. The ~8 Hz ATTITUDE rate is the
firmware's design; "the rates the radio really carries are to be measured
on the desk" (ADR-0024 CF7) [V:mavlink]: **unknown until the desk**.

Up: 52 packets/s (sticks and heartbeat, ~1 KB/s with the BLE control
bytes) plus commands. Parameter download: the core has 83 parameters
[V:params] plus the board's own (`SER1..6_ALLOW` and others), about 90 ×
PARAM_VALUE of 37 bytes, ~3.3 KB; with ~280 B/s left over beside the
streams that is about 12 s, more if OxiDeck's batches of 16 requests
(~600 bytes of answers) overflow the 512-byte queue and are asked again.
**Log download over BLE is not offered** by the vehicle (USB only, A3).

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

> **2026-11-19:** superseded for the take-off by the vehicle's own
> `NAV_TAKEOFF` (see the note at the top); what follows is option A, kept
> in `hop.rs`.

### Commanded flight panel (Stages 3..4)

A FLIGHT ribbon group **AUTO**, the same for every Oxipilot vehicle that
takes ground-station sticks:

- **Take off**: climb (s of throttle up, see the procedure) and hover time
  (s, default 3 for the first hops, ADR-0024 §6.4); a confirmation that
  names both. Enabled only while linked, disarmed and the stick stream
  runs. On confirmation it runs the virtual-stick sequence below; the
  hover timer runs in OxiDeck, and the vehicle's RC-loss landing covers
  OxiDeck failing at any point.
- **Land**: the existing button (mode 7), or Land at the end of the hover.
- **KILL**: a large red control, always visible while armed, in every tab,
  plus a keyboard key (proposal: Space while the OxiDeck window has focus).
  One action, no confirmation dialog (an emergency), sends the repeated
  forced disarm (section 2a). Today's forced disarm is offered only after a
  denied disarm and behind a `confirm()`; the commanded-flight panel is
  where a one-press kill belongs.
- Gate: Take off is enabled only when the pre-flight checklist has no
  *not ready* item and the vehicle sends no `prearm:` reason; its
  *unknown* items are listed in the confirmation and must be acknowledged
  once per connection.

### Take-off and land procedure

What the operator presses, what OxiDeck sends, what it waits for. The
order and the stick values are those of the simulated hop
(`sim/runner/src/tests_nano.rs`: arm with the throttle at 0, AltHold,
throttle 700 to climb, 500 to hold, Land) [V:sitl]; `MANUAL_CONTROL` axes
map to RC as roll `y`, pitch `x`, throttle `z` 0..1000 (1000..2000 µs),
yaw `r` [V:mavlink], so `z` 0 is throttle down and 500 is centre (AltHold
holds height there). Mode changes go as `COMMAND_LONG` `DO_SET_MODE`
(param2 = custom mode: 3 AltHold, 7 Land), which the board answers with a
`COMMAND_ACK` for command 176. The board also takes `SET_MODE` (as the
`DO_SET_MODE` it means) and answers it with the same ACK for 176
[V:mavlink] (Oxipilot `docs/book/src/architecture/ground-command.md`,
`reference/mavlink.md`); OxiDeck sends `DO_SET_MODE` and matches the ACK
by command number, so both paths end the same way.

Before: battery in, **USB cable out** (the vehicle refuses to arm on USB
power or while charging), BLE connected, parameters loaded with
`FS_HOLD_T` 0, checklist without a *not ready*
item. From connect on, OxiDeck streams sticks at 25 Hz with `x = y = r =
0`, `z = 0`.

| Step | Operator | OxiDeck sends | Waits for (gives up after) | Then |
|---|---|---|---|---|
| 1 | presses **Take off**, confirms | sticks `z` 0 (already streaming) | checklist: no *not ready*, no `prearm:` | - |
| 2 | - | `COMPONENT_ARM_DISARM` param1 1 | ACK ACCEPTED and the heartbeat armed (1.5 s) | on DENIED: stop, show the `arm refused:` reason |
| 3 | - | `DO_SET_MODE` 3 (AltHold), sticks still `z` 0 | ACK ACCEPTED and heartbeat `custom_mode` 3 (1.5 s) | on failure: Land (step 6) |
| 4 | - | sticks `z` 700 for the **climb time** | the climb time; a tilt over 20 deg in ATTITUDE ends it early | step 6 if the tilt limit hit |
| 5 | - | sticks `z` 500 (centre: hold height) for the **hover time** | the hover time; the same tilt limit | - |
| 6 | (or presses **Land** at any time) | `DO_SET_MODE` 7 (Land), sticks `z` 500 | ACK; then the heartbeat disarmed (the vehicle detects touchdown and disarms by itself) | after 20 s still armed: say so, offer KILL |
| 7 | - | sticks `z` 0 again | - | done; the stream goes on |

**The climb stops on reported height, with the timed climb as the
fallback.** The board sends `LOCAL_POSITION_NED` at 5 Hz on the radio
while its height estimate is valid [V:mavlink] (Oxipilot
`docs/book/src/reference/mavlink.md`); the height above the take-off point
is `-z` (`x`, `y` are NaN without a horizontal fix and are ignored). Step 4
sends `z` 700 until `-z` reaches the target height (0.3 m for the first
hop) or the climb-time cap runs out, whichever comes first, then goes to
step 5. At 5 Hz one sample is 0.2 s apart, about 0.2 m of climb at 1 m/s
[V:sitl], so the stop is aimed a sample early (target minus the climb rate
times 0.2 s) and the first target stays low. If no `LOCAL_POSITION_NED`
arrives (the height is not valid yet, an older board, a stalled link),
step 4 is the timed climb as before: `z` 700 for the climb time the
operator confirmed, capped (proposal: 1 s). In the SITL nano plant `z` 700
climbs at about 1 m/s [V:sitl], so 0.3 s for the first 0.3 m hop; on the
real vehicle the climb rate per stick, the hover thrust and the
barometer's offset near the floor are **unknown until the desk**
(ADR-0024 CF8, CF9). The geofence ceiling (1.5 m, ADR-0024 bench
procedure) is the vehicle's own limit either way.

**Abort and kill:**

- **Land** at any step: `DO_SET_MODE` 7 with sticks centred; the vehicle
  descends at `FS_DESCENT_VEL` and disarms on the ground. The normal
  abort.
- **KILL** at any step: the repeated forced disarm (section 2a); the
  motors stop at once, also in the air (a fall from 0.3 m onto a soft
  floor). Sticks go to `z` 0 and keep streaming.
- **The operator does nothing, OxiDeck fails or the link drops:** the
  sticks stop, the vehicle declares RC lost 0.5 s later and lands at once
  (`FS_HOLD_T` 0), or descends without a height estimate, then disarms.
  OxiDeck shows "link lost: the vehicle lands by itself".
- Closing the window, or the page not pinging the back end for 300 ms,
  stops the sticks: the same RC-loss landing.

### Gamepad manual flight (Stage 5, optional)

- **Today:** OxiDeck has no gamepad code. The stick stream for the
  virtual sticks is built (`sticks.rs`); the gamepad only replaces the
  scripted values with a human's.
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
  stops `MANUAL_CONTROL`, and the vehicle lands after `RC_TIMEOUT_T`
  (0.5 s) without one (the RC-loss chain, section 2a).
- **Safety rules (proposals):** no setpoints while the window is not
  focused; the stick-stream liveness rule above still applies; KILL on a
  gamepad button too.
- **Risk:** BLE latency and jitter for a human-in-the-loop attitude loop are
  unknown (section 5); Stage 5 starts only after Stage 1's measurement
  shows a round trip under about 50 ms at the 95th percentile.

## 5. Risks, unknowns, stages, decisions

### Risks and unknowns

| Risk | Effect | Mitigation |
|---|---|---|
| BLE throughput and latency unknown (Windows chooses the connection interval) | telemetry rate, stick-stream gaps, manual flight feasibility | measure in Stage 1; the stick stream needs ~52 writes/s, telemetry ~26 notifications/s |
| A BLE stall longer than 0.5 s while connected | RC lost: the vehicle lands (safe, but ends the hop) | measure the worst gap in Stage 1; never raise `RC_TIMEOUT_T` to hide it without an owner decision |
| Windows BLE stack quirks (connection drops, slow reconnects, adapter-specific behaviour) | link loss mid-flight | RC-loss landing (`FS_HOLD_T` 0); reconnect logic; test with the owner's adapter |
| No height message while the board's height is invalid (or a stalled link) | the climb falls back to the timed one, the reached height not known on the ground | short capped climb, tether or net, low ceiling; the climb stops on `-z` as soon as it arrives |
| nRF firmware older than 2024.2 (S110) | slower BLE | flash the 2024.2+ nRF firmware with Bitcraze's tool (owner decision Q2) |
| Fragmentation rule ambiguity on Bitcraze's page | corrupt packets | check both encodings in Stage 1 |
| BLE disabled by any Crazyradio traffic until reboot | no link | UI message; power-cycle procedure |
| No authentication on the BLE service | anyone nearby could command the vehicle | fly only where no one else is; long-term a vehicle-side check (not available on stock nRF firmware) |
| No kill without a link | a fly-away when the link is gone | RC-loss landing, low height (0.3 m first), net or tether, indoor, small area |
| Downlink only after uplink (the vehicle answers each packet with one) | stalled telemetry when OxiDeck sends nothing | sticks at 25 Hz, null packets whenever nothing went up for 20 ms (section 2a) |
| Vehicle side changes again | rework | reconciled with ADR-0024 on 2026-11-18; check the book's MAVLink page before Stage 2 |

### Stages

| Stage | Work | Done when |
|---|---|---|
| 1 | BLE transport (scan, connect, CRTP framing, MAVLink tunnel on port 10 channel 0, 18-byte pieces, null-packet poll), with a fake `BleLink` and a fake peripheral | OxiDeck connects to the Crazyflie over BLE and shows HEARTBEAT, ATTITUDE, SYS_STATUS, STATUSTEXT and the parameters; measured: writes and notifications per second, the ATTITUDE rate that arrives, worst gap between notifications, command round trip (median, 95th percentile), reconnect time after a power cycle; written into this document |
| 2 | Stick stream (`MANUAL_CONTROL` 25 Hz with the UI-liveness rule), checklist and commands over BLE: arm / disarm, AltHold, Land, kill | props off, USB out: the checklist goes green (RC from the stick stream), arm and kill from OxiDeck work; stopping the sticks (adapter off) shows RC lost within 0.5 s and the vehicle disarming on the ground |
| 3 | AUTO panel (take off, hover, land, KILL) for any vehicle that takes ground-station sticks | SITL: the procedure of section 4 with the climb closed on `-z` from `LOCAL_POSITION_NED` and the timed climb as the fallback, hover 3 s, land, disarm, driven from OxiDeck; a test with a fake transport that loses the link mid-hover shows the vehicle landing |
| 4 | First flight on the Crazyflie (net or tether, 0.3 m, then 0.5 m) | take off, hover, land and auto-disarm from OxiDeck; one KILL test from hover at low height; the vehicle's log downloaded over USB if a log flash exists (ADR-0024 D6: none at first; telemetry kept instead) |
| 5 (optional) | Gamepad manual flight | Stage 1 latency criterion met; dead-man and timeouts tested on the bench; a manual hover |

### Questions for the owner

- Q1. Is a Crazyradio PA available at all, now or later? (BLE and the
  radio exclude each other until a reboot.)
- Q2. May the borrowed Crazyflie's nRF firmware be updated to 2024.2 or
  newer if it is older?
- Q3. Which adapter is in the PC (built-in or a USB dongle)? Its behaviour
  decides Stage 1's figures.
- Q4. Is there a Flow deck (position hold) or only the barometer (height
  hold with drift)? (The vehicle side starts with the barometer alone,
  ADR-0024 D5.)
- Q5. Kill on Space, or another key? One press, or a press-and-hold of
  0.3 s?
- Q6. Decided 2026-11-18 on the bench with the GEPRC board: "no item not
  ready" plus the vehicle's own arming checks passed. A fully green card
  is not reachable there (the compliance item stays unknown under the
  bench profile), so that gate would never open.
- Q7. Climb time cap and hover time for the first flights (proposal: a
  climb of at most 1 s, 3 s hover; ADR-0024's first hop is 0.3 m, 3 s)?
- Q8. Should the vehicle side add a height message on the radio (for
  example `VFR_HUD` or `LOCAL_POSITION_NED` z), so the climb can stop at a
  height instead of after a time?

### Numbers unknown until the vehicle is on the desk

BLE writes and notifications per second on the owner's adapter and the
worst gap between them; the ATTITUDE rate that really arrives (designed
~8 Hz); whether the nRF forwards each BLE write to the STM32 at once;
the climb rate per stick value, the hover throttle and the barometer's
offset near the floor (ADR-0024 CF8, CF9); whether a 16-request parameter
batch overflows the vehicle's 512-byte radio queue in practice.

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

Vehicle side, Oxipilot repository, branch `feat/crazyflie-board`
(2026-11-18), read only:

- [V:adr]: `docs/adr/0024-crazyflie-first-flight-vehicle.md` (§2.3
  syslink duties, §4 link and link-loss rule, §6 take-off, §8 battery
  flags, decisions D1..D8).
- [V:mavlink]: `docs/book/src/reference/mavlink.md` (radio transport,
  messages by side, board SYS_STATUS bits, commands, flight modes).
- [V:params]: `docs/book/src/reference/parameters.md` (`RC_TIMEOUT_T`
  0.5 s, `FS_HOLD_T`; the count has changed since).
- [V:control]: `docs/book/src/subsystems/control.md`, "Values to set on a
  nano vehicle".
- [V:failsafe]: `docs/book/src/subsystems/modes-and-failsafe.md` (arm
  refusal table, `OutputsHeld` for charging or USB power; failsafe chain).
- [V:drivers]: `docs/book/src/subsystems/drivers.md` (the syslink task,
  tunnel pipes).
- [V:sitl]: `sim/runner/src/tests_nano.rs` (the simulated hop: stick
  values, 50 Hz sticks, link loss with `FS_HOLD_T` 0).

[ble]: https://www.bitcraze.io/documentation/repository/crazyflie2-nrf-firmware/master/protocols/ble/
[crtp]: https://www.bitcraze.io/documentation/repository/crazyflie-firmware/master/functional-areas/crtp/
[syslink]: https://www.bitcraze.io/documentation/repository/crazyflie2-nrf-firmware/master/protocols/syslink/
[rel2024]: https://bitcraze.io/?p=12814
[cvb]: https://bitcraze.io/?p=8579
[ds21]: https://www.bitcraze.io/documentation/hardware/crazyflie_2_1/crazyflie_2_1-datasheet.pdf

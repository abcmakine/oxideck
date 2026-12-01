# OxiDeck UI and MIL-STD-1472H

OxiDeck's user interface is checked against **MIL-STD-1472H**, *Department of
Defense Design Criteria Standard: Human Engineering* (Distribution Statement
A, approved for public release). Where 1472H says nothing, the colour and
alerting practice of FAA AC 25-11B applies. Where the two conflict, 1472H
wins.

The table gives each requirement's paragraph, a short paraphrase (in our
own words, not the standard's), its status, and where it is met in the code.
Status values:

- **meets**: the UI already did this.
- **fixed**: changed by one of the review PRs (#36, the one that added the section, the SETUP card Save PR, the one that gave Board alignment and Video / OSD the same Save, and the wide-view layout PR that added the 5.1.2 and 5.2 sections).
- **open**: not met yet, or not reviewed yet.
- **n/a**: does not apply to a ground station.

A UI change that rests on a requirement cites its paragraph in a code
comment and updates its row here.

## Reviewed requirements

| Paragraph | Requirement (paraphrase) | Status | Where |
|---|---|---|---|
| 5.2.2.7 | Characters reach a 6:1 contrast ratio against their background | meets | `ui/style.css` colour tokens (every text pair is 6:1 or more) |
| 5.2.2.7 c | The user can raise the contrast | fixed | SETTINGS → Contrast: High puts every label and note at full text contrast (`ui/js/theme.js`, `[data-contrast="high"]` in `ui/style.css`) |
| 5.7.3.5.1 | A visual warning flashes red at 3 to 5 Hz, 50 % duty | fixed | MASTER WARNING flashes at 4 Hz, 50 %, while unacknowledged (`ui/style.css`) |
| 5.7.3.5.1.1 | Flashing warning text alternates between two intensities and stays readable | fixed | the flash is between two reds over a small area; the text never disappears |
| 5.7.3.5.1.2 | All flashing warnings share one flash clock | fixed | one CSS animation for every warning element (`ui/js/alerts.js` header) |
| 5.7.3.6 | Warning and caution text subtends 8.7 to 17.4 mrad at the longest viewing distance | fixed | `--fs-alert: 28px` (capital of about 20 px, 5.2 mm at 96 dpi, which is 8.7 mrad at 600 mm) for MASTER WARNING, the alert summary and the warning strip |
| 5.7.3.7.1 | Listed warnings and cautions are grouped by level | fixed | the alert list shows Warning, Caution and Advisory groups |
| 5.7.3.7.2 | The user can sort the list by priority or by time | fixed | an "Order" choice in the alert list: by level, newest first, oldest first |
| 5.3.1.8 | Non-critical sounds can be turned off | meets | SETTINGS → Alerts turns the caution chime off; the warning tone cannot be turned off there, only acknowledged |
| 5.3.1.9 | When non-critical sound is off, the screen says so | fixed | a "CAUTION SOUND OFF" badge in the header (`#snd-off-badge`) |
| 5.3.2.1.5.2 | An acknowledged warning sound comes back after a set time if the condition remains | fixed | `REARM_MS` = 60 s while the vehicle is armed (`ui/js/alerts.js`) |
| 5.3.2.2.3.5, 5.3.3.2.2.5, 5.3.5.11 | Volume control cannot make a warning inaudible; full level returns automatically | fixed | warnings always play at full level; the volume control sets cautions only, cannot go below 20 %, and each new caution's first chime is at full level (`ui/js/sound.js`) |
| 5.3.2.6 | After a top-priority message, lower messages wait | fixed | no caution sound while a warning is unacknowledged (`ui/js/alerts.js`) |
| 5.3.5.1 | A spoken warning follows an alerting tone | fixed | speech follows the tone and never replaces it (`ui/js/sound.js`) |
| 5.3.5.9 | A critical spoken warning repeats until acknowledged | fixed | a warning's phrase repeats until acknowledged (`ui/js/sound.js`) |
| 5.1.3.1.17 | Touch targets are large enough and separated | fixed | confirmation-dialog buttons (`ui/js/dialog.js`) at 60 px, about 15 mm at 96 dpi (`.cd-btns .btn`); ribbon buttons were already 60 px high |
| 5.1.3.11.1.8.2 | A reference of abbreviations is easy to reach | fixed | SETTINGS → Reference → Abbreviations dialog (`#abbrev-dlg`) |
| 5.12.4.4 | When the system answers with a delay, the control shows the command is out and then its result | fixed | a command button shows "sent, waiting" (dashed accent border, `.answer-wait`) until the vehicle accepts, refuses or does not answer (`ui/js/app.js` `send`) |
| 5.12.3.4.12.1, 5.12.2.2.4.1 | A mode change the operator did not make is made known | fixed | an advisory "Mode changed by the vehicle: A → B" until acknowledged; arming, disarming and changes within 5 s of a command sent from OxiDeck are not reported (`ui/js/app.js` `modeWatch`) |
| 5.7.2, 5.7.3 (operating limits; table XXXV) | Approaching a hazard is cautioned | fixed | SETTINGS → Limits: height above home (default 120 m) and distance from home (default 500 m) raise a caution while armed; 0 turns one off (`ui/js/app.js`) |
| 5.7.3 (two senses) | Warnings are both seen and heard | meets | the alert area with MASTER WARNING/CAUTION, plus the tone and speech (since the themes PR) |
| 5.1.1 (critical controls guarded) | A critical control cannot be used by accident | meets | arming and stop motors go through a confirmation dialog (since the themes PR) |

### Configurator shell (P1, [configurator-design.md](configurator-design.md))

| Paragraph | Requirement (paraphrase) | Status | Where |
|---|---|---|---|
| 5.1.2.2.1.5 | Recurring groups are in the same place on every screen | fixed | the link strip (source, Connect, sensor lamps, arm state) in the title bar on every tab, moved from the FLY ribbon (`#linkstrip`, `ui/index.html`) |
| 5.1.3.1.16 | Colour coding is redundant to another code | fixed | each sensor lamp is a word, a mark (✓ ! – ?) and a frame (solid, amber, dashed); menu marks are the words "✓" and "! check" (`lamps`, `ui/js/app.js`; `marks`, `ui/js/vehicle.js`) |
| 5.12.3.4.15.1 | Missing, old or unreliable data is marked | fixed | lamps turn to "?" on a dim dashed frame when the last SYS_STATUS is older than 3 s; "SENSORS ?" before the first one (`LAMP_OLD_US`) |
| 5.7.19.4 | Safety-critical displays are duplicated | fixed | the arm state is in the link strip as well as the status bar and the PFD block (`#ls-arm`) |
| 5.7.19.3.1 | A hazardous function needs two or more distinct actions | fixed | Disconnect while the vehicle is (or was last seen) armed opens the critical dialog first (`btn-connect`, `ui/js/app.js`) |
| 5.12.3.4.12.1 | A view change the operator did not make is not forced in flight | fixed | the start view (SETUP → Overview on connect) never switches while the vehicle is or was last seen armed, nor after the operator pressed a tab (`startView`, `ui/js/app.js`) |
| 5.1.3.11.1.2 | Every entry is visibly accepted | fixed | SETTINGS → START VIEW says "saved"; *Do not show again* answers that SETUP will not open by itself and where to turn it back on |
| 5.1.2.2.1.5, 5.1.2.1.6.10 | A message does not hide controls or the data under it | fixed | the start-view notice sits in the Overview's page head (`#startview-note`, P2); as a message over the ribbon it covered the Reboot button |
| 5.12.3.4.15.1 | Missing or old data is marked | fixed | the 3D attitude and the gyro graph dim and say why when ATTITUDE is older than 1 s or the link is down; the accelerometer and barometer rows say "Not sent by this firmware" (`GAP F-1`) instead of a flat line (`ui/js/live.js`) |
| 5.1.3.1.16 | Colour coding is redundant | fixed | gyro graph: roll solid, pitch dotted, yaw dashed, also in the legend; RC switch positions in words (low / mid / high / slot n); sensor tiles "✓ healthy", "! not healthy", "– not present" |
| 5.2.4.6.1, 5.2.4.2 | Scales with graduations in 1, 2, 5 steps; the scale is shown | meets | gyro graph labelled at 0, ±half and ±full scale with a chosen fixed scale (±10 / ±100 / ±1000 deg/s) and its window (-10 s .. now); RC bars ticked at 1000 / 1500 / 2000 µs |
| 5.4.7.1 | Values read at 5.8 mrad | fixed | attitude digits at 24 px, gyro values at 18 px, RC values at 16 px mono |
| 5.2.2.14.1.2 | The primary 3-D presentation is egocentric | meets | the Overview's attitude view starts behind the vehicle (nose away); *Zero yaw* keeps it so, and turns the drawing only |
| 5.1.2.2.1, 5.2.2.10.4, 5.2.2.14.1.7 | Information grouped by task, headed, with little clutter | fixed | the Overview shows six cards in two rows (attitude, sensors; arming, board and firmware, setup steps); the full checklist and the board / estimator detail are pages of their own; rows that only said "not reported" or "awaiting" are one line naming the firmware gap (`gapRow`, `ui/js/vehicle.js`) |
| 5.1.3.1.16 | Colour coding is redundant | fixed | kill and return bands: "■ ACTIVE" / "□ inactive" in words and a mark, the band hatched as well as tinted (`bandRow`, `ui/js/vehicle.js`) |
| 5.1.3.11.1.5, 5.1.2.1.7.5 | Entries are checked for range and consistency before they are sent | fixed | band ends snap to 25 µs inside 900..2100 and stay 25 µs apart when dragged or moved with the arrow keys; a typed low end at or above the high end is listed and blocks Save (`bandErrors`) |
| 5.2.4.2, 5.2.4.6.1 | The scale is shown, graduated in 1, 2, 5 steps | fixed | the band bar is labelled 900, 1000, 1500, 2000, 2100 µs, ticked at 1000 / 1500 / 2000 with the 1300 / 1700 switch thresholds dashed |
| 5.1.3.1.17 | Targets large enough | fixed | band grips are 24 x 40 px; the values can also be typed or moved with the arrow keys |
| 5.7.19.3.1, 5.12.3.4.12.7 | A setting that can make the vehicle hazardous cannot be chosen by accident | fixed | Safety: turning launch control on or airmode to 2 (motors can spin at zero throttle) opens the critical dialog first; Cancel puts the choice back (`launchAirmode`, `ui/js/vehicle.js`, P4) |
| 5.7.2, 5.7.3 | A hazard is cautioned where it is set | fixed | Safety: while launch control is on, a caution box says a stick move on the ground can spin the motors up |
| 5.1.3.11.1.1, 5.1.3.11.1.2 | Entries are paced by the user and visibly accepted | fixed | crash guard, launch and airmode choices are staged and written by the card's Save, with each value's answer (card save); refused while armed, with the reason |
| 5.1.2.2.1.5, 5.1.3.1.16 | Same form for the same kind of choice; not colour alone | fixed | the four settings share one radio-row form; the selected row is filled and checked, the vehicle default is a chip with the words |
| 5.7.19.3.1, 5.1.1 | A hazardous function needs two distinct actions; a critical control cannot be used by accident | fixed | Motor check: the propellers-off acknowledgement (its first tick in a session asks first, Enter never confirms), then a held HOLD TO RUN button; a level slider never runs a motor (`motorCheck`, `ui/js/vehicle.js`, P3) |
| 5.7.19.2.1 | One action brings the system to a safe state | fixed | Motor check: releasing HOLD TO RUN, Escape, Space or window blur sends 0 %; STOP ALL sends 0 % to every output |
| 5.1.2.2.3.11, 5.1.2.2.3.12 | Emergency controls are visible and reachable at once | fixed | Motor check: STOP ALL in the same place under the motor columns, enabled whenever the acknowledgement is ticked and the link is up |
| 5.7.19.7 | Safety-critical timing is the computer's | meets | the test limit (8 / 15 / 25 %), the 250 ms repeat and the 0.5 s test length are fixed in OxiDeck |
| 5.1.3.1.17 | Touch targets are large enough and separated | fixed | HOLD TO RUN and STOP ALL are 60 px high, the columns 150 px wide with a gap |
| 5.1.2.3.2 | Up increases a value | fixed | Motor check level sliders are vertical, up is more |
| 5.12.3.4.15.1 | Missing data and functions are marked as such | fixed | Outputs: what the firmware lacks (servo functions and limits, a servo test, the Cube's MAIN outputs, group membership without metadata) is one line each with its gap, never a control that does nothing; the board's output count says where it comes from (`outputsTable`, `ui/js/vehicle.js`) |
| 5.1.2.1.1 to 5.1.2.1.3 | Which control goes with which display is obvious | fixed | Outputs: each motor row of the table names its HOLD TO RUN column; functions are changed only on Frame and outputs, linked from the page |
| 5.7.19.3.1, 5.7.19.2.1, 5.7.19.7 | Two actions for a hazard; release to a safe state; fixed limits | fixed | Outputs → Motor idle: SPIN AT IDLE needs the propellers-off acknowledgement and a held button, stops on release, and is refused above the fixed test limit with the reason (`motorIdle`, `ui/js/vehicle.js`) |
| 5.7.2, 5.7.3 | A hazard is cautioned where it is set | fixed | Motor idle: one caution line on what too low and too high idle do |
| 5.7.19.3.1, 5.7.19.5.4.1 | A hazardous function needs two actions and is refused in a wrong state | fixed | Firmware update: Flash opens the critical dialog; refused while the vehicle is or was last seen armed, in the page and in the back end (`flash.rs`), with the reason |
| 5.1.2.1.6.6, 5.1.2.1.6.8.2, 5.1.2.1.6.7 | A long process is announced, shows progress and time left, and can be aborted | fixed | Firmware update: the image's size before Flash; five steps marked in words; the write as a bar with bytes, percent and the time left; the waits with their seconds left; Cancel while it is safe to stop (`js/firmware.js`) |
| 5.1.2.1.6.11, 5.1.2.1.6.13, 5.1.2.1.6.14 | Refusals and outcomes say why and what next, in words | fixed | Firmware update: a misfit image lists each row that does not fit and says nothing was written; DFU status codes in words (`dfu::status_text`); the end says the link is back or what to check |
| 5.1.3.11.4.5 | A control with no function now is greyed, with the reason | fixed | Firmware update: Flash disabled with the reason beside it (no image, not an image, CRC mismatch, armed) |
| 5.1.2.2.1, 5.1.2.2.1.1, 5.1.2.1.1 | Related controls grouped in order of use; control and display together | fixed | Actuators: geometry, outputs and testing as three headed sections in the order of setup; each motor's spin direction sits beside its test, the idle with its test; the firmware gaps in one list at the bottom (`motors`, `ui/js/vehicle.js`) |
| 5.7.19.3.1, 5.7.19.2.1 | Two actions for a hazard; release to a safe state | fixed | Actuators → Identify & assign: needs the propellers-off switch, and each output turns only while its button is held |
| 5.4.6.1, 5.4.6.6, 5.1.2.1.6.14 | Short plain wording, no unexplained jargon in feedback | fixed | Firmware (redesign): "bootloader", plain step names and errors; chip ids, layout, CRC and DFU codes only under Details, Recovery and For developers (`js/firmware.js`, `flash.rs`, `dfu.rs`) |
| 5.2.2.6.3, 5.7.19.4 | The current state is always shown; what the system is stays in view | fixed | The board and its firmware ("GEPRC F405 HD · Oxipilot 0.1.0") are in the status bar whenever a source is open, dimmed after a lost link, and say so when older firmware does not report them (`#sb-board`, `ui/js/app.js`, `ui/js/boardid.js`) |
| 5.1.2.1.6.13, 5.7.19.3.1 | A risky entry is questioned in words, not silently accepted | fixed | Firmware: flashing a file older than, or the same as, the firmware on the board asks *Flash an older version?* / *Flash the same version again?* with both versions; it is not blocked (`js/firmware.js`) |
| 5.1.3.12.2.3, 5.1.2.2.1.1 | Only the controls needed now, in order of use | fixed | Firmware: the main path is Load firmware → Flash firmware; restarts into the bootloader or the chip's loader are in the collapsed Recovery; the ribbon keeps only Restart board |
| 5.7.19.3.1, 5.7.19.5.4.1 | Restart is a two-action command, refused when armed | fixed | Restart board (ribbon) and the Recovery restarts open the critical dialog and are refused while the vehicle is or was last seen armed |
| 5.1.3.1.16, 5.2.2.6.3 | What the vehicle is stays in view, not by colour alone | fixed | The vehicle class from the HEARTBEAT's `MAV_TYPE`: a plane is drawn as a plane outline on the map (36 px, about 45 minutes of arc at 70 cm) and in 3D, and named in words in the PFD's TYPE row beside the same symbol; every class has the ownship fill and outline, so shape and word carry the class (`ui/js/vehicleclass.js`) |
| 5.1.2.1.6.13, 5.1.3.12.2.3 | Only valid choices offered; no wrong data shown | fixed | A plane's MODE ribbon shows its modes (Manual, Stabilize) and no RETURN button; its mode slots list its modes and name a stored number it does not have; Actuators and Tuning say in words they are multirotor pages instead of showing a quad's frame and gains; the back end refuses a mode the class does not have (`VehicleClass::modes`) |
| 5.4.1.2 | Every control is labeled with what it does | meets | link strip buttons carry words (*Connect*, the source) without icons; each SETUP page has a head with its name and purpose (`.phead`) |

### 5.12 Remote and automated systems

| Paragraph | Requirement (paraphrase) | Status | Where |
|---|---|---|---|
| 5.12.4.1 | One central place shows vehicle status and alerts | meets | the header alert area plus the primary flight data block and the status bar |
| 5.12.4.2 (table XXXV) loss of link | Losing the link raises an alert | meets | "LINK LOST mm:ss": a warning when the vehicle was last seen armed, a caution otherwise (`ui/js/app.js` `alerts`) |
| 5.12.4.2 (table XXXV) power | The power source nearing a critical level raises an alert | meets | per-cell caution and warning against BAT_WARN_V / BAT_CRIT_V |
| 5.12.4.2 (table XXXV) waypoints | The vehicle having flown all waypoints, or not knowing where to go, raises an alert | open | the frame carries no mission progress (MISSION_CURRENT / MISSION_ITEM_REACHED are not read yet) |
| 5.12.4.2 (table XXXV) range, altitude | Approaching maximum range or altitude limits raises an alert | meets | SETTINGS → Limits (row above) |
| 5.12.4.3 (table XXXVI) | Latency is kept below what the operator notices, or is made known | fixed | the status bar shows the last command's answer time ("Answer: 180 ms", amber over 1 s, "none (timeout)"), beside the frame rate in Hz (`#sb-answer`). The display latency itself is not measured |
| 5.12.4.7 (table XXXVII) | Altitude, distance, heading, attitude, position and speed are shown | meets | the PFD block (always on: altitude, vertical and ground speed, heading, home distance and bearing, attitude), the compass, and the Details panel (attitude, position from home, velocity) |
| 5.12.3.4.15.1 | Missing, old or unreliable data is marked as such | meets | "not reported" values, greyed instruments and the "No live link" note when the link is down |
| 5.12.3.4.12.1 | The current mode is always shown | meets | mode in the PFD block, status bar and the lit mode button |
| 5.12.3.4.12.7 | A potentially unsafe mode cannot be selected by accident | fixed | Stabilize chosen while the vehicle is (or was last seen) armed asks first, with the vehicle state (`ui/js/app.js`, mode buttons) |
| 5.12.3.2.10.3, 5.12.3.4.14.6 | The operator can override or stop the automation | meets | Land, Return and the held Stop motors button, available whenever the vehicle was last seen armed, on every tab (the emergency group, row 5.1.2.2.3.11) |
| 5.12.3.4.13.4 | Quiet automation still shows it is working | meets | the frame rate (Hz) and the link dot in the status bar |
| 5.12.3.4.15.7 | Changes to critical information can be reviewed | meets | the event log and the alert list with times; replay of the GCS log |
| 5.12.4.6 | Map symbols follow MIL-STD-2525; flight symbols MIL-STD-1787 | open | not reviewed against those standards (they are separate documents) |
| 5.12.1, 5.12.2.4 to 5.12.2.6, 5.12.5, 5.12.6 | Virtual environments, manipulators, viewing and lighting of remote work areas, telepresence, telemedicine | n/a | not part of a ground station for a flying vehicle |

### 5.7.19 Software safety

| Paragraph | Requirement (paraphrase) | Status | Where |
|---|---|---|---|
| 5.7.19.2.1 | One action cancels and brings the system to a safe state | meets | Land and Return are one press each; Stop motors is one held press (0.6 s) |
| 5.7.19.3.1, 5.7.19.3.2 | A hazardous function needs two or more distinct actions | meets | Arm, Take off and Force disarm open a confirmation dialog (Enter never confirms); Stop motors is held; the two restarts into a loader ask first |
| 5.7.19.5.1, 5.7.19.5.3 | An action is confirmed as accepted; anything taking 2 s or more shows progress | meets | "sent, waiting" on the button and in a message until the vehicle answers (row 5.12.4.4 above); parameter loading shows a count and, after 2 s, the time left |
| 5.7.19.5.2 | The system shows in real time that it is working | meets | the frame rate and link dot in the status bar |
| 5.7.19.5.4.1, 5.7.19.5.4.2 | A wrong entry or sequence is caught before a safety-critical function runs, with the reason and the fix | fixed | a restart into OxiBoot or the ROM loader is refused while the vehicle is (or was last seen) armed: "not sent, the vehicle is armed. Land and disarm first", also in the event log. Take off already said why it is unavailable (`#fly-why`) |
| 5.7.19.6.1 | Safety-critical alerts are coded differently from routine ones | meets | warning, caution and advisory differ in word, shape, colour and sound |
| 5.7.19.6.2 | A safety-critical alert cannot be cleared without dealing with it | meets | acknowledging silences a warning but never removes a condition that is still present (`ui/js/alerts.js`) |
| 5.7.19.7 | Safety-critical timing is the computer's and cannot be changed from the console | meets | the Stop motors hold time and the alert rearm time are fixed in the code; failsafe timing is the vehicle's |
| 5.7.19.4 | Safety-critical displays are unambiguous and, where possible, duplicated | meets | arm state and mode are shown in the PFD block and the status bar |

### 5.4 Labeling

| Paragraph | Requirement (paraphrase) | Status | Where |
|---|---|---|---|
| 5.4.1.2, 5.4.1.5 | Every control is labeled with what it does | meets | ribbon buttons carry a verb or the mode name, with a tooltip for the details |
| 5.4.1.7.1.1, 5.4.1.7.2 | Group labels are about 25 % larger than the labels of the controls in them | fixed | SETUP menu group heads (START, HARDWARE ...) at 20 px over the 16 px entries (`.vnav .vnav-head`, configurator P1); ribbon group labels (CONNECTION, now the link strip, MOTORS, MODE ...) at 20 px over the 16 px button labels (`.rlabel` in `ui/style.css`); they were the same size |
| 5.4.2.1, 5.4.2.4 | Labels sit in the same place relative to their item, close to it | meets | ribbon group label under each group; field labels above their field; panel heads above their panel |
| 5.4.3.8, 5.4.3.9 | Adjacent labels are kept apart; grouped controls are labeled as a group | meets | ribbon groups are separated by rules; the critical groups are boxed |
| 5.4.4.1 | Labels read horizontally | meets | no vertical text |
| 5.4.6.1, 5.4.6.2 | Wording is short, direct and active | meets | e.g. "Land and disarm first", "Enter does not confirm" |
| 5.4.6.6, 5.4.6.6.5 | Abbreviations are familiar and all are defined in an easy-to-reach list | fixed | the Abbreviations dialog now also lists BARO, Bluetooth LE, EXPO, ICAO, MAG, MAVLink, QNH, ROM loader, SITL and USB, which were on screen but not in the list. Parameter names (BAT_CRIT_V, TKO_ALT_MAX ...) are the vehicle's own names, explained in the parameter table, and are not abbreviations of the UI |
| 5.4.6.6.2 | No periods in abbreviations | meets | none used |
| 5.4.6.9, 5.4.6.11 | The same word never names two different controls; similar labels side by side are told apart | meets | Land (action) and Return (mode) are distinct words; Disarm and Force disarm are separate steps |
| 5.4.6.13 | No trade names on labels | meets | only protocol names (MAVLink, CRSF, SBUS) where they are the function |
| 5.4.7.1, 5.4.7.2 | Label characters subtend at least 4.4 mrad (5.8 mrad preferred) at the reading distance | meets (minimum) | text read in flight is 16 px (capital about 11.5 px, 3.0 mm at 96 dpi, 5.0 mrad at 600 mm); notes at 14 px are at the minimum. The preferred 5.8 mrad is met by the alert text and PFD values (24 to 28 px), not by every label: open |

### 5.1.3 Information system controls (data entry, dialog, menus)

| Paragraph | Requirement (paraphrase) | Status | Where |
|---|---|---|---|
| 5.1.3.11.1.1, 5.1.3.11.1.4 | The user paces entry; an entry takes effect on an explicit action | meets | parameter edits are written with Write (Enter or the button); settings fields apply on change (leaving the field or Enter) |
| 5.1.3.11.1.2 | Every entry is visibly accepted or refused | fixed | SETTINGS → Limits and → Battery now say "saved" or "not changed ... kept ..." and a refused entry puts the value in effect back in the field (it used to stay showing a value that was not used). Parameters already showed the vehicle's answer |
| 5.1.3.11.1.5 | Entries are checked for format and range | fixed | parameters against their range (`ui/js/vehicle.js`, "not sent"); settings fields against their range, and an empty Limits field is now refused instead of being read as 0, which turned that caution off |
| 5.1.3.11.1.10 | Deleting more than a character needs undo or an "are you sure?" | fixed | PLAN: an Undo button for Delete, Clear and Example (up to 20 steps, this session; `ui/js/mission.js`); Clear and Example still ask first. Map provider and tile deletion ask first |
| 5.1.3.11.1.11 | Changing a value not on screen shows the old value first | meets | an edited parameter row shows the vehicle's value in its tooltip and is marked changed until written |
| 5.1.3.11.5.2, 5.1.3.11.5.3 | One key press never makes a critical action; critical actions are confirmed | meets | row 5.7.19.3.1 above; keyboard shortcuts only switch views |
| 5.1.3.12.1.16 to 5.1.3.12.1.18 | Feedback for correct input; an error message for a wrong one | meets | command results as messages and on the button ("accepted", "refused: reason", "no answer (timeout)"); refusals made before sending go to the event log |
| 5.1.3.12.2.3 | Only the menu choices available now are offered | open (kept on purpose) | unavailable actions stay visible but greyed, with the reason written beside them (`#fly-why`), so the operator learns why rather than wondering where a button went |
| 5.1.3.12.2.4 to 5.1.3.12.2.6 | Menus look the same, are always at hand and are in a logical order | meets | one ribbon per tab, same layout; tabs always visible; FLY ordered connection, motors, actions, mode (the view's own controls are on the view) |
| 5.1.3.12.2.14 | Hierarchical menus allow a step back to the level above | meets | SETUP pages are one level, reached from a side list that stays visible; SETTINGS is one page of cards |
| Undo of field edits | (5.1.3.11.1.10, general) | open | plan field edits and settings have no undo; parameters have "Discard" before Write, SETUP cards "Revert" before Save |
| 5.1.3.11.1.1 | Data entry is paced by the user, not the system | fixed | every SETUP card that edits vehicle parameters stages each edit; nothing goes to the vehicle until the card's Save (`ui/js/vehicle.js` `stage`, `saveCard`; Board alignment `ui/js/boardalign.js` `stage`, `save`; Video / OSD `ui/js/osd.js` `stage`, `save`, where a drag, nudge, checkbox or selector no longer writes at once) |
| 5.1.3.11.1.2 | The system tells the user whether an entry was accepted or rejected | fixed | after a card's Save each parameter shows "confirmed by the vehicle", "refused by the vehicle: it keeps x", "no answer" or "not sent", from the vehicle's `PARAM_VALUE` echo (`settleLive`, `mark`; Board alignment `setAndCheck`; Video / OSD `settle`, per element: "it keeps column c, row r"; the markup is `OxiCardSave.markHtml`, `ui/js/cardsave.js`) |
| 5.1.3.11.1.4 | Data entry needs an explicit completion action | fixed | SETUP cards: Save (n) / Save and reboot (n) / Save and restart (n) (Board alignment, which stores only when every value is confirmed and then offers the restart); Video / OSD: Save (n), then Store and restart; the Parameters page already had Save |
| 5.1.3.11.1.5 | Entries are checked for format and legal range | fixed | a staged value out of range or not a number blocks the card's Save, the reason under the field (`cardErrors`, `OxiCardSave.rangeError` from `ui/js/parammeta.js`, which now also holds the OSD table's ranges); Board alignment also asks the back end's `board_mounting_check` before writing |
| 5.1.3.11.1.9 | Cancelling needs an explicit action | fixed | Revert on each SETUP card (Board alignment and Video / OSD included); Discard in the leave dialog |
| 5.1.3.11.4.5 | A key with no function now is greyed out | fixed | a card's Save and Revert are disabled with nothing pending (`OxiCardSave.barHtml`); Board alignment's Save also while armed or before its parameters are reported, with the reason beside it |
| 5.1.3.1.16 | Colour coding is redundant to another code | fixed | a changed field carries the word "changed", results a check or cross mark and words (`.pchg`, `.pres` in `ui/style.css`); a staged OSD element is also outlined on the grid and tagged in the list |
| 5.16.4.2 a | Before an exit, pending transactions are checked and a probable data loss is announced | fixed | leaving a SETUP section or the SETUP tab with staged edits asks Stay / Discard / Save, listing each change (`leaveOk`, `OxiDialog.choose`); Board alignment and Video / OSD answer through `OxiCardSave.register` |

### 5.1.2 Control/display integration

Hardware paragraphs (lighting and paint of physical panels, rotary
selectors, knob and lever movement, control/display ratios of knobs:
5.1.2.1.8, 5.1.2.2.1.4.2, 5.1.2.2.1.4.4 to 5.1.2.2.1.4.6, 5.1.2.2.1.6,
5.1.2.2.2, 5.1.2.2.3.2 to 5.1.2.2.3.10, 5.1.2.2.3.13, 5.1.2.3.5 to 5.1.2.3.8,
5.1.2.3.11 to 5.1.2.3.16, 5.1.2.4) are the computer's and the room's, not
the UI's, and are not listed.

| Paragraph | Requirement (paraphrase) | Status | Where |
|---|---|---|---|
| 5.1.2.1.1 to 5.1.2.1.3 | Which control goes with which display is obvious, by place, grouping, framing and labels | meets | each ribbon page belongs to its tab (`selectTab`, `ui/js/app.js`); ribbon groups are framed and labeled (`.rgroup`, `.rgroup.critical`, `ui/style.css`); the 3D view's own controls sit on it (control bar, view tools) |
| 5.1.2.1.4, 5.1.2.1.5 | Control and display precision fit the task and the user | meets | values in SI units with the precision the vehicle uses; parameter ranges come from the vehicle's metadata |
| 5.1.2.1.6.1 to 5.1.2.1.6.3 | Every input gets a perceptible, consistent response; mode and availability are always shown | meets | hover/active/disabled states on every button; mode and arm state in the PFD block and the status bar (`#pfd-mode`, `#pfd-arm`, `#sb-mode`, `#sb-arm`) |
| 5.1.2.1.6.4, 5.1.2.3.3, 5.1.2.3.4 | Response times within table V (0.1 to 0.2 s for key and pointing feedback); no visible lag between a change and its display | open (measured later) | local feedback is immediate but not measured. To measure with the stub bridge: `performance.now()` from a pointer event to the next painted frame for a button press (target 0.1 to 0.2 s), written here |
| 5.12.4.3, 5.1.2.3.3 (display latency) | The time from a frame's arrival to its display is known and small | open (measured later) | not measured. To measure with the stub bridge: `performance.now()` from a frame's arrival in `bridge.js` to its paint, written here; the command answer time is shown already (row 5.12.4.3 above) |
| 5.1.2.1.6.4.1, 5.1.2.1.6.4.2, 5.1.2.1.6.5 | Not slower than the predecessor system | n/a | no predecessor system is named for OxiDeck |
| 5.1.2.1.6.4.3, 5.1.2.1.6.8, 5.1.2.1.6.8.1 | Over 1 s: a "processing / stand by" message until the user can act again | meets | "sent, waiting for the vehicle's acknowledgement" (`send`, `ui/js/app.js`); "Parameters loading n/m: commands wait" (`alerts`, `ui/js/app.js`) |
| 5.1.2.1.6.8.2 | Over 10 s: a countdown of the time left | fixed | parameter load: ", about N s left" in the advisory and the status bar once the load has run 2 s, from the rate since it started (`paramsLeft`, `ui/js/app.js`); offline tile download: the same in `#mo-count` (`timeLeft`, `ui/js/map.js`); the log download already said "about N s left" (`ui/js/vehicle.js`) |
| 5.1.2.1.6.6 | A long or heavy command is announced before it starts | meets | the offline area shows tile count, size and time before Download (`ui/js/map.js`); the log list shows each log's size (`ui/js/vehicle.js`) |
| 5.1.2.1.6.7 | A long process can be aborted | meets | Cancel for the log download, the offline download (`#mo-cancel`) and board alignment (`ba-cancel`, `ui/js/boardalign.js`); the parameter load cannot be cancelled, it is what makes commands safe to send |
| 5.1.2.1.6.9 | When not yet available after start, say so and block input | meets | the UI is usable at once; with no vehicle, "No live link" and greyed instruments (`ui/js/app.js`) |
| 5.1.2.1.6.10 | Confirming an input does not remove the displayed data | meets | the confirmation dialog lists the vehicle state and leaves the view under it (`ui/js/dialog.js`) |
| 5.1.2.1.6.11, 5.1.2.1.7.8 | A refused input says why and what to do | fixed | refusals made before sending already said both (rows 5.7.19.5.4); a refusal by the vehicle now carries the vehicle's own reason, its last STATUSTEXT of severity warning or worse within 1 s of the COMMAND_ACK ("refused: denied by the vehicle; the vehicle says: ..."), or, when it sent none, "the vehicle gave no reason; see the event log and the pre-flight checklist (SETUP → Overview)" (`refusalReason`, `ui/js/bridge.js`; `send`, `ui/js/app.js`) |
| 5.1.2.1.6.12 | A selected option or item is highlighted | meets | `.rbtn.active`, `.node.sel`, `.mlist li.sel`, `.lgrow.sel`, `.osd-el.sel` (`ui/style.css`); an open panel's button is outlined (`[aria-expanded="true"]`) |
| 5.1.2.1.6.13 | The outcome of a finished or aborted process is shown with what to do next | meets | log "Saved to" with Show in folder / Open in the viewer (`ui/js/vehicle.js`); offline Done / Cancelled / Stopped with counts (`ui/js/map.js`) |
| 5.1.2.1.6.14, 5.1.2.1.6.15 | Feedback needs no code sheet and avoids abbreviations | meets | MAV_RESULT codes are turned into words (`WHY`, `ui/js/bridge.js`) |
| 5.1.2.1.7.1, 5.1.2.1.7.2 | Errors are easy to correct, one field at a time | meets | every field stays editable; a card keeps its other staged values when one is wrong (`cardErrors`, `ui/js/vehicle.js`) |
| 5.1.2.1.7.3 | Errors are caught and highlighted before the entry goes in | meets | `.invalid` row and the reason under the field; Save blocked (`ui/js/vehicle.js`) |
| 5.1.2.1.7.4 | Checking happens at the end of a field, not character by character | fixed | the parameter table checks the range on `change` (Enter or leaving the field), not on every keystroke; while typing, an error already shown goes away only once the value is valid (`fieldError`, `showFieldError`, `ui/js/vehicle.js`). The SETUP card fields (`livenum`) and Board alignment already redrew on `change` |
| 5.1.2.1.7.5 | Entries are checked for item, sequence, completeness and range | meets | range and number checks (row 5.1.3.11.1.5); PLAN runs its mission checks |
| 5.1.2.1.7.6 | Critical entries are acknowledged before they take effect | meets | confirmation dialog (`ui/js/dialog.js`); SETUP cards wait for Save |
| 5.1.2.1.7.9, 5.1.2.1.7.10 | A correction takes effect on an explicit action and is acknowledged | meets | Save / Write; the per-parameter result (rows 5.1.3.11.1.2) |
| 5.1.2.1.7.11, 5.1.2.1.7.12 | Misspelled or stacked typed commands | n/a | OxiDeck has no command line |
| 5.1.2.1.7.13 | An error message stays until corrected or dismissed | fixed | field errors stay; a refused command's message (refusal, no answer, a refusal made before sending, a failed Stop motors) now stays with a Dismiss button until dismissed or replaced by the next result of the same command (`toast`, `ui/js/app.js`, `.toast.sticky`); the button keeps its refused state (`answer-bad`) until its next press; the event log keeps every result |
| 5.1.2.1.9 | Several operators at once do not interfere | n/a | one operator per OxiDeck; a second GCS on the link is the vehicle's matter |
| 5.1.2.2.1, 5.1.2.2.1.1 to 5.1.2.2.1.3 | Related controls are grouped, left to right in order of use, the important ones easiest to reach | meets | FLY ribbon: connection, motors, actions, mode (`ui/index.html`); the view's own controls (camera, zoom, Follow) in its control bar |
| 5.1.2.2.1.4.1, 5.1.2.2.1.4.3 | Critical groups are outlined (red 5 mm border, or a contrasting pad) | meets (different code) | critical groups are framed, with a filled background and capitals (`.rgroup.critical`, `ui/style.css`); not red, because red means a warning (AC 25-11B, from memory: red is kept for warnings) |
| 5.1.2.2.1.5, 5.1.2.2.1.5.1 to 5.1.2.2.1.5.3 | Recurring groups, names and message fields are in the same place on every screen; no mirror layouts | meets | title bar alert area (`#alert-sum`), status bar and toasts on every tab, and now the emergency group (`#emerg`) at one place; the same words (MODE, ARM) in PFD and status bar |
| 5.1.2.2.1.5.4 | Consistency with other systems the user flies | meets | MAVLink mode names and the PX4/ArduPilot layout conventions (tabs SETUP, PLAN, FLY, ANALYZE) |
| 5.1.2.2.3, 5.1.2.2.3.1 | Within a group, order of use or importance | meets | Arm before Take off, Land before Return; modes from manual to automatic (`ui/index.html`) |
| 5.1.2.2.3.11, 5.1.2.2.3.12 | Emergency controls can be seen and reached at once | fixed | STOP MOTORS left the 3D view for a group of its own (`#emerg`, fixed above the status bar, bottom right), with LAND and RETURN beside it: on every tab while the vehicle is (or was last seen) armed, STOP MOTORS always on FLY. Same commands and the same hold for STOP MOTORS (`emergency`, `ui/js/app.js`) |
| 5.1.2.3.1, 5.1.2.3.2, 5.1.2.3.10 | Displays respond to controls predictably; up and right increase values | meets | number fields and the throttle slider (right = more, `ui/js/vehicle.js`); wheel up zooms in on all three views |

### 5.2 Visual displays (rest of 5.2.1, 5.2.2, 5.2.4)

Monitor, room and lighting paragraphs (5.2.1.1.1, 5.2.1.1.2, 5.2.1.1.7 to
5.2.1.1.9, 5.2.1.2 to 5.2.1.9, 5.2.2.1 to 5.2.2.5, 5.2.2.8, 5.2.2.9, 5.2.2.11
to 5.2.2.13), stereoscopic and special display types (5.2.2.14.1.3,
5.2.2.14.1.5, 5.2.2.14.1.6, 5.2.2.14.2 to 5.2.2.14.8, 5.2.2.15 to 5.2.2.20),
lights and legends (5.2.3) and physical dials (5.2.4.4, 5.2.4.8) are not
listed.

| Paragraph | Requirement (paraphrase) | Status | Where |
|---|---|---|---|
| 5.2.1.1 | Displays show the equipment and environment state clearly | meets | PFD block, Details panel (properties), alert area |
| 5.2.1.1.3 | Display items move no faster than 60°/s of visual angle (20°/s preferred) | fixed | camera moves (Top, Chase, Home, Fit) are time-based: the larger of the two angle changes sets the duration at a 60°/s peak (40°/s mean, smoothstep), never under 0.6 s, whatever the frame rate; the Chase follow turn is limited to 60°/s per frame (`animateTo`, `CAM_DEG_S`, `frame`, `ui/js/viewport.js`). The view cube, which made the largest jumps, is gone (owner's request). 20°/s is not used: a 180° turn would take 9 s |
| 5.2.1.1.4 a | Every view has a vertical or north reference | fixed | 3D: compass tape and the N/E axes; PLAN: "N ↑" and "north up"; MAP: a fixed "N ↑" mark (`.map-north`, `ui/js/map.js`), the map is always north up |
| 5.2.1.1.4 b, c | Object orientation shows front/back and motion | meets | vehicle model, trail and height line |
| 5.2.1.1.5 | Flash coding per 5.17.27 | meets | rows 5.7.3.5.1 to 5.7.3.5.1.2 |
| 5.2.1.1.6 | International conventions are followed | meets | heading tape, attitude indicator and roll scale follow aviation practice (rows 5.2.4.6.1, 5.2.4.7.2) |
| 5.2.2.6 | Light on dark in the dark; dark on light otherwise | meets | Dark ("Glass cockpit") and Light ("Sunlight") themes, System follows the OS (`ui/js/theme.js`, `ui/style.css`) |
| 5.2.2.10.3, 5.2.2.10.3.1, 5.2.2.10.3.2 | A standard sans-serif font; I/1, Z/2, O/0 told apart | meets | `--font: "Segoe UI", ... sans-serif`, values in a coding mono font (`ui/style.css`) |
| 5.2.2.10.4, 5.2.2.10.4.2 | Long text has headings; scrolling content has scroll markers | meets | panel heads and group heads; visible scroll bars |
| 5.2.2.10.4.1 | Hyphenate on small screens | n/a | OxiDeck targets 13 in and larger; text is short labels and notes |
| 5.2.2.14.1.1 | A 3-D view only where it helps | meets | the 3D view is for spatial judgment around home; the map and PLAN are 2-D |
| 5.2.2.14.1.2 | The primary 3-D presentation is egocentric | open (owner's call) | the default camera stays Free, an outside orbit (`let cam = "free"`, `ui/js/viewport.js`), by the owner's choice: an outside view is what the operator on the ground has; Chase (key 1) is the egocentric one |
| 5.2.2.14.1.4 | A control to move the horizon line | meets | Free camera: left drag tilts the view; Top and Chase presets |
| 5.2.2.14.1.7, 5.2.2.14.1.8.3 to 5.2.2.14.1.8.6 | Little clutter; correct occlusion; natural depth; grid lines as a depth cue | meets | depth-buffered perspective scene; Grid on by default, labeled "grid x m / 5x m" (`#gridscale`); the secondary panels (Details, Timeline) are closed by default |
| 5.2.4.1.1, 5.2.4.1.3 (AC 25-11B, from memory: altitude and speed as tapes with trend) | Use a scale where trend matters; circular scales for fast reading | fixed | a vertical-speed scale beside the attitude indicator: zero in the middle, climb up, 5 m/s full scale, a mark per 1 m/s, the pointer on the right of the scale and a bar from zero (`#vs-scale`, `vsScale`, `ui/js/app.js`); the digits stay. No altitude tape (optional) |
| 5.2.4.1.2, 5.2.4.1.5, 5.1.2.3.9 | Moving pointer on a fixed scale preferred; values increase clockwise, left to right or upwards | meets | roll: pointer turns against a fixed scale; heading tape: moving tape against a fixed index, larger values to the right; V/S: moving pointer, up is climb |
| 5.2.4.1.4 | Linear scales | meets | pitch ladder at 1.2 units per degree; V/S scale at 10 units per m/s |
| 5.2.4.2 | A representational display shows its scale | fixed | 3D: grid size text; PLAN: scale bar; MAP: a metric scale bar, bottom left (`L.control.scale`, `ui/js/map.js`; `.leaflet-control-scale-line` in the theme's text and overlay colours) |
| 5.2.4.3 | The scale can be adjusted | meets | zoom in the 3D view, the map and PLAN |
| 5.2.4.5 | Composite displays (artificial horizon) follow the scale and motion rules | meets | `#horizon` |
| 5.2.4.6.1 | Graduations in steps of 1, 2 or 5 (or ×10) | meets (convention) | ticks every 10°; heading labels every 30° and the 45° roll mark follow the aviation instruments (5.2.1.1.6); V/S marks every 1 m/s |
| 5.2.4.6.2 to 5.2.4.6.5 | At most three mark sizes; at most four minor marks between numbers without an intermediate mark | meets | compass: two sizes, two minor marks between labels; roll: two sizes; V/S: two sizes, four minor marks between 0 and 5 |
| 5.2.4.7.1, 5.2.4.7.3 | Fixed-scale numerals upright; whole numbers at major marks | meets | compass labels upright, 000 to 330 and N/E/S/W; V/S 5, 0, 5 |
| 5.2.4.7.2 | Numerals on a software rotating scale stay upright | meets (convention) | the pitch ladder numbers turn with the horizon, as on aircraft attitude indicators |
| 5.2.4.7.4 | Scales start at zero unless that is wrong for the function | n/a | no zero-based gauge on screen; heading and attitude are circular, V/S is centred on zero |
| 5.2.4.6.6, 5.2.4.8 | Mark and pointer dimensions, pointer placement and colour | n/a | physical dial geometry; the on-screen marks are vector strokes sized with the instrument |

## Not reviewed yet (open)

The review stopped before reaching these sections. They are open until a
later PR fills in their rows:

- 5.1.3: undo of field edits, and the greyed-not-hidden choice (rows above);
  the device paragraphs (keyboards, mice, joysticks, 5.1.3.2 to 5.1.3.10)
  are the computer's, not OxiDeck's.
- 5.2: colour coding rules in full; the monitor and room paragraphs listed
  as skipped above the 5.2 table are not the UI's.
- 5.1.2.1.6.4 and the display latency: to be measured (rows above).
- 5.4.7.1: every label at the preferred 5.8 mrad (row above).
- 5.12: mission-end alert (table XXXV) and the MIL-STD-2525 / 1787
  symbology (5.12.4.6), see the rows above; video is not part of OxiDeck yet.

## Not applicable

Ground vehicles (5.6), maintainability (5.9), workstation and physical
environment (5.10, 5.11), weapons (5.13), valves (5.14), habitability (5.15)
and anthropometry (5.8) concern hardware and spaces, not this UI.

## Not verified

The changes were checked in a browser with the stubbed bridge (`docs/howto.md`),
in both themes. They were not tried in the Tauri app, on a tablet, with sound
on real speakers, or against a live vehicle.

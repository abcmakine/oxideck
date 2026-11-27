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
- **fixed**: changed by one of the review PRs (#36, the one that added the section, the SETUP card Save PR, and the one that gave Board alignment and Video / OSD the same Save).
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

### 5.12 Remote and automated systems

| Paragraph | Requirement (paraphrase) | Status | Where |
|---|---|---|---|
| 5.12.4.1 | One central place shows vehicle status and alerts | meets | the header alert area plus the primary flight data block and the status bar |
| 5.12.4.2 (table XXXV) loss of link | Losing the link raises an alert | meets | "LINK LOST mm:ss": a warning when the vehicle was last seen armed, a caution otherwise (`ui/js/app.js` `alerts`) |
| 5.12.4.2 (table XXXV) power | The power source nearing a critical level raises an alert | meets | per-cell caution and warning against BAT_WARN_V / BAT_CRIT_V |
| 5.12.4.2 (table XXXV) waypoints | The vehicle having flown all waypoints, or not knowing where to go, raises an alert | open | the frame carries no mission progress (MISSION_CURRENT / MISSION_ITEM_REACHED are not read yet) |
| 5.12.4.2 (table XXXV) range, altitude | Approaching maximum range or altitude limits raises an alert | meets | SETTINGS → Limits (row above) |
| 5.12.4.3 (table XXXVI) | Latency is kept below what the operator notices, or is made known | fixed | the status bar shows the last command's answer time ("Answer: 180 ms", amber over 1 s, "none (timeout)"), beside the frame rate in Hz (`#sb-answer`). The display latency itself is not measured |
| 5.12.4.7 (table XXXVII) | Altitude, distance, heading, attitude, position and speed are shown | meets | the properties panel (attitude, position from home, velocity), the PFD block and the compass |
| 5.12.3.4.15.1 | Missing, old or unreliable data is marked as such | meets | "not reported" values, greyed instruments and the "No live link" note when the link is down |
| 5.12.3.4.12.1 | The current mode is always shown | meets | mode in the PFD block, status bar and the lit mode button |
| 5.12.3.4.12.7 | A potentially unsafe mode cannot be selected by accident | fixed | Stabilize chosen while the vehicle is (or was last seen) armed asks first, with the vehicle state (`ui/js/app.js`, mode buttons) |
| 5.12.3.2.10.3, 5.12.3.4.14.6 | The operator can override or stop the automation | meets | Land, Return and the held Stop motors button, available whenever the vehicle was last seen armed |
| 5.12.3.4.13.4 | Quiet automation still shows it is working | meets | the frame rate (Hz) and the link dot in the status bar |
| 5.12.3.4.15.7 | Changes to critical information can be reviewed | meets | the event log and the alert list with times; replay of the GCS log |
| 5.12.4.6 | Map symbols follow MIL-STD-2525; flight symbols MIL-STD-1787 | open | not reviewed against those standards (they are separate documents) |
| 5.12.1, 5.12.2.4 to 5.12.2.6, 5.12.5, 5.12.6 | Virtual environments, manipulators, viewing and lighting of remote work areas, telepresence, telemedicine | n/a | not part of a ground station for a flying vehicle |

### 5.7.19 Software safety

| Paragraph | Requirement (paraphrase) | Status | Where |
|---|---|---|---|
| 5.7.19.2.1 | One action cancels and brings the system to a safe state | meets | Land and Return are one press each; Stop motors is one held press (0.6 s) |
| 5.7.19.3.1, 5.7.19.3.2 | A hazardous function needs two or more distinct actions | meets | Arm, Take off and Force disarm open a confirmation dialog (Enter never confirms); Stop motors is held; the two restarts into a loader ask first |
| 5.7.19.5.1, 5.7.19.5.3 | An action is confirmed as accepted; anything taking 2 s or more shows progress | meets | "sent, waiting" on the button and in a message until the vehicle answers (row 5.12.4.4 above); parameter loading shows a count |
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
| 5.4.1.7.1.1, 5.4.1.7.2 | Group labels are about 25 % larger than the labels of the controls in them | fixed | ribbon group labels (CONNECTION, MOTORS, MODE ...) at 20 px over the 16 px button labels (`.rlabel` in `ui/style.css`); they were the same size |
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
| 5.1.3.12.2.4 to 5.1.3.12.2.6 | Menus look the same, are always at hand and are in a logical order | meets | one ribbon per tab, same layout; tabs always visible; FLY ordered connection, motors, actions, mode, view |
| 5.1.3.12.2.14 | Hierarchical menus allow a step back to the level above | meets | SETUP and SETTINGS pages are one level, reached from a side list that stays visible |
| Undo of field edits | (5.1.3.11.1.10, general) | open | plan field edits and settings have no undo; parameters have "Discard" before Write, SETUP cards "Revert" before Save |
| 5.1.3.11.1.1 | Data entry is paced by the user, not the system | fixed | every SETUP card that edits vehicle parameters stages each edit; nothing goes to the vehicle until the card's Save (`ui/js/vehicle.js` `stage`, `saveCard`; Board alignment `ui/js/boardalign.js` `stage`, `save`; Video / OSD `ui/js/osd.js` `stage`, `save`, where a drag, nudge, checkbox or selector no longer writes at once) |
| 5.1.3.11.1.2 | The system tells the user whether an entry was accepted or rejected | fixed | after a card's Save each parameter shows "confirmed by the vehicle", "refused by the vehicle: it keeps x", "no answer" or "not sent", from the vehicle's `PARAM_VALUE` echo (`settleLive`, `mark`; Board alignment `setAndCheck`; Video / OSD `settle`, per element: "it keeps column c, row r"; the markup is `OxiCardSave.markHtml`, `ui/js/cardsave.js`) |
| 5.1.3.11.1.4 | Data entry needs an explicit completion action | fixed | SETUP cards: Save (n) / Save and reboot (n) / Save and restart (n) (Board alignment, which stores only when every value is confirmed and then offers the restart); Video / OSD: Save (n), then Store and restart; the Parameters page already had Save |
| 5.1.3.11.1.5 | Entries are checked for format and legal range | fixed | a staged value out of range or not a number blocks the card's Save, the reason under the field (`cardErrors`, `OxiCardSave.rangeError` from `ui/js/parammeta.js`, which now also holds the OSD table's ranges); Board alignment also asks the back end's `board_mounting_check` before writing |
| 5.1.3.11.1.9 | Cancelling needs an explicit action | fixed | Revert on each SETUP card (Board alignment and Video / OSD included); Discard in the leave dialog |
| 5.1.3.11.4.5 | A key with no function now is greyed out | fixed | a card's Save and Revert are disabled with nothing pending (`OxiCardSave.barHtml`); Board alignment's Save also while armed or before its parameters are reported, with the reason beside it |
| 5.1.3.1.16 | Colour coding is redundant to another code | fixed | a changed field carries the word "changed", results a check or cross mark and words (`.pchg`, `.pres` in `ui/style.css`); a staged OSD element is also outlined on the grid and tagged in the list |
| 5.16.4.2 a | Before an exit, pending transactions are checked and a probable data loss is announced | fixed | leaving a SETUP section or the SETUP tab with staged edits asks Stay / Discard / Save, listing each change (`leaveOk`, `OxiDialog.choose`); Board alignment and Video / OSD answer through `OxiCardSave.register` |

## Not reviewed yet (open)

The review stopped before reaching these sections. They are open until a
later PR fills in their rows:

- 5.1.2 control/display integration (beyond the command feedback above).
- 5.1.3: undo of field edits, and the greyed-not-hidden choice (rows above);
  the device paragraphs (keyboards, mice, joysticks, 5.1.3.2 to 5.1.3.10)
  are the computer's, not OxiDeck's.
- 5.2.1 and the rest of 5.2.2: display layout, colour coding rules in full,
  flicker, scales (5.2.4).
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

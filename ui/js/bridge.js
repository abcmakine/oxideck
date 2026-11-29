// SPDX-License-Identifier: GPL-3.0-or-later
// Data bridge: inside Tauri it uses the back end's events and commands;
// opened as a plain web page it has no data source (MAVLink needs the app).
// The rest of the UI only sees this interface.
//
// Commands the vehicle answers with COMMAND_ACK (arm, disarm, force
// disarm, mode, motor test, save, bootloader reboot) resolve only when the
// answer arrives: null when the vehicle ACCEPTED, else a reason ("denied
// by the vehicle", "no answer from the vehicle", ...). Writing the bytes
// is not success.
"use strict";

window.OxiBridge = (function () {
  const tauri = window.__TAURI__;
  const hasTauri = !!(tauri && tauri.core && tauri.event);

  let onFrame = () => {}, onEvents = () => {}, onStatus = () => {}, onTraffic = () => {};

  // Command tickets waiting for the vehicle's answer, and answers that
  // arrived before their ticket was known (the pump can be faster than the
  // invoke round trip).
  const waiting = new Map();   // id -> resolve(result)
  const early = new Map();     // id -> result
  // The back end gives up after 1.5 s; this only covers a source change
  // that drops the ticket.
  const ANSWER_WAIT_MS = 4000;
  // Save and bootloader reboot: after ACCEPTED the board may answer once
  // more (DENIED about 50 ms later, when it armed in between and did not
  // reset). The back end hands that answer out under the same ticket.
  const SECOND_ANSWER_MS = 400;
  const WHY = {
    TemporarilyRejected: "temporarily rejected by the vehicle",
    Denied: "denied by the vehicle",
    Unsupported: "not supported by the vehicle",
    Failed: "the vehicle failed to do it",
    Cancelled: "cancelled by the vehicle",
    NoAnswer: "no answer from the vehicle",
  };
  function onResults(list) {
    for (const r of list || []) {
      const w = waiting.get(r.id);
      if (w) { waiting.delete(r.id); w(r); } else {
        early.set(r.id, r);
        if (early.size > 64) early.delete(early.keys().next().value);
      }
    }
  }
  const verdict = (r) => (r.outcome === "Accepted" ? null : WHY[r.outcome] || String(r.outcome));
  // The vehicle's own reason for a refusal (MIL-STD-1472H 5.1.2.1.6.11,
  // 5.1.2.1.7.8): PX4, ArduPilot and Oxipilot send it as a STATUSTEXT of
  // severity warning or worse (MAV_SEVERITY 0..4) next to the
  // COMMAND_ACK. The recent ones are kept with the time they came.
  const REASON_WINDOW_MS = 1000;
  const REASON_WAIT_MS = 250; // a STATUSTEXT may follow the ACK
  const REFUSALS = ["Denied", "TemporarilyRejected", "Failed"];
  const recentWarnings = []; // { at, text }
  const refusedAt = new Map(); // verdict -> time of the last such answer
  function noteStatus(list) {
    const now = performance.now();
    for (const s of list || []) if (s && s.severity <= 4 && s.text) recentWarnings.push({ at: now, text: String(s.text) });
    while (recentWarnings.length && now - recentWarnings[0].at > 10000) recentWarnings.shift();
  }
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  // The next answer for ticket `id`, or `fallback` after `ms`.
  function answer(id, ms, fallback) {
    if (early.has(id)) { const r = early.get(id); early.delete(id); return Promise.resolve(r); }
    return new Promise((resolve) => {
      const t = setTimeout(() => { waiting.delete(id); resolve(fallback); }, ms);
      waiting.set(id, (r) => { clearTimeout(t); resolve(r); });
    });
  }
  // Invokes a ticketed command; resolves with null only on ACCEPTED. With
  // `second`, an ACCEPTED is held for SECOND_ANSWER_MS in case a refusal
  // follows under the same ticket.
  async function tracked(name, args, second) {
    let id;
    try { id = await tauri.core.invoke(name, args); } catch (e) { return String(e); }
    if (id == null) return null;
    const r = await answer(id, ANSWER_WAIT_MS, { outcome: "NoAnswer" });
    if (REFUSALS.includes(r.outcome)) {
      refusedAt.set(verdict(r), performance.now());
      await sleep(REASON_WAIT_MS);
    }
    if (!second || r.outcome !== "Accepted") return verdict(r);
    const again = await answer(id, SECOND_ANSWER_MS, null);
    return again ? verdict(again) : null;
  }

  // A command the back end answers itself: null, or the reason.
  async function untracked(name, args) {
    if (!hasTauri) return "Needs the OxiDeck app and MAVLink";
    try { await tauri.core.invoke(name, args); return null; } catch (e) { return String(e); }
  }

  return {
    kind: hasTauri ? "tauri" : "browser",
    // The reason a command resolves with when the vehicle DENIED it, and
    // when no answer came in time.
    denied: WHY.Denied,
    noAnswer: WHY.NoAnswer,
    // Whether a command's result text is the vehicle's answer (logged by the
    // back end) rather than a refusal made before sending.
    isVehicleAnswer: (t) => Object.values(WHY).includes(t),
    // For a refusal by the vehicle (`err` from a command): the vehicle's
    // last warning STATUSTEXT within 1 s of its answer, or a next step when
    // it gave none. "" for anything else (accepted, no answer, a refusal
    // made before sending).
    refusalReason(err) {
      const at = refusedAt.get(err);
      if (at === undefined) return "";
      const near = recentWarnings.filter((w) => Math.abs(w.at - at) <= REASON_WINDOW_MS);
      return near.length ? "the vehicle says: " + near[near.length - 1].text
        : "the vehicle gave no reason; see the event log and the pre-flight checklist (SETUP → Overview)";
    },

    // statusCb gets every STATUSTEXT in order ([{time_us, severity, text}]);
    // the frame's status_text is only the latest.
    async init(frameCb, eventsCb, statusCb) {
      onFrame = frameCb; onEvents = eventsCb; onStatus = statusCb || onStatus;
      if (hasTauri) {
        await tauri.event.listen("telemetry", (e) => onFrame(e.payload));
        await tauri.event.listen("gcs-events", (e) => onEvents(e.payload));
        await tauri.event.listen("status-text", (e) => { noteStatus(e.payload); onStatus(e.payload); });
        await tauri.event.listen("command-result", (e) => onResults(e.payload));
        await tauri.event.listen("traffic", (e) => onTraffic(e.payload));
        // The back end hands back the events logged since it started.
        const backlog = await tauri.core.invoke("event_backlog");
        if (backlog && backlog.length) onEvents(backlog);
      } else {
        onEvents([{ time_us: 0, kind: "Link", text: "Opened in a browser: no data source. Run the OxiDeck app to connect over MAVLink." }]);
      }
    },

    // Command: {kind: "arm"} | {kind: "disarm"} | {kind: "force_disarm"}
    // | {kind: "reboot_oxiboot"} | {kind: "reboot_rom_loader"}
    // | {kind: "mode", mode: "AltHold"}
    // | {kind: "takeoff", heightM: 2.5} | {kind: "land"}. null when the
    // vehicle accepted it, else the reason.
    async command(cmd) {
      if (!hasTauri) return "Not connected (browser page)";
      if (cmd.kind === "mode") return tracked("set_mode", { mode: cmd.mode });
      if (cmd.kind === "takeoff") return tracked("takeoff", { heightM: cmd.heightM });
      return tracked(cmd.kind, undefined, cmd.kind === "reboot_oxiboot" || cmd.kind === "reboot_rom_loader");
    },
    // Emergency stop: disarms even in the air (the caller asks first).
    async forceDisarm() {
      if (!hasTauri) return "Not connected (browser page)";
      return tracked("force_disarm");
    },

    // Parameters: ask the vehicle for the list, read what has arrived, change one.
    // Errors come back as text; the browser page has no parameters.
    async requestParams() {
      if (!hasTauri) return "No parameters in the browser page (needs the OxiDeck app and MAVLink)";
      try { await tauri.core.invoke("request_params"); return null; } catch (e) { return String(e); }
    },
    async params() {
      if (!hasTauri) return [];
      try { return await tauri.core.invoke("params"); } catch (e) { return []; }
    },
    async serialPorts() {
      if (!hasTauri) return [];
      try { return await tauri.core.invoke("serial_ports"); } catch (e) { return []; }
    },
    async saveParams() {
      if (!hasTauri) return "No vehicle in the browser page";
      return tracked("save_params", undefined, true);
    },
    // Plain restart (param1 1): what the vehicle reads at boot applies.
    async reboot() {
      if (!hasTauri) return "No vehicle in the browser page";
      return tracked("reboot", undefined, true);
    },
    // Board alignment (src-tauri/src/board_align.rs, align_session.rs).
    // boardMountingCheck resolves with { value: {rot, roll_deg, pitch_deg,
    // yaw_deg} } or { error }; the align* steps with null or the reason;
    // alignStatus with the tool's state (null in the browser page).
    async boardMountingCheck(rot, roll, pitch, yaw) {
      if (!hasTauri) return { error: "Needs the OxiDeck app" };
      try { return { value: await tauri.core.invoke("board_mounting_check", { rot, roll, pitch, yaw }) }; }
      catch (e) { return { error: String(e) }; }
    },
    async alignStart() { return untracked("align_start"); },
    async alignPose2() { return untracked("align_pose2"); },
    async alignLevelOnly() { return untracked("align_level_only"); },
    async alignCancel() { return untracked("align_cancel"); },
    async alignStatus() {
      if (!hasTauri) return null;
      try { return await tauri.core.invoke("align_status"); } catch (e) { return null; }
    },
    async calibrateAccel() {
      if (!hasTauri) return "Calibration needs the OxiDeck app and MAVLink";
      return tracked("calibrate_accel");
    },
    async calibrateGyro() {
      if (!hasTauri) return "Gyro calibration needs the OxiDeck app and MAVLink";
      return tracked("calibrate_gyro");
    },
    async motorTest(output, percent, timeoutS) {
      if (!hasTauri) return "Motor test needs the OxiDeck app and MAVLink";
      return tracked("motor_test", { output, percent, timeoutS });
    },
    // Actuator metadata (Oxipilot ADR-0048): the vehicle's last
    // COMPONENT_METADATA answer ({ file_crc, uri, time_boot_ms } or null),
    // and asking for it (MAV_CMD_REQUEST_MESSAGE 397; null when accepted).
    // Which board the vehicle is and what it runs (AUTOPILOT_VERSION and
    // its version line; null without a vehicle source).
    async boardIdentity() {
      if (!hasTauri) return null;
      try { return await tauri.core.invoke("board_identity"); } catch (e) { return null; }
    },
    async componentMetadata() {
      if (!hasTauri) return null;
      try { return await tauri.core.invoke("component_metadata"); } catch (e) { return null; }
    },
    async requestComponentMetadata() {
      if (!hasTauri) return "Needs the OxiDeck app and MAVLink";
      return tracked("request_component_metadata");
    },
    async setParam(name, value) {
      if (!hasTauri) return "No parameters in the browser page";
      try { await tauri.core.invoke("set_param", { name, value }); return null; } catch (e) { return String(e); }
    },

    // OSD settings (MAVLink component 157, Oxipilot ADR-0027). osdLayout()
    // is the decoded table (null in the browser page); osdRequest() asks
    // the vehicle for it (again). osdPlace() moves one element (the back
    // end clamps it onto the screen) and resolves with { value } sent or
    // { error }; osdSet() writes a setting as is. The vehicle's PARAM_VALUE
    // answer shows up in the next osdLayout().
    async osdLayout() {
      if (!hasTauri) return null;
      try { return await tauri.core.invoke("osd_layout"); } catch (e) { return null; }
    },
    async osdRequest() {
      if (!hasTauri) return "The OSD page needs the OxiDeck app and MAVLink";
      try { await tauri.core.invoke("osd_request"); return null; } catch (e) { return String(e); }
    },
    async osdPlace(name, col, row, shown) {
      if (!hasTauri) return { error: "The OSD page needs the OxiDeck app and MAVLink" };
      try { return { value: await tauri.core.invoke("osd_place", { name, col, row, shown }) }; }
      catch (e) { return { error: String(e) }; }
    },
    async osdSet(name, value) {
      if (!hasTauri) return "The OSD page needs the OxiDeck app and MAVLink";
      try { await tauri.core.invoke("osd_set", { name, value }); return null; } catch (e) { return String(e); }
    },

    // SETUP -> Firmware update (src-tauri flash.rs, fwimage.rs).
    // firmwareOpen(): the native dialog, then the file's header
    // ({path, image, error}); null when the dialog was closed or in the browser.
    async firmwareOpen(path) {
      if (!hasTauri) return null;
      try { return await tauri.core.invoke("firmware_open", { path: path || null }); } catch (e) { return { path: "", image: null, error: String(e) }; }
    },
    // Starts the flash; the refusal text, or "" when it started.
    async firmwareFlash() {
      if (!hasTauri) return "needs the OxiDeck app";
      try { await tauri.core.invoke("firmware_flash"); return ""; } catch (e) { return String(e); }
    },
    async firmwareStatus() {
      if (!hasTauri) return null;
      try { return await tauri.core.invoke("firmware_status"); } catch (e) { return null; }
    },
    // Every USB device the back end sees (for the bench).
    async firmwareUsbList() {
      if (!hasTauri) return ["needs the OxiDeck app"];
      try { return await tauri.core.invoke("firmware_usb_list"); } catch (e) { return [String(e)]; }
    },
    async firmwareCancel() {
      if (!hasTauri) return;
      try { await tauri.core.invoke("firmware_cancel"); } catch (e) { /* nothing running */ }
    },

    // Pre-flight checklist ({state, ready, items: [{id, label, state,
    // reason, source}]}); null in the browser page (no data source).
    async preflight() {
      if (!hasTauri) return null;
      try { return await tauri.core.invoke("preflight"); } catch (e) { return null; }
    },

    // Vehicle flight logs (MAVLink LOG_*). Each resolves with null when
    // started, else the reason; progress comes from logStatus().
    async logList() {
      if (!hasTauri) return "Vehicle logs need the OxiDeck app and MAVLink";
      try { await tauri.core.invoke("log_list"); return null; } catch (e) { return String(e); }
    },
    // Opens the "Save as" dialog, then downloads; resolves with "" when the
    // user closed the dialog.
    async logDownload(entry) {
      if (!hasTauri) return "Vehicle logs need the OxiDeck app and MAVLink";
      try {
        const started = await tauri.core.invoke("log_download", { id: entry.id, size: entry.size, timeUtc: entry.time_utc });
        return started ? null : "";
      } catch (e) { return String(e); }
    },
    async logCancel() {
      if (!hasTauri) return null;
      try { await tauri.core.invoke("log_cancel"); return null; } catch (e) { return String(e); }
    },
    async logStatus() {
      if (!hasTauri) return null;
      try { return await tauri.core.invoke("log_status"); } catch (e) { return null; }
    },
    async logReveal() {
      if (!hasTauri) return "Needs the OxiDeck app";
      try { await tauri.core.invoke("log_reveal"); return null; } catch (e) { return String(e); }
    },

    // LOG tab: an .oxl flight log decoded in the back end. Open and
    // openSaved resolve with { summary } (null summary: the dialog was
    // closed) or { error } (not a log, an unknown schema, ...). window()
    // gets series reduced to `buckets` columns; at() the values under the
    // cursor. Outside the app there is no decoder.
    async flightLogOpen() {
      if (!hasTauri) return { error: "The log viewer needs the OxiDeck app (the decoder runs in its back end)" };
      try { return { summary: await tauri.core.invoke("flight_log_open") }; } catch (e) { return { error: String(e) }; }
    },
    async flightLogOpenSaved() {
      if (!hasTauri) return { error: "The log viewer needs the OxiDeck app" };
      try { return { summary: await tauri.core.invoke("flight_log_open_downloaded") }; } catch (e) { return { error: String(e) }; }
    },
    async flightLogSummary() {
      if (!hasTauri) return null;
      try { return await tauri.core.invoke("flight_log_summary"); } catch (e) { return null; }
    },
    async flightLogWindow(ids, t0, t1, buckets) {
      if (!hasTauri) return null;
      try { return await tauri.core.invoke("flight_log_window", { ids, t0, t1, buckets }); } catch (e) { return null; }
    },
    async flightLogAt(ids, t) {
      if (!hasTauri) return null;
      try { return await tauri.core.invoke("flight_log_at", { ids, t }); } catch (e) { return null; }
    },
    async flightLogClose() {
      if (!hasTauri) return;
      try { await tauri.core.invoke("flight_log_close"); } catch (e) { /* nothing open */ }
    },

    // The link in use, {kind: "none" | "mavlink" | "serial" | "ble", target},
    // however it was opened (by hand or by OXIDECK_SOURCE); null outside the app.
    async linkInfo() {
      if (!hasTauri) return null;
      try { return await tauri.core.invoke("link_info"); } catch (e) { return null; }
    },

    // Bluetooth LE: devices advertising nearby that match a device profile
    // ([{id, name, rssi, profile, choice}]: profile is the display name,
    // choice is what selectSource takes); listens about 2.5 s, connects
    // nothing.
    async bleScan() {
      if (!hasTauri) return { error: "Bluetooth needs the OxiDeck app", devices: [] };
      try { return { error: null, devices: await tauri.core.invoke("ble_scan") }; }
      catch (e) { return { error: String(e), devices: [] }; }
    },

    // FLY view. flyStatus() is what the fly view shows besides the frame
    // (Bluetooth LE link quality, TKO_ALT_MAX, Stop motors running; null
    // without a MAVLink source). stopMotors() is the forced disarm the back
    // end repeats until the vehicle reports disarmed (at most 2 s): null
    // when sent, else the reason.
    async flyStatus() {
      if (!hasTauri) return null;
      try { return await tauri.core.invoke("fly_status"); } catch (e) { return null; }
    },
    // Air traffic (traffic.rs): cb gets each `traffic` event (a snapshot
    // with entries, or null without a source). Thresholds: trafficSettings
    // resolves with them (null outside the app), setTrafficSettings with
    // null or the reason they were refused.
    onTraffic(cb) { onTraffic = cb; },
    async trafficSettings() {
      if (!hasTauri) return null;
      try { return await tauri.core.invoke("traffic_settings"); } catch (e) { return null; }
    },
    async setTrafficSettings(settings) {
      if (!hasTauri) return "Traffic settings need the OxiDeck app";
      try { await tauri.core.invoke("traffic_set_settings", { settings }); return null; } catch (e) { return String(e); }
    },
    async stopMotors() {
      if (!hasTauri) return "Stop motors needs the OxiDeck app";
      try { await tauri.core.invoke("stop_motors"); return null; } catch (e) { return String(e); }
    },

    // Map (map_service.rs). tileUrl(id) is the Leaflet URL template of a
    // provider's tiles on the back end's `tile:` protocol (null outside the
    // app: the page never fetches tiles from a server itself). mapCall
    // invokes a map_* command: {value} or {error}.
    tileUrl(id) {
      if (!hasTauri || !tauri.core.convertFileSrc) return null;
      return tauri.core.convertFileSrc("", "tile") + encodeURIComponent(id) + "/{z}/{x}/{y}";
    },
    async mapCall(name, args) {
      if (!hasTauri) return { error: "the map needs the OxiDeck app" };
      try { return { value: await tauri.core.invoke("map_" + name, args || {}) }; }
      catch (e) { return { error: String(e) }; }
    },

    // Source: "mavlink" (UDP) | "serial" (USB / serial) | "ble" (Bluetooth,
    // addr = the choice of a device from bleScan). Needs the app.
    async selectSource(kind, addr) {
      if (!hasTauri) return "The browser page cannot open MAVLink connections; run the OxiDeck app";
      try { await tauri.core.invoke("select_source", { kind, addr }); return null; }
      catch (e) { return String(e); }
    },
  };
})();

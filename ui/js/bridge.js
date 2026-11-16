// SPDX-License-Identifier: GPL-3.0-or-later
// Data bridge: inside Tauri it uses the back end's events and commands;
// opened as a plain web page it has no data source (MAVLink needs the app).
// The rest of the UI only sees this interface.
//
// Commands the vehicle answers with COMMAND_ACK (arm, disarm, mode, motor
// test, save, bootloader reboot) resolve only when the answer arrives:
// null when the vehicle ACCEPTED, else a reason ("denied by the vehicle",
// "no answer from the vehicle", ...). Writing the bytes is not success.
"use strict";

window.OxiBridge = (function () {
  const tauri = window.__TAURI__;
  const hasTauri = !!(tauri && tauri.core && tauri.event);

  let onFrame = () => {}, onEvents = () => {};

  // Command tickets waiting for the vehicle's answer, and answers that
  // arrived before their ticket was known (the pump can be faster than the
  // invoke round trip).
  const waiting = new Map();   // id -> resolve(result)
  const early = new Map();     // id -> result
  // The back end gives up after 1.5 s; this only covers a source change
  // that drops the ticket.
  const ANSWER_WAIT_MS = 4000;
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
  // Invokes a ticketed command; resolves with null only on ACCEPTED.
  async function tracked(name, args) {
    let id;
    try { id = await tauri.core.invoke(name, args); } catch (e) { return String(e); }
    if (id == null) return null;
    if (early.has(id)) { const r = early.get(id); early.delete(id); return verdict(r); }
    return new Promise((resolve) => {
      const t = setTimeout(() => { waiting.delete(id); resolve(WHY.NoAnswer); }, ANSWER_WAIT_MS);
      waiting.set(id, (r) => { clearTimeout(t); resolve(verdict(r)); });
    });
  }

  return {
    kind: hasTauri ? "tauri" : "browser",

    async init(frameCb, eventsCb) {
      onFrame = frameCb; onEvents = eventsCb;
      if (hasTauri) {
        await tauri.event.listen("telemetry", (e) => onFrame(e.payload));
        await tauri.event.listen("gcs-events", (e) => onEvents(e.payload));
        await tauri.event.listen("command-result", (e) => onResults(e.payload));
        // The back end hands back the events logged since it started.
        const backlog = await tauri.core.invoke("event_backlog");
        if (backlog && backlog.length) onEvents(backlog);
      } else {
        onEvents([{ time_us: 0, kind: "Link", text: "Opened in a browser: no data source. Run the OxiDeck app to connect over MAVLink." }]);
      }
    },

    // Command: {kind: "arm"} | {kind: "disarm"} | {kind: "reboot_bootloader"}
    // | {kind: "mode", mode: "Land"}. null when the vehicle accepted it,
    // else the reason.
    async command(cmd) {
      if (!hasTauri) return "Not connected (browser page)";
      if (cmd.kind === "mode") return tracked("set_mode", { mode: cmd.mode });
      return tracked(cmd.kind);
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
      return tracked("save_params");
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
    async setParam(name, value) {
      if (!hasTauri) return "No parameters in the browser page";
      try { await tauri.core.invoke("set_param", { name, value }); return null; } catch (e) { return String(e); }
    },

    // Source: "mavlink" (UDP) | "serial" (USB / serial). Needs the app.
    async selectSource(kind, addr) {
      if (!hasTauri) return "The browser page cannot open MAVLink connections; run the OxiDeck app";
      try { await tauri.core.invoke("select_source", { kind, addr }); return null; }
      catch (e) { return String(e); }
    },
  };
})();

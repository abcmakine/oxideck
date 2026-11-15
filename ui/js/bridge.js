// SPDX-License-Identifier: GPL-3.0-or-later
// Veri köprüsü: Tauri içinde arka uç olaylarını/komutlarını kullanır,
// opened as a plain web page it has no data source (MAVLink needs the app).
// Uygulamanın geri kalanı yalnızca bu arayüzü görür.
"use strict";

window.OxiBridge = (function () {
  const tauri = window.__TAURI__;
  const hasTauri = !!(tauri && tauri.core && tauri.event);

  let onFrame = () => {}, onEvents = () => {};

  return {
    kind: hasTauri ? "tauri" : "browser",

    async init(frameCb, eventsCb) {
      onFrame = frameCb; onEvents = eventsCb;
      if (hasTauri) {
        await tauri.event.listen("telemetry", (e) => onFrame(e.payload));
        await tauri.event.listen("gcs-events", (e) => onEvents(e.payload));
        // Arka uç açılıştan beri biriken olayları geri verir.
        const backlog = await tauri.core.invoke("event_backlog");
        if (backlog && backlog.length) onEvents(backlog);
      } else {
        onEvents([{ time_us: 0, kind: "Link", text: "Opened in a browser: no data source. Run the OxiDeck app to connect over MAVLink." }]);
      }
    },

    // Komut: {kind: "arm"} | {kind: "disarm"} | {kind: "mode", mode: "Land"}.
    // Başarıda null, redde Türkçe gerekçe döner.
    async command(cmd) {
      if (hasTauri) {
        try {
          if (cmd.kind === "mode") await tauri.core.invoke("set_mode", { mode: cmd.mode });
          else await tauri.core.invoke(cmd.kind);
          return null;
        } catch (e) { return String(e); }
      }
      return "Not connected (browser page)";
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
      try { await tauri.core.invoke("save_params"); return null; } catch (e) { return String(e); }
    },
    async motorTest(output, percent, timeoutS) {
      if (!hasTauri) return "Motor test needs the OxiDeck app and MAVLink";
      try { await tauri.core.invoke("motor_test", { output, percent, timeoutS }); return null; } catch (e) { return String(e); }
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

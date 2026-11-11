// SPDX-License-Identifier: Apache-2.0
// Veri köprüsü: Tauri içinde arka uç olaylarını/komutlarını kullanır,
// tarayıcıda (window.__TAURI__ yok) JS demo üreticisine düşer.
// Uygulamanın geri kalanı yalnızca bu arayüzü görür.
"use strict";

window.OxiBridge = (function () {
  const tauri = window.__TAURI__;
  const hasTauri = !!(tauri && tauri.core && tauri.event);

  let onFrame = () => {}, onEvents = () => {};
  let demo = null, timer = null, last = 0;

  function startBrowserDemo() {
    demo = window.OxiDemo.create();
    last = performance.now();
    // ~30 Hz; arka uçtaki üreticiyle aynı hız.
    timer = setInterval(() => {
      const now = performance.now();
      const dt = (now - last) / 1000;
      last = now;
      const f = demo.step(dt);
      const ev = demo.drainEvents();
      onFrame(f);
      if (ev.length) onEvents(ev);
    }, 1000 / 30);
  }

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
        startBrowserDemo();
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
      return demo.command(cmd);
    },

    // Parameters: ask the vehicle for the list, read what has arrived, change one.
    // Errors come back as text; the browser demo has no parameters.
    async requestParams() {
      if (!hasTauri) return "The browser demo has no parameters (needs the Tauri app and MAVLink)";
      try { await tauri.core.invoke("request_params"); return null; } catch (e) { return String(e); }
    },
    async params() {
      if (!hasTauri) return [];
      try { return await tauri.core.invoke("params"); } catch (e) { return []; }
    },
    async setParam(name, value) {
      if (!hasTauri) return "The browser demo has no parameters";
      try { await tauri.core.invoke("set_param", { name, value }); return null; } catch (e) { return String(e); }
    },

    // Kaynak seçimi: "demo" | "mavlink". Tarayıcıda yalnızca demo vardır.
    async selectSource(kind, addr) {
      if (hasTauri) {
        try { await tauri.core.invoke("select_source", { kind, addr }); return null; }
        catch (e) { return String(e); }
      }
      if (kind !== "demo") return "Tarayıcı modunda yalnızca demo kaynağı var (MAVLink UDP için Tauri uygulaması gerekir)";
      clearInterval(timer);
      startBrowserDemo();
      return null;
    },
  };
})();

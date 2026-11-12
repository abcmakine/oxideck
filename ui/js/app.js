// SPDX-License-Identifier: Apache-2.0
// Arayüz yapıştırıcısı: köprüden gelen kareleri geçmiş tamponuna yazar,
// 3B görünümü, grafikleri, özellik panelini, olay günlüğünü ve durum
// çubuğunu günceller; şerit düğmelerini komutlara bağlar.
"use strict";

(function () {
  const $ = (id) => document.getElementById(id);
  const HISTORY_MAX = 30 * 60 * 10; // 10 dk @30 Hz
  const RAD2DEG = 57.29578;
  const MODE_LABEL = { Stabilize: "Stabilize", AltHold: "İrtifa tutma", PositionHold: "Konum tutma", Land: "İniş",
    ReturnToLaunch: "Return", Mission: "Mission" };
  const PHASE_LABEL = { Idle: "Yerde", Spool: "Motorlar dönüyor", Climb: "Kalkış", Hold: "Tutma",
    Descend: "Alçalma", Landed: "İndi", Unknown: "Bilinmiyor" };
  const LINK_LABEL = { Connected: "Bağlı", Waiting: "Veri bekleniyor", Disconnected: "Bağlantı yok" };

  const history = [];
  const events = [];
  let live = true, cursor = -1, selection = "vehicle";
  let rateCount = 0, rateHz = 0, lastFrame = null;

  const view = window.OxiViewport.create($("scene"), $("viewcube"));
  const charts = window.OxiCharts.create($("charts"));
  view.onFollowChange = (on) => $("btn-follow").classList.toggle("active", on);
  $("btn-follow").classList.add("active");

  // ---------- yardımcılar ----------
  const fmtTime = (us) => {
    const s = us / 1e6, m = Math.floor(s / 60);
    return String(m).padStart(2, "0") + ":" + (s - m * 60).toFixed(1).padStart(4, "0");
  };
  const deg = (r) => (r * RAD2DEG).toFixed(1) + "°";
  const hdg = (r) => { let d = r * RAD2DEG; d = ((d % 360) + 360) % 360; return d; };
  const num = (v, d, u) => v.toFixed(d) + (u ? " " + u : "");
  const shown = () => (live || cursor < 0 ? history[history.length - 1] : history[cursor]);

  // ---------- özellik paneli ----------
  function group(title, rows) {
    return '<div class="pgroup"><div class="pgroup-head">' + title + "</div>" +
      rows.map((r) => r.bar != null
        ? '<div class="bar"><i style="width:' + Math.max(0, Math.min(100, r.bar)) + "%;background:" + r.color + '"></i></div>'
        : '<div class="prow"><span>' + r[0] + "</span><b" + (r[2] ? ' class="' + r[2] + '"' : "") + ">" + r[1] + "</b></div>").join("") +
      "</div>";
  }

  function esc(t) {
    return String(t).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" }[c]));
  }

  // Connect button shows the link: grey = not connected, amber = port open
  // but no vehicle data, green = vehicle data flowing.
  function showLink(f) {
    const b = $("btn-connect");
    const state = f.source === "none" ? "none" : f.link;
    b.classList.toggle("link-ok", state === "Connected");
    b.classList.toggle("link-wait", state === "Waiting" || state === "Disconnected" && f.source !== "none");
    b.querySelector("span").textContent =
      state === "Connected" ? "Bağlı" : state === "none" ? "Bağlan" : "Veri bekleniyor";
    b.title = state === "Connected" ? "Vehicle data is flowing; click to reconnect"
      : state === "none" ? "Connect to the selected source" : "Port open, no vehicle data yet";
  }

  function alerts(f) {
    const a = [];
    if (f.source !== "none" && !f.logging) a.push('<div class="alert bad">GCS log not recording: arming is blocked</div>');
    if (f.vehicle_critical) a.push('<div class="alert bad">Vehicle CRITICAL' + (f.status_text ? ": " + esc(f.status_text) : "") + "</div>");
    if (!f.rc_ok) a.push('<div class="alert bad">RC sinyali yok — failsafe etkin</div>');
    if (f.battery_pct < 30) a.push('<div class="alert">Pil düşük: %' + f.battery_pct.toFixed(0) + "</div>");
    if (f.link !== "Connected") a.push('<div class="alert">' + LINK_LABEL[f.link] + "</div>");
    return a.length ? a.join("") : '<div class="pnote">Uyarı yok.</div>';
  }

  function renderProps(f) {
    const body = $("props-body");
    if (!f) { body.innerHTML = '<div class="pnote">Veri bekleniyor…</div>'; return; }
    const alt = -f.pos_ned_m[2], vs = -f.vel_ned_mps[2];
    const gs = Math.hypot(f.vel_ned_mps[0], f.vel_ned_mps[1]);
    const battColor = f.battery_pct < 30 ? "var(--bad)" : f.battery_pct < 50 ? "var(--warn)" : "var(--ok)";
    let html = "";
    const s = selection;
    if (s === "vehicle" || s.startsWith("mode:")) {
      html += group("DURUM", [
        ["Arm", f.armed ? "ARM" : "DISARM", f.armed ? "warn" : ""],
        ["Mod", MODE_LABEL[f.mode] || f.mode],
        ["Evre", PHASE_LABEL[f.phase] || f.phase],
        ["Kaynak", f.source],
        ["Vehicle message", f.status_text ? esc(f.status_text) : "—", f.vehicle_critical ? "warn" : ""],
      ]);
      html += group("YÖNELİM", [["Roll", deg(f.roll_rad)], ["Pitch", deg(f.pitch_rad)], ["Yaw (yön)", hdg(f.yaw_rad).toFixed(1) + "°"]]);
      html += group("KONUM (NED, evden)", [
        ["Kuzey", num(f.pos_ned_m[0], 2, "m")], ["Doğu", num(f.pos_ned_m[1], 2, "m")], ["İrtifa", num(alt, 2, "m")]]);
      html += group("HIZ", [["Yer hızı", num(gs, 2, "m/s")], ["Dikey", num(vs, 2, "m/s")]]);
      html += group("PİL", [["Gerilim", num(f.battery_v, 2, "V")], ["Kalan", "%" + f.battery_pct.toFixed(0)], { bar: f.battery_pct, color: battColor }]);
      html += group("UYARILAR", []) + alerts(f);
      if (s.startsWith("mode:")) {
        const m = s.slice(5);
        html = group("MOD: " + MODE_LABEL[m].toUpperCase(), [["Etkin", f.mode === m ? "evet" : "hayır", f.mode === m ? "good" : ""]]) +
          '<div class="pnote">Ağaçta moda çift tıklayın veya şeritten seçin.</div>' + html;
      }
    } else if (s === "imu") {
      html += group("IMU (türetilmiş)", [["Roll", deg(f.roll_rad)], ["Pitch", deg(f.pitch_rad)], ["Yaw", deg(f.yaw_rad)], ["Durum", "sağlıklı", "good"]]);
      html += '<div class="pnote">Ham ivme/jiroskop henüz telemetride yok (yalnızca yönelim kestirimi).</div>';
    } else if (s === "baro") {
      html += group("BARO", [["İrtifa", num(alt, 2, "m")], ["Dikey hız", num(vs, 2, "m/s")], ["Durum", "sağlıklı", "good"]]);
    } else if (s === "gnss") {
      html += group("GNSS", [["Uydu", String(f.gnss_sats), f.gnss_sats >= 8 ? "good" : "warn"], ["Kuzey", num(f.pos_ned_m[0], 2, "m")], ["Doğu", num(f.pos_ned_m[1], 2, "m")], ["Yer hızı", num(gs, 2, "m/s")]]);
    } else if (s === "mag") {
      html += group("MAG", [["Yön", hdg(f.yaw_rad).toFixed(1) + "°"], ["Durum", "sağlıklı", "good"]]);
    } else if (s === "params") {
      renderParams(body);
      return;
    } else if (s === "wp:home") {
      html += group("EV NOKTASI", [["Konum", "orijin (0, 0, 0)"], ["Araca uzaklık", num(Math.hypot(f.pos_ned_m[0], f.pos_ned_m[1], alt), 1, "m")]]);
    }
    body.innerHTML = html;
  }

  // ---------- parameters ----------
  // The list is re-rendered only when it changes and never while a value is
  // being edited, so typing is not interrupted by the 30 Hz telemetry.
  let paramList = [], paramKey = "", paramNote = "";

  function renderParams(body) {
    const editing = body.querySelector("input.pval:focus");
    const key = JSON.stringify(paramList) + paramNote;
    if (editing || (key === paramKey && body.querySelector(".params"))) return;
    paramKey = key;
    let html = '<div class="pgroup params"><div class="pgroup-head">PARAMETERS <button class="mini" id="btn-params">Refresh</button></div>';
    if (!paramList.length) {
      html += '<div class="pnote">No parameters yet. Connect over MAVLink and press Refresh.</div>';
    }
    for (const p of paramList) {
      html += '<div class="prow"><span title="index ' + p.index + '">' + p.name + "</span>" +
        '<input class="pval" data-name="' + p.name + '" value="' + Number(p.value).toPrecision(6).replace(/\.?0+$/, "") + '"></div>';
    }
    if (paramNote) html += '<div class="pnote">' + paramNote + "</div>";
    body.innerHTML = html + "</div>";
    $("btn-params").addEventListener("click", refreshParams);
    for (const inp of body.querySelectorAll("input.pval")) {
      inp.addEventListener("keydown", async (e) => {
        if (e.key !== "Enter") return;
        const v = Number(inp.value);
        if (!Number.isFinite(v)) { paramNote = inp.dataset.name + ": not a number"; inp.blur(); return; }
        const err = await window.OxiBridge.setParam(inp.dataset.name, v);
        paramNote = err ? err : inp.dataset.name + " sent; the vehicle answers with the value in effect";
        inp.blur();
      });
      inp.addEventListener("blur", () => { paramKey = ""; });
    }
  }

  async function refreshParams() {
    const err = await window.OxiBridge.requestParams();
    paramNote = err || "Requested";
    paramKey = "";
  }

  setInterval(async () => {
    if (selection !== "params") return;
    paramList = await window.OxiBridge.params();
  }, 500);

  // ---------- olay günlüğü ----------
  function addEvents(list) {
    const ul = $("events");
    const stick = ul.scrollTop + ul.clientHeight >= ul.scrollHeight - 4;
    for (const e of list) {
      events.push(e);
      const li = document.createElement("li");
      li.className = "k-" + e.kind;
      li.innerHTML = "<time>" + fmtTime(e.time_us) + "</time><i></i><span></span>";
      li.lastChild.textContent = e.text;
      li.title = "Bu ana git";
      li.addEventListener("click", () => seekTo(e.time_us));
      ul.appendChild(li);
    }
    while (ul.children.length > 500) ul.removeChild(ul.firstChild);
    $("ev-count").textContent = String(events.length);
    if (stick) ul.scrollTop = ul.scrollHeight;
  }

  // ---------- zaman çizelgesi ----------
  function setLive(on) {
    live = on;
    $("btn-live").classList.toggle("on", on);
    $("btn-play").textContent = on ? "❚❚" : "▶";
    $("replay-banner").hidden = on;
    if (on) cursor = -1;
  }
  function seekTo(us) {
    if (!history.length) return;
    let lo = 0, hi = history.length - 1;
    while (lo < hi) { const m = (lo + hi) >> 1; if (history[m].time_us < us) lo = m + 1; else hi = m; }
    cursor = lo;
    setLive(false);
    $("scrub").value = String(cursor);
    redraw();
  }
  $("scrub").addEventListener("input", (e) => {
    cursor = Number(e.target.value);
    setLive(cursor >= history.length - 1);
    redraw();
  });
  $("btn-live").addEventListener("click", () => setLive(true));
  $("btn-live-link").addEventListener("click", (e) => { e.preventDefault(); setLive(true); });
  $("btn-play").addEventListener("click", () => {
    if (live) { cursor = history.length - 1; setLive(false); } else setLive(true);
  });

  // ---------- çizim ----------
  function redraw() {
    const f = shown();
    if (!f) return;
    view.update(f, live);
    const alt = -f.pos_ned_m[2];
    $("hud-alt").textContent = alt.toFixed(1);
    $("hud-vs").textContent = (-f.vel_ned_mps[2]).toFixed(1);
    $("hud-hdg").textContent = String(Math.round(hdg(f.yaw_rad))).padStart(3, "0");
    renderProps(f);
    $("scrub-time").textContent = fmtTime(f.time_us);
    // ağaç ve şerit
    $("tree-vehicle-mode").textContent = MODE_LABEL[f.mode] || "";
    for (const b of document.querySelectorAll("#mode-buttons .rbtn")) b.classList.toggle("active", b.dataset.mode === f.mode);
    $("btn-arm").classList.toggle("active", f.armed);
    $("st-gnss").className = "dot " + (f.gnss_sats >= 8 ? "ok" : "warn");
    // durum çubuğu (her zaman en güncel kare)
    const lf = history[history.length - 1];
    $("sb-link").textContent = LINK_LABEL[lf.link] + " · " + lf.source;
    $("sb-link-dot").className = "dot " + (lf.link === "Connected" ? "ok" : lf.link === "Waiting" ? "warn" : "bad");
    $("sb-mode").textContent = MODE_LABEL[lf.mode] || lf.mode;
    const arm = $("sb-arm");
    arm.textContent = lf.armed ? "ARM" : "DISARM";
    arm.className = lf.armed ? "armed" : "disarmed";
    $("sb-phase").textContent = PHASE_LABEL[lf.phase] || lf.phase;
    $("sb-batt").textContent = "%" + lf.battery_pct.toFixed(0) + " · " + lf.battery_v.toFixed(1) + " V";
    $("sb-rc").textContent = lf.rc_ok ? "var" : "YOK";
    $("sb-rc").style.color = lf.rc_ok ? "" : "var(--bad)";
    $("sb-runtime").textContent = "t = " + fmtTime(lf.time_us);
  }

  let pending = false;
  function onFrame(f) {
    // Kaynak değişince zaman geri gidebilir: geçmişi sıfırla.
    if (lastFrame && (f.time_us < lastFrame.time_us || f.source !== lastFrame.source)) {
      history.length = 0; view.clearTrail(); setLive(true);
    }
    lastFrame = f;
    showLink(f);
    history.push(f);
    if (history.length > HISTORY_MAX) { history.shift(); if (cursor > 0) cursor--; }
    rateCount++;
    const scrub = $("scrub");
    scrub.max = String(history.length - 1);
    if (live) scrub.value = scrub.max;
    if (!pending) { pending = true; requestAnimationFrame(() => { pending = false; redraw(); charts.draw(history, live ? null : history[cursor].time_us); }); }
  }
  setInterval(() => { rateHz = rateCount; rateCount = 0; $("sb-rate").textContent = rateHz + " Hz"; }, 1000);

  // ---------- şerit ----------
  for (const t of document.querySelectorAll(".tab")) {
    t.addEventListener("click", () => {
      document.querySelectorAll(".tab").forEach((x) => x.classList.toggle("active", x === t));
      document.querySelectorAll(".ribbon-page").forEach((p) => p.classList.toggle("active", p.dataset.page === t.dataset.tab));
    });
  }
  async function send(cmd) {
    const err = await window.OxiBridge.command(cmd);
    if (err && window.OxiBridge.kind === "tauri") console.warn(err); // olay günlüğüne arka uç yazar
  }
  $("btn-arm").addEventListener("click", () => send({ kind: "arm" }));
  $("btn-disarm").addEventListener("click", () => send({ kind: "disarm" }));
  $("btn-dfu").addEventListener("click", () => {
    if (confirm("Reboot the flight controller into the USB DFU bootloader? It stops flying software until reflashed or power-cycled.")) {
      send({ kind: "reboot_bootloader" });
    }
  });
  for (const b of document.querySelectorAll("#mode-buttons .rbtn")) {
    b.addEventListener("click", () => send({ kind: "mode", mode: b.dataset.mode }));
  }
  $("btn-connect").addEventListener("click", async () => {
    const kind = $("source-select").value;
    const err = await window.OxiBridge.selectSource(kind, $("source-addr").value.trim());
    if (err) addEvents([{ time_us: lastFrame ? lastFrame.time_us : 0, kind: "Rejected", text: err }]);
    else $("source-badge").textContent = kind === "serial" ? "MAVLINK USB" : "MAVLINK UDP";
  });
  $("source-select").addEventListener("change", (e) => {
    const v = e.target.value;
    const addr = $("source-addr");
    // Sensible default per transport; keep what the user typed otherwise.
    if (v === "serial" && addr.value.includes(":")) addr.value = "COM6";
    if (v === "mavlink" && !addr.value.includes(":")) addr.value = "0.0.0.0:14550";
  });

  $("btn-follow").addEventListener("click", () => { view.follow = !view.follow; $("btn-follow").classList.toggle("active", view.follow); });
  $("btn-clear-trail").addEventListener("click", () => view.clearTrail());
  $("btn-fit").addEventListener("click", () => view.fit());
  $("view-home").addEventListener("click", () => view.home());
  for (const b of document.querySelectorAll("#navbar button")) {
    b.addEventListener("click", () => {
      const n = b.dataset.nav;
      if (n === "orbit" || n === "pan") {
        view.setNavMode(n);
        document.querySelectorAll('#navbar [data-nav="orbit"], #navbar [data-nav="pan"]').forEach((x) => x.classList.toggle("active", x === b));
      } else if (n === "zoom-in") view.zoom(0.8);
      else if (n === "zoom-out") view.zoom(1.25);
      else if (n === "fit") view.fit();
    });
  }
  const sceneOpts = () => view.show({ grid: $("opt-grid").checked, trail: $("opt-trail").checked, dropline: $("opt-dropline").checked });
  ["opt-grid", "opt-trail", "opt-dropline"].forEach((id) => $(id).addEventListener("change", sceneOpts));
  $("opt-accent").addEventListener("change", (e) => {
    document.documentElement.dataset.accent = e.target.value;
    view.setAccent(getComputedStyle(document.documentElement).getPropertyValue("--accent").trim());
  });

  // ---------- tarayıcı ağacı ----------
  for (const n of document.querySelectorAll(".tree .node")) {
    n.addEventListener("click", () => {
      if (!n.classList.contains("leaf") && n.parentElement.querySelector("ul")) {
        n.parentElement.classList.toggle("open");
      }
      if (n.dataset.sel) {
        selection = n.dataset.sel;
        document.querySelectorAll(".tree .node").forEach((x) => x.classList.toggle("sel", x === n));
        const label = n.textContent.trim();
        $("props-title").textContent = label.length > 28 ? label.slice(0, 28) + "…" : label;
        renderProps(shown());
      }
    });
    if (n.dataset.sel && n.dataset.sel.startsWith("mode:")) {
      n.addEventListener("dblclick", () => send({ kind: "mode", mode: n.dataset.sel.slice(5) }));
    }
  }
  document.querySelector('.tree .node[data-sel="vehicle"]').classList.add("sel");

  // ---------- başlat ----------
  if (window.OxiBridge.kind === "browser") {
    $("source-badge").textContent = "BROWSER (no connection)";
  }
  renderProps(null);
  window.OxiBridge.init(onFrame, addEvents).catch((e) => {
    addEvents([{ time_us: 0, kind: "Rejected", text: "Köprü başlatılamadı: " + e }]);
  });
})();

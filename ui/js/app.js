// SPDX-License-Identifier: GPL-3.0-or-later
// UI glue: writes frames from the bridge into the history buffer, updates
// the 3D view, charts, properties panel, event log and status bar, binds the
// ribbon buttons to commands and switches the tab views.
//
// One place per piece of information: always-on vehicle state (link, mode,
// arm, battery) is in the status bar only; mode commands are in the ribbon
// only; per-selection details are in the properties panel.
"use strict";

(function () {
  const $ = (id) => document.getElementById(id);
  const HISTORY_MAX = 30 * 60 * 10; // 10 min at 30 Hz
  const RAD2DEG = 57.29578;
  // Same names as the back end's FlightMode::label.
  const MODE_LABEL = { Disarmed: "Disarmed", Manual: "Manual", Stabilize: "Stabilize", AltHold: "Altitude hold",
    PositionHold: "Position hold", Land: "Land", ReturnToLaunch: "Return", Mission: "Mission", SafetyOverride: "Safety override" };
  const LINK_KIND = { mavlink: "UDP", serial: "serial", ble: "Bluetooth" };
  // A Bluetooth choice is "<profile>:<device id>"; the bar shows the device.
  const linkTarget = (i) => (i.kind === "ble" ? i.target.slice(i.target.indexOf(":") + 1) : i.target);
  let linkInfo = null;
  const LINK_LABEL = { Connected: "Connected", Waiting: "Waiting for data", Disconnected: "No link" };
  const NOT_REPORTED = '<b class="na">not reported</b>';

  const history = [];
  const events = [];
  let live = true, cursor = -1, selection = "vehicle";
  let rateCount = 0, lastFrame = null;
  // Start view on connect (startView, below).
  let startPending = null, startBusy = false, startArmed = false, startToken = 0;
  // The arm state last seen on a live link (kept while the link is lost:
  // "armed, then silent" still counts as armed) and when data last came.
  let armedLatch = false, lastLiveMs = 0;
  const mmss = (ms) => { const s = Math.floor(ms / 1000); return String(Math.floor(s / 60)).padStart(2, "0") + ":" + String(s % 60).padStart(2, "0"); };
  // Parameters by name (filled from the vehicle's list).
  let paramMap = {};
  const pv = (name) => (name in paramMap ? paramMap[name] : null);

  const view = window.OxiViewport.create($("scene"), { arrow: $("offscreen"), scale: $("gridscale"),
    overlays: "#pfd > :not([hidden]), #compass:not([hidden]), #view-home, #traffic-list:not([hidden]), #navbar, #viewtools, #layers:not([hidden]), #gridscale, #replay-banner:not([hidden]), #emerg:not([hidden]), #warn-strip:not([hidden])" });
  const charts = window.OxiCharts.create($("charts"));
  const mission = window.OxiMission.create();
  const vehicle = window.OxiVehicle.create();
  // SETUP's live views (3D attitude, gyro graph), drawn while their page is shown.
  const liveViews = window.OxiLive.create(() => (document.getElementById("vehicle-view").hidden ? "" : vehicle.section()));
  const osd = window.OxiOsd.create();
  const boardAlign = window.OxiBoardAlign.create();
  // SETUP -> Firmware update; it reads the arm state and link from the frames.
  const firmware = window.OxiFirmware.create(() => (document.getElementById("vehicle-view").hidden ? "" : vehicle.section()), () => vehicle.identity());
  const logview = window.OxiLogView.create();
  logview.onWantShow = () => { selectTab("log"); showAnalyze("flight-log"); };
  // The map (FLY -> Map, key 4) shares Follow and Clear trail with the
  // 3D view; its settings are SETTINGS -> MAP.
  const mapView = window.OxiMap.create($("map"), $("map-offline"));
  const terrain = window.OxiTerrain.create();
  mapView.setTerrain(terrain);
  mission.setTerrain(terrain);
  const mapSettings = window.OxiMapSettings.create(mapView);
  // Air traffic from the vehicle (ADSB_VEHICLE): on the map and in a list.
  const traffic = window.OxiTraffic.create(mapView, $("traffic-list"));
  // Traffic alert levels go to the alert area too: the back end's
  // "advisory" level is a TRAFFIC CAUTION, its "warning" a TRAFFIC WARNING.
  // The aircraft come from ADS-B; the alert is computed by the ground
  // station, not by the aircraft. Shown or not on the map.
  window.OxiBridge.onTraffic((s) => {
    traffic.update(s);
    const list = [];
    for (const e of (s && s.entries) || []) {
      if (e.stale || (e.level !== "advisory" && e.level !== "warning")) continue;
      list.push({ key: e.icao, level: e.level === "warning" ? "warning" : "caution",
        text: (e.level === "warning" ? "TRAFFIC WARNING " : "TRAFFIC CAUTION ") + window.OxiTraffic.describe(e) + " (ADS-B; alert computed by the ground station)" });
    }
    window.OxiAlerts.set("traffic", list);
  });
  $("opt-traffic").checked = traffic.shown;
  $("opt-traffic").addEventListener("change", (e) => traffic.setShown(e.target.checked));
  mapView.onFollowChange = (on) => { if (mapView.visible) $("btn-follow").classList.toggle("active", on); };
  view.onFollowChange = (on) => $("btn-follow").classList.toggle("active", on);
  $("btn-follow").classList.add("active");

  // ---------- helpers ----------
  // Vertical speed scale (#vs-scale): 10 units per m/s, zero at 60, climb
  // up, clamped at 5 m/s (the digits carry the value beyond that).
  function vsScale(v) {
    const el = $("vs-scale");
    el.classList.toggle("stale", v == null);
    const c = v == null ? 0 : Math.max(-5, Math.min(5, v));
    const y = 60 - c * 10;
    $("vs-ptr").setAttribute("d", "M21 " + y.toFixed(1) + "l9 -5v10z");
    $("vs-bar").setAttribute("y", Math.min(60, y).toFixed(1));
    $("vs-bar").setAttribute("height", Math.abs(60 - y).toFixed(1));
  }
  // Time left of the parameter download (MIL-STD-1472H 5.1.2.1.6.8.2),
  // from the rate since it started; said once it has run 2 s.
  let paramLoad = null; // { t, n, total }
  function paramsLeft(f) {
    const pr = f.params_received, pt = f.params_total;
    if (!(f.source !== "none" && pt > 0 && pr < pt)) { paramLoad = null; return ""; }
    const now = performance.now();
    if (!paramLoad || pr < paramLoad.n || pt !== paramLoad.total) paramLoad = { t: now, n: pr, total: pt };
    const el = (now - paramLoad.t) / 1000, n = pr - paramLoad.n;
    if (el < 2 || n <= 0) return "";
    return ", about " + Math.max(1, Math.round((pt - pr) / (n / el))) + " s left";
  }
  const fmtTime = (us) => {
    const s = us / 1e6, m = Math.floor(s / 60);
    return String(m).padStart(2, "0") + ":" + (s - m * 60).toFixed(1).padStart(4, "0");
  };
  const deg = (r) => (r * RAD2DEG).toFixed(1) + "°";
  const COMPASS_PX = 4; // compass tape: pixels per degree
  const store = (k, val) => { try { localStorage.setItem(k, val); } catch (e) { /* storage off */ } };
  const hdg = (r) => { let d = r * RAD2DEG; d = ((d % 360) + 360) % 360; return d; };
  const num = (v, d, u) => v.toFixed(d) + (u ? " " + u : "");
  const shown = () => (live || cursor < 0 ? history[history.length - 1] : history[cursor]);
  const rep = (f, k) => !!(f.reported && f.reported[k]);
  // Vehicle data is shown only while it is flowing; otherwise the last
  // values would look live.
  const isLive = (f) => !!f && f.source !== "none" && f.link === "Connected";

  // ---------- properties panel ----------
  function group(title, rows) {
    return '<div class="pgroup"><div class="pgroup-head">' + title + "</div>" +
      rows.map((r) => r.bar != null
        ? '<div class="bar"><i style="width:' + Math.max(0, Math.min(100, r.bar)) + "%;background:" + r.color + '"></i></div>'
        : '<div class="prow"><span>' + r[0] + "</span>" + (r[1] === null ? NOT_REPORTED : "<b" + (r[2] ? ' class="' + r[2] + '"' : "") + ">" + r[1] + "</b>") + "</div>").join("") +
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
      state === "Connected" ? "Connected" : state === "none" ? "Connect" : "Waiting";
    b.title = state === "Connected" ? "Vehicle data is flowing; click to disconnect"
      : state === "none" ? "Connect to the selected source" : "Port open, no vehicle data yet; click to disconnect";
  }

  // Sensor lamps in the title bar's link strip, from the vehicle's
  // SYS_STATUS bits (docs/configurator-design.md 1.2). Each lamp is a word,
  // a mark and a frame (MIL-STD-1472H 5.1.3.1.16): "✓" solid frame present
  // and healthy, "!" amber present but not healthy, "–" dashed not present,
  // "?" dashed and dim when the bits are older than LAMP_OLD_US or missing
  // (5.12.3.4.15.1). Bits as Oxipilot sends them (book, SYS_STATUS B7a).
  const LAMPS = [
    ["GYRO", 0x1, "gyroscope"], ["ACC", 0x2, "accelerometer"], ["MAG", 0x4, "compass"],
    ["BARO", 0x8, "barometer"], ["GNSS", 0x20, "GNSS receiver"], ["RC", 0x10000, "RC receiver"],
    ["BATT", 0x2000000, "battery (healthy: not under BAT_WARN_V per cell)"],
  ];
  const LAMP_OLD_US = 3e6;
  let lampKey = "";
  function lamps(f) {
    const box = $("lamps");
    const open = !!f && f.source !== "none";
    const fresh = isLive(f) && rep(f, "sensors") && f.time_us - f.sensors_us <= LAMP_OLD_US;
    const k = !open ? "" : !fresh ? (rep(f, "sensors") ? "old" : "none") : [f.sensors.present, f.sensors.enabled, f.sensors.health].join();
    if (k === lampKey) return;
    lampKey = k;
    box.hidden = !open;
    if (!open) { box.innerHTML = ""; return; }
    if (k === "none") {
      box.innerHTML = '<span class="lamp old" title="The vehicle has sent no SYS_STATUS yet, so its sensors are not known">SENSORS ?</span>';
      return;
    }
    box.innerHTML = LAMPS.map(([w, bit, name]) => {
      if (!fresh) return '<span class="lamp old" title="' + name + ': no current SYS_STATUS from the vehicle">' + w + " ?</span>";
      const s = f.sensors;
      if (!(s.present & bit)) return '<span class="lamp none" title="' + name + ': not present on this vehicle">' + w + " &#8211;</span>";
      const ok = (s.health & bit) && (s.enabled & bit);
      return ok ? '<span class="lamp ok" title="' + name + ': present and healthy">' + w + " &#10003;</span>"
        : '<span class="lamp warn" title="' + name + (s.enabled & bit ? ": present, not healthy" : ": present, not enabled") +
          '. See SETUP → Overview">' + w + " !</span>";
    }).join("");
  }

  // Alerts that need action, for the alert area in the header
  // (js/alerts.js). The same conditions as before the 2026-11 themes, now
  // with a level: warning (immediate action), caution, advisory.
  function alerts(f) {
    const a = [];
    if (f.source !== "none" && !f.logging) a.push({ key: "gcs-log", level: "caution", text: "GCS log not recording: arming is blocked" });
    if (isLive(f) && f.vehicle_critical) a.push({ key: "critical", level: "warning", text: "Vehicle CRITICAL" + (f.status_text ? ": " + f.status_text : "") + " (details: SETUP tab)" });
    // Battery: per cell against the vehicle's BAT_CRIT_V / BAT_WARN_V (or
    // SETTINGS -> BATTERY when the vehicle has none), held 2 s like the
    // vehicle filters it; the percentage only when no cell voltage is known.
    // An unknown percentage (MAVLink -1) is no reason for an alert.
    const b = batteryState(f);
    if (b.level === "warning") a.push({ key: "battery", level: "warning", text: "BATTERY CRITICAL " + b.text });
    else if (b.level === "caution") a.push({ key: "battery", level: "caution", text: "Battery low " + b.text });
    else if (b.cell == null && rep(f, "battery_pct") && f.battery_pct < 30) a.push({ key: "battery", level: "caution", text: "Battery low: " + f.battery_pct.toFixed(0) + " %" });
    // A source is chosen but no vehicle data flows. Lost while the vehicle
    // was last seen armed: a warning; otherwise a caution. No source at all
    // is the normal start.
    if (f.source !== "none" && f.link !== "Connected") {
      const t = lastLiveMs ? "LINK LOST " + mmss(performance.now() - lastLiveMs) : "No vehicle data: " + (LINK_LABEL[f.link] || f.link);
      a.push({ key: "link", level: armedLatch ? "warning" : "caution", text: t + (armedLatch ? " (vehicle last seen armed)" : "") });
    }
    // Height and distance from home (SETTINGS -> LIMITS; MIL-STD-1472H
    // table XXXV): cautions computed here, while the vehicle is armed.
    if (isLive(f) && f.armed && rep(f, "position")) {
      const h = -f.pos_ned_m[2], d = Math.hypot(f.pos_ned_m[0], f.pos_ned_m[1]);
      if (limits.alt_m > 0 && h > limits.alt_m) a.push({ key: "lim-alt", level: "caution", text: "Height " + h.toFixed(0) + " m above home: over the " + limits.alt_m + " m limit" });
      if (limits.dist_m > 0 && rep(f, "horizontal") && d > limits.dist_m) a.push({ key: "lim-dist", level: "caution", text: "Distance " + d.toFixed(0) + " m from home: over the " + limits.dist_m + " m limit" });
    }
    if (f.source !== "none" && f.params_total > 0 && f.params_received < f.params_total) {
      a.push({ key: "params", level: "advisory", text: "Parameters loading " + f.params_received + "/" + f.params_total + paramsLeft(f) + ": commands wait" });
    }
    return a;
  }

  // Battery per cell: { cell (V or null), level, text }. The limits are the
  // vehicle's BAT_WARN_V / BAT_CRIT_V when it has them, else SETTINGS ->
  // BATTERY. A level counts once it has held for 2 s.
  const BAT_KEY = "oxideck.battery";
  const batSettings = (() => { try { return JSON.parse(localStorage.getItem(BAT_KEY) || "null"); } catch (e) { return null; } })() || { warn_v: 3.5, crit_v: 3.3 };
  const batSince = { warn: 0, crit: 0 };
  // SETTINGS -> LIMITS: height and distance from home that raise a caution
  // (0: off).
  const LIM_KEY = "oxideck.limits";
  const limits = Object.assign({ alt_m: 120, dist_m: 500 },
    (() => { try { return JSON.parse(localStorage.getItem(LIM_KEY) || "null"); } catch (e) { return null; } })() || {});
  function batteryLimits() {
    const w = pv("BAT_WARN_V"), c = pv("BAT_CRIT_V");
    return { warn: w != null ? w : batSettings.warn_v, crit: c != null ? Math.min(c, w != null ? w : c) : batSettings.crit_v,
      src: w != null && c != null ? "vehicle BAT_WARN_V / BAT_CRIT_V" : "SETTINGS → BATTERY" };
  }
  function batteryState(f) {
    const cells = f.battery_cells > 0 ? f.battery_cells : pv("BAT_CELLS") > 0 ? pv("BAT_CELLS") : 0;
    if (!isLive(f) || !rep(f, "battery") || !cells) { batSince.warn = batSince.crit = 0; return { cell: null, level: "" }; }
    const cell = f.battery_v / cells, lim = batteryLimits(), now = performance.now();
    const held = (k, limit) => { if (cell < limit) { if (!batSince[k]) batSince[k] = now; return now - batSince[k] >= 2000; } batSince[k] = 0; return false; };
    const crit = held("crit", lim.crit), warn = held("warn", lim.warn);
    const text = cell.toFixed(2) + " V/cell (limit " + (crit ? lim.crit : lim.warn).toFixed(2) + " V, " + lim.src + ")";
    return { cell, level: crit ? "warning" : warn ? "caution" : "", text };
  }
  // What the vehicle does on its own when the battery or the ground link
  // goes: BAT_CRIT_ACT (0 warn only, 1 Land, 2 Return); no parameter for a
  // ground-link loss exists in Oxipilot today.
  function failsafes() {
    const act = pv("BAT_CRIT_ACT");
    const battery = act == null ? null : act === 1 ? "Land" : act === 2 ? "Return" : "none (warn only)";
    const gcs = Object.keys(paramMap).some((n) => /^(FS_GCS|GCS_.*(FS|LOSS)|COM_DL)/.test(n));
    return { battery, gcs };
  }

  function renderProps(f) {
    const body = $("props-body");
    if (!f) { body.innerHTML = '<div class="pnote">Waiting for data…</div>'; return; }
    const alt = -f.pos_ned_m[2], vs = -f.vel_ned_mps[2];
    const gs = Math.hypot(f.vel_ned_mps[0], f.vel_ned_mps[1]);
    const pos = rep(f, "position");
    const hpos = pos && rep(f, "horizontal"); // north/east known (NaN x/y: height only)
    let html = isLive(f) ? "" : '<div class="pnote stale-note">No live link: the values below are the last ones received.</div>';
    const s = selection;
    if (s === "vehicle") {
      html += group("ATTITUDE", [["Roll", deg(f.roll_rad)], ["Pitch", deg(f.pitch_rad)], ["Yaw (heading)", hdg(f.yaw_rad).toFixed(1) + "°"]]);
      html += group("POSITION (NED, from home)", [
        ["North", hpos ? num(f.pos_ned_m[0], 2, "m") : null], ["East", hpos ? num(f.pos_ned_m[1], 2, "m") : null],
        ["Altitude (home)", pos ? num(alt, 2, "m") : null]]);
      html += group("VELOCITY", [["Ground speed", hpos ? num(gs, 2, "m/s") : null], ["Climb", pos ? num(vs, 2, "m/s") : null]]);
      const perCell = ["Per cell", rep(f, "battery") && f.battery_cells > 0 ? num(f.battery_v / f.battery_cells, 2, "V") + " (" + f.battery_cells + "S, BAT_CELLS)" : null];
      if (rep(f, "battery") && rep(f, "battery_pct")) {
        // Neutral while normal; amber below 30 % (the battery caution).
        const battColor = f.battery_pct < 30 ? "var(--warn)" : "var(--text-dim)";
        html += group("BATTERY", [["Voltage", num(f.battery_v, 2, "V")], perCell, ["Remaining", f.battery_pct.toFixed(0) + " %"], { bar: f.battery_pct, color: battColor }]);
      } else {
        html += group("BATTERY", [["Voltage", rep(f, "battery") ? num(f.battery_v, 2, "V") : null], perCell, ["Remaining", null]]);
      }
      html += '<div class="pnote">Alerts: the alert area in the header.</div>';
    } else if (s === "imu") {
      html += group("IMU (from the attitude estimate)", [["Roll", deg(f.roll_rad)], ["Pitch", deg(f.pitch_rad)], ["Yaw", deg(f.yaw_rad)], ["Health", null]]);
      html += '<div class="pnote">Raw accelerometer/gyro and sensor health are not in the telemetry yet (awaiting controller support).</div>';
    } else if (s === "baro") {
      html += group("BARO", [["Altitude (home)", pos ? num(alt, 2, "m") : null], ["Climb", pos ? num(vs, 2, "m/s") : null], ["Health", null]]);
      html += '<div class="pnote">Boot and error status of the baro: SETUP tab.</div>';
    } else if (s === "gnss") {
      html += group("GNSS", [["Satellites", rep(f, "gnss") ? String(f.gnss_sats) : null, f.gnss_sats >= 8 ? "good" : "warn"],
        ["North", hpos ? num(f.pos_ned_m[0], 2, "m") : null], ["East", hpos ? num(f.pos_ned_m[1], 2, "m") : null]]);
    } else if (s === "mag") {
      html += group("MAG", [["Heading", hdg(f.yaw_rad).toFixed(1) + "°"], ["Health", null]]);
    } else if (s === "wp:home") {
      html += group("HOME", [["Position", "origin (0, 0, 0)"], ["Distance to vehicle", hpos ? num(Math.hypot(f.pos_ned_m[0], f.pos_ned_m[1], alt), 1, "m") : null]]);
      html += '<div class="pnote">The mission plan is edited in the PLAN tab.</div>';
    }
    body.innerHTML = html;
  }

  // ---------- parameters ----------
  // Read on connect; edited on VEHICLE > Parameters.
  let paramList = [];

  // Parameters feed the editor, the failsafe chain and the mission's Return leg.
  let paramSig = "";
  setInterval(async () => {
    if (window.OxiBridge.kind !== "tauri") return;
    paramList = await window.OxiBridge.params();
    paramMap = {};
    for (const q of paramList) paramMap[q.name] = q.value;
    const sig = JSON.stringify(paramList);
    if (sig !== paramSig) { paramSig = sig; vehicle.params(paramList); mission.params(paramList); boardAlign.params(paramList); }
  }, 500);

  // ---------- event log ----------
  function addEvents(list) {
    const ul = $("events");
    const stick = ul.scrollTop + ul.clientHeight >= ul.scrollHeight - 4;
    for (const e of list) {
      events.push(e);
      const li = document.createElement("li");
      li.className = "k-" + e.kind;
      li.innerHTML = "<time>" + fmtTime(e.time_us) + "</time><i></i><span></span>";
      li.lastChild.textContent = e.text;
      li.title = "Go to this moment";
      li.addEventListener("click", () => seekTo(e.time_us));
      ul.appendChild(li);
      if (e.kind === "Failsafe") window.OxiAlerts.raise("fs-" + events.length, "warning", "Failsafe: " + e.text);
    }
    while (ul.children.length > 500) ul.removeChild(ul.firstChild);
    $("ev-count").textContent = String(events.length);
    if (stick) ul.scrollTop = ul.scrollHeight;
  }

  // ---------- timeline ----------
  // One control for live/paused: LIVE pauses on the latest frame, PAUSED
  // returns to live. Dragging the slider or clicking an event also pauses.
  function setLive(on) {
    live = on;
    const b = $("btn-live");
    b.classList.toggle("on", on);
    b.textContent = on ? "LIVE" : "PAUSED · go live";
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
  $("btn-live").addEventListener("click", () => {
    if (live) { if (!history.length) return; cursor = history.length - 1; setLive(false); } else setLive(true);
  });

  // ---------- drawing ----------
  function redraw() {
    const f = shown();
    if (!f) return;
    view.update(f, live);
    mapView.update(f, live);
    if (mapView.visible) $("offscreen").hidden = true;
    const alt = -f.pos_ned_m[2];
    // A frame without a live link: instruments greyed, numbers blanked.
    const on = isLive(f);
    const pos = on && rep(f, "position");
    const hpos = pos && rep(f, "horizontal");
    for (const id of ["hud", "compass", "horizon"]) $(id).classList.toggle("stale", !on);
    $("hud-alt").textContent = pos ? alt.toFixed(1) : "--";
    $("hud-vs").textContent = pos ? (-f.vel_ned_mps[2]).toFixed(1) : "--";
    vsScale(pos ? -f.vel_ned_mps[2] : null);
    $("hud-hdg").textContent = on ? String(Math.round(hdg(f.yaw_rad))).padStart(3, "0") : "---";
    $("hud-gs").textContent = hpos ? Math.hypot(f.vel_ned_mps[0], f.vel_ned_mps[1]).toFixed(1) : "--";
    // Home is the origin of the local frame: distance, and the bearing to fly back.
    const homeD = Math.hypot(f.pos_ned_m[0], f.pos_ned_m[1]);
    $("hud-home").textContent = hpos ? homeD.toFixed(homeD < 100 ? 1 : 0) : "--";
    $("hud-homedir").textContent = hpos && homeD > 1
      ? "m " + String(Math.round(hdg(Math.atan2(-f.pos_ned_m[1], -f.pos_ned_m[0])))).padStart(3, "0") + "°" : "m";
    $("compass-tape").style.transform = "translateX(" + (140 - (hdg(f.yaw_rad) + 180) * COMPASS_PX).toFixed(1) + "px)";
    $("hz-roll").setAttribute("transform", "rotate(" + (-f.roll_rad * RAD2DEG).toFixed(1) + ")");
    $("hz-pitch").setAttribute("transform", "translate(0," + (Math.max(-40, Math.min(40, f.pitch_rad * RAD2DEG)) * 1.2).toFixed(1) + ")");
    renderProps(f);
    $("scrub-time").textContent = fmtTime(f.time_us);
    for (const b of document.querySelectorAll("#mode-buttons .rbtn")) b.classList.toggle("active", on && rep(f, "mode") && b.dataset.mode === f.mode);
    $("btn-arm").classList.toggle("active", on && f.armed);
    $("st-gnss").className = "dot" + (rep(f, "gnss") ? (f.gnss_sats >= 8 ? " ok" : " warn") : "");
    // status bar: always the latest frame
    const lf = history[history.length - 1];
    // The source after the state is the link strip's too: a narrow window
    // drops it here (style.css) to keep the board in view.
    const sbLink = esc(LINK_LABEL[lf.link]) + '<span class="sbsrc"> · ' + esc(lf.source !== "none" && linkInfo && linkInfo.kind !== "none"
      ? LINK_KIND[linkInfo.kind] + (linkInfo.target ? " " + linkTarget(linkInfo) : "") : lf.source) + "</span>";
    if ($("sb-link").dataset.html !== sbLink) { $("sb-link").dataset.html = sbLink; $("sb-link").innerHTML = sbLink; }
    // Dark cockpit: no source is the calm start (grey); only a chosen
    // source without data draws the eye.
    $("sb-link-dot").className = "dot " + (lf.source === "none" ? "" : lf.link === "Connected" ? "ok" : lf.link === "Waiting" ? "warn" : "bad");
    const lon = isLive(lf);
    $("sb-mode").textContent = lon && rep(lf, "mode") ? MODE_LABEL[lf.mode] || lf.mode : "-";
    const arm = $("sb-arm");
    // Without a live link the arm state is unknown, not "disarmed".
    // Lost while last seen armed: the last state, marked as not current.
    const lastArmed = !lon && lf.source !== "none" && armedLatch;
    arm.textContent = lastArmed ? "ARMED?" : !lon ? "ARM ?" : lf.armed ? "ARMED" : "DISARMED";
    arm.className = lastArmed ? "armed stale-armed" : !lon ? "stale" : lf.armed ? "armed" : "disarmed";
    arm.title = lon ? "" : "No vehicle data: the last known state is not shown";
    // The link strip repeats the arm state (MIL-STD-1472H 5.7.19.4: shown twice).
    const la = $("ls-arm");
    la.textContent = arm.textContent;
    la.className = arm.className;
    la.hidden = lf.source === "none";
    lamps(lf);
    // Primary flight data block (top left of the view): mode, arm, battery, link.
    $("pfd-mode").textContent = $("sb-mode").textContent;
    const pa = $("pfd-arm");
    // Without a live link: the state last seen, marked as such.
    pa.textContent = !lon ? (lf.source !== "none" && armedLatch ? "ARMED?" : "?") : lf.armed ? "ARMED" : "DISARMED";
    pa.className = !lon ? (lf.source !== "none" && armedLatch ? "armed stale-armed" : "stale") : arm.className;
    const bs = batteryState(lf);
    const pb = $("pfd-batt");
    pb.textContent = !rep(lf, "battery") ? "-" : lf.battery_v.toFixed(1) + " V" + (bs.cell != null ? " " + bs.cell.toFixed(2) + "/c" : "") +
      (rep(lf, "battery_pct") ? " " + lf.battery_pct.toFixed(0) + " %" : "");
    pb.className = bs.level === "warning" ? "bad" : bs.level === "caution" || (bs.cell == null && rep(lf, "battery_pct") && lf.battery_pct < 30) ? "warn" : "";
    const pl = $("pfd-link");
    const lost = lf.source !== "none" && lf.link !== "Connected";
    pl.textContent = lf.source === "none" ? "none" : lost && lastLiveMs ? "LINK LOST " + mmss(performance.now() - lastLiveMs) : LINK_LABEL[lf.link] || lf.link;
    pl.className = lost ? (armedLatch ? "bad" : "warn") : "";
    // Failsafes the vehicle does not have, said plainly while a source is open.
    const fs = failsafes(), fsMiss = [];
    if (!fs.gcs) fsMiss.push("NO GCS-LOSS FAILSAFE");
    if (fs.battery === "none (warn only)") fsMiss.push("NO LOW-BATTERY FAILSAFE");
    else if (fs.battery == null) fsMiss.push("LOW-BATTERY FAILSAFE UNKNOWN");
    $("pfd-fs").hidden = lf.source === "none" || !fsMiss.length;
    $("pfd-fs").textContent = fsMiss.join(" · ");
    window.OxiAlerts.armed(lf.source !== "none" && armedLatch);
    window.OxiAlerts.set("vehicle", alerts(lf));
    // SYS_STATUS voltage; per cell when BAT_CELLS sets the count (0: the
    // vehicle counts the cells itself and does not report the count).
    $("sb-batt").textContent = !rep(lf, "battery") ? "-"
      : (rep(lf, "battery_pct") ? lf.battery_pct.toFixed(0) + " % · " : "") + lf.battery_v.toFixed(2) + " V" +
        (lf.battery_cells > 0 ? " · " + lf.battery_cells + "S " + (lf.battery_v / lf.battery_cells).toFixed(2) + " V/cell" : "");
    // Take off needs a live link and an armed vehicle on the ground. Land
    // and Stop motors stay available whenever a source is open and the
    // vehicle was last seen armed, also while the link is degraded or lost:
    // that is when they are needed. Return (MODE) is never greyed out.
    const stopping = !!(flyStatus && flyStatus.stopping_motors);
    const whyTko = !lon ? "no live link" : !lf.armed ? "disarmed: arm first" : "";
    const whyEmerg = lf.source === "none" ? "no source open" : !armedLatch && !stopping ? "vehicle not seen armed" : "";
    const why = { "btn-takeoff": whyTko, "btn-land": whyEmerg, "btn-stop": whyEmerg };
    const TIP = { "btn-takeoff": "Take off: the vehicle climbs to its TKO_ALT_MAX (asks first)", "btn-land": "Land where it is (NAV_LAND)",
      "btn-stop": STOP_TIP };
    const reasons = new Map(); // reason -> button names
    $("em-land").disabled = !!whyEmerg;
    emergency();
    for (const id of ["btn-takeoff", "btn-land", "btn-stop"]) {
      const b = $(id);
      b.disabled = !!why[id];
      const name = id === "btn-stop" ? "Stop" : b.querySelector("span").textContent;
      if (why[id]) reasons.set(why[id], (reasons.get(why[id]) || []).concat(name));
      if (!answers.has(b)) b.dataset.tip = why[id] ? name + " is not available: " + why[id] : TIP[id];
    }
    // The reasons as text beside the groups, not only in tooltips.
    const whyText = [...reasons].map(([r, names]) => names.join(", ").toUpperCase() + ": " + r).join("\n");
    if ($("fly-why").textContent !== whyText) $("fly-why").textContent = whyText;
    $("stop-state").textContent = stopping ? "sending, no acknowledgement yet" : "hold 0.6 s";
    $("btn-stop").classList.toggle("sending", stopping);
    showAnswers();
    $("sb-runtime").textContent = "t = " + fmtTime(lf.time_us);
    showBoard(lf);
    // Parameter download on connect: commands wait until it is complete.
    const pt = lf.params_total, pr = lf.params_received;
    const sp = $("sb-params");
    sp.textContent = pt > 0 ? (pr < pt ? "loading " + pr + "/" + pt + paramsLeft(lf) : pt + " loaded") : lf.source === "none" ? "-" : "waiting";
    sp.className = pt > 0 && pr >= pt ? "ok" : lf.source === "none" ? "" : "warn";
  }

  // The board and its firmware, always in the status bar while a source
  // is open: "GEPRC F405 HD · Oxipilot 0.1.0". Older firmware does not say
  // (it says so); after a lost link the last one stays, dimmed.
  let boardPolled = 0;
  function showBoard(lf) {
    const now = performance.now();
    if (now - boardPolled > 1000) { boardPolled = now; window.OxiBoardId.poll(); }
    const item = $("sb-board-item"), b = $("sb-board");
    const open = lf.source !== "none";
    item.hidden = !open;
    if (!open) return;
    const i = window.OxiBoardId.get();
    const live = lf.link === "Connected";
    const t = window.OxiBoardId.label(i) || (live && lf.params_total > 0 ? "board and version not reported" : "board: waiting");
    // Two parts: the board name may be cut short in a narrow window, the
    // version never is.
    const nm = i ? (i.board ? window.OxiBoardId.boardName(i.board) : i.no_board_image ? "no board image" : "") : t;
    const vr = i && i.version ? i.version : "";
    const html = '<span class="sbname">' + esc(nm) + "</span>" + (vr ? '<span class="sbver">' + (nm ? " · " : "") + '<span class="sbword">Oxipilot </span>' + esc(vr) + "</span>" : "");
    if (b.dataset.html !== html) { b.dataset.html = html; b.innerHTML = html; }
    b.className = i && live ? "" : "stale";
    // The whole label leads the tooltip: a narrow window cuts it short.
    const tip = !i ? "This firmware does not report its board and version (it predates AUTOPILOT_VERSION)."
      : t + " — " + (live ? "" : "last seen before the link was lost; ") + "board " + (i.board || "not said") + ", Oxipilot " + (i.version || "?") + (i.commit ? " (" + i.commit + (i.dirty ? ", local changes" : "") + ")" : "");
    if (item.title !== tip) item.title = tip;
  }

  let pending = false;
  // The connection group follows the link in use, however it was opened:
  // a connection made at start-up (OXIDECK_SOURCE) shows its kind and target
  // in the pickers as one made by hand does. Asked when the source changes.
  async function syncLink() {
    const i = await window.OxiBridge.linkInfo();
    if (!i) return;
    linkInfo = i;
    if (i.kind === "none") return;
    const sel = $("source-select");
    if (sel.value !== i.kind) { sel.value = i.kind; sel.dispatchEvent(new Event("change")); }
    if (i.kind === "serial") {
      const p = $("source-port");
      if (![...p.options].some((o) => o.value === i.target)) p.add(new Option(i.target, i.target));
      p.value = i.target;
    } else if (i.kind === "ble") {
      const b = $("source-ble");
      if (![...b.options].some((o) => o.value === i.target)) b.add(new Option(linkTarget(i) + " (connected)", i.target));
      b.value = i.target;
    } else $("source-addr").value = i.target;
  }
  // The vehicle class (frame.vehicle, js/vehicleclass.js): the ribbon
  // shows the modes this vehicle has (frame.modes, from the back end's one
  // table); a button marked data-only is for that class alone (the plane's
  // Manual: a multirotor's Manual is rate mode, not offered here). The
  // PFD's TYPE row names the class in words beside its symbol.
  const VC = window.OxiVehicleClass;
  let modesShown = null;
  function vehicleClass(f) {
    VC.fromFrame(f);
    const cls = VC.get();
    const modes = f.source !== "none" && Array.isArray(f.modes) ? f.modes : null;
    const k = cls + "|" + (modes ? modes.join(",") : "");
    if (k === modesShown) return;
    modesShown = k;
    for (const b of document.querySelectorAll("#mode-buttons .rbtn")) {
      const only = b.dataset.only;
      b.hidden = only ? only !== cls : !!modes && !modes.includes(b.dataset.mode);
    }
    const pv = $("pfd-veh");
    pv.innerHTML = cls === "Unknown" ? "-" : VC.svg(cls, 20) + esc(VC.LABEL[cls].toUpperCase());
    pv.className = cls === "Unknown" ? "stale" : "veh";
    pv.title = cls === "Unknown" ? "No vehicle HEARTBEAT yet" : VC.LABEL[cls] + " (MAV_TYPE " + f.mav_type + ")";
  }
  function onFrame(f) {
    // Time can go back when the source changes: reset the history.
    if (lastFrame && (f.time_us < lastFrame.time_us || f.source !== lastFrame.source)) {
      history.length = 0; view.clearTrail(); mapView.clearTrail(); setLive(true);
    }
    const sourceChanged = !lastFrame || f.source !== lastFrame.source;
    if (sourceChanged) { armedLatch = false; lastLiveMs = 0; startPending = null; startArmed = false; }
    // The first live frame of a source arms the start-view rule, once: a
    // link that drops and comes back (a restart after Save) does not.
    if (isLive(f) && !startArmed) { startArmed = true; startPending = performance.now(); }
    if (isLive(f)) { armedLatch = f.armed; lastLiveMs = performance.now(); }
    modeWatch(f, sourceChanged);
    vehicleClass(f);
    lastFrame = f;
    if (sourceChanged) syncLink();
    showLink(f);
    startView(f);
    history.push(f);
    if (history.length > HISTORY_MAX) { history.shift(); if (cursor > 0) cursor--; }
    rateCount++;
    vehicle.update(f);
    liveViews.update(f);
    osd.update(f);
    firmware.update(f, armedLatch);
    boardAlign.update(f);
    mission.update(f);
    terrain.update(f);
    const scrub = $("scrub");
    scrub.max = String(history.length - 1);
    if (live) scrub.value = scrub.max;
    if (!pending) { pending = true; requestAnimationFrame(() => { pending = false; redraw(); charts.draw(history, live ? null : history[cursor].time_us); }); }
  }
  setInterval(() => { $("sb-rate").textContent = rateCount + " Hz"; rateCount = 0; }, 1000);

  // ---------- tabs ----------
  function selectTab(name) {
    document.querySelectorAll(".tab").forEach((x) => x.classList.toggle("active", x.dataset.tab === name));
    document.querySelectorAll(".ribbon-page").forEach((p) => p.classList.toggle("active", p.dataset.page === name));
    const v = name;
    $("app").dataset.view = v;
    if (v === "flight") { view.setMission(mission.route()); mapView.setMission(mission.route()); }
    if (name === "settings") mapSettings.refresh();
    document.querySelectorAll("main.view").forEach((m) => { m.hidden = m.dataset.view !== v; });
    if (v === "mission") mission.shown();
    if (v === "vehicle") { vehicle.shown(); osd.shown(); boardAlign.shown(); liveViews.shown(); }
    // ANALYZE shows the log viewer or the vehicle's logs (its own menu).
    if (v === "log" && !$("lv-main").hidden) logview.shown(); else logview.hidden();
    if (v === "log" && $("lv-main").hidden) vehicle.shown();
    emergency();
  }
  // Leaving SETUP with staged card edits asks first (vehicle.leaveOk).
  for (const t of document.querySelectorAll(".tab")) {
    t.addEventListener("click", async () => {
      if ($("app").dataset.view === "vehicle" && t.dataset.tab !== "vehicle" && !(await vehicle.leaveOk())) return;
      startPending = null; startToken++;
      selectTab(t.dataset.tab);
    });
  }

  // ---------- start view on connect (docs/configurator-design.md 1.3) ----------
  // Once a link opens and the parameters are in, SETUP -> Overview opens by
  // itself when the pre-flight checklist is not ready, unless the operator
  // has chosen a tab since connecting, the vehicle is (or was last seen)
  // armed (5.12.3.4.12.1: no view change in flight), or "Do not show
  // again" was chosen for this vehicle. SETTINGS -> START VIEW: Automatic
  // (this rule), SETUP (always), Stay (never). The Setup flow (P5) takes
  // the Overview's place here once it exists.
  const START_KEY = "oxideck.startView", HIDE_KEY = "oxideck.startView.hidden";
  const START_WAIT_MS = 25000;   // longest wait for the firmware line (20 s rotation)
  const startMode = () => { try { return localStorage.getItem(START_KEY) || "auto"; } catch (e) { return "auto"; } };
  function hiddenVehicles() {
    try { return JSON.parse(localStorage.getItem(HIDE_KEY) || "[]"); } catch (e) { return []; }
  }
  async function startView(f) {
    if (!isLive(f)) return;
    if (startPending === null) return;
    if (startBusy) return;
    if (f.params_total === 0 || f.params_received < f.params_total) return;
    const id = vehicle.identity();
    if (!id && performance.now() - startPending < START_WAIT_MS) return;
    startPending = null;
    const mode = startMode();
    if (mode === "stay" || armedLatch || f.armed) return;
    const key = id || "unknown vehicle";
    if (mode === "auto" && hiddenVehicles().includes(key)) return;
    const tok = startToken;
    startBusy = true;
    const c = mode === "auto" ? await window.OxiBridge.preflight() : null;
    startBusy = false;
    if (mode === "auto" && (!c || c.ready)) return;
    if (tok !== startToken || armedLatch) return;   // the operator chose a tab meanwhile
    if ($("app").dataset.view !== "vehicle") { selectTab("vehicle"); vehicle.show("summary"); }
    if (mode !== "auto") return;
    startKey = key;
    $("startview-note").hidden = false;
  }
  // The notice sits in the Overview's page head (covers no control).
  let startKey = "";
  $("startview-ok").addEventListener("click", () => { $("startview-note").hidden = true; });
  $("startview-hide").addEventListener("click", () => {
    const list = hiddenVehicles();
    if (startKey && !list.includes(startKey)) list.push(startKey);
    store(HIDE_KEY, JSON.stringify(list.slice(-50)));
    $("startview-note").hidden = true;
    toast("SETUP will not open by itself for this vehicle; SETTINGS → START VIEW turns it back on", "");
  });
  const optStart = $("opt-startview");
  optStart.value = startMode();
  optStart.addEventListener("change", () => { store(START_KEY, optStart.value); $("startview-msg").textContent = "saved"; });
  $("startview-reset").addEventListener("click", () => {
    store(HIDE_KEY, "[]");
    $("startview-msg").textContent = "SETUP opens by itself again for every vehicle";
  });

  // A mode change the operator did not command here (a failsafe, the RC
  // switch, the vehicle's own logic) is said as an advisory until it is
  // acknowledged (MIL-STD-1472H 5.12.3.4.12.1, 5.12.2.2.4.1). Arming and
  // disarming, and any change within MODE_CMD_MS of a command sent from
  // here, are not.
  const MODE_CMD_MS = 5000;
  let watchedMode = null, lastCmdAt = -Infinity;
  function modeWatch(f, sourceChanged) {
    if (sourceChanged) watchedMode = null;
    if (!isLive(f) || !rep(f, "mode")) return;
    const was = watchedMode;
    watchedMode = f.mode;
    if (was == null || was === f.mode || was === "Disarmed" || f.mode === "Disarmed") return;
    if (performance.now() - lastCmdAt < MODE_CMD_MS) return;
    window.OxiAlerts.raise("mode-change", "advisory", "Mode changed by the vehicle: " + (MODE_LABEL[was] || was) + " → " + (MODE_LABEL[f.mode] || f.mode));
  }

  // ---------- ribbon ----------
  // The bridge resolves when the vehicle answers; the back end logs every
  // refusal and "no answer" in the event log, and the button that sent the
  // command shows the answer for a few seconds (class and tooltip).
  const ANSWER_SHOW_MS = 5000;
  const STOP_TIP = "STOP MOTORS: press and hold 0.6 s (or hold Space / Enter on it). A forced disarm at once, repeated until the vehicle reports disarmed; a flying vehicle falls. Releasing earlier does nothing.";
  const answers = new Map(); // button -> { text, ok, until }
  function showAnswers() {
    const now = performance.now();
    for (const b of document.querySelectorAll("#ribbon .rbtn[data-tip], #emerg .emerg-btn[data-tip]")) {
      const a = answers.get(b);
      const fresh = a && a.until > now;
      if (a && !fresh) answers.delete(b);
      b.classList.toggle("answer-ok", !!fresh && a.ok === true);
      b.classList.toggle("answer-bad", !!fresh && a.ok === false);
      b.classList.toggle("answer-wait", !!fresh && a.ok === null);
      b.title = fresh ? a.text : b.dataset.tip;
    }
  }
  // Every result is shown without hovering: a message (js/toast in this
  // file) and the button's state; the back end logs the vehicle's answers
  // in the event log, and a refusal made here (before anything is sent) is
  // logged here. Land and Return are sent again while no answer comes and
  // the vehicle was last seen armed (a degraded link), up to RETRY_MAX times.
  const RETRY_MAX = 8;
  async function send(cmd, btn, label) {
    const retry = cmd.kind === "land" || (cmd.kind === "mode" && cmd.mode === "ReturnToLaunch");
    let err = null;
    // Sent, then answered (MIL-STD-1472H 5.12.4.4): the button shows that
    // the command is out until the vehicle's answer (or no answer) comes.
    lastCmdAt = performance.now();
    toast(label + ": sent, waiting for the vehicle's acknowledgement", "", { key: label });
    if (btn) {
      answers.set(btn, { text: label + ": sent, waiting for the vehicle's acknowledgement", ok: null, until: Infinity });
      showAnswers();
    }
    for (let n = 1; ; n++) {
      const t0 = performance.now();
      err = await window.OxiBridge.command(cmd);
      lastCmdAt = performance.now();
      // Command round trip (MIL-STD-1472H 5.12.4.3): the time from sending
      // to the vehicle's answer, in the status bar, so a slow link shows
      // as a number before it shows as a missed command.
      if (!err || window.OxiBridge.isVehicleAnswer(err)) showAnswerTime(lastCmdAt - t0);
      else if (err === window.OxiBridge.noAnswer) showAnswerTime(null);
      if (!(retry && err === window.OxiBridge.noAnswer && armedLatch && lastFrame && lastFrame.source !== "none" && n < RETRY_MAX)) break;
      toast(label + ": sending (" + (n + 1) + "), no acknowledgement yet", "warn", { key: label });
    }
    if (err && window.OxiBridge.kind === "tauri") console.warn(err);
    // A refusal by the vehicle carries its reason (its STATUSTEXT) or what
    // to do next (MIL-STD-1472H 5.1.2.1.6.11, 5.1.2.1.7.8).
    const reason = err ? window.OxiBridge.refusalReason(err) : "";
    const result = err ? (err === window.OxiBridge.noAnswer ? "no answer (timeout)" : "refused: " + err) + (reason ? "; " + reason : "") : "accepted by the vehicle";
    if (btn) {
      // A refusal stays on the button until its next press (5.1.2.1.7.13).
      answers.set(btn, { text: label + ": " + result, ok: !err, until: err ? Infinity : performance.now() + ANSWER_SHOW_MS });
      showAnswers();
    }
    toast(label + ": " + result, err ? "warn" : "ok", { key: label, sticky: !!err });
    if (err && !window.OxiBridge.isVehicleAnswer(err)) {
      addEvents([{ time_us: lastFrame ? lastFrame.time_us : 0, kind: "Rejected", text: label + " not sent: " + err }]);
    }
    return err;
  }
  // The last command's answer time (null: no answer); amber over 1 s.
  function showAnswerTime(ms) {
    $("sb-answer-item").hidden = false;
    const b = $("sb-answer");
    b.textContent = ms == null ? "none (timeout)" : Math.round(ms) + " ms";
    b.className = ms == null ? "bad" : ms > 1000 ? "warn" : "";
  }
  // A short message under the title bar for each command result. With
  // `key` (the command's label) a newer message for the same command
  // replaces the older one. A `sticky` one (a refusal, no answer) stays
  // until it is dismissed or replaced (MIL-STD-1472H 5.1.2.1.7.13); the
  // event log keeps every result as well.
  const TOAST_MS = 6000, TOASTS_MAX = 5;
  function toast(text, level, opt) {
    const o = opt || {};
    const box = $("toasts");
    if (o.key) for (const old of [...box.children]) if (old.dataset.key === o.key) old.remove();
    const t = document.createElement("div");
    t.className = "toast " + (level || "") + (o.sticky ? " sticky" : "");
    if (o.key) t.dataset.key = o.key;
    if (o.sticky) {
      t.setAttribute("role", "alert");
      const span = document.createElement("span");
      span.textContent = text;
      const x = document.createElement("button");
      x.className = "toast-x";
      x.textContent = "Dismiss";
      x.title = "Dismiss this message (the event log keeps it)";
      x.addEventListener("click", () => t.remove());
      t.append(span, x);
    } else {
      t.textContent = text;
      setTimeout(() => t.remove(), TOAST_MS);
    }
    box.appendChild(t);
    // Too many: the oldest passing message goes first, a sticky one last.
    while (box.children.length > TOASTS_MAX) (box.querySelector(".toast:not(.sticky)") || box.firstChild).remove();
  }
  // The state the critical dialogs show (js/dialog.js).
  function stateRows() {
    const f = lastFrame;
    if (!f) return [["Vehicle", "no data"]];
    const lon = isLive(f);
    const b = batteryState(f), fs = failsafes();
    return [
      ["Link", lon ? "live" : "NO LIVE LINK", lon ? "" : "bad"],
      ["Mode", lon && rep(f, "mode") ? MODE_LABEL[f.mode] || f.mode : "unknown", lon ? "" : "warn"],
      ["Battery", rep(f, "battery") ? f.battery_v.toFixed(2) + " V" + (b.cell != null ? " · " + b.cell.toFixed(2) + " V/cell" : "") +
        (rep(f, "battery_pct") ? " · " + f.battery_pct.toFixed(0) + " %" : "") : "not reported", b.level === "warning" ? "bad" : b.level ? "warn" : rep(f, "battery") ? "" : "warn"],
      ["GNSS", rep(f, "gnss") ? f.gnss_sats + " satellites" : "not reported", rep(f, "gnss") && f.gnss_sats >= 8 ? "" : "warn"],
      ["Low-battery failsafe", fs.battery || "unknown (BAT_CRIT_ACT not read)", fs.battery && fs.battery !== "none (warn only)" ? "" : "warn"],
      ["GCS-loss failsafe", fs.gcs ? "yes" : "none on this vehicle", fs.gcs ? "" : "warn"],
      ["RC-loss failsafe", "Hold, then Return / Land (SETUP → Safety)"],
    ];
  }
  $("btn-arm").addEventListener("click", async () => {
    const ok = await window.OxiDialog.confirm({ title: "ARM THE VEHICLE", danger: true, confirm: "ARM",
      text: "The motors start spinning. Make sure nobody is near the propellers.", rows: stateRows() });
    if (ok) send({ kind: "arm" }, $("btn-arm"), "Arm");
  });
  // A disarm the vehicle denies (Oxipilot: it is in the air) is offered
  // again as a forced one, behind its own confirmation.
  $("btn-disarm").addEventListener("click", async () => {
    const err = await send({ kind: "disarm" }, $("btn-disarm"), "Disarm");
    if (err !== window.OxiBridge.denied) return;
    const ok = await window.OxiDialog.confirm({ title: "FORCE DISARM", danger: true, confirm: "FORCE DISARM",
      text: "The vehicle refused to disarm: it reports that it is in the air. A forced disarm stops the motors at once. If the vehicle is flying, it falls.",
      rows: stateRows() });
    if (!ok) return;
    send({ kind: "force_disarm" }, $("btn-disarm"), "Force disarm");
  });
  // Two restarts into a loader (Oxipilot ADR-0042): OxiBoot for a firmware
  // update (param1 3), the chip's ROM loader only for OxiBoot itself
  // (param1 97), each behind its own confirmation.
  // A restart stops the flight software: refused here while the vehicle is
  // or was last seen armed, with the reason and what to do instead
  // (MIL-STD-1472H 5.7.19.5.4.1, 5.7.19.5.4.2).
  const restartRefused = (label) => {
    if (!armedLatch) return false;
    toast(label + ": not sent, the vehicle is armed. Land and disarm first.", "warn", { key: label, sticky: true });
    addEvents([{ time_us: lastFrame ? lastFrame.time_us : 0, kind: "Rejected", text: label + " not sent: vehicle armed (land and disarm first)" }]);
    return true;
  };
  // Restart board (the ribbon's BOARD group): asks first, refused while
  // armed (MIL-STD-1472H 5.7.19.3.1, 5.7.19.5.4.1). Restarts into the
  // bootloader or the chip's loader are on SETUP -> Firmware -> Recovery.
  $("btn-reboot").addEventListener("click", async () => {
    if (restartRefused("Restart board")) return;
    const ok = await window.OxiDialog.confirm({ title: "RESTART THE BOARD", danger: true, confirm: "Restart",
      text: "The flight software stops and starts again; the link drops for a few seconds and comes back by itself. Settings that apply at start take effect.",
      rows: stateRows() });
    if (ok) send({ kind: "reboot" }, $("btn-reboot"), "Restart board");
  });
  // Stabilize leaves height and position to the pilot's sticks: chosen
  // while the vehicle is (or was last seen) armed, it asks first
  // (MIL-STD-1472H 5.12.3.4.12.7, 5.7.19.3.1). The other modes hold the
  // vehicle on their own and are sent at once, as before.
  for (const b of document.querySelectorAll("#mode-buttons .rbtn")) {
    b.addEventListener("click", async () => {
      const mode = b.dataset.mode, label = MODE_LABEL[mode] || mode;
      const plane = VC.isPlane(VC.get());
      if (mode === "Stabilize" && armedLatch) {
        const ok = await window.OxiDialog.confirm({ title: "SWITCH TO STABILIZE", danger: true, confirm: "STABILIZE",
          text: plane
            ? "Stabilize holds the wings level only: height, speed and throttle come from the RC sticks. Without a pilot on the sticks the plane can stall or descend."
            : "Stabilize holds attitude only: height and position come from the RC sticks. Without a pilot on the sticks the vehicle drifts and can fall.",
          rows: stateRows() });
        if (!ok) return;
      }
      // The plane's Manual levels nothing: asked first as well.
      if (mode === "Manual" && armedLatch) {
        const ok = await window.OxiDialog.confirm({ title: "SWITCH TO MANUAL", danger: true, confirm: "MANUAL",
          text: "Manual drives the control surfaces and the motor straight from the RC sticks: nothing levels the plane. Without a pilot on the sticks it falls.",
          rows: stateRows() });
        if (!ok) return;
      }
      send({ kind: "mode", mode }, b, label);
    });
  }
  $("btn-connect").addEventListener("click", async () => {
    // Connected or waiting: the button closes the link (releases the port).
    const open = lastFrame && lastFrame.source !== "none";
    // Closing the link of a vehicle seen armed asks first (MIL-STD-1472H
    // 5.7.19.3.1): its failsafe takes over once the GCS heartbeat stops.
    if (open && armedLatch && window.OxiDialog) {
      const ok = await window.OxiDialog.confirm({ title: "DISCONNECT WHILE ARMED", danger: true, confirm: "DISCONNECT",
        text: "The vehicle is (or was last seen) armed. Once the link closes OxiDeck no longer sees it and its heartbeat stops: a vehicle without RC (RC_NEED 0) lands by itself after 3 s.",
        rows: stateRows() });
      if (!ok) return;
    }
    const kind = open ? "none" : $("source-select").value;
    const addr = kind === "serial" ? $("source-port").value
      : kind === "ble" ? $("source-ble").value : $("source-addr").value.trim();
    if (kind === "serial" && !addr && !open) {
      addEvents([{ time_us: lastFrame ? lastFrame.time_us : 0, kind: "Rejected", text: "No serial port found; plug in the flight controller" }]);
      return;
    }
    if (kind === "ble" && !addr && !open) {
      addEvents([{ time_us: lastFrame ? lastFrame.time_us : 0, kind: "Rejected", text: "No Bluetooth device chosen: wait for the scan to end or open the Device list to scan again (device on, USB cable out)" }]);
      return;
    }
    if (kind === "serial" && addr) { try { localStorage.setItem("oxideck.port", addr); } catch (e) { /* optional */ } }
    if (kind === "ble" && addr) { try { localStorage.setItem("oxideck.ble", addr); } catch (e) { /* optional */ } }
    const err = await window.OxiBridge.selectSource(kind, addr);
    // In the app the back end logs the failure itself ("Could not switch source").
    if (err && window.OxiBridge.kind !== "tauri") addEvents([{ time_us: lastFrame ? lastFrame.time_us : 0, kind: "Rejected", text: err }]);
  });
  // Serial port picker: the list follows plugging and unplugging; the last
  // port used is chosen again when present, else a newly appeared one.
  let knownPorts = [];
  async function refreshPorts() {
    // While a flash runs the board is in its bootloader, off its port: the
    // choice stays on its port and another port is not picked meanwhile.
    if (firmware.busy()) return;
    const list = await window.OxiBridge.serialPorts();
    const sel = $("source-port");
    if (JSON.stringify(list) === JSON.stringify(knownPorts)) return;
    const fresh = list.find((p) => !knownPorts.includes(p));
    let want = sel.value;
    let saved = null;
    try { saved = localStorage.getItem("oxideck.port"); } catch (e) { /* optional */ }
    if (!list.includes(want)) want = list.includes(saved) ? saved : fresh || list[0] || "";
    else if (knownPorts.length > 0 && fresh) want = fresh;
    knownPorts = list;
    sel.innerHTML = list.length ? list.map((p) => '<option value="' + p + '">' + p + "</option>").join("")
      : '<option value="">no port found</option>';
    sel.value = want;
  }
  refreshPorts();
  setInterval(() => { if ($("source-select").value === "serial") refreshPorts(); }, 1500);
  $("source-port").addEventListener("mousedown", refreshPorts);

  $("source-select").addEventListener("change", (e) => {
    const serial = e.target.value === "serial", ble = e.target.value === "ble";
    $("field-port").hidden = !serial;
    $("field-addr").hidden = serial || ble;
    $("field-ble").hidden = !ble;
    if (serial) refreshPorts();
    if (ble) scanBle();
  });
  // Bluetooth LE device picker, like the port picker: a scan starts when
  // Bluetooth LE is chosen and when the list is opened, never in the
  // background, never while another source is chosen or a link is open, and
  // not again within one scan time of the last one. The last device used is
  // chosen again when it shows up.
  const BLE_SCAN_MS = 2500;
  let bleScanning = false, bleScannedAt = 0;
  async function scanBle() {
    const open = lastFrame && lastFrame.source !== "none";
    if (bleScanning || open || $("source-select").value !== "ble") return;
    if (Date.now() - bleScannedAt < BLE_SCAN_MS) return;
    bleScanning = true;
    const sel = $("source-ble");
    sel.innerHTML = '<option value="">scanning...</option>';
    const r = await window.OxiBridge.bleScan();
    bleScanning = false;
    bleScannedAt = Date.now();
    const t = lastFrame ? lastFrame.time_us : 0;
    if (r.error) addEvents([{ time_us: t, kind: "Rejected", text: "Bluetooth scan: " + r.error }]);
    let saved = null;
    try { saved = localStorage.getItem("oxideck.ble"); } catch (e) { /* optional */ }
    const esc = (x) => String(x).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" }[c]));
    sel.innerHTML = r.devices.length
      ? r.devices.map((d) => '<option value="' + esc(d.choice) + '">' + esc(d.name || d.id) + " · " + esc(d.profile) + (d.rssi != null ? " (" + d.rssi + " dBm)" : "") + "</option>").join("")
      : '<option value="">no device found</option>';
    if (r.devices.some((d) => d.choice === saved)) sel.value = saved;
    if (!r.error) addEvents([{ time_us: t, kind: "Link", text: "Bluetooth scan: " + r.devices.length + " device(s) found" }]);
  }
  $("source-ble").addEventListener("mousedown", scanBle);
  $("source-ble").addEventListener("focus", scanBle);

  // ---------- FLY: actions, Stop motors, link quality ----------
  // What the fly view shows besides the frame (fly_status): the Bluetooth
  // LE link quality for the status bar, the vehicle's TKO_ALT_MAX for Take
  // off, whether Stop motors is still repeating.
  let flyStatus = null;
  async function flyTick() {
    flyStatus = await window.OxiBridge.flyStatus();
    const link = flyStatus && flyStatus.link;
    $("sb-quality-item").hidden = !link;
    if (link) $("sb-quality").textContent = link.connected ? (link.quality_pct == null ? "-" : link.quality_pct + " %") : "off";
  }
  setInterval(flyTick, 500);
  $("btn-takeoff").addEventListener("click", () => {
    const h = flyStatus && flyStatus.tko_alt_max_m;
    if (h == null) {
      answers.set($("btn-takeoff"), { text: "Take off: the vehicle's TKO_ALT_MAX is not read yet (parameters loading)", ok: false, until: performance.now() + ANSWER_SHOW_MS });
      showAnswers();
      return;
    }
    window.OxiDialog.confirm({ title: "TAKE OFF TO " + h.toFixed(2) + " M", danger: true, confirm: "TAKE OFF",
      text: "The vehicle climbs to its TKO_ALT_MAX in altitude hold and holds there; Land brings it down, Stop motors stops the motors at once. Nobody near the propellers.",
      rows: stateRows() }).then((ok) => { if (ok) send({ kind: "takeoff", heightM: h }, $("btn-takeoff"), "Take off"); });
  });
  $("btn-land").addEventListener("click", () => send({ kind: "land" }, $("btn-land"), "Land"));
  // The emergency group (#emerg): the same commands as the FLY ribbon's
  // Land and Return, on every tab while the vehicle is or was last seen
  // armed; STOP MOTORS with it, always on FLY.
  $("em-land").dataset.tip = "Land where it is (NAV_LAND)";
  $("em-rtl").dataset.tip = "Return to launch (mode 6)";
  $("em-land").addEventListener("click", () => send({ kind: "land" }, $("em-land"), "Land"));
  $("em-rtl").addEventListener("click", () => send({ kind: "mode", mode: "ReturnToLaunch" }, $("em-rtl"), MODE_LABEL.ReturnToLaunch || "Return"));
  function emergency() {
    const lf = lastFrame;
    const armed = !!(lf && lf.source !== "none" && armedLatch) || !!(flyStatus && flyStatus.stopping_motors);
    const fly = $("app").dataset.view === "flight";
    $("em-land").hidden = !armed;
    // A vehicle without a Return mode (the plane, Oxipilot ADR-0052) has no RETURN button.
    $("em-rtl").hidden = !armed || !!(lf && Array.isArray(lf.modes) && lf.source !== "none" && !lf.modes.includes("ReturnToLaunch"));
    $("btn-stop").hidden = !fly && !armed;
    $("emerg").hidden = $("em-land").hidden && $("btn-stop").hidden;
  }
  // Stop motors: guarded but fast. Press and hold for STOP_HOLD_MS (the
  // fill shows the progress); releasing earlier does nothing. Space or
  // Enter held on the focused button do the same. No dialog: it must work
  // in an emergency, in one movement.
  const STOP_HOLD_MS = 600;
  let stopHold = null;
  function stopBegin() {
    const b = $("btn-stop");
    if (b.disabled || stopHold) return;
    const t0 = performance.now();
    // The timer decides; the animation frame only draws the fill.
    const step = () => {
      if (!stopHold) return;
      b.style.setProperty("--hold", Math.min(1, (performance.now() - t0) / STOP_HOLD_MS).toFixed(3));
      stopHold.raf = requestAnimationFrame(step);
    };
    stopHold = { raf: requestAnimationFrame(step), timer: setTimeout(() => {
      if (!stopHold) return;
      cancelAnimationFrame(stopHold.raf); stopHold = null;
      b.style.setProperty("--hold", "0");
      stopFire();
    }, STOP_HOLD_MS) };
    b.classList.add("holding");
  }
  function stopEnd() {
    const b = $("btn-stop");
    if (stopHold) { cancelAnimationFrame(stopHold.raf); clearTimeout(stopHold.timer); stopHold = null; }
    b.classList.remove("holding");
    b.style.setProperty("--hold", "0");
  }
  async function stopFire() {
    $("btn-stop").classList.remove("holding");
    const err = await window.OxiBridge.stopMotors();
    toast("Stop motors: " + (err || "forced disarm sent; repeating until the vehicle reports disarmed"), err ? "bad" : "warn", { key: "Stop motors", sticky: !!err });
    if (err) addEvents([{ time_us: lastFrame ? lastFrame.time_us : 0, kind: "Rejected", text: "Stop motors not sent: " + err }]);
    flyTick();
  }
  {
    const b = $("btn-stop");
    b.addEventListener("pointerdown", (e) => {
      if (e.button !== 0) return;
      try { b.setPointerCapture(e.pointerId); } catch (x) { /* a pointer the page cannot capture */ }
      stopBegin();
    });
    for (const ev of ["pointerup", "pointercancel", "lostpointercapture"]) b.addEventListener(ev, stopEnd);
    b.addEventListener("keydown", (e) => { if ((e.key === " " || e.key === "Enter") && !e.repeat) { e.preventDefault(); stopBegin(); } else if (e.key === " " || e.key === "Enter") e.preventDefault(); });
    b.addEventListener("keyup", (e) => { if (e.key === " " || e.key === "Enter") { e.preventDefault(); stopEnd(); } });
    b.addEventListener("blur", stopEnd);
    b.addEventListener("click", (e) => e.preventDefault());
  }

  $("btn-follow").addEventListener("click", () => {
    if (mapView.visible) { mapView.setFollow(!mapView.follow); $("btn-follow").classList.toggle("active", mapView.follow); return; }
    view.follow = !view.follow; $("btn-follow").classList.toggle("active", view.follow);
  });
  $("btn-clear-trail").addEventListener("click", () => { view.clearTrail(); mapView.clearTrail(); });
  // Side panel and timeline: closed by default so the view has the screen;
  // the choice is kept on this computer.
  function setDetails(on) {
    $("details").hidden = !on;
    $("btn-details").setAttribute("aria-expanded", String(on));
    store("oxideck.view.details", on ? "1" : "0");
  }
  function setTimeline(on) {
    // Closing it returns to live: the history is browsed in the timeline.
    if (!on && !live) setLive(true);
    $("app").classList.toggle("tl-open", on);
    $("btn-timeline").setAttribute("aria-expanded", String(on));
    store("oxideck.view.timeline", on ? "1" : "0");
  }
  $("btn-details").addEventListener("click", () => setDetails($("details").hidden));
  $("details-close").addEventListener("click", () => setDetails(false));
  $("btn-timeline").addEventListener("click", () => setTimeline(!$("app").classList.contains("tl-open")));
  try {
    setDetails(localStorage.getItem("oxideck.view.details") === "1");
    setTimeline(localStorage.getItem("oxideck.view.timeline") === "1");
  } catch (e) { setDetails(false); setTimeline(false); }
  // The source fields open from one button; it shows the choice.
  const SOURCE_SHORT = { mavlink: "UDP", serial: "USB", ble: "BLE" };
  function sourceSummary() {
    const k = $("source-select").value;
    if (k === "serial" && firmware.busy()) { $("source-sum").textContent = "USB bootloader"; return; }
    const t = k === "serial" ? $("source-port").value : k === "ble" ? ($("source-ble").selectedOptions[0] || {}).text || "" : $("source-addr").value;
    $("source-sum").textContent = SOURCE_SHORT[k] + (t && !/^(no |not |scanning)/.test(t) ? " " + t.split(" · ")[0] : "");
  }
  function sourcePop(on) {
    $("source-pop").hidden = !on;
    $("btn-source").setAttribute("aria-expanded", String(on));
    if (!on) sourceSummary();
  }
  $("btn-source").addEventListener("click", (e) => { e.stopPropagation(); sourcePop($("source-pop").hidden); });
  $("source-pop").addEventListener("click", (e) => e.stopPropagation());
  document.addEventListener("click", () => { if (!$("source-pop").hidden) sourcePop(false); });
  window.addEventListener("keydown", (e) => { if (e.key === "Escape" && !$("source-pop").hidden) sourcePop(false); });
  for (const id of ["source-select", "source-port", "source-ble", "source-addr"]) $(id).addEventListener("change", sourceSummary);
  setInterval(sourceSummary, 1500); // the port list follows plugging
  $("view-home").addEventListener("click", () => view.home());
  // ---------- 3D view: camera modes, layers, instruments ----------
  const camButtons = document.querySelectorAll("#navbar [data-cam]");
  const markCam = (m) => camButtons.forEach((x) => x.classList.toggle("active", x.dataset.cam === m));
  let camera3d = "free";
  view.onCameraChange = (m) => { camera3d = m; if (!mapView.visible) markCam(m); store("oxideck.view.camera", m); };
  // Map on: the 3D scene and its view-only controls give way to the map;
  // the instruments (numbers, compass, horizon) stay on top of it.
  function setMap(on) {
    mapView.show(on);
    traffic.redraw();
    for (const id of ["scene", "view-home", "gridscale"]) $(id).hidden = on;
    if (on) $("offscreen").hidden = true;
    $("btn-map").classList.toggle("active", on);
    if (on) camButtons.forEach((x) => x.classList.remove("active")); else markCam(camera3d);
    $("btn-follow").classList.toggle("active", on ? mapView.follow : view.follow);
    store("oxideck.view.map", on ? "1" : "0");
  }
  camButtons.forEach((b) => b.addEventListener("click", () => { setMap(false); view.setCamera(b.dataset.cam); }));
  $("btn-map").addEventListener("click", () => setMap(!mapView.visible));
  const fillProviders = (list) => {
    const sel = $("map-provider");
    sel.innerHTML = list.map((p) => '<option value="' + esc(p.id) + '">' + esc(p.name) + "</option>").join("");
    sel.value = mapView.provider() || "";
  };
  $("map-provider").addEventListener("change", (e) => mapView.setProvider(e.target.value));
  $("map-provider").addEventListener("focus", () => fillProviders(mapView.providers()));
  $("btn-offline").addEventListener("click", () => { $("layers").hidden = true; if (!mapView.visible) setMap(true); mapView.offlinePanel(); });
  mapView.loadProviders().then(fillProviders);
  for (const b of document.querySelectorAll("#navbar [data-nav]")) {
    b.addEventListener("click", () => {
      const n = b.dataset.nav;
      const target = mapView.visible ? mapView : view;
      if (n === "zoom-in") target.zoom(0.8);
      else if (n === "zoom-out") target.zoom(1.25);
      else if (n === "fit") target.fit();
    });
  }
  const setLayers = (on) => { $("layers").hidden = !on; $("btn-layers").setAttribute("aria-expanded", String(on)); };
  $("btn-layers").addEventListener("click", (e) => { e.stopPropagation(); setLayers($("layers").hidden); });
  $("layers").addEventListener("click", (e) => e.stopPropagation());
  document.addEventListener("click", () => setLayers(false));
  const LAYERS = ["grid", "rings", "trail", "dropline", "mission", "hud", "compass", "horizon"];
  const sceneOpts = () => {
    const o = {};
    for (const k of LAYERS) o[k] = $("opt-" + k).checked;
    view.show(o);
    mapView.layers({ trail: o.trail, mission: o.mission });
    $("hud").hidden = !o.hud; $("compass").hidden = !o.compass; $("horizon").hidden = !o.horizon;
    store("oxideck.view.layers", JSON.stringify(o));
  };
  try {
    const saved = JSON.parse(localStorage.getItem("oxideck.view.layers") || "{}");
    for (const k of LAYERS) if (typeof saved[k] === "boolean") $("opt-" + k).checked = saved[k];
  } catch (e) { /* storage off or damaged: defaults */ }
  LAYERS.forEach((k) => $("opt-" + k).addEventListener("change", sceneOpts));
  // Compass tape: a tick every 10 degrees, a label every 30, two turns wide
  // so any heading has tape on both sides.
  {
    let t = "";
    for (let d = -180; d <= 540; d += 10) {
      const x = (d + 180) * COMPASS_PX, n = ((d % 360) + 360) % 360;
      t += '<em' + (n % 30 === 0 ? ' class="big"' : "") + ' style="left:' + x + 'px"></em>';
      if (n % 30 === 0) {
        const card = { 0: "N", 90: "E", 180: "S", 270: "W" }[n];
        t += '<span' + (card ? ' class="card"' : "") + ' style="left:' + x + 'px">' + (card || String(n).padStart(3, "0")) + "</span>";
      }
    }
    $("compass-tape").innerHTML = t;
    $("compass-tape").style.transform = "translateX(" + (140 - 180 * COMPASS_PX) + "px)";
  }
  window.addEventListener("keydown", (e) => {
    const t = e.target.tagName;
    if (t === "INPUT" || t === "SELECT" || t === "TEXTAREA" || e.ctrlKey || e.altKey || e.metaKey) return;
    if ($("workspace").hidden) return;
    if (e.key === "1") { setMap(false); view.setCamera("chase"); }
    else if (e.key === "2") { setMap(false); view.setCamera("top"); }
    else if (e.key === "3") { setMap(false); view.setCamera("free"); }
    else if (e.key === "4") setMap(true);
    else if (e.key === "f" || e.key === "F") (mapView.visible ? mapView : view).fit();
    else if (e.key === "h" || e.key === "H") (mapView.visible ? mapView : view).home();
  });
  sceneOpts();
  view.setMission(mission.route());
  mapView.setMission(mission.route());
  try {
    const m = localStorage.getItem("oxideck.view.camera");
    if (m === "chase" || m === "top") view.setCamera(m);
    if (localStorage.getItem("oxideck.view.map") === "1") setMap(true);
  } catch (e) { /* storage off: free camera */ }
  // Theme (js/theme.js; SETTINGS -> THEME and the header toggle): the views
  // that keep colours repaint. The live charts read them on every frame.
  window.OxiTheme.onChange(() => {
    view.setTheme();
    mapView.themeChanged();
    mission.themeChanged();
    logview.themeChanged();
    redraw();
  });

  // ---------- SETTINGS -> ALERTS and BATTERY ----------
  {
    const c = window.OxiSound.config;
    $("snd-on").checked = c.on; $("snd-vol").value = String(Math.round(c.volume * 100)); $("snd-voice").checked = c.voice;
    const apply = () => {
      window.OxiSound.set({ on: $("snd-on").checked, volume: Number($("snd-vol").value) / 100, voice: $("snd-voice").checked });
      window.OxiAlerts.resound();
    };
    for (const id of ["snd-on", "snd-vol", "snd-voice"]) $(id).addEventListener("change", apply);
    $("snd-test").addEventListener("click", () => window.OxiSound.test("warning"));
    $("snd-test-caution").addEventListener("click", () => window.OxiSound.test("caution"));
    // The caution sound is off: said in the header (MIL-STD-1472H 5.3.1.9).
    const sndBadge = (cfg) => { $("snd-off-badge").hidden = cfg.on; };
    sndBadge(c);
    window.OxiSound.onChange(sndBadge);
    $("lim-alt").value = String(limits.alt_m); $("lim-dist").value = String(limits.dist_m);
    // Entries are accepted or refused out loud, and a refused one puts the
    // value in effect back in the field, so the field never shows a limit
    // that is not used. An empty field is refused, not read as 0 (off)
    // (MIL-STD-1472H 5.1.3.11.1.2, 5.1.3.11.1.5).
    const numIn = (id) => { const s = $(id).value.trim(); return s === "" ? NaN : Number(s); };
    const applyLim = () => {
      const h = numIn("lim-alt"), d = numIn("lim-dist");
      if (!(h >= 0 && h <= 10000 && d >= 0 && d <= 100000)) {
        $("lim-alt").value = String(limits.alt_m); $("lim-dist").value = String(limits.dist_m);
        toast("Limits not changed: height 0 .. 10000 m, distance 0 .. 100000 m (0: off). Kept " + limits.alt_m + " m / " + limits.dist_m + " m", "warn");
        return;
      }
      limits.alt_m = h; limits.dist_m = d;
      store(LIM_KEY, JSON.stringify(limits));
      toast("Limits saved: height " + h + " m, distance " + d + " m" + (h === 0 || d === 0 ? " (0: that caution is off)" : ""), "ok");
    };
    $("lim-alt").addEventListener("change", applyLim); $("lim-dist").addEventListener("change", applyLim);
    // SETTINGS -> REFERENCE -> Abbreviations.
    const abbrev = (open) => { $("abbrev-dlg").hidden = !open; };
    $("btn-abbrev").addEventListener("click", () => abbrev(true));
    $("abbrev-close").addEventListener("click", () => abbrev(false));
    $("abbrev-dlg").addEventListener("click", (e) => { if (e.target === $("abbrev-dlg")) abbrev(false); });
    window.addEventListener("keydown", (e) => { if (e.key === "Escape") abbrev(false); });
    $("bat-warn").value = String(batSettings.warn_v); $("bat-crit").value = String(batSettings.crit_v);
    const applyBat = () => {
      const w = numIn("bat-warn"), cv = numIn("bat-crit");
      if (!(w >= 2.8 && w <= 4.2 && cv >= 2.5 && cv <= w)) {
        $("bat-warn").value = String(batSettings.warn_v); $("bat-crit").value = String(batSettings.crit_v);
        toast("Battery limits not changed: caution 2.8 .. 4.2 V, warning 2.5 V .. the caution value. Kept " + batSettings.warn_v + " / " + batSettings.crit_v + " V", "warn");
        return;
      }
      batSettings.warn_v = w; batSettings.crit_v = cv;
      store(BAT_KEY, JSON.stringify(batSettings));
      toast("Battery limits saved: caution " + w + " V, warning " + cv + " V per cell", "ok");
    };
    $("bat-warn").addEventListener("change", applyBat); $("bat-crit").addEventListener("change", applyBat);
  }

  // ---------- browser tree ----------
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
  }
  document.querySelector('.tree .node[data-sel="vehicle"]').classList.add("sel");

  // ---------- ANALYZE: flight log / logs on the vehicle ----------
  function showAnalyze(name) {
    if (!document.querySelector('#anav [data-asec="' + name + '"]')) name = "flight-log";
    for (const b of document.querySelectorAll("#anav [data-asec]")) b.classList.toggle("active", b.dataset.asec === name);
    $("lv-main").hidden = name !== "flight-log";
    for (const d of document.querySelectorAll(".asec")) d.hidden = d.dataset.asec !== name;
    store("oxideck.analyze.section", name);
    if (name === "vehicle-logs") vehicle.shown(); else if (!$("log-view").hidden) logview.shown();
  }
  for (const b of document.querySelectorAll("#anav [data-asec]")) b.addEventListener("click", () => showAnalyze(b.dataset.asec));
  // The log viewer rewrites its empty-state text, so the link is delegated.
  document.addEventListener("click", (e) => {
    if (e.target instanceof HTMLElement && e.target.id === "lv-to-vehicle-logs") { e.preventDefault(); showAnalyze("vehicle-logs"); }
  });
  let analyzeSection = "flight-log";
  try { analyzeSection = localStorage.getItem("oxideck.analyze.section") || analyzeSection; } catch (e) { /* optional */ }
  showAnalyze(analyzeSection);

  // ---------- start ----------
  if (window.OxiBridge.kind === "browser") $("source-badge").hidden = false;
  renderProps(null);
  // Deep link for previews and screenshots: #setup, #setup/<page> (e.g.
  // #setup/osd), #plan, #plan/example, #fly, #analyze,
  // #analyze/vehicle-logs, #settings. The names of the views before the
  // 2026-11 restructure (#vehicle, #mission, #flight, #log, #vehicle/logs)
  // still work.
  const hash = location.hash.slice(1).split("/");
  const TAB_OF = { setup: "vehicle", plan: "mission", fly: "flight", analyze: "log" };
  if (hash[0] === "vehicle" && hash[1] === "logs") { hash[0] = "log"; hash[1] = "vehicle-logs"; }
  const tab = TAB_OF[hash[0]] || hash[0];
  if (["flight", "mission", "vehicle", "log", "settings"].includes(tab)) selectTab(tab);
  if (tab === "mission" && hash[1] === "example") mission.example();
  if (tab === "vehicle" && hash[1]) vehicle.show(hash[1]);
  if (tab === "log" && hash[1]) showAnalyze(hash[1]);
  window.OxiBridge.init(onFrame, addEvents, (list) => vehicle.status(list)).catch((e) => {
    addEvents([{ time_us: 0, kind: "Rejected", text: "Bridge failed to start: " + e }]);
  });
})();

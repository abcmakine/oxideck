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

  const view = window.OxiViewport.create($("scene"), $("viewcube"), { arrow: $("offscreen"), scale: $("gridscale"),
    overlays: "#pfd > :not([hidden]), #compass:not([hidden]), #viewcube, #view-home, #traffic-list:not([hidden]), #navbar, #layers:not([hidden]), #gridscale, #replay-banner:not([hidden])" });
  const charts = window.OxiCharts.create($("charts"));
  const mission = window.OxiMission.create();
  const vehicle = window.OxiVehicle.create();
  const osd = window.OxiOsd.create();
  const boardAlign = window.OxiBoardAlign.create();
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
  // Traffic alert levels go to the alert area too: an advisory (TA) is a
  // caution, a warning (RA) a warning. Shown or not on the map.
  window.OxiBridge.onTraffic((s) => {
    traffic.update(s);
    const list = [];
    for (const e of (s && s.entries) || []) {
      if (e.stale || (e.level !== "advisory" && e.level !== "warning")) continue;
      const who = e.callsign || e.icao;
      const d = e.distance_m == null ? "" : " at " + (e.distance_m >= 1000 ? (e.distance_m / 1000).toFixed(1) + " km" : Math.round(e.distance_m) + " m");
      list.push({ key: e.icao, level: e.level === "warning" ? "warning" : "caution", text: "Traffic " + (e.level === "warning" ? "RA" : "TA") + ": " + who + d });
    }
    window.OxiAlerts.set("traffic", list);
  });
  $("opt-traffic").checked = traffic.shown;
  $("opt-traffic").addEventListener("change", (e) => traffic.setShown(e.target.checked));
  mapView.onFollowChange = (on) => { if (mapView.visible) $("btn-follow").classList.toggle("active", on); };
  view.onFollowChange = (on) => $("btn-follow").classList.toggle("active", on);
  $("btn-follow").classList.add("active");

  // ---------- helpers ----------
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

  // Alerts that need action, for the alert area in the header
  // (js/alerts.js). The same conditions as before the 2026-11 themes, now
  // with a level: warning (immediate action), caution, advisory.
  function alerts(f) {
    const a = [];
    if (f.source !== "none" && !f.logging) a.push({ key: "gcs-log", level: "caution", text: "GCS log not recording: arming is blocked" });
    if (isLive(f) && f.vehicle_critical) a.push({ key: "critical", level: "warning", text: "Vehicle CRITICAL" + (f.status_text ? ": " + f.status_text : "") + " (details: SETUP tab)" });
    // An unknown percentage (MAVLink -1) is no reason for an alert.
    if (rep(f, "battery_pct") && f.battery_pct < 30) a.push({ key: "battery", level: "caution", text: "Battery low: " + f.battery_pct.toFixed(0) + " %" });
    // A source is chosen but no vehicle data flows (the Connect button and
    // the status bar show it too). No source at all is the normal start.
    if (f.source !== "none" && f.link !== "Connected") a.push({ key: "link", level: "caution", text: "No vehicle data: " + (LINK_LABEL[f.link] || f.link) });
    if (f.source !== "none" && f.params_total > 0 && f.params_received < f.params_total) {
      a.push({ key: "params", level: "advisory", text: "Parameters loading " + f.params_received + "/" + f.params_total + ": commands wait" });
    }
    return a;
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
        ["Height", pos ? num(alt, 2, "m") : null]]);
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
      html += group("BARO", [["Height", pos ? num(alt, 2, "m") : null], ["Climb", pos ? num(vs, 2, "m/s") : null], ["Health", null]]);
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
    $("sb-link").textContent = LINK_LABEL[lf.link] + " · " + (lf.source !== "none" && linkInfo && linkInfo.kind !== "none"
      ? LINK_KIND[linkInfo.kind] + (linkInfo.target ? " " + linkTarget(linkInfo) : "") : lf.source);
    // Dark cockpit: no source is the calm start (grey); only a chosen
    // source without data draws the eye.
    $("sb-link-dot").className = "dot " + (lf.source === "none" ? "" : lf.link === "Connected" ? "ok" : lf.link === "Waiting" ? "warn" : "bad");
    const lon = isLive(lf);
    $("sb-mode").textContent = lon && rep(lf, "mode") ? MODE_LABEL[lf.mode] || lf.mode : "-";
    const arm = $("sb-arm");
    // Without a live link the arm state is unknown, not "disarmed".
    arm.textContent = !lon ? "ARM ?" : lf.armed ? "ARMED" : "DISARMED";
    arm.className = !lon ? "stale" : lf.armed ? "armed" : "disarmed";
    arm.title = lon ? "" : "No vehicle data: the last known state is not shown";
    // Primary flight data block (top left of the view): mode, arm, battery, link.
    $("pfd-mode").textContent = $("sb-mode").textContent;
    const pa = $("pfd-arm");
    pa.textContent = !lon ? "?" : lf.armed ? "ARMED" : "DISARMED";
    pa.className = arm.className;
    const pb = $("pfd-batt");
    pb.textContent = !rep(lf, "battery") ? "-" : lf.battery_v.toFixed(1) + " V" + (rep(lf, "battery_pct") ? " " + lf.battery_pct.toFixed(0) + " %" : "");
    pb.className = rep(lf, "battery_pct") && lf.battery_pct < 30 ? "warn" : "";
    const pl = $("pfd-link");
    pl.textContent = lf.source === "none" ? "none" : LINK_LABEL[lf.link] || lf.link;
    pl.className = lf.source !== "none" && lf.link !== "Connected" ? "warn" : "";
    window.OxiAlerts.set("vehicle", alerts(lf));
    // SYS_STATUS voltage; per cell when BAT_CELLS sets the count (0: the
    // vehicle counts the cells itself and does not report the count).
    $("sb-batt").textContent = !rep(lf, "battery") ? "-"
      : (rep(lf, "battery_pct") ? lf.battery_pct.toFixed(0) + " % · " : "") + lf.battery_v.toFixed(2) + " V" +
        (lf.battery_cells > 0 ? " · " + lf.battery_cells + "S " + (lf.battery_v / lf.battery_cells).toFixed(2) + " V/cell" : "");
    // ACTIONS and Stop motors need a live link and an armed vehicle (the
    // vehicle takes off only armed and on the ground; it refuses Land
    // while disarmed).
    const why = !lon ? "no live link to the vehicle" : !lf.armed ? "the vehicle is disarmed: arm first" : "";
    for (const [id, tip] of [["btn-takeoff", "Take off: the vehicle climbs to its TKO_ALT_MAX (asks first)"],
      ["btn-land", "Land where it is (NAV_LAND)"],
      ["btn-stop", "Stop motors: forced disarm at once, repeated until the vehicle reports disarmed (at most 2 s); no confirmation, a flying vehicle falls"]]) {
      const b = $(id);
      b.disabled = !!why && !(id === "btn-stop" && flyStatus && flyStatus.stopping_motors);
      if (!answers.has(b)) b.dataset.tip = why ? b.querySelector("span").textContent + " is not available: " + why : tip;
    }
    showAnswers();
    $("sb-runtime").textContent = "t = " + fmtTime(lf.time_us);
    // Parameter download on connect: commands wait until it is complete.
    const pt = lf.params_total, pr = lf.params_received;
    const sp = $("sb-params");
    sp.textContent = pt > 0 ? (pr < pt ? "loading " + pr + "/" + pt : pt + " loaded") : lf.source === "none" ? "-" : "waiting";
    sp.className = pt > 0 && pr >= pt ? "ok" : lf.source === "none" ? "" : "warn";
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
  function onFrame(f) {
    // Time can go back when the source changes: reset the history.
    if (lastFrame && (f.time_us < lastFrame.time_us || f.source !== lastFrame.source)) {
      history.length = 0; view.clearTrail(); mapView.clearTrail(); setLive(true);
    }
    const sourceChanged = !lastFrame || f.source !== lastFrame.source;
    lastFrame = f;
    if (sourceChanged) syncLink();
    showLink(f);
    history.push(f);
    if (history.length > HISTORY_MAX) { history.shift(); if (cursor > 0) cursor--; }
    rateCount++;
    vehicle.update(f);
    osd.update(f);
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
    // SETTINGS changes the 3D scene, so it keeps the FLY workspace.
    const v = name === "settings" ? "flight" : name;
    $("app").dataset.view = v;
    if (v === "flight") { view.setMission(mission.route()); mapView.setMission(mission.route()); }
    if (name === "settings") mapSettings.refresh();
    document.querySelectorAll("main.view").forEach((m) => { m.hidden = m.dataset.view !== v; });
    if (v === "mission") mission.shown();
    if (v === "vehicle") { vehicle.shown(); osd.shown(); boardAlign.shown(); }
    // ANALYZE shows the log viewer or the vehicle's logs (its own menu).
    if (v === "log" && !$("lv-main").hidden) logview.shown(); else logview.hidden();
    if (v === "log" && $("lv-main").hidden) vehicle.shown();
  }
  for (const t of document.querySelectorAll(".tab")) t.addEventListener("click", () => selectTab(t.dataset.tab));

  // ---------- ribbon ----------
  // The bridge resolves when the vehicle answers; the back end logs every
  // refusal and "no answer" in the event log, and the button that sent the
  // command shows the answer for a few seconds (class and tooltip).
  const ANSWER_SHOW_MS = 5000;
  const answers = new Map(); // button -> { text, ok, until }
  function showAnswers() {
    const now = performance.now();
    for (const b of document.querySelectorAll("#ribbon .rbtn[data-tip]")) {
      const a = answers.get(b);
      const fresh = a && a.until > now;
      if (a && !fresh) answers.delete(b);
      b.classList.toggle("answer-ok", !!fresh && a.ok);
      b.classList.toggle("answer-bad", !!fresh && !a.ok);
      b.title = fresh ? a.text : b.dataset.tip;
    }
  }
  async function send(cmd, btn, label) {
    const err = await window.OxiBridge.command(cmd);
    if (err && window.OxiBridge.kind === "tauri") console.warn(err);
    if (btn) {
      answers.set(btn, { text: label + ": " + (err || "accepted by the vehicle"), ok: !err, until: performance.now() + ANSWER_SHOW_MS });
      showAnswers();
    }
    return err;
  }
  $("btn-arm").addEventListener("click", () => {
    if (confirm("Arm the vehicle? The motors start spinning. Make sure nobody is near the propellers.")) send({ kind: "arm" }, $("btn-arm"), "Arm");
  });
  // A disarm the vehicle denies (Oxipilot: it is in the air) is offered
  // again as a forced one, behind its own confirmation.
  $("btn-disarm").addEventListener("click", async () => {
    const err = await send({ kind: "disarm" }, $("btn-disarm"), "Disarm");
    if (err !== window.OxiBridge.denied) return;
    if (!confirm("The vehicle refused to disarm: it reports that it is in the air.\n\n" +
      "FORCE DISARM? The motors stop at once. If the vehicle is flying, it falls.")) return;
    send({ kind: "force_disarm" }, $("btn-disarm"), "Force disarm");
  });
  // Two restarts into a loader (Oxipilot ADR-0042): OxiBoot for a firmware
  // update (param1 3), the chip's ROM loader only for OxiBoot itself
  // (param1 97), each behind its own confirmation.
  $("btn-oxiboot").addEventListener("click", () => {
    if (confirm("Restart into OxiBoot (firmware update)?\n\n" +
      "The flight software stops; the board stays in OxiBoot on USB DFU (regions firmware, board, oxiboot) " +
      "until written with dfu-util or power-cycled. A board still on its shipped bootloader stays in that one instead.")) {
      send({ kind: "reboot_oxiboot" }, $("btn-oxiboot"), "Restart into OxiBoot");
    }
  });
  $("btn-romloader").addEventListener("click", () => {
    if (confirm("Restart into the chip's ROM loader?\n\n" +
      "Only to install or recover OxiBoot itself. For a firmware update use OxiBoot instead. " +
      "The ROM loader can overwrite OxiBoot: after a wrong write the firmware does not start until OxiBoot is written again " +
      "(the ROM loader itself stays reachable with the board's BOOT button).")) {
      send({ kind: "reboot_rom_loader" }, $("btn-romloader"), "Restart into the ROM loader");
    }
  });
  for (const b of document.querySelectorAll("#mode-buttons .rbtn")) {
    b.addEventListener("click", () => send({ kind: "mode", mode: b.dataset.mode }, b, MODE_LABEL[b.dataset.mode] || b.dataset.mode));
  }
  $("btn-connect").addEventListener("click", async () => {
    // Connected or waiting: the button closes the link (releases the port).
    const open = lastFrame && lastFrame.source !== "none";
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
    if (confirm("Take off to " + h.toFixed(2) + " m (the vehicle's TKO_ALT_MAX)?\n\n" +
      "The vehicle climbs in altitude hold and holds there; Land brings it down, Stop motors stops the motors at once. " +
      "Nobody near the propellers.")) send({ kind: "takeoff", heightM: h }, $("btn-takeoff"), "Take off");
  });
  $("btn-land").addEventListener("click", () => send({ kind: "land" }, $("btn-land"), "Land"));
  $("btn-stop").addEventListener("click", async () => {
    const err = await window.OxiBridge.stopMotors();
    answers.set($("btn-stop"), { text: "Stop motors: " + (err || "forced disarm repeating until disarmed"), ok: !err, until: performance.now() + ANSWER_SHOW_MS });
    showAnswers();
    flyTick();
  });

  $("btn-follow").addEventListener("click", () => {
    if (mapView.visible) { mapView.setFollow(!mapView.follow); $("btn-follow").classList.toggle("active", mapView.follow); return; }
    view.follow = !view.follow; $("btn-follow").classList.toggle("active", view.follow);
  });
  $("btn-clear-trail").addEventListener("click", () => { view.clearTrail(); mapView.clearTrail(); });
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
    for (const id of ["scene", "viewcube", "view-home", "gridscale"]) $(id).hidden = on;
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
  $("btn-layers").addEventListener("click", (e) => { e.stopPropagation(); $("layers").hidden = !$("layers").hidden; });
  $("layers").addEventListener("click", (e) => e.stopPropagation());
  document.addEventListener("click", () => { $("layers").hidden = true; });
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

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

  const view = window.OxiViewport.create($("scene"), $("viewcube"), { arrow: $("offscreen"), scale: $("gridscale") });
  const charts = window.OxiCharts.create($("charts"));
  const mission = window.OxiMission.create();
  const vehicle = window.OxiVehicle.create();
  const osd = window.OxiOsd.create();
  const logview = window.OxiLogView.create();
  logview.onWantShow = () => selectTab("log");
  // The map (FLIGHT -> Map, key 4) shares Follow and Clear trail with the
  // 3D view; its settings are SETTINGS -> MAP.
  const mapView = window.OxiMap.create($("map"), $("map-offline"));
  const terrain = window.OxiTerrain.create();
  mapView.setTerrain(terrain);
  mission.setTerrain(terrain);
  const mapSettings = window.OxiMapSettings.create(mapView);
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

  // Alerts that need action. Link state is not repeated here (Connect
  // button and status bar show it).
  function alerts(f) {
    const a = [];
    if (f.source !== "none" && !f.logging) a.push('<div class="alert bad">GCS log not recording: arming is blocked</div>');
    if (isLive(f) && f.vehicle_critical) a.push('<div class="alert bad">Vehicle CRITICAL' + (f.status_text ? ": " + esc(f.status_text) : "") +
      ' <small>(details: VEHICLE tab)</small></div>');
    // An unknown percentage (MAVLink -1) is no reason for an alert.
    if (rep(f, "battery_pct") && f.battery_pct < 30) a.push('<div class="alert">Battery low: ' + f.battery_pct.toFixed(0) + " %</div>");
    return a.length ? a.join("") : '<div class="pnote">No alerts.</div>';
  }

  function renderProps(f) {
    const body = $("props-body");
    if (!f) { body.innerHTML = '<div class="pnote">Waiting for data…</div>'; return; }
    const alt = -f.pos_ned_m[2], vs = -f.vel_ned_mps[2];
    const gs = Math.hypot(f.vel_ned_mps[0], f.vel_ned_mps[1]);
    const pos = rep(f, "position");
    const hpos = pos && rep(f, "horizontal"); // north/east known (NaN x/y: height only)
    let html = isLive(f) ? "" : '<div class="alert">No live link: the values below are the last ones received.</div>';
    const s = selection;
    if (s === "vehicle") {
      html += group("ATTITUDE", [["Roll", deg(f.roll_rad)], ["Pitch", deg(f.pitch_rad)], ["Yaw (heading)", hdg(f.yaw_rad).toFixed(1) + "°"]]);
      html += group("POSITION (NED, from home)", [
        ["North", hpos ? num(f.pos_ned_m[0], 2, "m") : null], ["East", hpos ? num(f.pos_ned_m[1], 2, "m") : null],
        ["Height", pos ? num(alt, 2, "m") : null]]);
      html += group("VELOCITY", [["Ground speed", hpos ? num(gs, 2, "m/s") : null], ["Climb", pos ? num(vs, 2, "m/s") : null]]);
      if (rep(f, "battery") && rep(f, "battery_pct")) {
        const battColor = f.battery_pct < 30 ? "var(--bad)" : f.battery_pct < 50 ? "var(--warn)" : "var(--ok)";
        html += group("BATTERY", [["Voltage", num(f.battery_v, 2, "V")], ["Remaining", f.battery_pct.toFixed(0) + " %"], { bar: f.battery_pct, color: battColor }]);
      } else {
        html += group("BATTERY", [["Voltage", rep(f, "battery") ? num(f.battery_v, 2, "V") : null], ["Remaining", null]]);
      }
      html += group("ALERTS", []) + alerts(f);
    } else if (s === "imu") {
      html += group("IMU (from the attitude estimate)", [["Roll", deg(f.roll_rad)], ["Pitch", deg(f.pitch_rad)], ["Yaw", deg(f.yaw_rad)], ["Health", null]]);
      html += '<div class="pnote">Raw accelerometer/gyro and sensor health are not in the telemetry yet (awaiting controller support).</div>';
    } else if (s === "baro") {
      html += group("BARO", [["Height", pos ? num(alt, 2, "m") : null], ["Climb", pos ? num(vs, 2, "m/s") : null], ["Health", null]]);
      html += '<div class="pnote">Boot and error status of the baro: VEHICLE tab.</div>';
    } else if (s === "gnss") {
      html += group("GNSS", [["Satellites", rep(f, "gnss") ? String(f.gnss_sats) : null, f.gnss_sats >= 8 ? "good" : "warn"],
        ["North", hpos ? num(f.pos_ned_m[0], 2, "m") : null], ["East", hpos ? num(f.pos_ned_m[1], 2, "m") : null]]);
    } else if (s === "mag") {
      html += group("MAG", [["Heading", hdg(f.yaw_rad).toFixed(1) + "°"], ["Health", null]]);
    } else if (s === "wp:home") {
      html += group("HOME", [["Position", "origin (0, 0, 0)"], ["Distance to vehicle", hpos ? num(Math.hypot(f.pos_ned_m[0], f.pos_ned_m[1], alt), 1, "m") : null]]);
      html += '<div class="pnote">The mission plan is edited in the MISSION tab.</div>';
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
    if (sig !== paramSig) { paramSig = sig; vehicle.params(paramList); mission.params(paramList); }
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
    $("sb-link-dot").className = "dot " + (lf.link === "Connected" ? "ok" : lf.link === "Waiting" ? "warn" : "bad");
    const lon = isLive(lf);
    $("sb-mode").textContent = lon && rep(lf, "mode") ? MODE_LABEL[lf.mode] || lf.mode : "-";
    const arm = $("sb-arm");
    // Without a live link the arm state is unknown, not "disarmed".
    arm.textContent = !lon ? "ARM ?" : lf.armed ? "ARMED" : "DISARMED";
    arm.className = !lon ? "stale" : lf.armed ? "armed" : "disarmed";
    arm.title = lon ? "" : "No vehicle data: the last known state is not shown";
    $("sb-batt").textContent = !rep(lf, "battery") ? "-"
      : (rep(lf, "battery_pct") ? lf.battery_pct.toFixed(0) + " % · " : "") + lf.battery_v.toFixed(1) + " V";
    // Land: the vehicle refuses it while disarmed; it needs a live link.
    const land = document.querySelector('#mode-buttons .rbtn[data-mode="Land"]');
    const landWhy = !lon ? "no live link to the vehicle" : !lf.armed ? "the vehicle is disarmed" : "";
    land.disabled = !!landWhy;
    land.dataset.tip = landWhy ? "Land is not available: " + landWhy : "Land in place (mode 7); the vehicle answers";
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
    // SETTINGS changes the 3D scene, so it keeps the FLIGHT workspace.
    const v = name === "settings" ? "flight" : name;
    $("app").dataset.view = v;
    if (v === "flight") { view.setMission(mission.route()); mapView.setMission(mission.route()); }
    if (name === "settings") mapSettings.refresh();
    document.querySelectorAll("main.view").forEach((m) => { m.hidden = m.dataset.view !== v; });
    if (v === "mission") mission.shown();
    if (v === "vehicle") { vehicle.shown(); osd.shown(); }
    if (v === "log") logview.shown(); else logview.hidden();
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
  $("btn-dfu").addEventListener("click", () => {
    if (confirm("Reboot the flight controller into the USB DFU bootloader? It stops flying software until reflashed or power-cycled.")) {
      send({ kind: "reboot_bootloader" });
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

  // ---------- hop panel (the commanded flight) ----------
  // The page pings the back end every 100 ms (the back end lands a running
  // flight when the page stops answering; the kept stick hop also needs
  // it). The answer is what the panel shows. Take off runs the commanded
  // flight: arm, the vehicle's own take-off, hold, Land; no sticks.
  const FLIGHT_PHASE = { Idle: "Idle", Arming: "Arming", HopStarting: "Hop sent", Hopping: "Hopping",
    TakingOff: "Take-off", Climbing: "Climbing",
    Holding: "Holding", Landing: "Landing", LinkLost: "Link lost", StoppingMotors: "Stopping",
    Landed: "Landed", Aborted: "Ended", MotorsStopped: "Stopped" };
  const HOP_PHASE = { Idle: "Idle", Arming: "Arming", AltHold: "AltHold", Climb: "Climb", Hover: "Hover",
    Land: "Landing", Done: "Done", Aborted: "Aborted", Kill: "Stopping", Killed: "Stopped" };
  let hop = null;
  // What RC_NEED means for the commanded flight, in words (null: nothing to say).
  function rcNeedNote(p) {
    if (p.rc_need === 1) return "RC_NEED is 1 on the vehicle: it arms only with RC frames, so the commanded flight still needs a transmitter " +
      "(or virtual sticks) for arming. OxiDeck does not change the parameter; set RC_NEED 0 yourself (VEHICLE → Parameters) to fly without RC.";
    if (p.rc_need == null && p.params_complete) return "The vehicle has no RC_NEED parameter: its firmware may not know the commanded take-off.";
    if (p.rc_need != null && p.rc_need !== 0) return "RC_NEED is " + p.rc_need + " on the vehicle.";
    return null;
  }
  function showHop(p) {
    hop = p;
    // The panel belongs to a vehicle flown from here: a tunnel link
    // (p.link), a vehicle that needs no RC (RC_NEED 0), or a flight, a stick
    // hop or sticks already running. On a plain serial or UDP link to a
    // vehicle with its own RC it stays out of the way.
    const stick = !!p && p.hop.active;
    const open = !!p && (!!p.link || p.rc_need === 0 || p.sticks_on || stick || p.flight.active);
    $("hop-panel").hidden = !open;
    $("hop-group").hidden = !open;
    if (!open) return;
    const st = stick ? p.hop : p.flight;
    const ph = st.phase;
    // Land: any time while armed, or while the flight runs and can send.
    const landable = stick ? !["Land", "Kill"].includes(ph)
      : (p.armed || p.flight.active) && !["LinkLost", "StoppingMotors"].includes(ph);
    $("hop-kill").hidden = !(p.armed || st.active);
    const thrust = $("hop-method").value === "thrust";
    $("hop-thrust-set").hidden = !thrust;
    $("hop-height-set").hidden = thrust;
    $("hop-drift").textContent = thrust
      ? "The thrust hop is open loop: no height, no position. Above the hover it keeps climbing until the ramp down; it drifts with its trim and the air. Tether or net, nobody near it."
      : "The take-off holds height only (AltHold), not position: with no position sensor the vehicle drifts sideways. Tether or net, nobody near it.";
    const startBlocked = thrust ? p.start_blocked : p.height_start_blocked;
    $("btn-hop-start").disabled = !!startBlocked;
    $("btn-hop-land").disabled = !landable;
    $("hop-panel").classList.toggle("active", st.active);
    $("hop-phase").textContent = stick ? "Stick hop: " + (HOP_PHASE[ph] || ph) : (FLIGHT_PHASE[ph] || ph);
    let step = st.step;
    if (!stick && st.tries > 1) step += " (try " + st.tries + ")";
    $("hop-step").textContent = step;
    $("hop-height").textContent = p.height_m == null ? "-" : p.height_m.toFixed(2) + (p.height_age_s > 1.0 ? "?" : "");
    $("hop-batt").textContent = p.battery_v == null ? "-" : p.battery_v.toFixed(2);
    $("hop-link").textContent = p.link ? (p.link.connected ? (p.link.quality_pct == null ? "-" : String(p.link.quality_pct)) : "off") : "n/a";
    const why = [st.reason, st.warning].filter(Boolean).join(" · ");
    $("hop-why").hidden = !why;
    $("hop-why").textContent = why;
    $("hop-why").classList.toggle("bad", ["Aborted", "LinkLost", "StoppingMotors", "MotorsStopped", "Kill", "Killed"].includes(ph) || !!st.warning);
    const blocked = !st.active && startBlocked;
    $("hop-blocked").hidden = !blocked;
    $("hop-blocked").textContent = blocked ? "Take off not available: " + startBlocked : "";
    // The thrust hop's warnings before the press: waived pre-flight items,
    // a ceiling over the vehicle's bench cap (BENCH_CAP_PCT in the back
    // end mirrors the vehicle's 50 %).
    const pct = Number($("hop-pct").value);
    const cap = [];
    if (thrust && !st.active && (p.start_warnings || []).length) cap.push("Warning, not a block for the thrust hop: " + p.start_warnings.join("; ") + ".");
    if (thrust && p.bench_profile && pct > p.bench_cap_pct) {
      cap.push("The vehicle reports its bench profile on: it caps the motors at " + p.bench_cap_pct.toFixed(0) + " %, so the " + pct.toFixed(0) + " % ceiling is clamped to it.");
    }
    $("hop-capnote").hidden = !cap.length;
    $("hop-capnote").textContent = cap.join(" ");
    const h = Number($("hop-h").value);
    let note = rcNeedNote(p);
    if (!thrust && p.tko_alt_max_m != null && h > p.tko_alt_max_m) {
      note = [note, "The vehicle clamps the take-off to TKO_ALT_MAX " + p.tko_alt_max_m.toFixed(2) + " m."].filter(Boolean).join(" ");
    }
    $("hop-rcneed").hidden = !note;
    $("hop-rcneed").textContent = note || "";
  }
  async function hopTick() {
    showHop(await window.OxiBridge.hopPing());
  }
  setInterval(hopTick, 100);
  async function stopMotors() {
    // One press, no dialog: the motors stop at once.
    const err = await window.OxiBridge.hopKill();
    if (err) addEvents([{ time_us: lastFrame ? lastFrame.time_us : 0, kind: "Rejected", text: "Stop motors: " + err }]);
    hopTick();
  }
  $("hop-kill").addEventListener("click", stopMotors);
  $("btn-hop-land").addEventListener("click", async () => {
    const err = await window.OxiBridge.hopLand();
    if (err) addEvents([{ time_us: lastFrame ? lastFrame.time_us : 0, kind: "Rejected", text: "Land: " + err }]);
    hopTick();
  });
  $("btn-hop-start").addEventListener("click", async () => {
    const h = Number($("hop-h").value), t = Number($("hop-t").value);
    const pct = Number($("hop-pct").value), ramp = Number($("hop-ramp").value), th = Number($("hop-th").value);
    const thrust = $("hop-method").value === "thrust";
    const ask = thrust
      ? "Thrust hop?\n\n" +
        "Arm, then the vehicle ramps its motors from idle to a motor command of " + pct.toFixed(0) + " % over " + ramp.toFixed(1) + " s, holds " +
        th.toFixed(1) + " s, ramps down as fast and disarms by itself. No height is used: below the hover it stays on the ground, " +
        "above it it climbs until the ramp down.\n\n" +
        "Land makes the vehicle ramp down at once; Stop motors stops them at once. If the link drops the vehicle ramps down by itself after 3 s. " +
        "Nothing in OxiDeck's thrust hop has been tried on a real vehicle. Net or tether, nobody near the propellers."
      : "Take off, hold, land?\n\n" +
        "Arm, then the vehicle takes off by itself to " + h.toFixed(2) + " m above the ground it stands on, " +
        "holds " + t.toFixed(0) + " s, then OxiDeck sends Land and waits for the disarm.\n\n" +
        "It holds height, not position: with no position sensor it drifts sideways. " +
        "Nothing in OxiDeck's commanded flight has been tried on a real vehicle. Net or tether, nobody near the propellers, USB cable out. " +
        "Land works at any time; Stop motors stops them at once.";
    if (!confirm(ask)) return;
    const err = await window.OxiBridge.flightTakeoff({
      method: thrust ? "thrust" : "height", heightM: h, holdS: t, thrustPct: pct, rampS: ramp, thrustHoldS: th,
    });
    if (err) addEvents([{ time_us: lastFrame ? lastFrame.time_us : 0, kind: "Rejected", text: "Take off: " + err }]);
    hopTick();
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
  $("opt-accent").addEventListener("change", (e) => {
    document.documentElement.dataset.accent = e.target.value;
    view.setAccent(getComputedStyle(document.documentElement).getPropertyValue("--accent").trim());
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

  // ---------- start ----------
  if (window.OxiBridge.kind === "browser") $("source-badge").hidden = false;
  renderProps(null);
  // Deep link for previews and screenshots: #mission, #vehicle,
  // #vehicle/<section> (e.g. #vehicle/logs, #vehicle/osd), #mission/example,
  // #log.
  const hash = location.hash.slice(1).split("/");
  if (["flight", "mission", "vehicle", "log", "settings"].includes(hash[0])) selectTab(hash[0]);
  if (hash[0] === "mission" && hash[1] === "example") mission.example();
  if (hash[0] === "vehicle" && hash[1]) vehicle.show(hash[1]);
  window.OxiBridge.init(onFrame, addEvents, (list) => vehicle.status(list)).catch((e) => {
    addEvents([{ time_us: 0, kind: "Rejected", text: "Bridge failed to start: " + e }]);
  });
})();

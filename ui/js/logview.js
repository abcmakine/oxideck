// SPDX-License-Identifier: GPL-3.0-or-later
// LOG tab: an Oxipilot .oxl flight log from a file. The back end decodes the
// file once (src-tauri/src/oxl.rs, log_view.rs); this page asks it for the
// summary, for the chosen series over the visible window (at most two points
// per pixel column) and for the values under the cursor. Nothing here reads
// the file or holds the raw samples, so a long log does not slow the page.
//
// Layout: an overview of the whole log (modes, the armed part, events, the
// visible window), a time axis, one chart lane per chosen group sharing the
// window, the cursor read-out and the event list.
//
// A file captured across a processor reset holds several segments (one per
// header): they are laid out one after the other, the reset drawn as a red
// line, each segment's header in the left panel. Gaps (a reset, damaged or
// dropped frames, records far apart) are grey bands; the back end breaks the
// lines there (a null value), so charts never join across them.
"use strict";

window.OxiLogView = (function () {
  const $ = (id) => document.getElementById(id);
  const esc = (t) => String(t).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" }[c]));
  const css = (n) => getComputedStyle(document.documentElement).getPropertyValue(n).trim();
  const PALETTE = ["--c-alt", "--c-roll", "--c-vs", "--c-pitch", "--c-5", "--c-6", "--c-7", "--c-8"];
  // Modes are categories: the --c-* set (no warning, caution or normal
  // colours), except the safety override, which is a warning state.
  const MODE_VAR = {
    Disarmed: "--line", Manual: "--c-5", Stabilize: "--c-2", AltHold: "--c-7", PositionHold: "--c-4",
    Mission: "--c-8", ReturnToLaunch: "--c-3", Land: "--c-6", SafetyOverride: "--bad",
  };
  const modeColor = (m) => css(MODE_VAR[m] || "--text-dim");
  const KIND_COLOR = { Arming: "--ok", ModeChange: "--c-2", Failsafe: "--bad", Rejected: "--bad", Warning: "--warn", Reset: "--bad" };
  const FILTERS = {
    main: ["Reset", "Arming", "ModeChange", "Failsafe", "Rejected"],
    all: null,
    cmd: ["Command", "Param"],
    warn: ["Warning", "Info", "Logger"],
  };
  const STORE_GROUPS = "oxideck.log.groups";
  const PAD_L = 62, PAD_R = 12, LANE_MIN = 120, MIN_SPAN_S = 0.02;

  function create() {
    let sum = null;            // the open log's summary
    let groupsOn = null;       // Set of group ids shown
    let v0 = 0, v1 = 1;        // visible window, s
    let cursorT = null;        // cursor, s
    let data = new Map();      // series id -> {t, v} for the last window fetched
    let gen = 0, inFlight = false, again = false;
    let atBusy = false, atNext = null, cursorVals = null;
    let message = null, messageBad = false;
    let shownNow = false, drawPending = false;
    let filter = "main";
    let drag = null, brush = null; // pan in the charts, window choice in the overview
    const ov = $("lv-overview"), ax = $("lv-axis"), ch = $("lv-charts"), wrap = $("lv-charts-wrap");

    // ---------- helpers ----------
    const fmtS = (t) => {
      if (t == null || !isFinite(t)) return "-";
      const a = Math.abs(t);
      if (a < 60) return t.toFixed(a < 10 ? 3 : 2) + " s";
      const m = Math.floor(a / 60), s = a - m * 60;
      return (t < 0 ? "-" : "") + m + ":" + s.toFixed(1).padStart(4, "0");
    };
    const fmtV = (v) => {
      if (v == null || !isFinite(v)) return "-";
      const a = Math.abs(v);
      return v.toFixed(a >= 1000 ? 0 : a >= 100 ? 1 : a >= 10 ? 2 : 3);
    };
    const kb = (n) => (n >= 1048576 ? (n / 1048576).toFixed(1) + " MB" : (n / 1024).toFixed(0) + " KB");
    const groupOf = (id) => sum && sum.groups.find((g) => g.id === id);
    const seriesOf = (gid) => (sum ? sum.series.filter((s) => s.group === gid) : []);
    const shownGroups = () => (sum ? sum.groups.filter((g) => groupsOn.has(g.id)) : []);
    const shownIds = () => shownGroups().flatMap((g) => seriesOf(g.id).map((s) => s.id));
    const colorOf = (s) => css(PALETTE[seriesOf(s.group).indexOf(s) % PALETTE.length]);
    function niceStep(span, n) {
      const raw = span / Math.max(1, n), p = Math.pow(10, Math.floor(Math.log10(raw)));
      for (const m of [1, 2, 5, 10]) if (m * p >= raw) return m * p;
      return 10 * p;
    }
    function sizeCanvas(c, hCss) {
      const dpr = window.devicePixelRatio || 1;
      const w = c.clientWidth;
      const h = hCss != null ? hCss : c.clientHeight;
      if (hCss != null) c.style.height = hCss + "px";
      c.width = Math.max(1, Math.round(w * dpr));
      c.height = Math.max(1, Math.round(h * dpr));
      const g = c.getContext("2d");
      g.setTransform(dpr, 0, 0, dpr, 0, 0);
      g.font = "12px Segoe UI, sans-serif";
      return { g, w, h };
    }
    const xOf = (t, w) => PAD_L + ((t - v0) / (v1 - v0)) * (w - PAD_L - PAD_R);
    const tOf = (x, w) => v0 + ((x - PAD_L) / (w - PAD_L - PAD_R)) * (v1 - v0);
    function clampWindow() {
      if (!sum) return;
      const d = Math.max(sum.duration_s, MIN_SPAN_S);
      let span = Math.min(Math.max(v1 - v0, MIN_SPAN_S), d);
      if (v0 < 0) v0 = 0;
      if (v0 + span > d) v0 = d - span;
      v1 = v0 + span;
    }
    function setWindow(a, b) {
      v0 = Math.min(a, b); v1 = Math.max(a, b);
      clampWindow();
      fetchWindow();
      schedule();
    }
    function zoom(f, around) {
      const c = around != null ? around : cursorT != null && cursorT >= v0 && cursorT <= v1 ? cursorT : (v0 + v1) / 2;
      setWindow(c - (c - v0) * f, c + (v1 - c) * f);
    }
    const resets = () => (sum ? sum.segments.filter((g) => g.restart === "reset") : []);
    const gapsIn = (a, b) => (sum ? sum.gaps.filter((g) => g.t1 >= a && g.t0 <= b) : []);
    function armedPart() {
      const a = sum.modes.filter((m) => m.armed);
      return a.length ? [a[0].t0, a[a.length - 1].t1] : null;
    }

    // ---------- data from the back end ----------
    async function fetchWindow() {
      if (!sum) return;
      if (inFlight) { again = true; return; }
      inFlight = true;
      const my = ++gen;
      const buckets = Math.max(50, Math.round(ch.clientWidth - PAD_L - PAD_R));
      const pad = (v1 - v0) * 0.02;
      const res = await window.OxiBridge.flightLogWindow(shownIds(), v0 - pad, v1 + pad, buckets);
      inFlight = false;
      if (res && my === gen && sum) {
        data = new Map(res.map((s) => [s.id, s]));
        schedule();
      }
      if (again) { again = false; fetchWindow(); }
    }
    async function readAt(t) {
      if (!sum) return;
      if (atBusy) { atNext = t; return; }
      atBusy = true;
      cursorVals = await window.OxiBridge.flightLogAt(shownIds(), t);
      atBusy = false;
      renderCursor();
      if (atNext != null) { const n = atNext; atNext = null; readAt(n); }
    }
    function setCursor(t) {
      cursorT = t;
      readAt(t);
      schedule();
      markNearEvent();
    }

    // ---------- open / close ----------
    function load(s) {
      sum = s;
      message = null;
      data = new Map();
      cursorVals = null;
      let saved = null;
      try { saved = JSON.parse(localStorage.getItem(STORE_GROUPS) || "null"); } catch (e) { saved = null; }
      groupsOn = new Set(sum.groups.filter((g) => (saved ? saved.includes(g.id) : g.default_on)).map((g) => g.id));
      if (!groupsOn.size) sum.groups.filter((g) => g.default_on).forEach((g) => groupsOn.add(g.id));
      const a = armedPart();
      v0 = 0; v1 = Math.max(sum.duration_s, MIN_SPAN_S);
      if (a && a[1] - a[0] > 1) { v0 = Math.max(0, a[0] - 1); v1 = Math.min(sum.duration_s, a[1] + 1); }
      clampWindow();
      cursorT = null;
      renderAll();
      fetchWindow();
    }
    function unload(msg, bad) {
      sum = null; data = new Map(); cursorVals = null; cursorT = null;
      message = msg || null; messageBad = !!bad;
      renderAll();
    }
    async function open(fn) {
      $("lv-open").disabled = true;
      message = "Reading the log..."; messageBad = false; renderInfo(); renderEmpty();
      const r = await fn();
      $("lv-open").disabled = false;
      if (r.error) {
        message = r.error; messageBad = true;
        if (sum) { renderInfo(); } else unload(r.error, true);
        renderEmpty();
        return false;
      }
      message = null;
      if (r.summary) load(r.summary); else { renderInfo(); renderEmpty(); }
      return !!r.summary;
    }

    // ---------- panels ----------
    function renderInfo() {
      const box = $("lv-info");
      $("lv-file").textContent = sum ? sum.file : "";
      let h = "";
      if (message) h += '<div class="lvwarn' + (messageBad ? " bad" : "") + '">' + esc(message) + "</div>";
      if (sum) {
        const hd = sum.header, st = sum.stats;
        const lm = sum.log_mode;
        const lmText = lm === 1 ? "1 normal (thinned)" : lm === 2 ? "2 replay (every input)" : lm === 0 ? "0 off" : lm == null ? "-" : String(lm);
        const segs = sum.segments || [];
        const byKind = {};
        for (const g of sum.gaps || []) byKind[g.kind] = (byKind[g.kind] || 0) + 1;
        const gapText = Object.keys(byKind).length
          ? Object.entries(byKind).map(([k, n]) => n + " " + ({ reset: "reset", damaged: "damaged", dropped: "dropped", time: "time" }[k] || k)).join(", ") +
            (sum.gaps_total > sum.gaps.length ? " (" + sum.gaps_total + " in all)" : "")
          : "none";
        const rows = [
          ["Schema", hd.schema],
          ["Length", fmtS(sum.duration_s)],
          ["Segments", segs.length > 1 ? segs.length + " (" + resets().length + " after a reset)" : "1"],
          ["Gaps", gapText],
          ["Starts at", "boot + " + fmtS(sum.t0_us / 1e6)],
          ["File", kb(sum.bytes)],
          ["LOG_MODE", lmText],
          ["Loop", hd.loop_rate_hz + " Hz"],
          ["Frame", hd.frame + ", " + hd.mass_kg.toFixed(2) + " kg"],
          ["Reset cause", hd.reset_cause],
          ["Bench profile", hd.bench_profile ? "on" : "off"],
          ["Platform fault", hd.platform_fault ? "yes" : "no"],
          ["Steps", st.steps],
          ["Output records", st.output_frames],
          ["Events", sum.events_total + (sum.events.length !== sum.events_total ? " (" + sum.events.length + " lines)" : "")],
        ];
        const head = segs.length > 1 ? "HEADER AND CONTENT (segment 1)" : "HEADER AND CONTENT";
        h += '<div class="pgroup"><div class="pgroup-head">' + head + "</div>" +
          rows.map((r) => '<div class="prow"><span>' + r[0] + "</span><b" + ((r[0] === "Platform fault" && hd.platform_fault) || (r[0] === "Segments" && resets().length) ? ' class="bad"' : "") + ">" + esc(r[1]) + "</b></div>").join("") + "</div>";
        if (segs.length > 1) {
          h += '<div class="pgroup"><div class="pgroup-head">SEGMENTS</div>' + segs.map((g, i) => {
            const how = g.restart === "reset" ? "reset: " + g.header.reset_cause : g.restart === "continued" ? "same clock (capture restarted)" : g.header.reset_cause;
            let r = '<div class="prow"><span>#' + (i + 1) + " " + esc(fmtS(g.t0)) + " .. " + esc(fmtS(g.t1)) + '</span><b class="' + (g.restart === "reset" ? "bad" : "") + '">' + esc(how) + "</b></div>" +
              '<div class="prow"><span>schema ' + g.header.schema + ", boot + " + esc(fmtS(g.boot_us / 1e6)) + "</span><b>" + g.steps + " steps</b></div>";
            if (g.params_changed.length) {
              r += '<div class="pnote">Parameters at start-up: ' + g.params_changed.map((c) => esc(c[0]) + " " + esc(c[1]) + " &rarr; " + esc(c[2])).join(", ") + "</div>";
            }
            return r;
          }).join("") + "</div>";
        }
        if (sum.warnings.length) {
          h += '<div class="pgroup"><div class="pgroup-head">WHAT WAS NOT READ</div>' +
            sum.warnings.map((w) => '<div class="lvwarn">' + esc(w) + "</div>").join("") + "</div>";
        }
      }
      box.innerHTML = h;
      ["lv-close", "lv-fit", "lv-zin", "lv-zout"].forEach((id) => { $(id).disabled = !sum; });
      $("lv-armed").disabled = !sum || !armedPart();
    }
    function renderGroups() {
      const box = $("lv-groups");
      if (!sum) { box.innerHTML = '<div class="pnote">Chart groups appear with a log.</div>'; return; }
      box.innerHTML = sum.groups.map((g) =>
        '<label title="' + esc(g.note) + '"><input type="checkbox" class="lv-group" data-id="' + esc(g.id) + '"' + (groupsOn.has(g.id) ? " checked" : "") + ">" +
        "<span>" + esc(g.title) + " <span class=\"muted\">" + esc(g.unit) + "</span></span><small>" + seriesOf(g.id).length + "</small></label>").join("");
    }
    function renderCursor() {
      const box = $("lv-cursor");
      $("lv-cursor-time").textContent = sum && cursorT != null ? fmtS(cursorT) : "";
      if (!sum) { box.innerHTML = ""; return; }
      if (cursorT == null || !cursorVals) {
        box.innerHTML = '<div class="pnote">Move the mouse over the charts to read the values at a moment.</div>';
        return;
      }
      const c = cursorVals;
      let h = '<div class="pgroup"><div class="prow"><span>Mode</span><b>' + esc(c.mode || "-") + "</b></div>" +
        '<div class="prow"><span>Armed</span><b class="' + (c.armed ? "warn" : "") + '">' + (c.armed == null ? "-" : c.armed ? "ARMED" : "disarmed") + "</b></div>" +
        ((sum.segments || []).length > 1 ? '<div class="prow"><span>Segment</span><b>' + (c.segment != null ? "#" + (c.segment + 1) : "between segments") + "</b></div>" : "") +
        '<div class="prow"><span>Since boot</span><b>' + (c.since_boot_s != null ? fmtS(c.since_boot_s) : "-") + "</b></div></div>";
      for (const g of shownGroups()) {
        h += '<div class="pgroup"><div class="pgroup-head">' + esc(g.title.toUpperCase()) + " <small>" + esc(g.unit) + "</small></div>";
        for (const s of seriesOf(g.id)) {
          const v = c.values.find((x) => x.id === s.id);
          const stale = v && cursorT - v.t > 1 ? ' title="last sample ' + fmtS(cursorT - v.t) + ' before the cursor"' : "";
          h += '<div class="prow"' + stale + '><span><i class="' + (s.dashed ? "dash" : "") + '" style="background-color:' + colorOf(s) + ';color:' + colorOf(s) + '"></i>' + esc(s.label) + "</span><b>" + (v ? fmtV(v.v) : "-") + "</b></div>";
        }
        h += "</div>";
      }
      box.innerHTML = h;
    }
    function filteredEvents() {
      if (!sum) return [];
      const k = FILTERS[filter];
      return k ? sum.events.filter((e) => k.includes(e.kind)) : sum.events;
    }
    function renderEvents() {
      const list = $("lv-events");
      const ev = filteredEvents();
      $("lv-ev-count").textContent = sum ? String(ev.length) : "";
      list.innerHTML = ev.map((e, i) =>
        '<li class="k-' + esc(e.kind) + '" data-i="' + i + '" title="' + esc(e.kind) + (e.count > 1 ? ", " + e.count + " times until " + fmtS(e.t_end) : "") + '"><time>' + fmtS(e.t) + "</time><i></i><span>" + esc(e.text) +
        (e.count > 1 ? " <small>x" + e.count + "</small>" : "") + "</span></li>").join("");
      markNearEvent();
    }
    function markNearEvent() {
      const items = $("lv-events").children;
      const ev = filteredEvents();
      let best = -1;
      if (cursorT != null) for (let i = 0; i < ev.length; i++) if (ev[i].t <= cursorT) best = i;
      for (let i = 0; i < items.length; i++) items[i].classList.toggle("near", i === best);
    }
    function renderLegend() {
      const used = sum ? [...new Set(sum.modes.map((m) => m.mode))] : [];
      $("lv-modes-legend").innerHTML = used.map((m) => '<span><i style="background:' + modeColor(m) + ';height:8px;margin-right:3px"></i>' + esc(m) + "</span>").join(" ");
    }
    function renderEmpty() {
      const e = $("lv-empty");
      e.hidden = !!sum;
      e.classList.toggle("bad", !sum && messageBad);
      if (!sum) {
        e.innerHTML = message ? esc(message) : window.OxiBridge.kind === "browser"
          ? "The log viewer needs the OxiDeck app: the decoder runs in its back end."
          : "No log open. <b>Open</b> one in the ribbon, or download one in <a href=\"#\" id=\"lv-to-vehicle-logs\">Logs on the vehicle</a>.";
      }
    }
    function renderAll() {
      renderInfo(); renderGroups(); renderEvents(); renderLegend(); renderCursor(); renderEmpty(); schedule();
    }

    // ---------- drawing ----------
    function schedule() {
      if (drawPending || !shownNow) return;
      drawPending = true;
      requestAnimationFrame(() => { drawPending = false; draw(); });
    }
    function draw() {
      drawOverview(); drawAxis(); drawCharts();
      $("lv-window").textContent = sum ? fmtS(v0) + " .. " + fmtS(v1) + " (" + fmtS(v1 - v0) + ")" : "";
    }
    function drawOverview() {
      const { g, w, h } = sizeCanvas(ov);
      g.clearRect(0, 0, w, h);
      if (!sum) return;
      const d = Math.max(sum.duration_s, MIN_SPAN_S);
      const X = (t) => PAD_L + (t / d) * (w - PAD_L - PAD_R);
      g.fillStyle = css("--text-faint");
      g.fillText("modes", 8, 16); g.fillText("armed", 8, 31); g.fillText("events", 8, 50);
      // gaps: grey bands under everything; resets: a red line
      // (the theme's colour, as the chart lanes draw gaps)
      g.fillStyle = css("--text-dim"); g.globalAlpha = 0.18;
      for (const q of sum.gaps) g.fillRect(X(q.t0), 2, Math.max(1, X(q.t1) - X(q.t0)), h - 4);
      g.globalAlpha = 1;
      for (const m of sum.modes) {
        g.fillStyle = modeColor(m.mode);
        g.fillRect(X(m.t0), 7, Math.max(1, X(m.t1) - X(m.t0)), 12);
        if (m.armed) { g.fillStyle = css("--accent"); g.fillRect(X(m.t0), 25, Math.max(1, X(m.t1) - X(m.t0)), 6); }
      }
      for (const e of sum.events) {
        const c = KIND_COLOR[e.kind];
        if (!c) continue;
        g.fillStyle = css(c);
        if (e.kind === "Reset") { g.fillRect(Math.round(X(e.t)), 2, 2, h - 4); continue; }
        g.fillRect(Math.round(X(e.t)), 38, 1.5, 18);
      }
      // the visible window
      g.fillStyle = css("--accent-soft");
      g.globalAlpha = 0.6; g.fillRect(X(v0), 2, Math.max(2, X(v1) - X(v0)), h - 4); g.globalAlpha = 1;
      g.strokeStyle = css("--accent"); g.lineWidth = 1;
      g.strokeRect(X(v0) + 0.5, 2.5, Math.max(2, X(v1) - X(v0)) - 1, h - 5);
      if (cursorT != null) { g.fillStyle = css("--accent"); g.fillRect(X(cursorT), 0, 1, h); }
      if (brush) {
        g.fillStyle = css("--accent-soft");
        g.fillRect(Math.min(brush.x0, brush.x1), 0, Math.abs(brush.x1 - brush.x0), h);
      }
    }
    function drawAxis() {
      const { g, w, h } = sizeCanvas(ax);
      g.clearRect(0, 0, w, h);
      if (!sum) return;
      const step = niceStep(v1 - v0, (w - PAD_L) / 90);
      g.fillStyle = css("--text-faint");
      for (let t = Math.ceil(v0 / step) * step; t <= v1; t += step) {
        const x = xOf(t, w);
        g.fillRect(x, h - 5, 1, 5);
        g.fillText(fmtS(Number(t.toPrecision(12))), x + 3, h - 7);
      }
      if (cursorT != null && cursorT >= v0 && cursorT <= v1) {
        const x = xOf(cursorT, w), label = fmtS(cursorT);
        const tw = g.measureText(label).width + 8;
        g.fillStyle = css("--accent"); g.fillRect(x - tw / 2, 1, tw, 14);
        g.fillStyle = css("--on-accent"); g.fillText(label, x - tw / 2 + 4, 12);
      }
    }
    function drawCharts() {
      const groups = shownGroups();
      const laneH = Math.max(LANE_MIN, groups.length ? Math.floor((wrap.clientHeight - 2) / groups.length) : 0);
      const { g, w, h } = sizeCanvas(ch, groups.length ? laneH * groups.length : wrap.clientHeight);
      g.clearRect(0, 0, w, h);
      if (!sum) return;
      const step = niceStep(v1 - v0, (w - PAD_L) / 90);
      const marks = sum.events.filter((e) => e.t >= v0 && e.t <= v1 && (e.kind === "Arming" || e.kind === "ModeChange" || e.kind === "Failsafe" || e.kind === "Reset"));
      const gaps = gapsIn(v0, v1);
      groups.forEach((grp, li) => {
        const top = li * laneH, bot = top + laneH;
        const series = seriesOf(grp.id);
        // y range from the data in the window
        let mn = Infinity, mx = -Infinity;
        for (const s of series) {
          const d = data.get(s.id);
          if (!d) continue;
          for (let i = 0; i < d.t.length; i++) {
            const v = d.v[i];
            if (v == null || d.t[i] < v0 || d.t[i] > v1) continue;
            if (v < mn) mn = v; if (v > mx) mx = v;
          }
        }
        if (grp.id === "motors") { mn = Math.min(0, mn); mx = Math.max(1, mx); }
        if (!isFinite(mn)) { mn = -1; mx = 1; }
        if (mx - mn < 1e-6) { mn -= 0.5; mx += 0.5; }
        const padY = (mx - mn) * 0.08; mn -= padY; mx += padY;
        const y0 = top + 20, y1 = bot - 8;
        const Y = (v) => y1 - ((v - mn) / (mx - mn)) * (y1 - y0);
        // armed shading
        for (const m of sum.modes) {
          if (!m.armed || m.t1 < v0 || m.t0 > v1) continue;
          g.fillStyle = css("--ok-bg");
          const a = Math.max(PAD_L, xOf(m.t0, w)), b = Math.min(w - PAD_R, xOf(m.t1, w));
          g.globalAlpha = 0.45; g.fillRect(a, top, b - a, laneH); g.globalAlpha = 1;
        }
        // gaps: no data there (the lines break)
        g.fillStyle = css("--text-dim"); g.globalAlpha = 0.18;
        for (const q of gaps) {
          const a = Math.max(PAD_L, xOf(q.t0, w)), b = Math.min(w - PAD_R, xOf(q.t1, w));
          if (b >= a) g.fillRect(a, top, Math.max(1, b - a), laneH);
        }
        g.globalAlpha = 1;
        // grid
        g.strokeStyle = css("--line-soft"); g.lineWidth = 1;
        g.beginPath(); g.moveTo(0, bot - 0.5); g.lineTo(w, bot - 0.5); g.stroke();
        for (let t = Math.ceil(v0 / step) * step; t <= v1; t += step) {
          const x = Math.round(xOf(t, w)) + 0.5;
          g.beginPath(); g.moveTo(x, top); g.lineTo(x, bot); g.stroke();
        }
        const ystep = niceStep(mx - mn, (y1 - y0) / 28);
        g.fillStyle = css("--text-faint");
        for (let v = Math.ceil(mn / ystep) * ystep; v <= mx; v += ystep) {
          const y = Math.round(Y(v)) + 0.5;
          g.strokeStyle = Math.abs(v) < ystep / 2 ? css("--line") : css("--line-soft");
          g.beginPath(); g.moveTo(PAD_L, y); g.lineTo(w - PAD_R, y); g.stroke();
          g.fillText(v.toFixed(Math.max(0, -Math.floor(Math.log10(ystep)))), 6, y + 3);
        }
        // event marks
        for (const e of marks) {
          const reset = e.kind === "Reset";
          g.strokeStyle = css(KIND_COLOR[e.kind] || "--line");
          g.globalAlpha = reset ? 0.9 : 0.45; g.setLineDash(reset ? [] : [2, 3]); g.lineWidth = reset ? 2 : 1;
          const x = Math.round(xOf(e.t, w)) + 0.5;
          g.beginPath(); g.moveTo(x, top); g.lineTo(x, bot); g.stroke();
          g.setLineDash([]); g.globalAlpha = 1; g.lineWidth = 1;
          if (reset && li === 0) { g.fillStyle = css("--bad"); g.fillText("reset", x + 4, top + 26); }
        }
        // series
        g.save();
        g.beginPath(); g.rect(PAD_L, top, w - PAD_L - PAD_R, laneH); g.clip();
        for (const s of series) {
          const d = data.get(s.id);
          if (!d) continue;
          g.strokeStyle = colorOf(s); g.lineWidth = 1.3;
          g.setLineDash(s.dashed ? [5, 3] : []);
          g.beginPath();
          let pen = false;
          for (let i = 0; i < d.t.length; i++) {
            const v = d.v[i];
            if (v == null) { pen = false; continue; }
            const x = xOf(d.t[i], w), y = Y(v);
            if (pen) g.lineTo(x, y); else { g.moveTo(x, y); pen = true; }
          }
          g.stroke();
        }
        g.setLineDash([]);
        g.restore();
        // title and legend
        g.fillStyle = css("--text-dim");
        g.font = "12px Segoe UI, sans-serif";
        const title = grp.title + " (" + grp.unit + ")";
        g.fillText(title, PAD_L + 6, top + 13);
        let lx = PAD_L + 14 + g.measureText(title).width;
        g.font = "12px Segoe UI, sans-serif";
        for (const s of series) {
          g.fillStyle = colorOf(s);
          g.fillRect(lx, top + 9, 10, 2);
          g.fillText(s.label + (s.dashed ? " (dashed)" : ""), lx + 13, top + 13);
          lx += 22 + g.measureText(s.label + (s.dashed ? " (dashed)" : "")).width;
        }
      });
      if (cursorT != null && cursorT >= v0 && cursorT <= v1) {
        g.fillStyle = css("--accent");
        g.fillRect(Math.round(xOf(cursorT, w)), 0, 1, h);
      }
    }

    // ---------- mouse and keys ----------
    ch.addEventListener("wheel", (e) => {
      if (!sum) return;
      e.preventDefault();
      const r = ch.getBoundingClientRect();
      zoom(e.deltaY > 0 ? 1.25 : 0.8, tOf(e.clientX - r.left, r.width));
    }, { passive: false });
    ch.addEventListener("pointerdown", (e) => {
      if (!sum || e.button !== 0) return;
      ch.setPointerCapture(e.pointerId);
      drag = { x: e.clientX, a: v0, b: v1, moved: false };
    });
    ch.addEventListener("pointermove", (e) => {
      if (!sum) return;
      const r = ch.getBoundingClientRect();
      if (drag) {
        const dx = e.clientX - drag.x;
        if (Math.abs(dx) > 3) { drag.moved = true; ch.classList.add("panning"); }
        if (drag.moved) {
          const dt = (dx / (r.width - PAD_L - PAD_R)) * (drag.b - drag.a);
          v0 = drag.a - dt; v1 = drag.b - dt;
          clampWindow(); fetchWindow(); schedule();
          return;
        }
      }
      const x = e.clientX - r.left;
      if (x >= PAD_L) setCursor(tOf(x, r.width));
    });
    const endDrag = () => { drag = null; ch.classList.remove("panning"); };
    ch.addEventListener("pointerup", endDrag);
    ch.addEventListener("pointercancel", endDrag);
    ch.addEventListener("dblclick", () => { if (sum) setWindow(0, sum.duration_s); });
    ov.addEventListener("pointerdown", (e) => {
      if (!sum || e.button !== 0) return;
      ov.setPointerCapture(e.pointerId);
      const x = e.clientX - ov.getBoundingClientRect().left;
      brush = { x0: x, x1: x };
    });
    ov.addEventListener("pointermove", (e) => {
      if (!brush) return;
      brush.x1 = e.clientX - ov.getBoundingClientRect().left;
      schedule();
    });
    ov.addEventListener("pointerup", (e) => {
      if (!brush || !sum) return;
      const r = ov.getBoundingClientRect();
      const d = Math.max(sum.duration_s, MIN_SPAN_S);
      const T = (x) => ((x - PAD_L) / (r.width - PAD_L - PAD_R)) * d;
      const b = brush; brush = null;
      if (Math.abs(b.x1 - b.x0) > 4) setWindow(T(b.x0), T(b.x1));
      else { const c = T(b.x0), half = (v1 - v0) / 2; setWindow(c - half, c + half); }
    });
    window.addEventListener("keydown", (e) => {
      if (!shownNow || !sum) return;
      const t = e.target.tagName;
      if (t === "INPUT" || t === "SELECT" || t === "TEXTAREA" || e.ctrlKey || e.altKey || e.metaKey) return;
      const span = v1 - v0;
      if (e.key === "+" || e.key === "=") zoom(0.8);
      else if (e.key === "-") zoom(1.25);
      else if (e.key === "ArrowLeft") setWindow(v0 - span * 0.1, v1 - span * 0.1);
      else if (e.key === "ArrowRight") setWindow(v0 + span * 0.1, v1 + span * 0.1);
      else if (e.key === "Home") setWindow(0, sum.duration_s);
      else return;
      e.preventDefault();
    });
    new ResizeObserver(() => { if (sum) fetchWindow(); schedule(); }).observe(wrap);

    // ---------- controls ----------
    $("lv-open").addEventListener("click", () => open(() => window.OxiBridge.flightLogOpen()));
    $("lv-close").addEventListener("click", async () => { await window.OxiBridge.flightLogClose(); unload(); });
    $("lv-fit").addEventListener("click", () => sum && setWindow(0, sum.duration_s));
    $("lv-armed").addEventListener("click", () => { const a = sum && armedPart(); if (a) setWindow(a[0] - 0.5, a[1] + 0.5); });
    $("lv-zin").addEventListener("click", () => zoom(0.5));
    $("lv-zout").addEventListener("click", () => zoom(2));
    $("lv-evfilter").addEventListener("change", (e) => { filter = e.target.value; renderEvents(); });
    $("lv-groups").addEventListener("change", (e) => {
      const t = e.target;
      if (!t.classList.contains("lv-group")) return;
      if (t.checked) groupsOn.add(t.dataset.id); else groupsOn.delete(t.dataset.id);
      try { localStorage.setItem(STORE_GROUPS, JSON.stringify([...groupsOn])); } catch (err) { /* storage off */ }
      fetchWindow(); renderCursor(); schedule();
      if (cursorT != null) readAt(cursorT);
    });
    $("lv-events").addEventListener("click", (e) => {
      const li = e.target.closest("li");
      if (!li || !sum) return;
      const ev = filteredEvents()[Number(li.dataset.i)];
      if (!ev) return;
      let span = v1 - v0;
      if (span > 30) span = 20;
      setWindow(ev.t - span / 2, ev.t + span / 2);
      setCursor(ev.t);
    });
    // VEHICLE -> Logs: "Open in LOG tab" after a download.
    document.addEventListener("click", async (e) => {
      const t = e.target;
      if (!(t instanceof HTMLElement) || t.id !== "lv-open-saved") return;
      t.disabled = true;
      const ok = await open(() => window.OxiBridge.flightLogOpenSaved());
      t.disabled = false;
      if (ok || messageBad) api.onWantShow();
    });

    const api = {
      onWantShow: () => {},
      // The theme changed (js/theme.js): the canvases and the legends read their colours again.
      themeChanged() { renderAll(); },
      // The tab became visible: pick up a log opened at start-up
      // (OXIDECK_OPEN_LOG) or before a page reload.
      async shown() {
        shownNow = true;
        if (!sum && !message) {
          const s = await window.OxiBridge.flightLogSummary();
          if (s && !sum) { load(s); return; }
        }
        renderAll();
        if (sum) fetchWindow();
      },
      hidden() { shownNow = false; },
    };
    renderAll();
    return api;
  }
  return { create };
})();

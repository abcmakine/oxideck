// SPDX-License-Identifier: GPL-3.0-or-later
// MISSION tab: a local mission plan on the home-centred NED grid.
//
// Design status: editing works locally (the plan lives in this window and in
// browser storage); nothing is sent to the vehicle. The controller side is
// done in SITL (Oxipilot F14b: Takeoff, Waypoint, Land, Return; up to 64
// items; atomic, validated upload over MISSION_*). OxiDeck still needs the
// MISSION_* protocol and the vehicle's lat/lon origin to convert NED to
// MISSION_ITEM_INT.
//
// Terrain (terrain.js, the back end's terrain.rs): with a home position
// from the vehicle and a terrain provider, the profile draws the ground
// under the track (relative to the ground at home, on the same "above home"
// axis), each item's height above ground, and CHECKS flag every leg that
// comes below the clearance, and every leg whose terrain is not known.
// The height checked is the path the vehicle flies (src-tauri flown_path.rs:
// Oxipilot takes each item's height at once and climbs or descends at its
// own rates while it flies across), drawn solid; the straight line between
// the points is drawn faint for reference.
"use strict";

window.OxiMission = (function () {
  const MAX_ITEMS = 64;          // core_types::MAX_MISSION_ITEMS
  const MAX_ALT_M = 1000;        // core_mission::MAX_ALT_M
  const MAX_HOLD_S = 3600;       // core_mission::MAX_HOLD_S
  const DEFAULT_RADIUS_M = 1;    // core_mission::DEFAULT_ACCEPT_RADIUS_M (radius 0)
  // Geofence defaults of the controller (F13). The vehicle's own values are
  // not readable over MAVLink yet (FENCE_* is open), so they are drawn as
  // defaults, dashed.
  const FENCE = { radius_m: 300, ceiling_m: 120, margin_m: 5 };
  const STORE_KEY = "oxideck.mission.v1";
  const LABEL = { takeoff: "Takeoff", wp: "Waypoint", land: "Land", rtl: "Return" };

  function create() {
    const $ = (id) => document.getElementById(id);
    let items = load();
    let sel = items.length ? 0 : -1;
    let adding = false;
    let vehicle = null; // last frame with a reported position
    let vehicleSig = ""; // what of it the plan shows (see update)
    let rtlAlt = null;  // RTL_RETURN_ALT from the vehicle, if read
    // Flight model fields the vehicle reported (RTL_CLIMB_VEL, POS_TILT_MAX);
    // the rest are Oxipilot's defaults in the back end.
    let vehModel = {};
    // view: metres per pixel and centre (north, east)
    const view = { mpp: 0.25, cn: 10, ce: 10 };
    const plan = $("mi-plan"), prof = $("mi-profile");
    const pctx = plan.getContext("2d"), rctx = prof.getContext("2d");
    let pw = 0, ph = 0, rw = 0, rh = 0, fitted = false;
    // Terrain: the hub, the home it was asked for, the last answer.
    let terrain = null, homeGeo = null, tans = null, tTimer = 0, tSeq = 0, tSettings = null;

    function load() {
      try { const v = JSON.parse(localStorage.getItem(STORE_KEY) || "[]"); return Array.isArray(v) ? v : []; }
      catch (e) { return []; }
    }
    function save() { try { localStorage.setItem(STORE_KEY, JSON.stringify(items)); } catch (e) { /* storage off */ } }
    const css = (n) => getComputedStyle(document.documentElement).getPropertyValue(n).trim();

    // ---------- geometry ----------
    const toPx = (n, e) => [pw / 2 + (e - view.ce) / view.mpp, ph / 2 - (n - view.cn) / view.mpp];
    const toNE = (x, y) => [view.cn - (y - ph / 2) * view.mpp, view.ce + (x - pw / 2) * view.mpp];

    // Track the vehicle would fly: [{n, e, alt, i, kind, accept}] starting
    // at home (kind: how it arrives there, terrain::PointKind).
    function track() {
      const pts = [{ n: 0, e: 0, alt: 0, i: -1, kind: "home", accept: 0 }];
      let cur = pts[0];
      const back = rtlAlt != null ? rtlAlt : 10; // RTL_RETURN_ALT default
      items.forEach((it, i) => {
        if (it.type === "takeoff") cur = { n: cur.n, e: cur.e, alt: it.alt, i, kind: "takeoff", accept: 0 };
        else if (it.type === "wp") cur = { n: it.n, e: it.e, alt: it.alt, i, kind: "waypoint", accept: it.radius || 0 };
        else if (it.type === "land") cur = { n: cur.n, e: cur.e, alt: 0, i, kind: "land", accept: 0 };
        else if (it.type === "rtl") {
          pts.push({ n: cur.n, e: cur.e, alt: Math.max(cur.alt, back), i, kind: "return", accept: 0 });
          pts.push({ n: 0, e: 0, alt: Math.max(cur.alt, back), i, kind: "return", accept: 0 });
          cur = { n: 0, e: 0, alt: 0, i, kind: "land", accept: 0 };
        }
        pts.push(cur);
      });
      return pts;
    }

    // ---------- checks (same rules as core-mission, plus fence defaults) ----------
    function checks() {
      const out = [];
      const add = (lvl, text, i) => out.push({ lvl, text, i });
      if (!items.length) { add("warn", "Empty plan", -1); return out; }
      if (items.length > MAX_ITEMS) add("bad", "More than " + MAX_ITEMS + " items: the vehicle refuses the upload (NO_SPACE)", -1);
      if (items[0].type !== "takeoff") add("warn", "First item is not a take-off: Mission mode refuses to start on the ground", 0);
      let ended = -1;
      items.forEach((it, i) => {
        const n = "#" + (i + 1) + " ";
        if (ended >= 0) { add("warn", n + "after " + LABEL[items[ended].type] + " at #" + (ended + 1) + ": never reached", i); return; }
        if (it.type === "takeoff" && !(it.alt > 0 && it.alt <= MAX_ALT_M)) add("bad", n + "take-off height must be above 0 and at most " + MAX_ALT_M + " m", i);
        if (it.type === "wp") {
          if (!(it.alt >= 0 && it.alt <= MAX_ALT_M)) add("bad", n + "height outside 0.." + MAX_ALT_M + " m", i);
          if (!(it.hold >= 0 && it.hold <= MAX_HOLD_S)) add("bad", n + "hold outside 0.." + MAX_HOLD_S + " s", i);
          if (!Number.isFinite(it.radius) || it.radius < 0) add("bad", n + "acceptance radius must be 0 or more", i);
          if (Math.hypot(it.n, it.e) > FENCE.radius_m - FENCE.margin_m) add("warn", n + "beyond the default fence radius (" + FENCE.radius_m + " m)", i);
        }
        if ((it.type === "wp" || it.type === "takeoff") && it.alt > FENCE.ceiling_m - FENCE.margin_m) {
          add("warn", n + "above the default fence ceiling (" + FENCE.ceiling_m + " m): the vehicle caps the climb", i);
        }
        if (it.type === "land" || it.type === "rtl") ended = i;
      });
      if (ended < 0) add("warn", "No Land or Return at the end: the vehicle holds at the last item", -1);
      if (!out.length) add("ok", "No problems found by the local checks", -1);
      terrainChecks(add);
      return out;
    }

    // ---------- terrain ----------
    function terrainChecks(add) {
      if (!terrain) return;
      const info = terrain.info();
      if (!info) { add("warn", "Terrain not checked: terrain is off (SETTINGS → MAP → Terrain)", -1); return; }
      if (!homeGeo) { add("warn", "Terrain not checked: needs the home position (a vehicle with a position fix)", -1); return; }
      const p = tans && tans.profile;
      if (!p) return; // asking
      if (p.home_why) { add("warn", "Terrain at home not known (" + whyText(p.home_why) + "): legs not checked", -1); return; }
      const cl = fmtM(p.clearance_m), mg = fmtM(p.margin_m);
      const why = "the terrain model may be wrong by up to " + mg + " m here (" + info.name + ": its stated 90 % error at home plus at the point)";
      let bad = 0, unknown = 0, caution = 0;
      for (const leg of p.legs) {
        if (leg.vertical) continue;
        const n = leg.item != null ? "#" + (leg.item + 1) + " " : "";
        if (leg.below) {
          bad++;
          add("bad", n + "the flown path comes to " + leg.min_agl_m.toFixed(0) + " m above the terrain model, below the " + cl + " m clearance (" + leg.min_at_m.toFixed(0) + " m along the track)", leg.item != null ? leg.item : -1);
        } else if (leg.caution) {
          caution++;
          add("warn", n + "caution: the flown path comes to " + leg.min_agl_m.toFixed(0) + " m above the terrain model (" + leg.min_at_m.toFixed(0) + " m along the track): above the " + cl + " m clearance, but " + why + "; your call", leg.item != null ? leg.item : -1);
        }
        if (leg.unknown > 0) {
          unknown++;
          add("warn", n + "terrain not known along part of the leg: not checked there", leg.item != null ? leg.item : -1);
        }
      }
      if (!bad && !unknown && !caution) add("ok", "The flown path stays at least " + cl + " m above the terrain model, with its " + mg + " m error margin on top (" + info.name + ")", -1);
      else if (!bad && !unknown) add("ok", "The flown path stays above the " + cl + " m clearance everywhere (" + info.name + ")", -1);
    }
    const fmtM = (v) => (Math.round(v * 10) / 10).toString();
    // What the page knows of the flight model: the vehicle's parameters and
    // the default geofence ceiling (targets above it are capped).
    function flightModel() {
      return Object.assign({ ceiling_m: FENCE.ceiling_m - FENCE.margin_m }, vehModel);
    }
    function modelText(p) {
      const m = p.model;
      return "flown path (Oxipilot mission model): climb " + fmtM(m.climb_max_mps) + " m/s" + (vehModel.climb_max_mps != null ? " (vehicle)" : "") +
        ", descent " + fmtM(m.descent_max_mps) + " m/s, " + fmtM(m.speed_max_mps) + " m/s across" + (vehModel.tilt_max_deg != null ? ", tilt " + fmtM(m.tilt_max_deg) + " deg (vehicle)" : "") +
        "; dashed: planned line";
    }
    function whyText(w) {
      return { no_provider: "no terrain provider", no_tile: "tile not available", void: "no height in the model", outside: "outside the model" }[w] || String(w);
    }
    function terrainRoute() {
      return track().map((p) => ({ n: p.n, e: p.e, alt: p.alt, item: p.i < 0 ? null : p.i, kind: p.kind, accept_m: p.accept }));
    }
    function askProfile() {
      clearTimeout(tTimer);
      tTimer = setTimeout(async () => {
        const seq = ++tSeq;
        if (!terrain || !homeGeo || !terrain.info()) { tans = null; showTerrain(); return; }
        const r = await terrain.profile(homeGeo, terrainRoute(), flightModel());
        if (seq !== tSeq) return;
        tans = r.value || null;
        showTerrain();
      }, 400);
    }
    function showTerrain() {
      const el = $("mi-terrain");
      if (el && terrain) {
        const info = terrain.info();
        el.innerHTML = "";
        const a = document.createElement("a");
        a.href = "#";
        if (!info) a.textContent = "terrain off";
        else if (!homeGeo) a.textContent = "terrain: needs home";
        else {
          a.textContent = "Terrain: " + info.name + (tans && tans.missing_tiles ? " (some tiles missing)" : "");
          a.title = info.attribution;
          a.addEventListener("click", (e) => { e.preventDefault(); terrain.openAttribution(); });
        }
        el.appendChild(a);
      }
      const bad = renderChecks();
      renderList(bad);
      if (!$("mi-props").contains(document.activeElement)) renderProps();
      draw();
    }
    // The terrain report of a plan item (its last route point).
    function pointOf(i) {
      const p = tans && tans.profile;
      if (!p) return null;
      let hit = null;
      p.points.forEach((x) => { if (x.item === i) hit = x; });
      return hit;
    }

    // ---------- list and properties ----------
    function summary(it) {
      if (it.type === "wp") return "N " + it.n.toFixed(0) + " E " + it.e.toFixed(0) + " · " + it.alt.toFixed(0) + " m";
      if (it.type === "takeoff") return it.alt.toFixed(0) + " m";
      return "";
    }
    function renderList(bad) {
      const ol = $("mi-list");
      ol.innerHTML = "";
      items.forEach((it, i) => {
        const li = document.createElement("li");
        li.className = (i === sel ? "sel" : "") + (bad.has(i) ? " bad" : "");
        li.innerHTML = "<span></span><small></small>";
        li.firstChild.textContent = LABEL[it.type];
        li.lastChild.textContent = summary(it);
        li.addEventListener("click", () => { sel = i; render(); });
        ol.appendChild(li);
      });
      $("mi-count").textContent = items.length + " / " + MAX_ITEMS;
      $("mi-empty").hidden = items.length > 0;
    }
    function field(label, key, value, unit, step) {
      return '<div class="prow"><span>' + label + (unit ? " (" + unit + ")" : "") + '</span><input class="mval" data-k="' + key +
        '" type="number" step="' + (step || 1) + '" value="' + value + '"></div>';
    }
    function renderProps() {
      const body = $("mi-props");
      const it = items[sel];
      $("mi-title").textContent = it ? "#" + (sel + 1) + " " + LABEL[it.type] : "-";
      if (!it) { body.innerHTML = '<div class="pnote">Select an item.</div>'; return; }
      if (body.contains(document.activeElement)) return; // do not disturb typing
      let h = '<div class="pgroup"><div class="pgroup-head">' + LABEL[it.type].toUpperCase() + "</div>";
      if (it.type === "takeoff") h += field("Height above home", "alt", it.alt, "m");
      if (it.type === "wp") {
        h += field("North", "n", it.n, "m") + field("East", "e", it.e, "m") + field("Height above home", "alt", it.alt, "m") +
          field("Hold", "hold", it.hold, "s") + field("Accept radius", "radius", it.radius, "m", 0.5);
        h += '<div class="src">0 m radius = controller default (' + DEFAULT_RADIUS_M + " m); reached within 1 m vertically.</div>";
      }
      if ((it.type === "wp" || it.type === "takeoff") && terrain && terrain.info() && homeGeo) {
        const tp = pointOf(sel);
        h += '<div class="src">' + (tp && tp.agl_m != null
          ? "Above ground: " + tp.agl_m.toFixed(0) + " m (terrain " + (tp.ground_m >= 0 ? "+" : "") + tp.ground_m.toFixed(0) + " m from home)"
          : "Above ground: not known" + (tp && tp.why ? " (" + whyText(tp.why) + ")" : (tans && tans.profile && tans.profile.home_why ? " (terrain at home: " + whyText(tans.profile.home_why) + ")" : ""))) + "</div>";
      }
      if (it.type === "land") h += '<div class="pnote">Lands where it is, then disarms.</div>';
      if (it.type === "rtl") h += '<div class="pnote">Hands over to Return: climbs to RTL_RETURN_ALT (' +
        (rtlAlt != null ? rtlAlt + " m, read from the vehicle" : "default 10 m; parameters not read") + "), flies home, lands.</div>";
      h += "</div>";
      body.innerHTML = h;
      for (const inp of body.querySelectorAll("input.mval")) {
        inp.addEventListener("change", () => {
          const v = Number(inp.value);
          if (Number.isFinite(v)) { it[inp.dataset.k] = v; save(); }
          render(true);
        });
      }
    }
    function renderChecks() {
      const list = checks();
      $("mi-checks").innerHTML = list.map((c) => '<div class="check ' + c.lvl + '"><i></i><span></span></div>').join("");
      [...$("mi-checks").children].forEach((d, k) => { d.lastChild.textContent = list[k].text; });
      return new Set(list.filter((c) => c.lvl === "bad" && c.i >= 0).map((c) => c.i));
    }

    // ---------- drawing ----------
    function resize() {
      const dpr = window.devicePixelRatio || 1;
      pw = plan.clientWidth; ph = plan.clientHeight; rw = prof.clientWidth; rh = prof.clientHeight;
      plan.width = pw * dpr; plan.height = ph * dpr; prof.width = rw * dpr; prof.height = rh * dpr;
      pctx.setTransform(dpr, 0, 0, dpr, 0, 0); rctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      draw();
    }
    function niceStep(px) {
      const raw = view.mpp * px;
      const p = Math.pow(10, Math.floor(Math.log10(raw)));
      return [1, 2, 5, 10].map((k) => k * p).find((s) => s >= raw);
    }
    function drawPlan() {
      const c = pctx;
      c.clearRect(0, 0, pw, ph);
      if (!pw) return;
      // grid
      const step = niceStep(40);
      const [nTop, eLeft] = toNE(0, 0), [nBot, eRight] = toNE(pw, ph);
      c.lineWidth = 1;
      for (let e = Math.ceil(eLeft / step) * step; e <= eRight; e += step) {
        const [x] = toPx(0, e);
        c.strokeStyle = Math.round(e / step) % 5 === 0 ? css("--grid-major") : css("--grid-fine");
        c.beginPath(); c.moveTo(x + 0.5, 0); c.lineTo(x + 0.5, ph); c.stroke();
      }
      for (let n = Math.ceil(nBot / step) * step; n <= nTop; n += step) {
        const [, y] = toPx(n, 0);
        c.strokeStyle = Math.round(n / step) % 5 === 0 ? css("--grid-major") : css("--grid-fine");
        c.beginPath(); c.moveTo(0, y + 0.5); c.lineTo(pw, y + 0.5); c.stroke();
      }
      // axes through home
      const [hx, hy] = toPx(0, 0);
      c.strokeStyle = css("--text-dim");
      c.beginPath(); c.moveTo(hx, 0); c.lineTo(hx, ph); c.moveTo(0, hy); c.lineTo(pw, hy); c.stroke();
      // default fence (dashed): the limit red, its margin amber
      c.setLineDash([6, 5]);
      c.strokeStyle = css("--bad");
      c.beginPath(); c.arc(hx, hy, FENCE.radius_m / view.mpp, 0, Math.PI * 2); c.stroke();
      c.strokeStyle = css("--warn");
      c.beginPath(); c.arc(hx, hy, (FENCE.radius_m - FENCE.margin_m) / view.mpp, 0, Math.PI * 2); c.stroke();
      c.setLineDash([]);
      // the route (magenta); the selected item in the accent
      const pts = track();
      const accent = css("--accent"), route = css("--route"), text = css("--text"), dim = css("--text-dim");
      c.strokeStyle = route; c.lineWidth = 2.5;
      c.beginPath();
      pts.forEach((p, k) => { const [x, y] = toPx(p.n, p.e); if (k) c.lineTo(x, y); else c.moveTo(x, y); });
      c.stroke();
      // home: a square (waypoints are circles)
      c.fillStyle = css("--bg-1"); c.strokeStyle = text; c.lineWidth = 2;
      c.beginPath(); c.rect(hx - 9, hy - 9, 18, 18); c.fill(); c.stroke();
      c.fillStyle = text; c.font = "bold 12px Segoe UI, sans-serif"; c.textAlign = "center"; c.textBaseline = "middle";
      c.fillText("H", hx, hy + 0.5);
      // waypoints
      items.forEach((it, i) => {
        if (it.type !== "wp") return;
        const [x, y] = toPx(it.n, it.e);
        const r = Math.max(it.radius || DEFAULT_RADIUS_M, 0) / view.mpp;
        if (r > 3) { c.strokeStyle = css("--grid-major"); c.lineWidth = 1; c.beginPath(); c.arc(x, y, r, 0, Math.PI * 2); c.stroke(); }
        c.fillStyle = i === sel ? accent : css("--bg-1"); c.strokeStyle = i === sel ? accent : text; c.lineWidth = 2;
        c.beginPath(); c.arc(x, y, 10, 0, Math.PI * 2); c.fill(); c.stroke();
        c.fillStyle = i === sel ? css("--on-accent") : text; c.font = "bold 12px Segoe UI, sans-serif";
        c.fillText(String(i + 1), x, y + 0.5);
        c.fillStyle = dim; c.font = "12px Segoe UI, sans-serif"; c.textAlign = "left";
        c.fillText(it.alt.toFixed(0) + " m", x + 12, y - 9);
        c.textAlign = "center";
      });
      // vehicle (only with a reported position)
      if (vehicle) {
        const [x, y] = toPx(vehicle.pos_ned_m[0], vehicle.pos_ned_m[1]);
        c.save(); c.translate(x, y); c.rotate(vehicle.yaw_rad);
        c.fillStyle = css("--own"); c.strokeStyle = css("--own-edge"); c.lineWidth = 1.5;
        c.beginPath(); c.moveTo(0, -11); c.lineTo(7, 8); c.lineTo(0, 4); c.lineTo(-7, 8); c.closePath(); c.fill(); c.stroke();
        c.restore();
      }
      // scale bar
      const sb = step / view.mpp;
      c.strokeStyle = dim; c.lineWidth = 1;
      c.beginPath(); c.moveTo(pw - 20 - sb, ph - 16); c.lineTo(pw - 20, ph - 16); c.moveTo(pw - 20 - sb, ph - 20); c.lineTo(pw - 20 - sb, ph - 12);
      c.moveTo(pw - 20, ph - 20); c.lineTo(pw - 20, ph - 12); c.stroke();
      c.fillStyle = dim; c.textAlign = "center"; c.fillText(step + " m", pw - 20 - sb / 2, ph - 26);
      // north arrow
      c.fillStyle = text; c.fillText("N ↑", 26, ph - 40);
    }
    function drawProfile() {
      const c = rctx;
      c.clearRect(0, 0, rw, rh);
      if (!rw) return;
      const pts = track();
      let d = 0;
      const dist = pts.map((p, k) => (k ? (d += Math.hypot(p.n - pts[k - 1].n, p.e - pts[k - 1].e)) : 0));
      const total = Math.max(d, 10);
      const tp = tans && tans.profile && !tans.profile.home_why && tans.profile.points.length === pts.length ? tans.profile : null;
      const gs = tp ? tp.samples.filter((s) => s.ground_m != null) : [];
      const gmax = gs.length ? Math.max(...gs.map((s) => s.ground_m)) : 0;
      const gmin = gs.length ? Math.min(0, ...gs.map((s) => s.ground_m)) : 0;
      const top = Math.max(FENCE.ceiling_m * 0.25, gmax + (tp ? tp.caution_m : 0), ...pts.map((p) => p.alt)) * 1.15;
      const lo = gmin < 0 ? gmin * 1.15 : 0;
      const L = 40, R = 14, T = 10, B = 20;
      const X = (m) => L + (m / total) * (rw - L - R), Y = (a) => rh - B - ((a - lo) / (top - lo)) * (rh - T - B);
      const red = css("--bad"), amber = css("--warn"), dim = css("--text-dim");
      c.font = "12px Segoe UI, sans-serif"; c.fillStyle = dim; c.strokeStyle = css("--line-soft"); c.lineWidth = 1;
      c.textAlign = "right"; c.textBaseline = "middle";
      for (let k = 0; k <= 4; k++) {
        const a = lo + ((top - lo) / 4) * k, y = Y(a);
        c.beginPath(); c.moveTo(L, y + 0.5); c.lineTo(rw - R, y + 0.5); c.stroke();
        c.fillText(a.toFixed(0) + " m", L - 6, y);
      }
      c.textAlign = "center";
      c.fillText("0 m", X(0), rh - 8); c.fillText(total.toFixed(0) + " m along track", X(total) - 40, rh - 8);
      if (FENCE.ceiling_m < top) {
        c.setLineDash([6, 5]); c.strokeStyle = red;
        c.beginPath(); c.moveTo(L, Y(FENCE.ceiling_m)); c.lineTo(rw - R, Y(FENCE.ceiling_m)); c.stroke(); c.setLineDash([]);
        c.fillStyle = css("--bad-fg"); c.textAlign = "left"; c.fillText("fence ceiling (default)", L + 6, Y(FENCE.ceiling_m) - 8);
      }
      if (tp) drawGround(c, tp, X, Y, lo);
      const accent = css("--accent"), route = css("--route");
      // The straight line between the points: what was planned, not what
      // is flown (faint and dashed when the flown path is known).
      c.strokeStyle = route; c.lineWidth = tp ? 1 : 2; c.globalAlpha = tp ? 0.55 : 1;
      if (tp) c.setLineDash([4, 4]);
      c.beginPath();
      pts.forEach((p, k) => { if (k) c.lineTo(X(dist[k]), Y(p.alt)); else c.moveTo(X(0), Y(p.alt)); });
      c.stroke(); c.setLineDash([]); c.globalAlpha = 1;
      if (tp) {
        // The flown path (the model's lower bound), red where it comes
        // below clearance + margin.
        c.strokeStyle = route; c.lineWidth = 2; c.beginPath();
        tp.samples.forEach((q, k) => (k ? c.lineTo(X(q.d_m), Y(q.flown_m)) : c.moveTo(X(q.d_m), Y(q.flown_m))));
        c.stroke();
        // Red below the clearance (a failure), amber inside clearance +
        // model margin (a caution).
        c.lineWidth = 3;
        for (let k = 1; k < tp.samples.length; k++) {
          const a = tp.samples[k - 1], b = tp.samples[k];
          if (a.agl_m == null || b.agl_m == null || !(Math.abs(b.d_m - a.d_m) > 0)) continue;
          const low = Math.min(a.agl_m, b.agl_m);
          if (low >= tp.caution_m) continue;
          c.strokeStyle = low < tp.clearance_m ? red : amber;
          c.beginPath(); c.moveTo(X(a.d_m), Y(a.flown_m)); c.lineTo(X(b.d_m), Y(b.flown_m)); c.stroke();
        }
        c.fillStyle = dim; c.textAlign = "right"; c.textBaseline = "middle";
        c.fillText(modelText(tp), rw - R - 6, T + 6);
        c.textAlign = "center";
      }
      pts.forEach((p, k) => {
        if (p.i < 0 || (k + 1 < pts.length && pts[k + 1].i === p.i)) return;
        c.fillStyle = p.i === sel ? accent : css("--bg-1"); c.strokeStyle = p.i === sel ? accent : css("--text");
        c.beginPath(); c.arc(X(dist[k]), Y(p.alt), 4, 0, Math.PI * 2); c.fill(); c.stroke();
        const tpt = tp && tp.points[k];
        if (tpt && tpt.agl_m != null && (items[p.i] || {}).type !== "land") {
          c.fillStyle = tpt.agl_m < tp.clearance_m ? css("--bad-fg") : tpt.agl_m < tp.caution_m ? css("--warn-fg") : dim;
          c.textAlign = "center";
          c.fillText(tpt.agl_m.toFixed(0) + " AGL", X(dist[k]), Y(p.alt) - 10);
        }
      });
    }
    // The ground under the track (above home), clearance + margin above it
    // (dashed; the caution line).
    function drawGround(c, tp, X, Y, lo) {
      const s = tp.samples;
      // The ground in the earth colour of the horizon; the caution line amber.
      const earth = css("--earth"), amber = css("--warn");
      c.fillStyle = earth; c.strokeStyle = earth; c.lineWidth = 1.2;
      let run = [];
      const flush = () => {
        if (run.length > 1) {
          c.beginPath(); c.moveTo(X(run[0].d_m), Y(lo));
          for (const q of run) c.lineTo(X(q.d_m), Y(q.ground_m));
          c.lineTo(X(run[run.length - 1].d_m), Y(lo)); c.closePath(); c.globalAlpha = 0.3; c.fill(); c.globalAlpha = 1;
          c.beginPath(); run.forEach((q, i) => (i ? c.lineTo(X(q.d_m), Y(q.ground_m)) : c.moveTo(X(q.d_m), Y(q.ground_m)))); c.stroke();
          c.setLineDash([3, 4]); c.strokeStyle = amber;
          c.beginPath(); run.forEach((q, i) => (i ? c.lineTo(X(q.d_m), Y(q.ground_m + tp.caution_m)) : c.moveTo(X(q.d_m), Y(q.ground_m + tp.caution_m)))); c.stroke();
          c.setLineDash([]); c.strokeStyle = earth;
        }
        run = [];
      };
      for (const q of s) { if (q.ground_m == null) flush(); else run.push(q); }
      flush();
      // Unknown stretches: a grey band at the bottom.
      c.fillStyle = css("--text-dim");
      for (let k = 1; k < s.length; k++) {
        if (s[k].ground_m == null || s[k - 1].ground_m == null) c.fillRect(X(s[k - 1].d_m), Y(lo) - 4, Math.max(1, X(s[k].d_m) - X(s[k - 1].d_m)), 4);
      }
    }
    function draw() { drawPlan(); drawProfile(); }

    // Fit home and every waypoint into the plan view.
    function fit() {
      if (!pw || !ph) return;
      const ns = [0], es = [0];
      for (const it of items) if (it.type === "wp") { ns.push(it.n); es.push(it.e); }
      const n0 = Math.min(...ns), n1 = Math.max(...ns), e0 = Math.min(...es), e1 = Math.max(...es);
      view.cn = (n0 + n1) / 2; view.ce = (e0 + e1) / 2;
      view.mpp = Math.min(20, Math.max(0.02, Math.max((n1 - n0 + 20) / ph, (e1 - e0 + 20) / pw)));
      draw();
    }

    function render(keepProps) {
      askProfile();
      const bad = renderChecks();
      renderList(bad);
      if (!keepProps || !$("mi-props").contains(document.activeElement)) renderProps();
      draw();
    }

    // ---------- editing ----------
    function insert(it) {
      if (items.length >= MAX_ITEMS) return;
      const at = sel >= 0 ? sel + 1 : items.length;
      items.splice(at, 0, it); sel = at; save(); render();
    }
    function setAdding(on) {
      adding = on;
      $("mi-add-wp").classList.toggle("active", on);
      plan.parentElement.classList.toggle("adding", on);
      $("mi-hint").textContent = on ? "Click to add a waypoint · Esc ends" : "Drag a waypoint to move it · wheel zooms · right-drag pans";
    }
    function lastAlt() {
      for (let i = Math.min(sel, items.length - 1); i >= 0; i--) if (items[i].alt != null) return items[i].alt;
      return 8;
    }
    function hit(x, y) {
      for (let i = items.length - 1; i >= 0; i--) {
        const it = items[i];
        if (it.type !== "wp") continue;
        const [px, py] = toPx(it.n, it.e);
        if (Math.hypot(px - x, py - y) <= 10) return i;
      }
      return -1;
    }
    let drag = null;
    plan.addEventListener("mousedown", (ev) => {
      const r = plan.getBoundingClientRect(), x = ev.clientX - r.left, y = ev.clientY - r.top;
      if (ev.button === 2 || ev.button === 1) { drag = { pan: true, x, y, cn: view.cn, ce: view.ce }; return; }
      if (adding) {
        const [n, e] = toNE(x, y);
        insert({ type: "wp", n: Math.round(n * 2) / 2, e: Math.round(e * 2) / 2, alt: lastAlt(), hold: 0, radius: 0 });
        return;
      }
      const i = hit(x, y);
      if (i >= 0) { sel = i; drag = { item: i }; render(); }
    });
    window.addEventListener("mousemove", (ev) => {
      const r = plan.getBoundingClientRect(), x = ev.clientX - r.left, y = ev.clientY - r.top;
      if (x >= 0 && y >= 0 && x <= pw && y <= ph) {
        const [n, e] = toNE(x, y);
        $("mi-cursor").textContent = "N " + n.toFixed(1) + " m · E " + e.toFixed(1) + " m";
      }
      if (!drag) return;
      if (drag.pan) { view.cn = drag.cn + (y - drag.y) * view.mpp; view.ce = drag.ce - (x - drag.x) * view.mpp; draw(); return; }
      const [n, e] = toNE(x, y);
      const it = items[drag.item];
      it.n = Math.round(n * 2) / 2; it.e = Math.round(e * 2) / 2;
      render(true);
    });
    window.addEventListener("mouseup", () => { if (drag && drag.item != null) save(); drag = null; });
    plan.addEventListener("contextmenu", (e) => e.preventDefault());
    plan.addEventListener("wheel", (ev) => {
      ev.preventDefault();
      const r = plan.getBoundingClientRect(), x = ev.clientX - r.left, y = ev.clientY - r.top;
      const [n0, e0] = toNE(x, y);
      view.mpp = Math.min(20, Math.max(0.02, view.mpp * (ev.deltaY > 0 ? 1.2 : 1 / 1.2)));
      const [n1, e1] = toNE(x, y);
      view.cn += n0 - n1; view.ce += e0 - e1;
      draw();
    }, { passive: false });
    window.addEventListener("keydown", (e) => { if (e.key === "Escape" && adding) setAdding(false); });

    $("mi-add-wp").addEventListener("click", () => setAdding(!adding));
    $("mi-add-takeoff").addEventListener("click", () => insert({ type: "takeoff", alt: 8 }));
    $("mi-add-land").addEventListener("click", () => insert({ type: "land" }));
    $("mi-add-rtl").addEventListener("click", () => insert({ type: "rtl" }));
    // Undo for the plan changes that remove items (Delete, Clear, Example):
    // MIL-STD-1472H 5.1.3.11.1.10 asks for undo or an "are you sure?"
    // before a deletion. Clear and Example keep their question as well.
    // Up to UNDO_MAX steps, in this session only; field edits are not
    // undone here.
    const UNDO_MAX = 20;
    const undo = [];
    function remember(what) {
      undo.push({ what, items: JSON.stringify(items), sel });
      if (undo.length > UNDO_MAX) undo.shift();
      showUndo();
    }
    function showUndo() {
      const b = $("mi-undo"), last = undo[undo.length - 1];
      b.disabled = !last;
      b.title = last ? "Undo " + last.what : "Nothing to undo";
    }
    $("mi-undo").addEventListener("click", () => {
      const u = undo.pop();
      if (!u) return;
      items = JSON.parse(u.items); sel = Math.min(u.sel, items.length - 1); save(); render(); showUndo();
    });
    $("mi-delete").addEventListener("click", () => {
      if (sel < 0) return;
      remember("delete of item #" + (sel + 1));
      items.splice(sel, 1); sel = Math.min(sel, items.length - 1); save(); render();
    });
    $("mi-clear").addEventListener("click", () => {
      if (items.length && confirm("Clear the local plan (" + items.length + " items)? The vehicle is not affected.")) { remember("clear"); items = []; sel = -1; save(); render(); }
    });
    function example() {
      // The shape of Oxipilot's F14b SITL test: take-off to 8 m, two
      // waypoints 20 m apart, Return.
      items = [
        { type: "takeoff", alt: 8 },
        { type: "wp", n: 20, e: 0, alt: 8, hold: 0, radius: 0 },
        { type: "wp", n: 20, e: 20, alt: 12, hold: 2, radius: 0 },
        { type: "rtl" },
      ];
      sel = 1; save(); render(); fit();
    }
    $("mi-example").addEventListener("click", () => {
      if (!items.length || confirm("Replace the local plan with the example?")) { if (items.length) remember("example"); example(); }
    });
    $("mi-example-link").addEventListener("click", (e) => { e.preventDefault(); if (items.length) remember("example"); example(); });

    new ResizeObserver(resize).observe(plan);
    new ResizeObserver(resize).observe(prof);
    setAdding(false);
    render();

    // The clearance lives in the map settings (map.json), with the provider.
    async function loadClearance() {
      const r = await window.OxiBridge.mapCall("settings");
      if (!r.value) return;
      tSettings = r.value;
      $("mi-clearance").value = r.value.clearance_m;
      $("mi-clearance").min = r.value.clearance_m_range[0]; $("mi-clearance").max = r.value.clearance_m_range[1];
    }
    $("mi-clearance").addEventListener("change", async () => {
      const v = Number($("mi-clearance").value);
      if (!Number.isFinite(v)) return;
      if (!tSettings) await loadClearance();
      const r = await window.OxiBridge.mapCall("set_terrain", { provider: tSettings ? tSettings.terrain_provider : "", clearance: v });
      if (r.error) alert("Clearance: " + r.error);
      await loadClearance();
      askProfile();
    });

    return {
      example,
      // The theme changed (js/theme.js): the canvases read their colours again.
      themeChanged() { draw(); },
      // The terrain hub (terrain.js): the home it knows, the ground along the plan.
      setTerrain(t) {
        terrain = t;
        t.onChange((what) => {
          if (what === "vehicle") return;
          const h = t.home();
          const moved = (h && !homeGeo) || (!h && homeGeo) || (h && homeGeo && (h.lat !== homeGeo.lat || h.lon !== homeGeo.lon));
          homeGeo = h;
          if (what === "changed") loadClearance();
          if (moved || what === "changed") { tans = null; askProfile(); }
        });
        loadClearance();
        askProfile();
      },
      // Latest frame: the vehicle is drawn only if it reports a position.
      // The plan is redrawn only when what it shows of the vehicle changed
      // (position to the centimetre, heading to 0.01 rad), not every frame.
      update(f) {
        const v = f && f.reported && f.reported.position && f.reported.horizontal ? f : null;
        const sig = v ? v.pos_ned_m[0].toFixed(2) + "," + v.pos_ned_m[1].toFixed(2) + "," + v.yaw_rad.toFixed(2) : "";
        vehicle = v;
        if (sig === vehicleSig) return;
        vehicleSig = sig;
        if (plan.offsetParent) drawPlan();
      },
      // Parameters from the vehicle: RTL_RETURN_ALT shapes the Return leg,
      // RTL_CLIMB_VEL and POS_TILT_MAX the flown path's climb and
      // acceleration.
      params(list) {
        const num = (name) => {
          const p = list.find((x) => x.name === name);
          const v = p ? Number(p.value) : NaN;
          return Number.isFinite(v) ? v : null;
        };
        const v = num("RTL_RETURN_ALT");
        const m = {};
        const climb = num("RTL_CLIMB_VEL"), tilt = num("POS_TILT_MAX");
        if (climb != null) m.climb_max_mps = climb;
        if (tilt != null) m.tilt_max_deg = tilt;
        const changed = JSON.stringify(m) !== JSON.stringify(vehModel);
        vehModel = m;
        if (v !== rtlAlt) { rtlAlt = v; render(true); }
        if (changed) askProfile();
      },
      shown() { resize(); if (!fitted) { fitted = true; fit(); } },
      // The planned route for the 3D view: take-off point and waypoints.
      route() {
        const out = [];
        for (const it of items) {
          if (it.type === "takeoff") out.push({ n: 0, e: 0, alt: it.alt });
          else if (it.type === "wp") out.push({ n: it.n, e: it.e, alt: it.alt });
        }
        return out;
      },
    };
  }

  return { create };
})();

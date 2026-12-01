// SPDX-License-Identifier: GPL-3.0-or-later
// FLIGHT -> Map (key 4): the vehicle, its home, the flown track and the
// MISSION plan on a real map (Leaflet, ui/vendor/leaflet), and the offline
// area download panel.
//
// Tiles never come from a server directly: the tile layer's URL is the
// back end's `tile:` protocol (bridge.tileUrl), which answers from the
// on-disk cache or fetches (src-tauri/src/map_service.rs). Providers are
// data (map-providers/*.toml plus the user's own, SETTINGS -> MAP); nothing
// here is specific to one. The attribution of the shown provider is always
// on the map (bottom right); its link opens in the system browser.
//
// Terrain (terrain.js, the back end's terrain.rs): the ground under the
// cursor and under the vehicle, bottom left, with the terrain provider's
// name (its attribution on hover, its link on click); the offline panel can
// add the area's terrain tiles to a download.
"use strict";

window.OxiMap = (function () {
  // Metres per degree: the same constant as the back end and the Oxipilot
  // SITL use between latitude/longitude and north/east.
  const M_PER_DEG = 111320;
  const TRACK_MAX = 20000;   // points kept in the flown track
  const TRACK_STEP_M = 0.5;  // a new point when the vehicle moved this far
  const esc = (t) => String(t).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" }[c]));
  const store = (k, v) => { try { localStorage.setItem(k, v); } catch (e) { /* storage off */ } };
  const load = (k) => { try { return localStorage.getItem(k); } catch (e) { return null; } };
  const fmtBytes = (b) => b >= 1e9 ? (b / 1e9).toFixed(2) + " GB" : b >= 1e6 ? (b / 1e6).toFixed(1) + " MB" : Math.round(b / 1e3) + " kB";
  const css = (n) => getComputedStyle(document.documentElement).getPropertyValue(n).trim();
  // The vehicle along its heading: an arrow, or a plane outline for a
  // fixed wing (js/vehicleclass.js), filled in --own with an --own-edge
  // outline so it reads on light and dark tiles alike.
  const VC = window.OxiVehicleClass;
  const vehicleIcon = (cls) => L.divIcon({ className: "map-vehicle", html: "<i>" + VC.svg(cls, VC.mapSize(cls)) + "</i>",
    iconSize: [VC.mapSize(cls), VC.mapSize(cls)] });
  const fmtTime = (s) => s >= 3600 ? (s / 3600).toFixed(1) + " h" : s >= 60 ? Math.round(s / 60) + " min" : s + " s";

  function create(el, panel) {
    const B = window.OxiBridge, L = window.L;
    let map = null, layer = null, providers = [], all = [], providerId = load("oxideck.map.provider");
    let follow = true, visible = false, opts = { trail: true, mission: true };
    let vehicle = null, heading = 0, home = null, route = [];
    const track = [];
    let trackLine, vehicleMarker, homeMarker, missionLine, missionMarks, areaRects, noFix;
    let terrain = null, groundBox = null, cursorText = "", groundTimer = 0, groundSeq = 0;
    const CURSOR_MIN_ZOOM = 10; // no cursor heights on a world view (each one may cost a tile)
    const api = { onFollowChange: null };

    // ---------- the map ----------
    function ensure() {
      if (map) return true;
      if (!L) return false;
      map = L.map(el, { zoomControl: false, minZoom: 1, maxZoom: 21, keyboard: false, worldCopyJump: true });
      map.attributionControl.setPrefix(false);
      // Its scale and a north mark (MIL-STD-1472H 5.2.4.2, 5.2.1.1.4 a):
      // the map is always north up, so the mark is fixed.
      L.control.scale({ metric: true, imperial: false, position: "bottomleft", maxWidth: 160 }).addTo(map);
      const north = document.createElement("div");
      north.className = "overlay map-north";
      north.title = "North is up: the map is not rotated";
      north.textContent = "N ↑";
      el.appendChild(north);
      // The side panel and the timeline open and close beside it.
      new ResizeObserver(() => { if (visible) map.invalidateSize(); }).observe(el);
      // Attribution links open outside the app (the view must not navigate).
      const ac = map.attributionControl.getContainer();
      ac.addEventListener("click", (e) => {
        const a = e.target.closest("a[data-provider]");
        if (!a) return;
        e.preventDefault();
        B.mapCall("open_attribution", { id: a.dataset.provider });
      });
      let saved = null;
      try { saved = JSON.parse(load("oxideck.map.view") || "null"); } catch (e) { /* damaged: world view */ }
      if (saved && isFinite(saved.lat) && isFinite(saved.lon) && isFinite(saved.z)) map.setView([saved.lat, saved.lon], saved.z);
      else map.setView([20, 0], 2);
      map.on("dragstart", () => setFollow(false));
      map.on("moveend", () => {
        const c = map.getCenter();
        store("oxideck.map.view", JSON.stringify({ lat: c.lat, lon: c.lng, z: map.getZoom() }));
        if (!panel.hidden) replan();
      });
      // Colours from the theme (style.css): the flown track grey, the plan
      // (the active route) magenta; repainted when the theme changes.
      trackLine = L.polyline([], { color: css("--track"), weight: 3, opacity: 0.9, interactive: false }).addTo(map);
      missionLine = L.polyline([], { color: css("--route"), weight: 3, interactive: false }).addTo(map);
      missionMarks = L.layerGroup().addTo(map);
      areaRects = L.layerGroup().addTo(map);
      homeMarker = L.marker([0, 0], { icon: L.divIcon({ className: "map-home", html: "H", iconSize: [20, 20] }), interactive: false, keyboard: false });
      vehicleMarker = L.marker([0, 0], { icon: vehicleIcon(VC.get()), interactive: false, keyboard: false, zIndexOffset: 1000 });
      VC.onChange((cls) => { vehicleMarker.setIcon(vehicleIcon(cls)); draw(); });
      noFix = document.createElement("div");
      noFix.className = "map-nofix";
      noFix.textContent = "No position from the vehicle (GLOBAL_POSITION_INT with a fix)";
      el.appendChild(noFix);
      groundBox = document.createElement("div");
      groundBox.className = "map-ground";
      groundBox.hidden = true;
      groundBox.addEventListener("click", (e) => {
        if (!e.target.closest("[data-terrain-link]") || !terrain) return;
        e.preventDefault();
        terrain.openAttribution();
      });
      el.appendChild(groundBox);
      map.on("mousemove", (e) => cursorGround(e.latlng));
      map.on("mouseout", () => { clearTimeout(groundTimer); groundSeq++; cursorText = ""; showGround(); });
      setLayer(providerId);
      return true;
    }

    // ---------- terrain readout ----------
    function unknownHtml(why) { return '<span class="muted" title="' + esc(why || "not known") + '">-</span>'; }
    function showGround() {
      if (!groundBox || !terrain) return;
      const info = terrain.info();
      const v = terrain.vehicle();
      let h = "";
      if (cursorText) h += "<div><span>Ground at cursor</span><b>" + cursorText + "</b></div>";
      if (vehicle) {
        h += "<div><span>Ground under vehicle</span><b>" + (v && v.ground_m != null ? Math.round(v.ground_m) + " m" : unknownHtml(v && v.why)) + "</b></div>";
        h += "<div><span>Above ground</span><b>" + (v && v.agl_m != null ? v.agl_m.toFixed(0) + " m" : unknownHtml(v && v.why)) + "</b></div>";
      }
      if (!h) { groundBox.hidden = true; return; }
      h += info
        ? '<a href="#" data-terrain-link title="' + esc(info.attribution) + '">Terrain: ' + esc(info.name) + "</a>"
        : '<span class="muted">Terrain off (SETTINGS → MAP)</span>';
      groundBox.innerHTML = h;
      groundBox.hidden = false;
    }
    function cursorGround(ll) {
      if (!terrain) return;
      clearTimeout(groundTimer);
      if (map.getZoom() < CURSOR_MIN_ZOOM) { cursorText = '<span class="muted">zoom in</span>'; showGround(); return; }
      groundTimer = setTimeout(async () => {
        const seq = ++groundSeq;
        const r = await terrain.ground(ll.lat, ll.lng);
        if (seq !== groundSeq) return; // a newer position was asked, or the cursor left
        const p = r.value && r.value.points[0];
        cursorText = r.error ? unknownHtml(r.error) : p && p.m != null ? Math.round(p.m) + " m" : unknownHtml(p && p.text);
        showGround();
      }, 200);
    }

    function provider(id) { return providers.find((p) => p.id === id) || null; }

    function attributionHtml(p) {
      return '<a href="#" data-provider="' + esc(p.id) + '" title="' + esc(p.attribution_url || p.name) + '">' + esc(p.attribution) + "</a>";
    }

    function setLayer(id) {
      const p = provider(id) || providers[0];
      if (!p) return;
      providerId = p.id;
      store("oxideck.map.provider", p.id);
      if (!map) return;
      if (layer) map.removeLayer(layer);
      const url = B.tileUrl(p.id);
      if (!url) return;
      layer = L.tileLayer(url, {
        tileSize: p.tile_size,
        zoomOffset: p.tile_size === 512 ? -1 : 0,
        minNativeZoom: p.min_zoom,
        maxNativeZoom: p.max_zoom,
        maxZoom: 21,
        attribution: attributionHtml(p),
      }).addTo(map);
      if (!panel.hidden) renderPanel();
    }

    function toLatLon(lat1e7, lon1e7) { return [lat1e7 * 1e-7, lon1e7 * 1e-7]; }

    // North/east metres from home to latitude/longitude (the MISSION plan
    // is local NED from home).
    function fromHome(n, e) {
      return [home[0] + n / M_PER_DEG, home[1] + e / (M_PER_DEG * Math.cos(home[0] * Math.PI / 180))];
    }

    function drawMission() {
      if (!map) return;
      missionMarks.clearLayers();
      if (!opts.mission || !home || !route.length) { missionLine.setLatLngs([]); return; }
      const pts = route.map((r) => fromHome(r.n, r.e));
      missionLine.setLatLngs(pts);
      pts.forEach((ll, i) => {
        if (i === 0) return; // the take-off point is home
        L.marker(ll, { icon: L.divIcon({ className: "map-wp", html: String(i), iconSize: [18, 18] }), interactive: false, keyboard: false }).addTo(missionMarks);
      });
    }

    function draw() {
      if (!map || !visible) return;
      noFix.hidden = !!vehicle;
      if (home) { homeMarker.setLatLng(home); if (!map.hasLayer(homeMarker)) homeMarker.addTo(map); }
      else if (map.hasLayer(homeMarker)) map.removeLayer(homeMarker);
      if (vehicle) {
        vehicleMarker.setLatLng(vehicle);
        if (!map.hasLayer(vehicleMarker)) vehicleMarker.addTo(map);
        const i = vehicleMarker.getElement() && vehicleMarker.getElement().firstChild;
        if (i) i.style.transform = "rotate(" + heading.toFixed(1) + "deg)";
        if (follow) {
          const c = map.latLngToContainerPoint(vehicle), s = map.getSize();
          if (Math.abs(c.x - s.x / 2) > 2 || Math.abs(c.y - s.y / 2) > 2) map.setView(vehicle, map.getZoom(), { animate: false });
        }
      } else if (map.hasLayer(vehicleMarker)) map.removeLayer(vehicleMarker);
      trackLine.setLatLngs(opts.trail ? track : []);
    }

    function setFollow(on) {
      if (follow === on) return;
      follow = on;
      if (api.onFollowChange) api.onFollowChange(on);
      if (on) draw();
    }

    // Distance in metres between two [lat, lon] (small distances).
    function dist(a, b) {
      const n = (b[0] - a[0]) * M_PER_DEG, e = (b[1] - a[1]) * M_PER_DEG * Math.cos(a[0] * Math.PI / 180);
      return Math.hypot(n, e);
    }

    // ---------- offline area panel ----------
    let planTimer = 0, plan = null, poll = 0, areas = [];
    function zoomInputs() {
      const lo = panel.querySelector("#mo-zmin"), hi = panel.querySelector("#mo-zmax");
      return { lo: Number(lo && lo.value), hi: Number(hi && hi.value) };
    }
    let withTerrain = load("oxideck.map.offlineTerrain") !== "0", terrainPlan = null, expectTerrain = null;
    function terrainId() { const i = terrain && terrain.info(); return i ? i.id : null; }
    function areaArgs(withT) {
      const b = map.getBounds(), z = zoomInputs();
      const area = { provider: providerId, south: b.getSouth(), west: b.getWest(), north: b.getNorth(), east: b.getEast(), min_zoom: z.lo, max_zoom: z.hi };
      if (withT && terrainId()) area.terrain = terrainId();
      return { area };
    }
    async function replanTerrain() {
      const box = panel.querySelector("#mo-tplan");
      terrainPlan = null;
      if (!box) return;
      if (!withTerrain) { box.textContent = ""; return; }
      const r = await B.mapCall("offline_plan_terrain", areaArgs(true));
      if (r.error) { box.innerHTML = '<span class="bad">' + esc(r.error) + "</span>"; return; }
      terrainPlan = r.value;
      const p = r.value;
      box.innerHTML = p.ok
        ? p.tiles.toLocaleString() + " terrain tiles at zoom " + p.min_zoom + ", about " + fmtBytes(p.est_bytes) + ", up to " + fmtTime(p.est_seconds)
        : '<span class="bad">' + esc(p.note || "not possible") + "</span>";
    }
    function renderPanel() {
      const p = provider(providerId);
      if (!p) { panel.innerHTML = '<div class="ovl-head">OFFLINE AREA</div><div class="mo-note bad">No map provider.</div>'; return; }
      const z = map ? map.getZoom() : 10;
      const rule = { forbidden: "not allowed", limited: "limited to " + p.offline.max_tiles + " tiles", allowed: "allowed" }[p.offline.mode];
      panel.innerHTML =
        '<div class="ovl-head">OFFLINE AREA <button class="mo-x" id="mo-close" title="Close">✕</button></div>' +
        '<div class="mo-row"><span>Provider</span><b>' + esc(p.name) + "</b></div>" +
        '<div class="mo-row"><span>Offline</span><b class="' + (p.offline.mode === "forbidden" ? "bad" : p.offline.mode === "limited" ? "warn" : "good") + '">' + rule + "</b></div>" +
        '<div class="mo-why">' + esc(p.offline.reason) + "</div>" +
        '<div class="mo-row"><span>Area</span><b>the visible map</b></div>' +
        '<div class="mo-zoom"><label>Zoom <input id="mo-zmin" type="number" min="' + p.min_zoom + '" max="' + p.max_zoom + '" value="' + Math.max(p.min_zoom, Math.min(p.max_zoom, z) - 4) + '"></label>' +
        '<label>to <input id="mo-zmax" type="number" min="' + p.min_zoom + '" max="' + p.max_zoom + '" value="' + Math.max(p.min_zoom, Math.min(p.max_zoom, z)) + '"></label></div>' +
        '<div id="mo-plan" class="mo-plan">…</div>' +
        (terrainId() ? '<label class="mo-terrain" title="Also download the terrain heights of the area (one zoom) as a second saved area, within the terrain provider\'s own limits"><input type="checkbox" id="mo-with-terrain"' + (withTerrain ? " checked" : "") + "> Also terrain heights</label><div id=\"mo-tplan\" class=\"mo-why\"></div>" : "") +
        '<div class="mo-btns"><button class="btn primary" id="mo-start">Download</button><button class="btn" id="mo-cancel" hidden>Cancel</button></div>' +
        '<div id="mo-progress" hidden><div class="bar"><i id="mo-bar" style="width:0%"></i></div><div id="mo-count" class="mo-why"></div></div>' +
        '<div class="ovl-head mo-sub">SAVED AREAS</div><div id="mo-areas"></div>';
      panel.querySelector("#mo-close").addEventListener("click", () => showPanel(false));
      panel.querySelector("#mo-zmin").addEventListener("input", replan);
      panel.querySelector("#mo-zmax").addEventListener("input", replan);
      const wt = panel.querySelector("#mo-with-terrain");
      if (wt) wt.addEventListener("change", () => { withTerrain = wt.checked; store("oxideck.map.offlineTerrain", withTerrain ? "1" : "0"); replan(); });
      panel.querySelector("#mo-start").addEventListener("click", start);
      panel.querySelector("#mo-cancel").addEventListener("click", () => B.mapCall("offline_cancel"));
      replan();
      loadAreas();
      pollStatus();
    }
    function replan() {
      clearTimeout(planTimer);
      planTimer = setTimeout(async () => {
        if (!map || panel.hidden) return;
        const box = panel.querySelector("#mo-plan");
        replanTerrain();
        const r = await B.mapCall("offline_plan", areaArgs(false));
        plan = r.value || null;
        if (!box) return;
        if (r.error) { box.innerHTML = '<div class="mo-note bad">' + esc(r.error) + "</div>"; return; }
        const p = r.value;
        if (!p.ok && !p.tiles) { box.innerHTML = '<div class="mo-note bad">' + esc(p.note || "not possible") + "</div>"; const s0 = panel.querySelector("#mo-start"); if (s0) s0.disabled = true; return; }
        box.innerHTML =
          '<div class="mo-row"><span>Tiles</span><b>' + p.tiles.toLocaleString() + "</b></div>" +
          '<div class="mo-row"><span>Size</span><b>about ' + fmtBytes(p.est_bytes) + "</b></div>" +
          '<div class="mo-row"><span>Time</span><b>up to ' + fmtTime(p.est_seconds) + " (" + p.rate_per_s + " /s)</b></div>" +
          (p.note ? '<div class="mo-note ' + (p.ok ? "warn" : "bad") + '">' + esc(p.note) + "</div>" : "");
        const s = panel.querySelector("#mo-start");
        if (s) s.disabled = !p.ok || running;
      }, 250);
    }
    let running = false;
    async function start() {
      const withT = !!(withTerrain && terrainPlan && terrainPlan.ok);
      const r = await B.mapCall("offline_start", areaArgs(withT));
      if (r.error) { const box = panel.querySelector("#mo-plan"); if (box) box.insertAdjacentHTML("beforeend", '<div class="mo-note bad">' + esc(r.error) + "</div>"); return; }
      expectTerrain = withT ? terrainId() : null;
      pollStatus();
    }
    // Time left of a running download (MIL-STD-1472H 5.1.2.1.6.8.2), from
    // the rate since it started; said once it has run 2 s.
    let runStart = null;
    function timeLeft(s) {
      if (s.state !== "running") { runStart = null; return ""; }
      const now = performance.now();
      if (!runStart || s.done < runStart.done) runStart = { t: now, done: s.done };
      const el = (now - runStart.t) / 1000, n = s.done - runStart.done;
      if (el < 2 || n <= 0) return ", estimating the time left";
      const left = Math.round((s.total - s.done) / (n / el));
      return ", about " + (left >= 120 ? Math.round(left / 60) + " min" : left + " s") + " left";
    }
    async function pollStatus() {
      clearTimeout(poll);
      if (panel.hidden) return;
      const r = await B.mapCall("offline_status");
      const s = r.value;
      if (!s) return;
      const wasRunning = running;
      running = s.state === "running";
      const prog = panel.querySelector("#mo-progress");
      if (prog) {
        prog.hidden = s.state === "idle";
        const pct = s.total ? (100 * s.done / s.total) : 0;
        panel.querySelector("#mo-bar").style.width = pct.toFixed(1) + "%";
        const label = { running: "Downloading", done: "Done", cancelled: "Cancelled", failed: "Stopped", idle: "" }[s.state] +
          (s.provider && !provider(s.provider) ? " (terrain)" : "");
        panel.querySelector("#mo-count").textContent = label + ": " + s.done.toLocaleString() + " of " + s.total.toLocaleString() +
          " (" + s.fetched + " fetched, " + s.skipped + " already cached, " + s.failed + " failed, " + fmtBytes(s.bytes) + ")" + timeLeft(s) +
          (s.message ? " - " + s.message : "");
        panel.querySelector("#mo-cancel").hidden = !running;
        const st = panel.querySelector("#mo-start");
        st.disabled = running || !(plan && plan.ok);
      }
      // The terrain part starts right after the map part is done.
      const terrainNext = !running && !!expectTerrain && s.state === "done" && s.provider !== expectTerrain;
      if (!running && !terrainNext) expectTerrain = null;
      if (wasRunning && !running && !terrainNext) { loadAreas(); replan(); }
      if (running || terrainNext) poll = setTimeout(pollStatus, 500);
    }
    async function loadAreas() {
      const r = await B.mapCall("offline_areas");
      areas = r.value || [];
      const box = panel.querySelector("#mo-areas");
      areaRects.clearLayers();
      for (const a of areas) {
        L.rectangle([[a.bbox.south, a.bbox.west], [a.bbox.north, a.bbox.east]], { color: css("--text-dim"), weight: 1, dashArray: "4 3", fill: false, interactive: false }).addTo(areaRects);
      }
      if (!box) return;
      if (!areas.length) { box.innerHTML = '<div class="mo-why">None yet. Tiles in a saved area are kept whatever the cache limit.</div>'; return; }
      box.innerHTML = areas.map((a) => {
        const p = provider(a.provider);
        const d = new Date(a.created_s * 1000).toISOString().slice(0, 10);
        return '<div class="mo-area"><span>' + esc(p ? p.name : a.provider) + " · z" + a.min_zoom + "-" + a.max_zoom + " · " + a.tiles.toLocaleString() + " tiles · " + d + "</span>" +
          '<button class="btn" data-show="' + a.id + '" title="Show the area">Show</button><button class="btn" data-forget="' + a.id + '" title="Forget the area: its tiles become ordinary cache tiles">Forget</button></div>';
      }).join("");
      box.querySelectorAll("[data-show]").forEach((b) => b.addEventListener("click", () => {
        const a = areas.find((x) => String(x.id) === b.dataset.show);
        if (a) { setFollow(false); map.fitBounds([[a.bbox.south, a.bbox.west], [a.bbox.north, a.bbox.east]]); }
      }));
      box.querySelectorAll("[data-forget]").forEach((b) => b.addEventListener("click", async () => {
        await B.mapCall("offline_delete", { id: Number(b.dataset.forget) });
        loadAreas();
      }));
    }
    function showPanel(on) {
      panel.hidden = !on;
      if (on) renderPanel();
      else { clearTimeout(poll); if (areaRects) areaRects.clearLayers(); }
    }

    // ---------- interface ----------
    // (getOwnPropertyDescriptors keeps the getters live.)
    Object.defineProperties(api, Object.getOwnPropertyDescriptors({
      get follow() { return follow; },
      get visible() { return visible; },
      // The Leaflet map once shown the first time (other layers, traffic.js).
      leaflet() { return map; },
      // Shows or hides the map (it is created the first time it is shown).
      show(on) {
        visible = on;
        el.hidden = !on;
        if (!on) { showPanel(false); return; }
        if (!ensure()) return;
        map.invalidateSize();
        drawMission();
        draw();
      },
      // Providers from the back end (bundled, then the user's).
      async loadProviders() {
        const r = await B.mapCall("providers");
        all = r.value || [];
        providers = all.filter((p) => p.kind === "image");
        if (!provider(providerId)) providerId = providers.length ? providers[0].id : null;
        if (map) setLayer(providerId);
        return providers;
      },
      providers() { return providers; },
      // Every provider, terrain (elevation) ones too.
      allProviders() { return all; },
      provider() { return providerId; },
      setProvider(id) { setLayer(id); },
      // A frame (live or from history). The track grows only from live frames.
      update(f, live) {
        const rep = (k) => !!(f.reported && f.reported[k]);
        vehicle = rep("global") ? toLatLon(f.lat_1e7, f.lon_1e7) : null;
        const h = rep("home") ? toLatLon(f.home_lat_1e7, f.home_lon_1e7) : null;
        const homeMoved = (h && !home) || (!h && home) || (h && home && (h[0] !== home[0] || h[1] !== home[1]));
        home = h;
        heading = ((f.yaw_rad * 180 / Math.PI) % 360 + 360) % 360;
        if (live && vehicle && (!track.length || dist(track[track.length - 1], vehicle) >= TRACK_STEP_M)) {
          track.push(vehicle);
          if (track.length > TRACK_MAX) track.shift();
        }
        if (homeMoved) drawMission();
        draw();
      },
      setMission(points) { route = points || []; drawMission(); },
      // The terrain hub (terrain.js): ground under the cursor and the vehicle.
      setTerrain(t) { terrain = t; t.onChange(() => { if (visible) showGround(); }); },
      layers(o) { opts = Object.assign(opts, o); drawMission(); draw(); },
      clearTrail() { track.length = 0; draw(); },
      setFollow,
      zoom(f) { if (map) (f < 1 ? map.zoomIn() : map.zoomOut()); },
      // Fits vehicle, track, home and plan.
      fit() {
        if (!map) return;
        const pts = track.slice();
        if (vehicle) pts.push(vehicle);
        if (home) pts.push(home);
        if (home) for (const r of route) pts.push(fromHome(r.n, r.e));
        if (!pts.length) return;
        setFollow(false);
        if (pts.length === 1) map.setView(pts[0], Math.max(map.getZoom(), 17));
        else map.fitBounds(pts, { padding: [40, 40], maxZoom: 19 });
      },
      home() { if (map && home) { setFollow(false); map.setView(home, Math.max(map.getZoom(), 17)); } },
      // The theme changed (js/theme.js): repaint the lines drawn in theme colours.
      themeChanged() {
        if (!map) return;
        trackLine.setStyle({ color: css("--track") });
        missionLine.setStyle({ color: css("--route") });
        areaRects.eachLayer((r) => r.setStyle({ color: css("--text-dim") }));
      },
      offlinePanel(on) { if (map) showPanel(on === undefined ? panel.hidden : on); },
    }));
    return api;
  }

  return { create };
})();

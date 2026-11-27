// SPDX-License-Identifier: GPL-3.0-or-later
// Air traffic the vehicle forwards (MAVLink ADSB_VEHICLE; the table, ages,
// distances and alert levels are the back end's, src-tauri/src/traffic.rs).
// Draws each aircraft on the map (FLY -> Map) as an arrow turned to its
// course with a label (callsign, altitude, speed), lists them in FLY, and
// holds the alert thresholds of SETTINGS -> TRAFFIC. Display only: nothing
// goes to the vehicle.
"use strict";

window.OxiTraffic = (function () {
  const esc = (t) => String(t).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" }[c]));
  const store = (k, v) => { try { localStorage.setItem(k, v); } catch (e) { /* storage off */ } };
  const load = (k) => { try { return localStorage.getItem(k); } catch (e) { return null; } };
  const KEY_SHOW = "oxideck.traffic.show", KEY_SETTINGS = "oxideck.traffic.settings";
  const FIELDS = ["warn_h_m", "warn_v_m", "advise_h_m", "advise_v_m", "cpa_time_s"];
  const DATUM = { qnh: "QNH", gnss: "GNSS" };

  const name = (e) => e.callsign || e.icao;
  const dist = (m) => (m == null ? "-" : m >= 1000 ? (m / 1000).toFixed(1) + " km" : Math.round(m) + " m");
  // Relative altitude with a climb/descent mark (their vertical speed).
  function rel(e) {
    if (e.rel_alt_m == null) return "?";
    const v = Math.round(e.rel_alt_m);
    const mark = e.climb_mps == null || Math.abs(e.climb_mps) < 0.5 ? "" : e.climb_mps > 0 ? "↑" : "↓";
    return (v > 0 ? "+" : "") + v + " m" + mark;
  }
  const abs = (e) => (e.alt_m == null ? "alt ?" : Math.round(e.alt_m) + " m " + DATUM[e.datum]);
  const speed = (e) => (e.speed_mps == null ? "" : Math.round(e.speed_mps) + " m/s");
  const brg = (e) => (e.bearing_deg != null ? String(Math.round(e.bearing_deg) % 360).padStart(3, "0") + "°" : "bearing ?");
  // One line for the alert area: who, distance, bearing, relative height.
  const describe = (e) => name(e) + " · " + dist(e.distance_m) + " · " + brg(e) + " · " + rel(e) + " rel";
  // The level as words (the back end's "advisory" / "warning").
  const LEVEL_WORD = { advisory: "CAUTION", warning: "WARNING" };

  // mapView: map.js (its leaflet map once created); list: the FLY list box.
  function create(mapView, list) {
    const L = window.L;
    let snap = null, layer = null, show = load(KEY_SHOW) !== "0";
    const markers = new Map(); // icao -> Leaflet marker

    function ensureLayer() {
      if (layer) return true;
      const map = mapView.leaflet();
      if (!map || !L) return false;
      layer = L.layerGroup().addTo(map);
      return true;
    }

    function drawMap() {
      if (!ensureLayer()) return;
      const seen = new Set();
      for (const e of show && snap ? snap.entries : []) {
        if (e.lat == null || e.lon == null) continue;
        seen.add(e.icao);
        let m = markers.get(e.icao);
        if (!m) {
          m = L.marker([e.lat, e.lon], {
            icon: L.divIcon({ className: "map-traffic", html: "<i></i><span></span>", iconSize: [24, 24] }),
            keyboard: false, zIndexOffset: 500,
          }).addTo(layer);
          markers.set(e.icao, m);
        }
        m.setLatLng([e.lat, e.lon]);
        const el = m.getElement();
        if (!el) continue;
        el.className = el.className.replace(/\s*(lvl-\S+|stale|nohdg)/g, "") + " lvl-" + e.level + (e.stale ? " stale" : "") + (e.heading_deg == null ? " nohdg" : "");
        el.firstChild.style.transform = "rotate(" + (e.heading_deg || 0).toFixed(0) + "deg)";
        el.lastChild.innerHTML = (LEVEL_WORD[e.level] ? '<em class="lvlw">TRAFFIC ' + LEVEL_WORD[e.level] + "</em><br>" : "") +
          "<b>" + esc(name(e)) + (e.simulated ? " (sim)" : "") + "</b><br>" +
          esc(rel(e)) + " · " + esc(abs(e)) + (speed(e) ? "<br>" + esc(speed(e)) : "");
        el.title = tip(e);
      }
      for (const [id, m] of markers) {
        if (!seen.has(id)) { layer.removeLayer(m); markers.delete(id); }
      }
    }

    function tip(e) {
      return "ICAO " + e.icao + (e.squawk != null ? ", squawk " + e.squawk.toString(8).padStart(4, "0") : "") +
        "\nAge " + e.age_s.toFixed(1) + " s" +
        (e.cpa_s != null ? "\nClosest approach in " + Math.round(e.cpa_s) + " s at " + dist(e.cpa_m) : "") +
        "\nRelative altitude: its " + DATUM[e.datum] + " altitude minus our MSL altitude";
    }

    function drawList() {
      const rows = show && snap ? snap.entries : [];
      list.hidden = !rows.length;
      if (!rows.length) { list.innerHTML = ""; return; }
      let h = '<div class="tr-head">TRAFFIC (ADS-B) <span>' + rows.length + '</span></div><div class="tr-note">Alerts computed by the ground station</div>';
      if (!snap.own_position) h += '<div class="tr-note">No vehicle position: no distances or alerts</div>';
      else if (!snap.own_altitude) h += '<div class="tr-note">No vehicle altitude: heights unknown</div>';
      h += rows.slice(0, 12).map((e) =>
        '<div class="tr-row lvl-' + e.level + (e.stale ? " stale" : "") + '" data-icao="' + esc(e.icao) + '" title="' + esc(tip(e)) + '">' +
        "<i></i><b>" + (LEVEL_WORD[e.level] ? '<em class="lvlw">' + LEVEL_WORD[e.level] + "</em> " : "") + esc(name(e)) + "</b><span>" + dist(e.distance_m) +
        (e.bearing_deg != null ? " " + String(Math.round(e.bearing_deg) % 360).padStart(3, "0") + "°" : "") +
        "</span><span>" + esc(rel(e)) + "</span></div>").join("");
      if (rows.length > 12) h += '<div class="tr-note">and ' + (rows.length - 12) + " more on the map</div>";
      list.innerHTML = h;
    }
    list.addEventListener("click", (ev) => {
      const r = ev.target.closest("[data-icao]");
      const e = r && snap && snap.entries.find((x) => x.icao === r.dataset.icao);
      const map = mapView.leaflet();
      if (!e || e.lat == null || !map || !mapView.visible) return;
      mapView.setFollow(false);
      map.setView([e.lat, e.lon], Math.max(map.getZoom(), 12));
    });

    // ---------- settings (SETTINGS -> TRAFFIC) ----------
    const input = (k) => document.getElementById("tr-" + k);
    async function applySettings(s) {
      const err = await window.OxiBridge.setTrafficSettings(s);
      const box = document.getElementById("tr-error");
      if (box) { box.textContent = err || ""; box.hidden = !err; }
      if (!err) store(KEY_SETTINGS, JSON.stringify(s));
      return err;
    }
    async function initSettings() {
      let s = null;
      try { s = JSON.parse(load(KEY_SETTINGS) || "null"); } catch (e) { s = null; }
      if (s && (await applySettings(s))) s = null; // saved values no longer accepted: the back end's stay
      if (!s) s = await window.OxiBridge.trafficSettings();
      if (!s) return;
      for (const k of FIELDS) {
        const el = input(k);
        if (!el) continue;
        el.value = s[k];
        el.addEventListener("change", () => {
          const next = {};
          for (const f of FIELDS) next[f] = Number(input(f).value);
          applySettings(next);
        });
      }
    }
    initSettings();

    return {
      // A `traffic` event (the back end's TrafficSnapshot), or null.
      update(s) { snap = s; drawList(); if (mapView.visible) drawMap(); },
      // The map was shown: draw what is known.
      redraw() { if (mapView.visible) drawMap(); },
      get shown() { return show; },
      setShown(on) { show = on; store(KEY_SHOW, on ? "1" : "0"); drawList(); drawMap(); },
    };
  }

  return { create, describe };
})();

// SPDX-License-Identifier: GPL-3.0-or-later
// Terrain heights for the page: the vehicle's height above ground (the HUD's
// AGL row, about once a second), the ground under a point (the map's cursor
// readout) and the ground along the mission plan (MISSION profile). All the
// arithmetic is in the back end (src-tauri/src/terrain.rs); this file only
// asks and shows, and shows nothing rather than a number it cannot back.
//
// Height reference: the vehicle's reported height (-z of its NED position,
// i.e. LOCAL_POSITION_NED or GLOBAL_POSITION_INT.relative_alt) counts from
// home. Height above ground = that height + terrain at home - terrain under
// the vehicle. It is trusted only when home is the vehicle's own
// HOME_POSITION, or the first fix of the session taken while the vehicle was
// disarmed at about zero height (then home is where the height counts from,
// on the ground).
"use strict";

window.OxiTerrain = (function () {
  const VEHICLE_PERIOD_MS = 1000;

  function create() {
    const B = window.OxiBridge;
    const $ = (id) => document.getElementById(id);
    let homeKey = "", homeOnGround = false, home = null;
    let last = null, asking = false, askedAt = 0, lastFrame = null;
    let info = null;           // the elevation provider of the last answer
    const listeners = [];

    function notify(what) { for (const fn of listeners) { try { fn(what); } catch (e) { /* a listener's own fault */ } } }

    function trackHome(f) {
      const rep = f.reported || {};
      const key = rep.home ? f.home_lat_1e7 + "," + f.home_lon_1e7 : "";
      if (key !== homeKey) {
        homeKey = key;
        homeOnGround = !!key && (rep.home_from_vehicle ||
          (!f.armed && rep.position && Math.abs(f.pos_ned_m[2]) < 1.0));
        home = key ? { lat: f.home_lat_1e7 * 1e-7, lon: f.home_lon_1e7 * 1e-7 } : null;
        notify("home");
      } else if (key && rep.home_from_vehicle && !homeOnGround) {
        homeOnGround = true;
      }
    }

    function input(f) {
      const rep = f.reported || {};
      return {
        lat_1e7: f.lat_1e7, lon_1e7: f.lon_1e7, height_m: -f.pos_ned_m[2],
        home_lat_1e7: f.home_lat_1e7, home_lon_1e7: f.home_lon_1e7,
        global: !!rep.global, position: !!rep.position, home: !!rep.home, home_on_ground: homeOnGround,
      };
    }

    function showHud() {
      const b = $("hud-agl"), row = $("hud-agl-row");
      if (!b || !row) return;
      const ref = "Height above ground = the vehicle's height above home + terrain at home - terrain under the vehicle";
      const model = info ? info.name + ", zoom " + info.zoom + " (about " + Math.round(info.pixel_m) + " m pixels at the equator)" : "no terrain provider";
      if (last && last.agl_m != null) {
        b.textContent = last.agl_m.toFixed(0);
        row.title = ref + ".\nTerrain: " + model + ". The model's own error is metres to tens of metres; trees and buildings are not in it. Not for landing.";
      } else {
        b.textContent = "-";
        row.title = "No height above ground: " + (last && last.why ? last.why : "not asked yet") + ".\n" + ref + ".";
      }
    }

    async function askVehicle() {
      if (asking || !lastFrame) return;
      asking = true;
      askedAt = Date.now();
      const r = await B.mapCall("terrain_vehicle", { vehicle: input(lastFrame) });
      asking = false;
      if (r.error) { last = { agl_m: null, why: r.error }; }
      else { last = r.value; info = r.value.provider || null; }
      showHud();
      notify("vehicle");
    }

    const hub = {
      // A telemetry frame (live or history).
      update(f) {
        lastFrame = f;
        trackHome(f);
        if (Date.now() - askedAt >= VEHICLE_PERIOD_MS) askVehicle();
      },
      // The last vehicle answer: {agl_m, ground_m, home_ground_m, why, provider}.
      vehicle() { return last; },
      // Home as {lat, lon}, or null; whether the height counts from it on the ground.
      home() { return home; },
      homeOnGround() { return homeOnGround; },
      info() { return info; },
      // Ground height at a point: {provider, points: [{m, why, text}]}.
      async ground(lat, lon) {
        const r = await B.mapCall("terrain_ground", { points: [{ lat, lon }] });
        if (r.value) info = r.value.provider || null;
        return r;
      },
      // The ground along a route [{n, e, alt, item, kind, accept_m}] from
      // home {lat, lon}; model: the flight model's fields the page knows
      // (flown_path::FlightModel; missing ones take Oxipilot's defaults).
      async profile(h, route, model) {
        const r = await B.mapCall("terrain_profile", { home: h, route, model: model || null });
        if (r.value) info = r.value.provider || null;
        return r;
      },
      // fn(what): "home", "vehicle" or "changed" (settings changed).
      onChange(fn) { listeners.push(fn); },
      // The terrain settings changed: ask again.
      changed() { askedAt = 0; refreshInfo().then(() => { askVehicle(); notify("changed"); }); },
      // Opens the provider's attribution link.
      openAttribution() { if (info) B.mapCall("open_attribution", { id: info.id }); },
    };
    // Which provider is in use (no points: nothing is fetched).
    async function refreshInfo() {
      const r = await B.mapCall("terrain_ground", { points: [] });
      info = r.value ? r.value.provider || null : null;
    }
    showHud();
    refreshInfo().then(() => notify("changed"));
    window.OxiTerrainHub = hub;
    return hub;
  }

  return { create };
})();

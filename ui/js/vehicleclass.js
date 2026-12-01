// SPDX-License-Identifier: GPL-3.0-or-later
// The vehicle class (frame.vehicle: the autopilot HEARTBEAT's MAV_TYPE,
// src-tauri/src/mavlink_link.rs vehicle_class) and its symbol, shared by
// the map, the primary flight data, the 3D views and the SETUP pages.
// The modes a class offers come from the back end (frame.modes, the one
// table in VehicleClass::modes, src-tauri/src/telemetry.rs).
//
// The class is told by the symbol's shape and by its name in words,
// never by colour alone (MIL-STD-1472H 5.1.3.1.16): every class uses the ownship
// fill (--own) with its contrasting outline (--own-edge).
"use strict";

window.OxiVehicleClass = (function () {
  const LABEL = { Unknown: "Unknown", Multirotor: "Multirotor", FixedWing: "Plane", Other: "Other vehicle" };
  // Top-down outlines in a 30 x 30 box, nose up.
  const PATH = {
    // The ownship arrow every vehicle had: multirotor, other, unknown.
    arrow: "M15 2 L26 27 L15 20 L4 27 Z",
    // A plane from above: fuselage, straight wing, tailplane. Wing chord
    // and fuselage are 4 units or more, so at the map's 36 px every part
    // is wider than the 2 px outline on both sides.
    plane: "M15 1 C16.4 1 17.2 2.4 17.2 4.5 L17.2 10 L29 13.5 L29 17.5 L17.2 16.5 L16.6 23 L22 25.5 L22 28.5 L15 27.5 L8 28.5 L8 25.5 L13.4 23 L12.8 16.5 L1 17.5 L1 13.5 L12.8 10 L12.8 4.5 C12.8 2.4 13.6 1 15 1 Z",
  };
  const isPlane = (cls) => cls === "FixedWing";
  const pathFor = (cls) => (isPlane(cls) ? PATH.plane : PATH.arrow);
  // The map symbol's size: the plane's thinner parts get a larger symbol
  // (36 px, about 9.5 mm: some 45 minutes of arc at 70 cm).
  const mapSize = (cls) => (isPlane(cls) ? 36 : 30);
  const svg = (cls, size) => '<svg viewBox="0 0 30 30" width="' + size + '" height="' + size +
    '" aria-hidden="true" focusable="false"><path d="' + pathFor(cls) + '"/></svg>';

  let current = "Unknown";
  const subs = [];
  // The class of the latest frame; without a source it is not known.
  function fromFrame(f) {
    const cls = f && f.source !== "none" && LABEL[f.vehicle] ? f.vehicle : "Unknown";
    if (cls === current) return;
    current = cls;
    document.documentElement.dataset.vehicle = cls;
    for (const fn of subs) fn(cls);
  }
  return {
    LABEL, svg, pathFor, mapSize, isPlane,
    get: () => current,
    fromFrame,
    onChange: (fn) => subs.push(fn),
  };
})();

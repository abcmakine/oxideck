"use strict";
// Which board the vehicle is and what it runs (the back end's
// identity.rs: AUTOPILOT_VERSION and Oxipilot's version line), in plain
// words for the status bar, the Overview and the Firmware page.

window.OxiBoardId = (function () {
  // Board image uids (Oxipilot boards/*.toml) and the names people know
  // them by. Another uid is shown as it is.
  const NAMES = {
    "geprc-f405-hd": "GEPRC F405 HD",
    "cube-orange": "Cube Orange",
    "cube-orange-plus": "Cube Orange+",
    "crazyflie-2-1": "Crazyflie 2.1",
    "example-f405": "Example F405 board",
  };
  let id = null;   // the last identity, or null (no source)

  function boardName(uid) {
    if (!uid) return "";
    return NAMES[uid] || uid;
  }

  // "0.1.0" -> [0, 1, 0]; "0.9.2+7" -> [0, 9, 2] (the build after + is
  // not part of the order); anything else -> null.
  function parse(v) {
    const m = /^(\d+)\.(\d+)\.(\d+)/.exec(String(v || ""));
    return m ? [+m[1], +m[2], +m[3]] : null;
  }
  // -1 a older than b, 0 same, 1 newer; null when either is unknown.
  function compare(a, b) {
    const x = parse(a), y = parse(b);
    if (!x || !y) return null;
    for (let i = 0; i < 3; i++) if (x[i] !== y[i]) return x[i] < y[i] ? -1 : 1;
    return 0;
  }
  // The version as people say it: "0.1.0", without a "+0" build.
  function plain(v) {
    const p = parse(v);
    return p ? p.join(".") : "";
  }

  // "GEPRC F405 HD · Oxipilot 0.1.0", or as much of it as is known.
  function label(i) {
    i = i || id;
    if (!i) return "";
    const parts = [];
    if (i.board) parts.push(boardName(i.board));
    else if (i.no_board_image) parts.push("no board image");
    if (i.version) parts.push("Oxipilot " + i.version);
    return parts.join(" · ");
  }

  async function poll() {
    const r = window.OxiBridge.boardIdentity ? await window.OxiBridge.boardIdentity() : null;
    id = r && (r.version || r.board || r.no_board_image || r.answered) ? r : null;
    return id;
  }

  return { boardName, compare, plain, label, poll, get: () => id };
})();

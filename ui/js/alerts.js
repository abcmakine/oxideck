// SPDX-License-Identifier: GPL-3.0-or-later
// The one alert area (header): warnings, cautions and advisories, sorted by
// severity, then newest first, with the master warning and master caution
// indicators beside it.
//
// - A source (app.js: the frame; the traffic table) reports the conditions
//   it sees now with set(source, list); a condition that goes away leaves
//   the list, except an unacknowledged warning, which stays (marked
//   "cleared") until it is acknowledged.
// - raise() adds a one-off event (a failsafe in the event log): it stays
//   until it is acknowledged.
// - A master indicator is lit while an alert of its level is
//   unacknowledged; pressing it acknowledges that level. Acknowledging
//   never removes a condition that is still present.
// Level is told by the word (WARNING / CAUTION / ADVISORY) and the shape
// (triangle / diamond / circle) as well as the colour, and by sound: the
// warning tone repeats until acknowledged, a caution chimes and repeats
// every 15 s until acknowledged (js/sound.js). With more than one warning,
// all of them are shown.
//
// MIL-STD-1472H (docs/ui-mil-std-1472.md):
// - MASTER WARNING flashes at 4 Hz, 50 % duty, between two intensities of
//   red that both keep the text legible; every flashing warning element
//   uses the same clock (5.7.3.5.1, 5.7.3.5.1.1, 5.7.3.5.1.2).
// - No caution sound while a warning is unacknowledged (5.3.2.6).
// - A warning acknowledged while its condition is still present sounds
//   again after REARM_MS while the vehicle is armed (5.3.2.1.5.2).
// - The list is grouped by level and can be ordered by priority, newest or
//   oldest first (5.7.3.7.1, 5.7.3.7.2).
"use strict";

window.OxiAlerts = (function () {
  const RANK = { warning: 0, caution: 1, advisory: 2 };
  const WORD = { warning: "WARNING", caution: "CAUTION", advisory: "ADVISORY" };
  const GROUP = { warning: "WARNINGS", caution: "CAUTIONS", advisory: "ADVISORIES" };
  const ORDERS = { priority: "Priority", newest: "Newest first", oldest: "Oldest first" };
  const ORDER_KEY = "oxideck.alertOrder";
  const REARM_MS = 60000;
  const FLASH_HALF_MS = 125; // 4 Hz, 50 % duty
  const items = new Map(); // key -> { key, source, level, text, since, active, acked, ackedAt }
  const $ = (id) => document.getElementById(id);
  const esc = (t) => String(t).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" }[c]));
  const clock = (ms) => new Date(ms).toTimeString().slice(0, 8);
  let lastSig = "";
  let armed = false;
  let order = (() => { try { const o = localStorage.getItem(ORDER_KEY); return ORDERS[o] ? o : "priority"; } catch (e) { return "priority"; } })();

  function sorted() {
    return [...items.values()].sort((a, b) => RANK[a.level] - RANK[b.level] || b.since - a.since);
  }

  // list: [{ key, level: "warning" | "caution" | "advisory", text }]
  function set(source, list) {
    const now = Date.now(), seen = new Set();
    for (const a of list) {
      const key = source + ":" + a.key;
      seen.add(key);
      const it = items.get(key);
      if (it && it.level === a.level) { it.text = a.text; it.active = true; }
      else items.set(key, { key, source, level: a.level, text: a.text, since: now, active: true, acked: false, ackedAt: 0 });
    }
    for (const [k, it] of items) {
      if (it.source !== source || seen.has(k)) continue;
      it.active = false;
      if (it.level !== "warning" || it.acked) items.delete(k);
    }
    render();
  }

  function raise(key, level, text) {
    items.set("event:" + key, { key: "event:" + key, source: "event", level, text, since: Date.now(), active: false, acked: false, ackedAt: 0 });
    render();
  }

  function ack(pred) {
    const now = Date.now();
    for (const [k, it] of items) {
      if (!pred(it)) continue;
      it.acked = true; it.ackedAt = now;
      if (!it.active) items.delete(k);
    }
    lastSig = "";
    render();
  }

  // A warning acknowledged while it is still present comes back (master
  // warning lit again, tone again) after REARM_MS, while the vehicle
  // is armed: on the ground, disarmed, an acknowledgement holds.
  function rearm() {
    if (!armed) return;
    const now = Date.now();
    let changed = false;
    for (const it of items.values()) {
      if (it.level === "warning" && it.active && it.acked && now - it.ackedAt >= REARM_MS) { it.acked = false; changed = true; }
    }
    if (changed) { lastSig = ""; render(); }
  }

  // One flash clock for every flashing warning element: data-flash on
  // <html> toggles every FLASH_HALF_MS while a warning is unacknowledged.
  let flashTimer = null;
  function flash(on) {
    const root = document.documentElement;
    if (on && !flashTimer) {
      root.dataset.flash = "on";
      flashTimer = setInterval(() => { root.dataset.flash = root.dataset.flash === "on" ? "off" : "on"; }, FLASH_HALF_MS);
    } else if (!on && flashTimer) {
      clearInterval(flashTimer); flashTimer = null;
      delete root.dataset.flash;
    }
  }

  function render() {
    const list = sorted();
    const sig = list.map((a) => a.key + a.level + a.text + a.active + a.acked).join("|");
    if (sig === lastSig) return;
    lastSig = sig;
    const mw = $("master-warning"), mc = $("master-caution"), sum = $("alert-sum"), pop = $("alert-list");
    if (!sum) return;
    const unackedWarning = list.some((a) => a.level === "warning" && !a.acked);
    mw.hidden = !unackedWarning;
    mc.hidden = !list.some((a) => a.level === "caution" && !a.acked);
    flash(unackedWarning);
    // Dark cockpit: a quiet line when all is normal; the most severe alert
    // (and how many more) otherwise.
    const top = list[0];
    const warnings = list.filter((a) => a.level === "warning");
    sum.className = "alert-sum" + (top ? " lvl-" + top.level : "") + (unackedWarning ? " unacked" : "");
    // More than one warning: every warning is named, here and in the strip
    // over the FLY view, not only the newest.
    sum.innerHTML = warnings.length > 1
      ? '<i class="al-shape"></i><b>' + warnings.length + " WARNINGS</b> " + warnings.map((a) => esc(a.text)).join(" · ") +
        (list.length > warnings.length ? " <small>+" + (list.length - warnings.length) + "</small>" : "")
      : top
        ? '<i class="al-shape"></i><b>' + WORD[top.level] + "</b> " + esc(top.text) + (list.length > 1 ? " <small>+" + (list.length - 1) + "</small>" : "")
        : "No alerts";
    const strip = $("warn-strip");
    if (strip) {
      strip.hidden = warnings.length < 2;
      strip.innerHTML = warnings.length < 2 ? "" : warnings.map((a) =>
        '<div class="lvl-warning' + (a.acked ? "" : " unacked") + '"><i class="al-shape"></i><b>WARNING</b> ' + esc(a.text) + (a.active ? "" : " <small>(cleared)</small>") + "</div>").join("");
    }
    if (!pop.hidden) renderList(list);
    sound(list);
  }

  // The warning tone sounds while any warning is unacknowledged. A caution
  // chimes (and repeats) while one is unacknowledged and no warning is: a
  // caution raised during a warning chimes once the warnings are
  // acknowledged. Advisories are silent (js/sound.js).
  const heard = new Set();
  const spoken = (a) => a.text.replace(/\s*\(.*\)$/, "");
  function sound(list) {
    const S = window.OxiSound;
    if (!S) return;
    const warns = list.filter((a) => a.level === "warning" && !a.acked);
    S.warning(warns.length > 0, warns.length ? spoken(warns[0]) : "");
    const cautions = list.filter((a) => a.level === "caution" && !a.acked);
    if (warns.length || !cautions.length) S.caution(false);
    else {
      const fresh = cautions.filter((a) => !heard.has(a.key + "|caution"));
      if (!S.cautionChiming) S.caution(true, spoken(fresh[0] || cautions[0]));
      else if (fresh.length) S.cautionAgain(spoken(fresh[0]));
      for (const a of fresh) heard.add(a.key + "|caution");
    }
    const now = new Set(list.filter((a) => a.level === "caution").map((a) => a.key + "|caution"));
    for (const id of heard) if (!now.has(id)) heard.delete(id);
  }

  // The list, grouped by level (warnings, then cautions, then advisories);
  // inside a group, by the chosen order. Priority: unacknowledged first,
  // then newest.
  function ordered(group) {
    const g = group.slice();
    if (order === "oldest") g.sort((a, b) => a.since - b.since);
    else if (order === "newest") g.sort((a, b) => b.since - a.since);
    else g.sort((a, b) => (a.acked - b.acked) || b.since - a.since);
    return g;
  }
  function renderList(list) {
    const pop = $("alert-list");
    let h = '<div class="panel-head">ALERTS <span>' + list.length + "</span>" +
      '<label class="al-order">Order <select data-order>' +
      Object.keys(ORDERS).map((k) => '<option value="' + k + '"' + (k === order ? " selected" : "") + ">" + ORDERS[k] + "</option>").join("") +
      "</select></label>" +
      '<button class="btn" data-ack="all"' + (list.some((a) => !a.acked) ? "" : " disabled") + ">Acknowledge all</button>" +
      '<button class="mo-x" data-close title="Close (Escape)">✕</button></div>';
    if (!list.length) h += '<div class="pnote">No warnings, cautions or advisories.</div>';
    for (const level of ["warning", "caution", "advisory"]) {
      const group = ordered(list.filter((a) => a.level === level));
      if (!group.length) continue;
      h += '<div class="al-group lvl-' + level + '">' + GROUP[level] + " <span>" + group.length + "</span></div>";
      for (const a of group) {
        h += '<div class="al-row lvl-' + a.level + (a.acked ? " acked" : "") + '"><i class="al-shape"></i><b>' + WORD[a.level] + "</b>" +
          "<span>" + esc(a.text) + (a.active ? "" : ' <small>(cleared)</small>') + "</span><time>" + clock(a.since) + "</time>" +
          (a.acked ? "<small>acknowledged</small>" : '<button class="btn" data-ack="' + esc(a.key) + '">Acknowledge</button>') + "</div>";
      }
    }
    pop.innerHTML = h;
  }

  function toggle(open) {
    const pop = $("alert-list");
    pop.hidden = open === undefined ? !pop.hidden : !open;
    if (!pop.hidden) renderList(sorted());
  }

  document.addEventListener("DOMContentLoaded", () => {
    $("alert-sum").addEventListener("click", () => toggle());
    $("master-warning").addEventListener("click", () => ack((a) => a.level === "warning"));
    $("master-caution").addEventListener("click", () => ack((a) => a.level === "caution"));
    $("alert-list").addEventListener("click", (e) => {
      const b = e.target.closest("[data-ack], [data-close]");
      if (!b) return;
      if (b.hasAttribute("data-close")) { toggle(false); return; }
      const k = b.dataset.ack;
      ack(k === "all" ? () => true : (a) => a.key === k);
    });
    $("alert-list").addEventListener("change", (e) => {
      const s = e.target.closest("[data-order]");
      if (!s || !ORDERS[s.value]) return;
      order = s.value;
      try { localStorage.setItem(ORDER_KEY, order); } catch (err) { /* storage off */ }
      renderList(sorted());
    });
    document.addEventListener("keydown", (e) => { if (e.key === "Escape") toggle(false); });
    document.addEventListener("pointerdown", (e) => {
      const pop = $("alert-list");
      if (!pop.hidden && !pop.contains(e.target) && !$("alert-sum").contains(e.target)) toggle(false);
    });
    setInterval(rearm, 1000);
    render();
  });

  return {
    set, raise, list: sorted,
    resound() { lastSig = ""; render(); },
    // The vehicle's armed state as last seen (app.js): an acknowledged
    // warning comes back after REARM_MS only while armed.
    armed(on) { armed = !!on; },
  };
})();

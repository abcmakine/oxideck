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
// warning tone repeats until acknowledged, a caution chimes once
// (js/sound.js). With more than one warning, all of them are shown.
"use strict";

window.OxiAlerts = (function () {
  const RANK = { warning: 0, caution: 1, advisory: 2 };
  const WORD = { warning: "WARNING", caution: "CAUTION", advisory: "ADVISORY" };
  const items = new Map(); // key -> { key, source, level, text, since, active, acked }
  const $ = (id) => document.getElementById(id);
  const esc = (t) => String(t).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" }[c]));
  const clock = (ms) => new Date(ms).toTimeString().slice(0, 8);
  let lastSig = "";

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
      else items.set(key, { key, source, level: a.level, text: a.text, since: now, active: true, acked: false });
    }
    for (const [k, it] of items) {
      if (it.source !== source || seen.has(k)) continue;
      it.active = false;
      if (it.level !== "warning" || it.acked) items.delete(k);
    }
    render();
  }

  function raise(key, level, text) {
    items.set("event:" + key, { key: "event:" + key, source: "event", level, text, since: Date.now(), active: false, acked: false });
    render();
  }

  function ack(pred) {
    for (const [k, it] of items) {
      if (!pred(it)) continue;
      it.acked = true;
      if (!it.active) items.delete(k);
    }
    lastSig = "";
    render();
  }

  function render() {
    const list = sorted();
    const sig = list.map((a) => a.key + a.level + a.text + a.active + a.acked).join("|");
    if (sig === lastSig) return;
    lastSig = sig;
    const mw = $("master-warning"), mc = $("master-caution"), sum = $("alert-sum"), pop = $("alert-list");
    if (!sum) return;
    mw.hidden = !list.some((a) => a.level === "warning" && !a.acked);
    mc.hidden = !list.some((a) => a.level === "caution" && !a.acked);
    // Dark cockpit: a quiet line when all is normal; the most severe alert
    // (and how many more) otherwise.
    const top = list[0];
    const warnings = list.filter((a) => a.level === "warning");
    sum.className = "alert-sum" + (top ? " lvl-" + top.level : "");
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
        '<div class="lvl-warning"><i class="al-shape"></i><b>WARNING</b> ' + esc(a.text) + (a.active ? "" : " <small>(cleared)</small>") + "</div>").join("");
    }
    if (!pop.hidden) renderList(list);
    sound(list);
  }

  // The warning tone sounds while any warning is unacknowledged; a new
  // caution chimes once; advisories are silent (js/sound.js).
  const heard = new Set();
  function sound(list) {
    const S = window.OxiSound;
    if (!S) return;
    S.warning(list.some((a) => a.level === "warning" && !a.acked));
    const now = new Set();
    for (const a of list) {
      const id = a.key + "|" + a.level;
      now.add(id);
      if (a.acked || heard.has(id)) continue;
      heard.add(id);
      if (a.level === "caution") S.caution();
      if (a.level !== "advisory") S.say(WORD[a.level].toLowerCase() + ". " + a.text.replace(/\s*\(.*\)$/, ""));
    }
    for (const id of heard) if (!now.has(id)) heard.delete(id);
  }

  function renderList(list) {
    const pop = $("alert-list");
    let h = '<div class="panel-head">ALERTS <span>' + list.length + "</span>" +
      '<button class="btn" data-ack="all"' + (list.some((a) => !a.acked) ? "" : " disabled") + ">Acknowledge all</button>" +
      '<button class="mo-x" data-close title="Close (Escape)">✕</button></div>';
    if (!list.length) h += '<div class="pnote">No warnings, cautions or advisories.</div>';
    for (const a of list) {
      h += '<div class="al-row lvl-' + a.level + (a.acked ? " acked" : "") + '"><i class="al-shape"></i><b>' + WORD[a.level] + "</b>" +
        "<span>" + esc(a.text) + (a.active ? "" : ' <small>(cleared)</small>') + "</span><time>" + clock(a.since) + "</time>" +
        (a.acked ? "<small>acknowledged</small>" : '<button class="btn" data-ack="' + esc(a.key) + '">Acknowledge</button>') + "</div>";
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
    document.addEventListener("keydown", (e) => { if (e.key === "Escape") toggle(false); });
    document.addEventListener("pointerdown", (e) => {
      const pop = $("alert-list");
      if (!pop.hidden && !pop.contains(e.target) && !$("alert-sum").contains(e.target)) toggle(false);
    });
    render();
  });

  return { set, raise, list: sorted, resound() { lastSig = ""; render(); } };
})();

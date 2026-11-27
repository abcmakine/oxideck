// SPDX-License-Identifier: GPL-3.0-or-later
// The card save of the SETUP tab, shared by every card that edits vehicle
// parameters (vehicle.js, boardalign.js, osd.js): the range check, the
// "changed" mark after a field's label, the Save / Revert bar, the store
// row, and the list of cards outside vehicle.js that the leave dialog
// asks about. The flow itself is in docs/ui.md "Card save in detail":
// a control only stages its value; the card's Save writes, waits for each
// PARAM_VALUE answer and shows it per parameter (MIL-STD-1472H
// 5.1.3.11.1.1, 5.1.3.11.1.2, 5.1.3.11.1.4, 5.1.3.11.1.5, 5.1.3.11.1.9).
"use strict";

window.OxiCardSave = (function () {
  const META = window.OxiParamMeta || {};
  function esc(t) {
    return String(t).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" }[c]));
  }
  // Out of the range in js/parammeta.js, or not a number: the reason, else "".
  // A parameter the table does not know is only checked for being a number.
  function rangeError(name, v) {
    const m = META[name];
    if (!Number.isFinite(v)) return name + ": not a number";
    if (!m || m.lo == null || m.hi == null) return "";
    if (v < m.lo || v > m.hi) return name + ": " + v + " is outside " + m.lo + " .. " + m.hi + (m.u ? " " + m.u : "") + "; not sent";
    if ((m.t === "i32" || m.t === "bool" || m.t === "u8" || m.t === "i8") && !Number.isInteger(v)) return name + ": a whole number is needed; not sent";
    return "";
  }
  // Values compared as the vehicle stores them (f32).
  const same = (a, b) => Math.fround(Number(a)) === Math.fround(Number(b));

  // After a field's label. o: { unsaved, changed, error, waiting,
  // result: { s: "ok" | "refused" | "noanswer" | "error", t } }.
  // "changed" in words, not only colour (5.1.3.1.16).
  function markHtml(o) {
    let h = o.unsaved ? " *" : "";
    if (o.changed) {
      h += ' <em class="pchg">changed</em>';
      if (o.error) h += ' <small class="perr">' + esc(o.error.replace(/; not sent$/, "")) + "</small>";
    }
    if (o.waiting) h += ' <small class="pres">waiting for the vehicle...</small>';
    else if (o.result) h += ' <small class="pres' + (o.result.s === "ok" ? " ok" : " bad") + '">' + esc(o.result.t) + "</small>";
    return h;
  }

  // Save (n) / Revert and the pending line, once per editing card.
  // o: { id, n (staged), bad (invalid staged), busy, linked, label
  // ("Save", "Save and reboot", ...), msg (last outcome), why (another
  // reason Save is off, e.g. "Disarm first") }. The buttons carry
  // `.csave` / `.crevert` and `data-card`; the card that owns `id`
  // handles the clicks.
  function barHtml(o) {
    const why = o.busy ? "writing, waiting for the vehicle's answers..."
      : !o.n ? "" : o.bad ? "Save is blocked: " + o.bad + (o.bad > 1 ? " values are" : " value is") + " not valid (reason next to the field)"
        : !o.linked ? "Save needs the link to the vehicle" : o.why || "";
    const can = o.n && !o.bad && !o.busy && o.linked && !o.why;
    return '<div class="porthead cardbar"><button class="btn primary csave" data-card="' + esc(o.id) + '"' + (can ? "" : " disabled") + ">" +
      esc(o.label || "Save") + (o.n ? " (" + o.n + ")" : "") + "</button>" +
      '<button class="btn crevert" data-card="' + esc(o.id) + '"' + (o.n && !o.busy ? "" : " disabled") + ">Revert</button> <span>" +
      esc([o.n ? o.n + (o.n > 1 ? " changes" : " change") + " pending, not sent" : "no changes pending", why, o.msg || ""].filter(Boolean).join(" · ")) + "</span></div>";
  }

  // The store row: values the vehicle confirmed are live there but not
  // stored; storing (MAV_CMD_PREFLIGHT_STORAGE) restarts it.
  // o: { cls, id, count, enabled, msg, note }.
  function storeHtml(o) {
    const n = o.count;
    return '<div class="porthead"><button class="btn ' + (o.cls || "") + '"' + (o.id ? ' id="' + esc(o.id) + '"' : "") + (o.enabled ? "" : " disabled") +
      ">Store and restart</button> <span>" + esc([o.msg, n ? n + (n > 1 ? " saved values are" : " saved value is") +
        " live on the vehicle, not stored (*); storing restarts the vehicle" + (o.note || "") : ""].filter(Boolean).join(" · ")) + "</span></div>";
  }

  // Cards outside vehicle.js, for the leave dialog (vehicle.leaveOk):
  // id (the card body) -> { rows() -> [[name, "old -> new", bad?]],
  // blocked() -> reason Save cannot run now or "", label, save() ->
  // Promise<true when every value went through>, revert() }.
  const cards = {};
  const register = (id, api) => { cards[id] = api; };
  const card = (id) => cards[id] || null;

  return { esc, rangeError, same, markHtml, barHtml, storeHtml, register, card };
})();

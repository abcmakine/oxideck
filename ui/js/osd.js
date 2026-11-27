// SPDX-License-Identifier: GPL-3.0-or-later
// VEHICLE > Video / OSD: arrange the vehicle's analog OSD (Oxipilot
// ADR-0027). The settings are MAVLink component 157's parameters; the back
// end keeps them apart from the autopilot's and decodes them
// (src-tauri/src/osd.rs, Tauri `osd_layout`).
//
// Write model: the card save of the other SETUP cards (js/cardsave.js,
// docs/ui.md "Card save in detail"). A drop, a nudge, a checkbox or the
// video and font selectors only stage the value in `pending`; the page
// draws it at once, marked "changed". The card's Save checks the range
// (js/parammeta.js), writes each (osd_place / osd_set, one PARAM_SET),
// waits for the vehicle's PARAM_VALUE answer and shows "confirmed",
// "refused" or "no answer" per element; the vehicle draws a saved value
// within 100 ms, so the goggles show it after Save. Revert drops the
// staged values. "Store and restart" is the autopilot's
// MAV_CMD_PREFLIGHT_STORAGE, which stores the OSD table with the core's.
// There is no "reset to defaults": the vehicle has no command for it.
"use strict";

window.OxiOsd = (function () {
  const CW = 20, CH = 28;              // cell size on the page, px (MAX7456 cells are 12 x 18)
  const COLS = 30, PAL_ROWS = 16;
  const SHOWN = 1024;
  const WAIT_MS = 2500;                // no PARAM_VALUE answer within this: report it
  const POLL_MS = 250;
  const CARD = "vh-osd";
  const CS = window.OxiCardSave;
  const esc = CS.esc;

  const pack = (shown, col, row) => (shown ? SHOWN : 0) + row * 32 + col;
  function unpack(v) {
    if (!Number.isInteger(v) || v < 0 || v > 2047) return null;
    const col = v & 31, row = (v >> 5) & 31;
    if (col >= COLS || row >= PAL_ROWS) return null;
    return { shown: (v & SHOWN) !== 0, col, row };
  }
  // Same rule as osd::clamp in the back end (which clamps again).
  function clamp(fp, col, row, rows) {
    const left = fp.anchor === "Centre" ? Math.floor(fp.width / 2) : 0;
    const right = fp.width - 1 - left;
    const c = Math.max(left, Math.min(COLS - 1 - right, col));
    const r = Math.max(fp.above, Math.min(rows - 1 - fp.below, row));
    return [Math.max(0, Math.min(COLS - 1, c)), Math.max(0, Math.min(PAL_ROWS - 1, r))];
  }

  function create() {
    const $ = (id) => document.getElementById(id);
    let frame = null;
    let lay = null;                    // osd::Layout from the back end
    let key = "";
    let sel = null;                    // selected element name
    let drag = null;                   // { name, x0, y0, col0, row0, col, row, el }
    let msg = "";
    let saveMsg = "";                  // outcome of the last Store
    let saving = false;                // Store running
    let busy = false;                  // the card's Save running
    let cardMsg = "";                  // outcome of the last Save / Revert
    let lastAsk = 0;
    const pending = {};                // name -> staged value, not sent yet
    const req = {};                    // name -> { want, base, at }: written by Save, answer awaited
    const results = {};                // name -> { s: "ok" | "refused" | "noanswer" | "error", t }

    const linked = () => !!frame && frame.source !== "none" && frame.link === "Connected";
    const visible = () => !$("vehicle-view").hidden && !document.querySelector('.vsec[data-sec="osd"]').hidden;
    const byName = (n) => (lay ? lay.elements.find((e) => e.name === n) : null);
    const param = (n) => (lay ? lay.params.find((p) => p.name === n) : null);
    const vehicleValue = (n) => { const p = param(n); return p ? Number(p.value) : null; };
    const isUnsaved = (n) => !!lay && lay.unsaved.includes(n);

    // The position shown: the staged one, else the vehicle's.
    function posOf(e) {
      if (e.name in pending) { const p = unpack(pending[e.name]); if (p) return p; }
      return e.position;
    }
    function valueOf(name) {
      if (name in pending) return pending[name];
      return vehicleValue(name);
    }
    // A value in words: an element as its cell, a setting as is.
    function words(name, v) {
      if (v === null || v === undefined) return "not reported";
      const q = byName(name) ? unpack(v) : null;
      return q ? "column " + q.col + ", row " + q.row + (q.shown ? "" : ", hidden") : String(v);
    }

    // ---------- card save ----------
    // Stages a value; one equal to the vehicle's is no change.
    function stage(name, v) {
      const cur = vehicleValue(name);
      if (cur !== null && CS.same(v, cur)) delete pending[name];
      else pending[name] = v;
      delete results[name];
      cardMsg = "";
      key = ""; render();
    }
    const staged = () => Object.keys(pending);
    const errorOf = (n) => (n in pending ? CS.rangeError(n, Number(pending[n])) : "");
    const errors = () => staged().map(errorOf).filter(Boolean);
    const mark = (n) => CS.markHtml({ unsaved: isUnsaved(n), changed: n in pending, error: errorOf(n), waiting: n in req, result: results[n] });

    // Files the vehicle's answers (ParamEntry.updates grows with every
    // PARAM_VALUE, so a refusal that repeats the old value counts).
    function settle() {
      let changed = false;
      for (const [name, r] of Object.entries(req)) {
        const p = param(name);
        if (p && p.updates > r.base) {
          delete req[name];
          changed = true;
          if (CS.same(p.value, r.want)) results[name] = { s: "ok", t: "confirmed by the vehicle" };
          else results[name] = { s: "refused", t: "refused by the vehicle: it keeps " + words(name, Number(p.value)) };
          // The vehicle has answered: its value is shown again.
          if (name in pending && CS.same(pending[name], r.want)) delete pending[name];
        } else if (Date.now() - r.at > WAIT_MS) {
          delete req[name];
          changed = true;
          results[name] = { s: "noanswer", t: "no answer from the vehicle; still pending" };
        }
      }
      return changed;
    }

    async function save() {
      const names = staged();
      if (!names.length || busy || errors().length || !linked()) return false;
      busy = true; cardMsg = "";
      key = ""; render();
      for (const name of names) {
        const v = Number(pending[name]);
        const p = param(name);
        const base = p ? p.updates : 0;
        delete results[name];
        let err = null, want = v;
        if (byName(name)) {
          // An element goes through osd_place: the back end clamps it onto
          // the screen again and packs it.
          const q = unpack(v);
          const r = q ? await window.OxiBridge.osdPlace(name, q.col, q.row, q.shown) : { error: "not a position" };
          if (r.error) err = r.error; else want = r.value;
        } else err = await window.OxiBridge.osdSet(name, v);
        if (err) results[name] = { s: "error", t: "not sent: " + err };
        else req[name] = { want, base, at: Date.now() };
      }
      key = ""; render();
      // The answers arrive in the layout; read it here as well, so a Save
      // from the leave dialog settles while the page is about to go.
      while (names.some((n) => n in req)) {
        await new Promise((r) => setTimeout(r, 100));
        const l = await window.OxiBridge.osdLayout();
        if (l) lay = l;
        settle();
        if (!linked()) for (const k of Object.keys(req)) delete req[k];
      }
      busy = false;
      const ok = names.filter((n) => results[n] && results[n].s === "ok").length;
      cardMsg = ok + " of " + names.length + " confirmed by the vehicle";
      key = ""; render();
      return staged().length === 0;
    }
    function revert() {
      for (const n of staged()) delete pending[n];
      for (const n of Object.keys(results)) delete results[n];
      cardMsg = "reverted to the vehicle's values";
      key = ""; render();
    }
    // For the leave dialog (vehicle.leaveOk).
    CS.register(CARD, {
      rows: () => staged().map((n) => [n, words(n, vehicleValue(n)) + " -> " + words(n, Number(pending[n])), errorOf(n) ? "bad" : ""]),
      blocked: () => (!linked() ? "no link to the vehicle" : errors().length ? "a value is not valid" : busy ? "a save is running" : ""),
      label: "Save",
      save,
      revert,
    });

    function place(name, col, row, shown) {
      if (byName(name)) stage(name, pack(shown, col, row));
    }

    // ---------- drawing ----------
    function cells(text, width) {
      let h = "";
      for (let i = 0; i < width; i++) h += "<i>" + (i < text.length ? esc(text[i]) : "") + "</i>";
      return h;
    }
    function elementHtml(e, rows) {
      const p = posOf(e);
      if (!p) return "";
      const fp = e.info.footprint;
      const left = fp.anchor === "Centre" ? Math.floor(fp.width / 2) : 0;
      const drawn = Math.min(p.row, rows - 1);
      const x = (p.col - left) * CW, y = (drawn - fp.above) * CH;
      const h = (fp.above + fp.below + 1) * CH;
      const cls = ["osd-el", fp.above + fp.below > 0 ? "box" : "", p.shown ? "" : "off",
        sel === e.name ? "sel" : "", e.name in pending ? "changed" : "", req[e.name] ? "pending" : "", e.unsaved ? "unsaved" : "",
        drawn !== p.row ? "moved" : ""].filter(Boolean).join(" ");
      const tip = e.info.label + " (" + e.name + "): column " + p.col + ", row " + p.row +
        (drawn !== p.row ? ", drawn on row " + drawn + " on NTSC" : "") + (p.shown ? "" : ", hidden") +
        (e.name in pending ? "; changed, not saved" : "");
      // A tall element (the horizon) shows its sample on its centre row.
      const line = '<div class="osd-line" style="top:' + fp.above * CH + 'px">' + cells(e.info.sample, fp.width) + "</div>";
      return '<div class="' + cls + '" data-name="' + esc(e.name) + '" title="' + esc(tip) +
        '" style="left:' + x + "px;top:" + y + "px;width:" + fp.width * CW + "px;height:" + h + 'px">' + line + "</div>";
    }

    function screenHtml() {
      const rows = lay.rows;
      let h = '<div class="osd-grid" id="osd-grid" tabindex="0" style="width:' + COLS * CW + "px;height:" + PAL_ROWS * CH +
        "px;background-size:" + CW + "px " + CH + 'px">';
      if (rows < PAL_ROWS) {
        h += '<div class="osd-ntsc" style="top:' + rows * CH + "px;height:" + (PAL_ROWS - rows) * CH +
          'px"><span>rows ' + rows + "-" + (PAL_ROWS - 1) + " are not on an NTSC screen; an element placed there is drawn on row " + (rows - 1) + "</span></div>";
      }
      // Centred elements first, text on top (the vehicle's drawing order).
      const order = lay.elements.slice().sort((a, b) => (b.info.footprint.anchor === "Centre") - (a.info.footprint.anchor === "Centre"));
      for (const e of order) h += elementHtml(e, rows);
      h += "</div>";
      return h;
    }

    function listHtml() {
      let h = '<div class="osd-list"><div class="osd-lrow osd-lhead"><span></span><span>Element</span><span>Col, row</span></div>';
      for (const e of lay.elements) {
        const p = posOf(e);
        const drawn = p ? Math.min(p.row, lay.rows - 1) : null;
        h += '<div class="osd-lrow' + (sel === e.name ? " sel" : "") + (e.name in pending ? " changed" : "") + '" data-name="' + esc(e.name) + '">' +
          '<input type="checkbox" class="osd-show" data-name="' + esc(e.name) + '"' + (p && p.shown ? " checked" : "") +
          (p && linked() && !busy ? "" : " disabled") + ' title="Shown">' +
          "<span>" + esc(e.info.label) + mark(e.name) + "</span>" +
          "<b>" + (p ? p.col + ", " + p.row + (drawn !== p.row ? " → " + drawn : "") : "invalid " + esc(e.value)) + "</b></div>";
      }
      h += "</div>";
      return h;
    }

    function option(v, label, cur) {
      return '<option value="' + v + '"' + (cur === v ? " selected" : "") + ">" + label + "</option>";
    }

    function toolsHtml() {
      const v = valueOf("OSD_VIDEO"), f = valueOf("OSD_FONT");
      const armed = !!(frame && frame.armed);
      const n = lay.unsaved.length;
      const off = linked() && !busy ? "" : " disabled";
      let h = '<div class="osd-tools">';
      if (v != null) {
        h += '<label>Video' + mark("OSD_VIDEO") + ' <select class="osd-set" data-name="OSD_VIDEO"' + off + ">" +
          option(0, "Auto (the camera's; PAL without one)", v) + option(1, "PAL", v) + option(2, "NTSC", v) + "</select></label>";
      }
      if (f != null) {
        h += '<label>Font' + mark("OSD_FONT") + ' <select class="osd-set" data-name="OSD_FONT"' + off + ">" +
          option(0, "ASCII only (any font)", f) + option(1, "Betaflight font symbols", f) + "</select></label>";
      }
      h += '<button class="btn" id="osd-reload" title="Read the OSD settings from the vehicle again">Reload</button></div>';
      h += CS.barHtml({ id: CARD, n: staged().length, bad: errors().length, busy, linked: linked(), label: "Save", msg: cardMsg });
      h += CS.storeHtml({ id: "osd-save", count: n, enabled: n && linked() && !armed && !saving, msg: saveMsg,
        note: armed ? " (the vehicle stores only while disarmed)" : "" });
      const st = lay.status_text ? "Status: " + lay.status_text + "." : "Status: not reported.";
      h += '<div class="osd-status"><span>' + esc(st) + "</span> <span>Screen: " + (lay.rows < PAL_ROWS ? "NTSC, 30 x 13" : "PAL, 30 x 16") + ".</span>" +
        (lay.mismatch ? ' <span class="warn">' + esc(lay.mismatch) + ".</span>" : "") +
        (msg ? ' <span class="warn">' + esc(msg) + "</span>" : "") + "</div>";
      return h;
    }

    function note(text, button) {
      return '<div class="pnote osd-empty">' + text + (button ? ' <button class="btn" id="osd-reload">' + button + "</button>" : "") + "</div>";
    }

    function bodyHtml() {
      if (window.OxiBridge.kind !== "tauri") return note("The OSD layout is read from the vehicle: this needs the OxiDeck app and a MAVLink link.");
      if (!linked()) return note("No link. Connect to the vehicle (FLY, Connect): the OSD layout is read from it, as MAVLink component 157.");
      if (!lay || lay.state === "NotRequested" || lay.state === "Waiting") return note("Asking the vehicle for its OSD settings (component 157)…");
      if (lay.state === "NoAnswer") {
        return note("The vehicle does not answer as an OSD (MAVLink component 157): its firmware has no OSD settings, so there is nothing to arrange.", "Ask again");
      }
      if (lay.state === "Loading") return note("Reading the OSD settings: " + lay.received + " of " + lay.total + "…");
      if (lay.status === 0) return note("No OSD on this vehicle: the board has no OSD chip (OSD_STATUS 0), so there is nothing to arrange.");
      if (!lay.elements.length) return note("The vehicle's OSD reports no elements (no OSD_*_POS parameters).");
      return toolsHtml() + '<div class="osd-main">' + screenHtml() + listHtml() + "</div>" +
        '<div class="pnote">Drag an element (it snaps to the character cells and stays on the screen), or select it and use the arrow keys. ' +
        "A change is only staged here, marked <i>changed</i>; nothing is sent until <i>Save</i>, so <b>the goggles show it only after Save</b>: " +
        "the vehicle draws a saved value within 100 ms. Save shows the vehicle's answer for each element (a refused one goes back to the vehicle's value); <i>Revert</i> drops the staged changes. " +
        "<i>Store and restart</i> stores the saved layout (with the other parameters); without it the layout is lost at the next power cycle. " +
        "Samples are representative text, not live values. Hidden elements are drawn faded here only.</div>";
    }

    function render() {
      if (drag) return;
      const body = $("vh-osd");
      const k = JSON.stringify([lay, sel, msg, saveMsg, saving, busy, cardMsg, pending, results, Object.keys(req),
        frame && [frame.source, frame.link, frame.armed], window.OxiBridge.kind]);
      if (k === key) return;
      key = k;
      const focused = document.activeElement && document.activeElement.id === "osd-grid";
      body.innerHTML = bodyHtml();
      if (focused && $("osd-grid")) $("osd-grid").focus();
    }

    async function poll() {
      if (!visible() || window.OxiBridge.kind !== "tauri") return;
      const l = await window.OxiBridge.osdLayout();
      lay = l;
      if (linked() && l && l.state === "NotRequested" && Date.now() - lastAsk > 2000) {
        lastAsk = Date.now();
        const err = await window.OxiBridge.osdRequest();
        if (err) msg = err;
      }
      settle();
      render();
    }
    setInterval(poll, POLL_MS);

    // ---------- input ----------
    const body = $("vh-osd");
    body.addEventListener("pointerdown", (e) => {
      const el = e.target instanceof Element ? e.target.closest(".osd-el") : null;
      if (!el || !lay || e.button !== 0 || busy) return;
      const ent = byName(el.dataset.name);
      const p = ent && posOf(ent);
      if (!p) return;
      e.preventDefault();
      sel = ent.name;
      drag = { name: ent.name, x0: e.clientX, y0: e.clientY, col0: p.col, row0: Math.min(p.row, lay.rows - 1), col: p.col, row: p.row, shown: p.shown, el, moved: false };
      el.classList.add("sel", "drag");
      $("osd-grid").focus();
      el.setPointerCapture(e.pointerId);
    });
    body.addEventListener("pointermove", (e) => {
      if (!drag) return;
      const ent = byName(drag.name);
      if (!ent) return;
      const fp = ent.info.footprint;
      const [c, r] = clamp(fp, drag.col0 + Math.round((e.clientX - drag.x0) / CW), drag.row0 + Math.round((e.clientY - drag.y0) / CH), lay.rows);
      if (c === drag.col && r === drag.row) return;
      drag.col = c; drag.row = r; drag.moved = true;
      const left = fp.anchor === "Centre" ? Math.floor(fp.width / 2) : 0;
      drag.el.style.left = (c - left) * CW + "px";
      drag.el.style.top = (r - fp.above) * CH + "px";
      drag.el.title = "column " + c + ", row " + r;
    });
    function endDrag(send) {
      if (!drag) return;
      const d = drag;
      drag = null;
      const p = byName(d.name) && posOf(byName(d.name));
      if (send && d.moved && p && (d.col !== p.col || d.row !== p.row)) place(d.name, d.col, d.row, d.shown);
      else { key = ""; render(); }
    }
    body.addEventListener("pointerup", () => endDrag(true));
    body.addEventListener("pointercancel", () => endDrag(false));
    body.addEventListener("lostpointercapture", () => endDrag(true));

    body.addEventListener("keydown", (e) => {
      if (!(e.target instanceof Element) || e.target.id !== "osd-grid" || !sel || !lay) return;
      const d = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] }[e.key];
      if (e.key === "Escape") { sel = null; key = ""; render(); return; }
      if (!d || !linked() || busy) return;
      e.preventDefault();
      const ent = byName(sel);
      const p = ent && posOf(ent);
      if (!p) return;
      const [c, r] = clamp(ent.info.footprint, p.col + d[0], Math.min(p.row, lay.rows - 1) + d[1], lay.rows);
      if (c === p.col && r === p.row) return;
      place(sel, c, r, p.shown);   // staged; sent by Save
    });

    body.addEventListener("click", async (e) => {
      const t = e.target;
      if (!(t instanceof HTMLElement)) return;
      if (t.id === "osd-reload") {
        msg = (await window.OxiBridge.osdRequest()) || "";
        lastAsk = Date.now();
        key = ""; render();
        return;
      }
      if (t.classList.contains("csave") && t.dataset.card === CARD) { save(); return; }
      if (t.classList.contains("crevert") && t.dataset.card === CARD) { revert(); return; }
      if (t.id === "osd-save") {
        saving = true; saveMsg = "storing…"; key = ""; render();
        const err = await window.OxiBridge.saveParams();
        saving = false;
        saveMsg = err ? "not stored: " + err : "stored; the vehicle restarts and the link comes back";
        key = ""; render();
        return;
      }
      if (t.classList.contains("osd-show")) return; // handled on change
      const rowEl = t.closest(".osd-lrow[data-name]");
      if (rowEl) { sel = rowEl.dataset.name; key = ""; render(); if ($("osd-grid")) $("osd-grid").focus(); }
    });
    body.addEventListener("change", (e) => {
      const t = e.target;
      if (!(t instanceof HTMLElement)) return;
      if (t.classList.contains("osd-show")) {
        const ent = byName(t.dataset.name);
        const p = ent && posOf(ent);
        if (p) place(ent.name, p.col, p.row, t.checked);
      } else if (t.classList.contains("osd-set")) {
        stage(t.dataset.name, Number(t.value));
      }
    });

    return {
      update(f) {
        const was = linked();
        frame = f;
        if (was && !linked()) {
          // The vehicle may restart (Store) or be gone: unanswered writes
          // are moot, staged values were relative to values that may no
          // longer hold, and a new list is read on return.
          for (const k of Object.keys(req)) delete req[k];
          for (const k of Object.keys(pending)) delete pending[k];
          for (const k of Object.keys(results)) delete results[k];
        }
        if (visible()) render();
      },
      shown() { key = ""; poll(); },
    };
  }

  return { create };
})();

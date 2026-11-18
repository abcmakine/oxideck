// SPDX-License-Identifier: GPL-3.0-or-later
// VEHICLE > Video / OSD: arrange the vehicle's analog OSD (Oxipilot
// ADR-0027). The settings are MAVLink component 157's parameters; the back
// end keeps them apart from the autopilot's and decodes them
// (src-tauri/src/osd.rs, Tauri `osd_layout`).
//
// Write model: every change (a drop, a nudge, a checkbox, the video and
// font selectors) is one PARAM_SET at once; the vehicle draws it within
// 100 ms, so the goggles show it live. The page shows the asked value until
// the vehicle's PARAM_VALUE answer arrives, then the vehicle's value: a
// refused change snaps back and is reported. "Save to the vehicle" is the
// autopilot's MAV_CMD_PREFLIGHT_STORAGE, which stores the OSD table with
// the core's. There is no "reset to defaults": the vehicle has no command
// for it.
"use strict";

window.OxiOsd = (function () {
  const CW = 20, CH = 28;              // cell size on the page, px (MAX7456 cells are 12 x 18)
  const COLS = 30, PAL_ROWS = 16;
  const SHOWN = 1024;
  const WAIT_MS = 2500;                // no PARAM_VALUE answer within this: report it
  const POLL_MS = 250;

  function esc(t) {
    return String(t).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" }[c]));
  }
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
    let saveMsg = "";
    let saving = false;
    let lastAsk = 0;
    const req = {};                    // name -> { want, base, at }: written, not answered yet
    const nudge = {};                  // name -> timer of a keyboard move not sent yet

    const linked = () => !!frame && frame.source !== "none" && frame.link === "Connected";
    const visible = () => !$("vehicle-view").hidden && !document.querySelector('.vsec[data-sec="osd"]').hidden;
    const byName = (n) => (lay ? lay.elements.find((e) => e.name === n) : null);
    const param = (n) => (lay ? lay.params.find((p) => p.name === n) : null);

    // The position shown: the asked one while a write is unanswered.
    function posOf(e) {
      const r = req[e.name];
      if (r) { const p = unpack(r.want); if (p) return p; }
      return e.position;
    }
    function valueOf(name) {
      if (req[name]) return req[name].want;
      const p = param(name);
      return p ? p.value : null;
    }

    // Settles writes the vehicle answered (ParamEntry.updates grows with
    // every PARAM_VALUE, so a refusal that repeats the old value counts).
    function settle() {
      let changed = false;
      for (const [name, r] of Object.entries(req)) {
        const p = param(name);
        if (p && p.updates > r.base) {
          delete req[name];
          changed = true;
          if (p.value !== r.want) {
            const q = unpack(p.value), w = unpack(r.want);
            msg = name + " refused by the vehicle: it keeps " +
              (q && w ? "column " + q.col + ", row " + q.row + (q.shown ? "" : ", hidden") : String(p.value));
          }
        } else if (Date.now() - r.at > WAIT_MS) {
          delete req[name];
          changed = true;
          msg = name + ": no answer from the vehicle";
        }
      }
      return changed;
    }

    function track(name, want) {
      const p = param(name);
      req[name] = { want, base: p ? p.updates : 0, at: Date.now() };
      msg = "";
    }

    async function place(name, col, row, shown) {
      const e = byName(name);
      if (!e) return;
      const r = await window.OxiBridge.osdPlace(name, col, row, shown);
      if (r.error) msg = name + ": " + r.error;
      else track(name, r.value);
      key = ""; render();
    }
    async function setValue(name, v) {
      const err = await window.OxiBridge.osdSet(name, v);
      if (err) msg = name + ": " + err; else track(name, v);
      key = ""; render();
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
        sel === e.name ? "sel" : "", req[e.name] ? "pending" : "", e.unsaved ? "unsaved" : "",
        drawn !== p.row ? "moved" : ""].filter(Boolean).join(" ");
      const tip = e.info.label + " (" + e.name + "): column " + p.col + ", row " + p.row +
        (drawn !== p.row ? ", drawn on row " + drawn + " on NTSC" : "") + (p.shown ? "" : ", hidden");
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
        h += '<div class="osd-lrow' + (sel === e.name ? " sel" : "") + '" data-name="' + esc(e.name) + '">' +
          '<input type="checkbox" class="osd-show" data-name="' + esc(e.name) + '"' + (p && p.shown ? " checked" : "") +
          (p && linked() ? "" : " disabled") + ' title="Shown">' +
          "<span>" + esc(e.info.label) + (e.unsaved ? " *" : "") + (req[e.name] ? " …" : "") + "</span>" +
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
      let h = '<div class="osd-tools">';
      if (v != null) {
        h += '<label>Video <select class="osd-set" data-name="OSD_VIDEO"' + (linked() ? "" : " disabled") + ">" +
          option(0, "Auto (the camera's; PAL without one)", v) + option(1, "PAL", v) + option(2, "NTSC", v) + "</select></label>";
      }
      if (f != null) {
        h += '<label>Font <select class="osd-set" data-name="OSD_FONT"' + (linked() ? "" : " disabled") + ">" +
          option(0, "ASCII only (any font)", f) + option(1, "Betaflight font symbols", f) + "</select></label>";
      }
      h += '<button class="btn" id="osd-reload" title="Read the OSD settings from the vehicle again">Reload</button>';
      h += '<button class="btn primary" id="osd-save"' + (n && linked() && !armed && !saving ? "" : " disabled") +
        ' title="Store the parameters, the OSD settings with them (MAV_CMD_PREFLIGHT_STORAGE); Oxipilot restarts to store, refused while armed">Save to the vehicle</button>';
      const note = [saveMsg, n ? n + " change" + (n > 1 ? "s" : "") + " live, not stored yet" + (armed ? " (the vehicle stores only while disarmed)" : "") : ""].filter(Boolean).join(" · ");
      h += "<span>" + esc(note) + "</span></div>";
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
      if (!linked()) return note("No link. Connect to the vehicle (FLIGHT, Connect): the OSD layout is read from it, as MAVLink component 157.");
      if (!lay || lay.state === "NotRequested" || lay.state === "Waiting") return note("Asking the vehicle for its OSD settings (component 157)…");
      if (lay.state === "NoAnswer") {
        return note("The vehicle does not answer as an OSD (MAVLink component 157): its firmware has no OSD settings, so there is nothing to arrange.", "Ask again");
      }
      if (lay.state === "Loading") return note("Reading the OSD settings: " + lay.received + " of " + lay.total + "…");
      if (lay.status === 0) return note("No OSD on this vehicle: the board has no OSD chip (OSD_STATUS 0), so there is nothing to arrange.");
      if (!lay.elements.length) return note("The vehicle's OSD reports no elements (no OSD_*_POS parameters).");
      return toolsHtml() + '<div class="osd-main">' + screenHtml() + listHtml() + "</div>" +
        '<div class="pnote">Drag an element (it snaps to the character cells and stays on the screen), or select it and use the arrow keys. ' +
        "Every change is written at once and the vehicle draws it within 100 ms, so the goggles show it live; the value the vehicle answers is shown, so a refused change snaps back. " +
        "<i>Save to the vehicle</i> stores it (with the other parameters); without a Save the layout is lost at the next power cycle. " +
        "Samples are representative text, not live values. Hidden elements are drawn faded here only.</div>";
    }

    function render() {
      if (drag) return;
      const body = $("vh-osd");
      const k = JSON.stringify([lay, sel, msg, saveMsg, saving, Object.keys(req), frame && [frame.source, frame.link, frame.armed], window.OxiBridge.kind]);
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
      if (!el || !lay || e.button !== 0) return;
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
      if (!d || !linked()) return;
      e.preventDefault();
      const ent = byName(sel);
      const p = ent && posOf(ent);
      if (!p) return;
      const [c, r] = clamp(ent.info.footprint, p.col + d[0], Math.min(p.row, lay.rows - 1) + d[1], lay.rows);
      if (c === p.col && r === p.row) return;
      // Shown at once; sent when the key rests (one PARAM_SET per move,
      // not per auto-repeat).
      const name = sel;
      track(name, pack(p.shown, c, r));
      req[name].at = Date.now() + 10000;
      key = ""; render();
      clearTimeout(nudge[name]);
      nudge[name] = setTimeout(() => { delete nudge[name]; delete req[name]; place(name, c, r, p.shown); }, 250);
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
      if (t.id === "osd-save") {
        saving = true; saveMsg = "saving…"; key = ""; render();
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
        setValue(t.dataset.name, Number(t.value));
      }
    });

    return {
      update(f) {
        const was = linked();
        frame = f;
        if (was && !linked()) {
          // The vehicle may restart (Save) or be gone: unanswered writes
          // are moot, and a new list is read on return.
          for (const k of Object.keys(req)) delete req[k];
        }
        if (visible()) render();
      },
      shown() { key = ""; poll(); },
    };
  }

  return { create };
})();

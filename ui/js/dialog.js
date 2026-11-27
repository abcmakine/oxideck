// SPDX-License-Identifier: GPL-3.0-or-later
// The confirmation dialog for critical commands (Arm, Take off, Force
// disarm), in place of the browser's confirm(): it shows the state the
// operator should check (mode, battery, GNSS, failsafes) beside the
// question. Enter never confirms; Escape and Cancel cancel; the confirm
// button is set apart and named after the action. Focus starts on Cancel.
"use strict";

window.OxiDialog = (function () {
  const esc = (t) => String(t).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" }[c]));
  let open = null;

  // opts: { title, text, rows: [[label, value, level?]], confirm, danger }
  // level: "warn" | "bad" marks a row. Resolves true only on the confirm button.
  function confirm(opts) {
    if (open) open.finish(false);
    return new Promise((resolve) => {
      const box = document.createElement("div");
      box.className = "dlg crit-dlg";
      box.setAttribute("role", "alertdialog");
      box.setAttribute("aria-modal", "true");
      const rows = (opts.rows || []).map(([k, v, lvl]) =>
        '<div class="cd-row' + (lvl ? " " + lvl : "") + '"><span>' + esc(k) + "</span><b>" + esc(v) + "</b></div>").join("");
      box.innerHTML = '<div class="dlg-box cd-box"><div class="panel-head">' + esc(opts.title) + "</div>" +
        '<div class="cd-body"><p>' + esc(opts.text || "") + "</p>" + (rows ? '<div class="cd-rows">' + rows + "</div>" : "") +
        '<p class="cd-keys">Enter does not confirm. Escape cancels.</p></div>' +
        '<div class="cd-btns"><button class="btn cd-cancel">Cancel</button><span class="cd-gap"></span>' +
        '<button class="btn cd-ok' + (opts.danger ? " danger" : "") + '">' + esc(opts.confirm || "Confirm") + "</button></div></div>";
      document.body.appendChild(box);
      const finish = (v) => {
        if (open !== state) return;
        open = null;
        document.removeEventListener("keydown", onKey, true);
        box.remove();
        resolve(v);
      };
      const onKey = (e) => {
        if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); finish(false); }
        else if (e.key === "Enter") { e.preventDefault(); e.stopPropagation(); } // never confirms
        else if (e.key === "Tab") {
          // Keep focus inside the dialog.
          const f = [...box.querySelectorAll("button")];
          const i = f.indexOf(document.activeElement);
          e.preventDefault();
          f[(i + (e.shiftKey ? f.length - 1 : 1)) % f.length].focus();
        }
      };
      const state = { finish };
      open = state;
      document.addEventListener("keydown", onKey, true);
      box.querySelector(".cd-cancel").addEventListener("click", () => finish(false));
      box.querySelector(".cd-ok").addEventListener("click", () => finish(true));
      box.addEventListener("pointerdown", (e) => { if (e.target === box) finish(false); });
      box.querySelector(".cd-cancel").focus();
    });
  }

  // A question with several answers (unsaved card edits: Stay / Discard /
  // Save). opts: { title, text, rows, buttons: [[value, label, primary?]] };
  // the first answer is the safe one: focus starts on it, Escape and a
  // click outside give it, Enter gives none.
  function choose(opts) {
    if (open) open.finish(false);
    return new Promise((resolve) => {
      const box = document.createElement("div");
      box.className = "dlg crit-dlg";
      box.setAttribute("role", "alertdialog");
      box.setAttribute("aria-modal", "true");
      const rows = (opts.rows || []).map(([k, v, lvl]) =>
        '<div class="cd-row' + (lvl ? " " + lvl : "") + '"><span>' + esc(k) + "</span><b>" + esc(v) + "</b></div>").join("");
      const btns = opts.buttons.map(([, label, primary], i) =>
        '<button class="btn' + (primary ? " primary" : "") + '" data-i="' + i + '">' + esc(label) + "</button>" + (i === 0 ? '<span class="cd-gap"></span>' : ""));
      box.innerHTML = '<div class="dlg-box cd-box"><div class="panel-head">' + esc(opts.title) + "</div>" +
        '<div class="cd-body"><p>' + esc(opts.text || "") + "</p>" + (rows ? '<div class="cd-rows">' + rows + "</div>" : "") +
        '<p class="cd-keys">Enter does not choose. Escape: ' + esc(opts.buttons[0][1]) + ".</p></div>" +
        '<div class="cd-btns">' + btns.join("") + "</div></div>";
      document.body.appendChild(box);
      const safe = opts.buttons[0][0];
      const finish = (v) => {
        if (open !== state) return;
        open = null;
        document.removeEventListener("keydown", onKey, true);
        box.remove();
        resolve(v);
      };
      const onKey = (e) => {
        if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); finish(safe); }
        else if (e.key === "Enter") { e.preventDefault(); e.stopPropagation(); }
        else if (e.key === "Tab") {
          const f = [...box.querySelectorAll("button")];
          const i = f.indexOf(document.activeElement);
          e.preventDefault();
          f[(i + (e.shiftKey ? f.length - 1 : 1)) % f.length].focus();
        }
      };
      const state = { finish: () => finish(safe) };
      open = state;
      document.addEventListener("keydown", onKey, true);
      for (const b of box.querySelectorAll("button[data-i]")) b.addEventListener("click", () => finish(opts.buttons[Number(b.dataset.i)][0]));
      box.addEventListener("pointerdown", (e) => { if (e.target === box) finish(safe); });
      box.querySelector("button[data-i]").focus();
    });
  }

  return { confirm, choose, get open() { return !!open; } };
})();

// SPDX-License-Identifier: GPL-3.0-or-later
// Theme: "Glass cockpit" (dark) or "Sunlight" (light). The choice is
// System, Dark or Light (SETTINGS -> THEME, the header toggle), remembered
// in localStorage; System follows prefers-color-scheme and its changes.
// Sets data-theme ("dark" | "light"), data-accent and data-contrast
// ("high": every label at full text contrast, MIL-STD-1472H 5.2.2.7 c) on
// <html>; the colours
// themselves are the custom properties in style.css. Loaded in <head>, before
// the style sheet is applied, so the first paint is already in the theme.
// Canvases and the 3D scene read the properties when they draw; the views
// that keep colours (three.js materials, Leaflet lines) listen to
// OxiTheme.onChange.
"use strict";

window.OxiTheme = (function () {
  const KEY = "oxideck.theme", KEY_ACCENT = "oxideck.accent", KEY_CONTRAST = "oxideck.contrast";
  const CHOICES = ["system", "dark", "light"];
  const LABEL = { system: "System", dark: "Dark", light: "Light" };
  const load = (k) => { try { return localStorage.getItem(k); } catch (e) { return null; } };
  const store = (k, v) => { try { localStorage.setItem(k, v); } catch (e) { /* storage off */ } };
  const media = window.matchMedia ? window.matchMedia("(prefers-color-scheme: light)") : null;
  const listeners = [];
  let choice = CHOICES.includes(load(KEY)) ? load(KEY) : "system";
  let accent = load(KEY_ACCENT) === "blue" ? "blue" : "standard";
  let contrast = load(KEY_CONTRAST) === "high" ? "high" : "standard";

  const resolved = () => (choice === "system" ? (media && media.matches ? "light" : "dark") : choice);

  function apply() {
    const root = document.documentElement;
    const was = root.dataset.theme;
    root.dataset.theme = resolved();
    if (accent === "blue") root.dataset.accent = "blue"; else delete root.dataset.accent;
    if (contrast === "high") root.dataset.contrast = "high"; else delete root.dataset.contrast;
    syncControls();
    if (was !== undefined) for (const f of listeners) { try { f(resolved()); } catch (e) { console.error(e); } }
  }

  function syncControls() {
    const sel = document.getElementById("opt-theme");
    if (sel) sel.value = choice;
    const acc = document.getElementById("opt-accent");
    if (acc) acc.value = accent;
    const con = document.getElementById("opt-contrast");
    if (con) con.value = contrast;
    const t = document.getElementById("theme-toggle");
    if (t) {
      t.textContent = "Theme: " + LABEL[choice];
      t.title = "Theme: " + LABEL[choice] + (choice === "system" ? " (now " + LABEL[resolved()] + ")" : "") +
        ". Press for " + LABEL[CHOICES[(CHOICES.indexOf(choice) + 1) % 3]] + "; SETTINGS → THEME has the same choice";
    }
  }

  function set(c) {
    if (!CHOICES.includes(c)) return;
    choice = c; store(KEY, c); apply();
  }
  function setAccent(a) {
    accent = a === "blue" ? "blue" : "standard"; store(KEY_ACCENT, accent); apply();
  }
  function setContrast(c) {
    contrast = c === "high" ? "high" : "standard"; store(KEY_CONTRAST, contrast); apply();
  }

  if (media) {
    const follow = () => { if (choice === "system") apply(); };
    if (media.addEventListener) media.addEventListener("change", follow); else if (media.addListener) media.addListener(follow);
  }
  apply();
  // The controls are in the page body, which is parsed after this script.
  document.addEventListener("DOMContentLoaded", () => {
    syncControls();
    const sel = document.getElementById("opt-theme");
    if (sel) sel.addEventListener("change", () => set(sel.value));
    const acc = document.getElementById("opt-accent");
    if (acc) acc.addEventListener("change", () => setAccent(acc.value));
    const con = document.getElementById("opt-contrast");
    if (con) con.addEventListener("change", () => setContrast(con.value));
    const t = document.getElementById("theme-toggle");
    if (t) t.addEventListener("click", () => set(CHOICES[(CHOICES.indexOf(choice) + 1) % 3]));
  });

  return {
    get choice() { return choice; },
    get theme() { return resolved(); },
    set,
    setAccent,
    setContrast,
    get contrast() { return contrast; },
    // f(theme) after every change of the shown theme or accent.
    onChange(f) { listeners.push(f); },
  };
})();

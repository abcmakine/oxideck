// SPDX-License-Identifier: GPL-3.0-or-later
// Alert sounds, made with Web Audio (no audio files): a warning tone that
// repeats until the warning is acknowledged, a caution chime that sounds
// once, nothing for an advisory. Optional spoken callouts (speechSynthesis)
// and vibration (navigator.vibrate) where the platform has them.
// SETTINGS -> ALERTS: sound on/off (default on), volume, voice on/off
// (default off); stored in localStorage. js/alerts.js drives it.
"use strict";

window.OxiSound = (function () {
  const KEY = "oxideck.sound";
  const load = () => { try { return JSON.parse(localStorage.getItem(KEY) || "null"); } catch (e) { return null; } };
  const saved = load() || {};
  const cfg = { on: saved.on !== false, volume: Number.isFinite(saved.volume) ? saved.volume : 0.6, voice: saved.voice === true };
  const store = () => { try { localStorage.setItem(KEY, JSON.stringify(cfg)); } catch (e) { /* storage off */ } };
  let ctx = null, warnTimer = null;

  // Browsers start audio only after a user gesture: the context is made (or
  // resumed) on the first press anywhere.
  function audio() {
    if (!ctx) {
      const AC = window.AudioContext || window.webkitAudioContext;
      if (!AC) return null;
      try { ctx = new AC(); } catch (e) { return null; }
    }
    if (ctx.state === "suspended") ctx.resume().catch(() => {});
    return ctx;
  }
  document.addEventListener("pointerdown", audio, { capture: true });
  document.addEventListener("keydown", audio, { capture: true });

  // One tone: frequency in Hz, start offset and length in seconds.
  function tone(c, hz, at, len, type) {
    const o = c.createOscillator(), g = c.createGain();
    o.type = type || "square";
    o.frequency.value = hz;
    const t0 = c.currentTime + at, peak = 0.25 * cfg.volume;
    g.gain.setValueAtTime(0, t0);
    g.gain.linearRampToValueAtTime(peak, t0 + 0.01);
    g.gain.setValueAtTime(peak, t0 + len - 0.03);
    g.gain.linearRampToValueAtTime(0, t0 + len);
    o.connect(g).connect(c.destination);
    o.start(t0); o.stop(t0 + len + 0.02);
  }
  // Warning: a fast high-low pair, three times (about 1 s), every 2 s.
  function warningBurst() {
    const c = cfg.on && cfg.volume > 0 ? audio() : null;
    if (!c || c.state !== "running") return;
    for (let i = 0; i < 3; i++) { tone(c, 1000, i * 0.32, 0.14); tone(c, 750, i * 0.32 + 0.16, 0.14); }
  }
  // Caution: one two-note chime, lower and softer in timbre.
  function caution() {
    const c = cfg.on && cfg.volume > 0 ? audio() : null;
    if (c && c.state === "running") { tone(c, 660, 0, 0.22, "triangle"); tone(c, 520, 0.26, 0.3, "triangle"); }
    vibrate([150]);
  }
  function vibrate(p) { try { if (cfg.on && navigator.vibrate) navigator.vibrate(p); } catch (e) { /* not available */ } }
  function say(text) {
    if (!cfg.voice || !window.speechSynthesis || !window.SpeechSynthesisUtterance) return;
    try { const u = new SpeechSynthesisUtterance(text); u.volume = Math.min(1, cfg.volume + 0.2); window.speechSynthesis.speak(u); } catch (e) { /* not available */ }
  }

  return {
    get config() { return Object.assign({}, cfg); },
    set(next) { Object.assign(cfg, next); store(); if (!cfg.on) this.warning(false); },
    // on: the warning tone repeats until warning(false).
    warning(on) {
      if (on && !warnTimer) {
        warningBurst(); vibrate([300, 150, 300]);
        warnTimer = setInterval(warningBurst, 2000);
      } else if (!on && warnTimer) { clearInterval(warnTimer); warnTimer = null; }
    },
    caution,
    say,
    test(level) { if (level === "warning") warningBurst(); else caution(); },
  };
})();

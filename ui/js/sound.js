// SPDX-License-Identifier: GPL-3.0-or-later
// Alert sounds, made with Web Audio (no audio files): a warning tone that
// repeats until the warning is acknowledged, a caution chime that repeats
// every CAUTION_REPEAT_MS until the caution is acknowledged or clears,
// nothing for an advisory. Optional spoken callouts (speechSynthesis) and
// vibration (navigator.vibrate) where the platform has them.
// SETTINGS -> ALERTS: caution sound on/off (default on), caution volume,
// voice on/off (default off); stored in localStorage. js/alerts.js drives it.
//
// MIL-STD-1472H (docs/ui-mil-std-1472.md):
// - A warning is critical: its tone cannot be switched off or turned down
//   here (5.3.1.8, 5.3.3.2.2.5, 5.3.5.11); acknowledging it silences it.
//   It always plays at full level.
// - "Sound off" and the volume apply to the caution chime only; the first
//   chime of each new caution is at full level (5.3.2.2.3.5).
// - Speech follows the tone, never replaces it (5.3.5.1); a warning's
//   callout repeats with at most a 3 s pause while it is unacknowledged
//   (5.3.5.9).
"use strict";

window.OxiSound = (function () {
  const KEY = "oxideck.sound";
  const CAUTION_REPEAT_MS = 15000;
  const MIN_VOLUME = 0.2; // caution volume cannot go below audible
  const load = () => { try { return JSON.parse(localStorage.getItem(KEY) || "null"); } catch (e) { return null; } };
  const saved = load() || {};
  const clampVol = (v) => Math.max(MIN_VOLUME, Math.min(1, v));
  const cfg = { on: saved.on !== false, volume: clampVol(Number.isFinite(saved.volume) ? saved.volume : 0.6), voice: saved.voice === true };
  const store = () => { try { localStorage.setItem(KEY, JSON.stringify(cfg)); } catch (e) { /* storage off */ } };
  const listeners = [];
  let ctx = null, warnTimer = null, warnText = "", cautionTimer = null;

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

  // One tone: frequency in Hz, start offset and length in seconds, level 0..1.
  function tone(c, hz, at, len, type, level) {
    const o = c.createOscillator(), g = c.createGain();
    o.type = type || "square";
    o.frequency.value = hz;
    const t0 = c.currentTime + at, peak = 0.25 * level;
    g.gain.setValueAtTime(0, t0);
    g.gain.linearRampToValueAtTime(peak, t0 + 0.01);
    g.gain.setValueAtTime(peak, t0 + len - 0.03);
    g.gain.linearRampToValueAtTime(0, t0 + len);
    o.connect(g).connect(c.destination);
    o.start(t0); o.stop(t0 + len + 0.02);
  }
  // Warning: a fast high-low pair (1000 / 750 Hz), three times (about 1 s),
  // at full level whatever the settings.
  function warningBurst() {
    const c = audio();
    if (!c || c.state !== "running") return;
    for (let i = 0; i < 3; i++) { tone(c, 1000, i * 0.32, 0.14, "square", 1); tone(c, 750, i * 0.32 + 0.16, 0.14, "square", 1); }
  }
  // Caution: one two-note chime (660 / 520 Hz), lower and softer in timbre.
  function chime(level) {
    const c = cfg.on ? audio() : null;
    if (c && c.state === "running") { tone(c, 660, 0, 0.22, "triangle", level); tone(c, 520, 0.26, 0.3, "triangle", level); }
  }
  function vibrate(p) { try { if (navigator.vibrate) navigator.vibrate(p); } catch (e) { /* not available */ } }
  // Speech: done() runs when the callout ends (or at once without a voice).
  function say(text, done) {
    if (!cfg.voice || !text || !window.speechSynthesis || !window.SpeechSynthesisUtterance) { if (done) done(false); return; }
    try {
      const u = new SpeechSynthesisUtterance(text);
      u.volume = 1;
      let fired = false;
      const end = () => { if (!fired) { fired = true; if (done) done(true); } };
      u.onend = end; u.onerror = end;
      setTimeout(end, 8000); // a voice that never reports its end
      window.speechSynthesis.speak(u);
    } catch (e) { if (done) done(false); }
  }
  function hush() { try { if (window.speechSynthesis) window.speechSynthesis.cancel(); } catch (e) { /* not available */ } }

  // The warning cycle: the tone, then (Voice on) the callout 1.1 s later,
  // then the next cycle 1 s after the callout ends; without a voice, every
  // 2 s.
  let warnGen = 0; // a stopped cycle's late callbacks do nothing
  function warnCycle() {
    const gen = warnGen;
    warnTimer = null;
    warningBurst();
    if (cfg.voice && warnText) {
      warnTimer = setTimeout(() => {
        if (gen !== warnGen) return;
        warnTimer = "speaking";
        say("warning. " + warnText, () => { if (gen === warnGen && warnTimer === "speaking") warnTimer = setTimeout(warnCycle, 1000); });
      }, 1100);
    } else warnTimer = setTimeout(warnCycle, 2000);
  }
  function stopWarning() {
    warnGen++;
    if (warnTimer && warnTimer !== "speaking") clearTimeout(warnTimer);
    if (warnTimer) hush();
    warnTimer = null;
  }

  function notify() { for (const f of listeners) { try { f(Object.assign({}, cfg)); } catch (e) { console.error(e); } } }

  return {
    get config() { return Object.assign({}, cfg); },
    set(next) {
      Object.assign(cfg, next);
      cfg.volume = clampVol(Number(cfg.volume) || 0);
      store();
      if (!cfg.on) this.caution(false);
      notify();
    },
    // f(config) after every settings change (the header shows "caution
    // sound off").
    onChange(f) { listeners.push(f); },
    // on: the warning tone repeats until warning(false). text: the most
    // severe unacknowledged warning, for the spoken callout.
    warning(on, text) {
      warnText = text || "";
      if (on && !warnTimer) { vibrate([300, 150, 300]); warnCycle(); }
      else if (!on && warnTimer) stopWarning();
    },
    get warningSounding() { return !!warnTimer; },
    get cautionChiming() { return !!cautionTimer; },
    // on: a new caution chimes now at full level, then every
    // CAUTION_REPEAT_MS at the set volume until caution(false). A caution
    // already chiming is left alone.
    caution(on, text) {
      if (!on) { if (cautionTimer) { clearInterval(cautionTimer); cautionTimer = null; } return; }
      if (cautionTimer) return;
      chime(1); vibrate([150]);
      if (text) setTimeout(() => say("caution. " + text), 700);
      cautionTimer = setInterval(() => chime(cfg.volume), CAUTION_REPEAT_MS);
    },
    // A newly raised caution while another one is already chiming: one
    // chime at full level, the repeat continues.
    cautionAgain(text) {
      chime(1); vibrate([150]);
      if (text) setTimeout(() => say("caution. " + text), 700);
    },
    // Everything off at once (page unload, tests).
    silence() { stopWarning(); this.caution(false); hush(); },
    test(level) { if (level === "warning") warningBurst(); else chime(1); },
  };
})();

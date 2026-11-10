// SPDX-License-Identifier: Apache-2.0
// Tarayıcı yedeği: Tauri yokken (window.__TAURI__ tanımsız) ön yüzü besleyen
// JS demo üreticisi. Rust tarafındaki `src-tauri/src/demo.rs` ile aynı profili
// izler (kalkış → 5 m tutma → iniş, tutmada bir RC kaybı canlandırması).
// Fizik simülasyonu DEĞİLDİR; yalnızca arayüzü beslemek içindir.
"use strict";

window.OxiDemo = (function () {
  const HOLD_ALT_M = 5.0, CLIMB_RATE_MPS = 1.0, DESCEND_RATE_MPS = 0.6;
  const SPOOL_S = 1.0, HOLD_S = 14.0, AUTO_DISARM_S = 2.0, AUTO_REARM_S = 4.0;
  const RC_LOSS_AT_S = 8.0, RC_LOSS_S = 1.5;
  const MODE_LABEL = { Stabilize: "Stabilize", AltHold: "İrtifa tutma", PositionHold: "Konum tutma", Land: "İniş" };
  const PHASE_TEXT = {
    Idle: "Yerde, beklemede", Spool: "Motorlar dönüyor", Climb: "Kalkış",
    Hold: "Hedef irtifa: tutma", Descend: "Alçalma", Landed: "Yere değdi",
  };

  function create() {
    const s = {
      autoCycle: true, timeUs: 0, phase: "Idle", phaseS: 0, mode: "AltHold", armed: false,
      rcOk: true, rcLossDone: false, rcLossLeft: 0, lowBattWarned: false,
      pos: [0, 0, 0], vel: [0, 0, 0], yaw: 0, batt: 100, noise: 0x12345678, events: [],
    };
    const push = (kind, text) => s.events.push({ time_us: s.timeUs, kind, text });
    const setPhase = (p) => { if (s.phase === p) return; s.phase = p; s.phaseS = 0; push("Phase", PHASE_TEXT[p]); };
    const setMode = (m, why) => { if (s.mode === m) return; s.mode = m; push("ModeChange", "Mod: " + MODE_LABEL[m] + (why || "")); };
    const rand = () => { let x = s.noise; x ^= x << 13; x >>>= 0; x ^= x >>> 17; x ^= x << 5; x >>>= 0; s.noise = x; return x / 4294967295 * 2 - 1; };

    function arm() {
      if (s.armed) return "Zaten arm durumunda";
      if (s.pos[2] < -0.05) return "Havada arm edilemez";
      if (!s.rcOk) return "RC yok: arm reddedildi";
      s.armed = true; s.rcLossDone = false; push("Arming", "Arm edildi");
      if (s.mode === "Land") setMode("AltHold", "");
      setPhase("Spool");
      return null;
    }
    function disarm(why) {
      if (!s.armed) return;
      s.armed = false; s.vel = [0, 0, 0]; push("Arming", "Disarm" + why); setPhase("Idle");
    }

    function advance(dt) {
      s.phaseS += dt;
      const alt = -s.pos[2];
      if (!s.rcLossDone && s.phase === "Hold" && s.phaseS >= RC_LOSS_AT_S) {
        s.rcLossDone = true; s.rcOk = false; s.rcLossLeft = RC_LOSS_S;
        push("Rc", "RC sinyali kayboldu");
        push("Failsafe", "RC failsafe: konumda iniş başlatıldı");
        setMode("Land", " (failsafe)");
      }
      if (!s.rcOk) { s.rcLossLeft -= dt; if (s.rcLossLeft <= 0) { s.rcOk = true; push("Rc", "RC sinyali geri geldi"); } }

      let vd = 0;
      switch (s.phase) {
        case "Idle": if (s.autoCycle && s.phaseS >= AUTO_REARM_S) arm(); break;
        case "Spool": if (s.phaseS >= SPOOL_S) setPhase("Climb"); break;
        case "Climb":
          if (s.mode === "Land") setPhase("Descend");
          else if (alt >= HOLD_ALT_M) { s.pos[2] = -HOLD_ALT_M; setPhase("Hold"); }
          else vd = -Math.min(CLIMB_RATE_MPS, (HOLD_ALT_M - alt) * 1.5 + 0.1);
          break;
        case "Hold":
          if (s.mode === "Land" || s.phaseS >= HOLD_S) { setMode("Land", ""); setPhase("Descend"); }
          else vd = (HOLD_ALT_M - alt) * -0.8;
          break;
        case "Descend":
          if (s.mode !== "Land") setPhase("Climb");
          else if (alt <= 0.02) { s.pos[2] = 0; setPhase("Landed"); }
          else vd = Math.min(DESCEND_RATE_MPS, alt * 0.8 + 0.15);
          break;
        case "Landed":
          if (s.phaseS >= AUTO_DISARM_S) { disarm(" (iniş algılandı, otomatik)"); setMode("AltHold", ""); }
          break;
      }
      const airborne = s.phase === "Climb" || s.phase === "Hold" || s.phase === "Descend";
      let vn = 0, ve = 0;
      if (airborne && s.phase === "Hold" && s.mode !== "PositionHold") {
        const w = 2 * Math.PI / 12, r = 1.5, t = s.phaseS * w;
        vn = r * w * Math.cos(t); ve = -r * w * Math.sin(t); s.yaw += 0.15 * dt;
      } else if (airborne) { vn = -s.pos[0] * 0.5; ve = -s.pos[1] * 0.5; }
      if (s.yaw > Math.PI) s.yaw -= 2 * Math.PI;
      s.vel = s.armed && s.phase !== "Landed" ? [vn, ve, vd] : [0, 0, 0];
      for (let i = 0; i < 3; i++) s.pos[i] += s.vel[i] * dt;
      if (s.pos[2] > 0) s.pos[2] = 0;
      if (s.armed) s.batt = Math.max(0, s.batt - (airborne ? 0.35 : 0.05) * dt);
      if (s.batt < 30 && !s.lowBattWarned) { s.lowBattWarned = true; push("Battery", "Pil düşük (%30 altı)"); }
      if (!s.armed && s.batt < 40) { s.batt = 100; s.lowBattWarned = false; push("Battery", "Pil değiştirildi (demo)"); }
    }

    function frame() {
      const airborne = s.armed && (s.phase === "Climb" || s.phase === "Hold" || s.phase === "Descend");
      const sy = Math.sin(s.yaw), cy = Math.cos(s.yaw);
      const vFwd = s.vel[0] * cy + s.vel[1] * sy, vRight = -s.vel[0] * sy + s.vel[1] * cy;
      const k = 1.2 / 9.81, jitter = airborne ? 0.012 : 0, wobble = s.mode === "Stabilize" ? 3 : 1;
      return {
        time_us: s.timeUs, source: "demo-js", link: "Connected", armed: s.armed, mode: s.mode, phase: s.phase,
        roll_rad: vRight * k + rand() * jitter * wobble, pitch_rad: -vFwd * k + rand() * jitter * wobble,
        yaw_rad: s.yaw, pos_ned_m: s.pos.slice(), vel_ned_mps: s.vel.slice(),
        battery_v: 13.6 + 3.2 * s.batt / 100 - (airborne ? 0.4 : 0), battery_pct: s.batt,
        rc_ok: s.rcOk, gnss_sats: 14,
      };
    }

    push("Link", "Tarayıcı demo kaynağı başlatıldı (Tauri yok, sahte veri)");
    return {
      step(dt) {
        dt = Number.isFinite(dt) && dt > 0 ? Math.min(dt, 0.5) : 0;
        s.timeUs += Math.round(dt * 1e6);
        advance(dt);
        return frame();
      },
      drainEvents() { const e = s.events; s.events = []; return e; },
      command(cmd) {
        let err = null;
        if (cmd.kind === "arm") err = arm();
        else if (cmd.kind === "disarm") {
          if (!s.armed) err = "Zaten disarm";
          else if (-s.pos[2] > 0.3) err = "Havada disarm reddedildi (önce iniş)";
          else { s.autoCycle = false; disarm(" (komut)"); }
        } else if (cmd.kind === "mode") setMode(cmd.mode, " (komut)");
        if (err) push("Rejected", "Komut reddedildi: " + err);
        return err;
      },
    };
  }
  return { create };
})();

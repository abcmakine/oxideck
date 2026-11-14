// SPDX-License-Identifier: GPL-3.0-or-later
// VEHICLE tab: board and firmware, arming checks, failsafe chain, estimator,
// core events, compliance.
//
// Only three things here are live: the STATUSTEXT lines Oxipilot firmware
// rotates at 1 Hz (boot, reset cause, firmware CRC, parameter storage, baro,
// loop timing), the vehicle's parameters, and OxiDeck's own state (link, GCS
// log). Everything else is a design for data the controller does not send
// over MAVLink yet, and says so.
"use strict";

window.OxiVehicle = (function () {
  // STATUSTEXT kinds, by the start of the text (Oxipilot firmware, F15b..h).
  const KINDS = [
    ["boot", /^(Oxipilot |no board image|board image |imu )/],
    ["firmware", /^(firmware |FIRMWARE )/],
    ["params", /^params: /],
    ["baro", /^baro/],
    ["loop", /^loop us /],
    ["est", /^est us /],
    ["step", /^step max us /],
    ["ports", /^(ports|port \d)/],
  ];

  function esc(t) {
    return String(t).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" }[c]));
  }
  const NA = (why) => '<b class="na">' + esc(why || "not reported") + "</b>";
  // An empty value is shown as "not reported", never as a blank or a zero.
  const row = (k, v, cls) => '<div class="prow"><span>' + k + "</span>" +
    (v === "" ? "<b></b>" : v.startsWith("<b") ? v : "<b" + (cls ? ' class="' + cls + '"' : "") + ">" + esc(v) + "</b>") + "</div>";
  const head = (t) => '<div class="pgroup-head">' + t + "</div>";
  const src = (t) => '<div class="src">' + t + "</div>";

  function create() {
    const $ = (id) => document.getElementById(id);
    const lines = {};          // kind -> latest text
    let params = {};           // name -> value
    let frame = null;
    let key = "";
    const shownHtml = {};     // card id -> html last written

    function kindOf(t) {
      for (const [k, re] of KINDS) if (re.test(t)) return k;
      return "other";
    }

    function resetCause() {
      const m = /reset: ([A-Za-z-]+)/.exec(lines.boot || "");
      return m ? m[1] : null;
    }

    function board() {
      const f = frame;
      const linked = f && f.source !== "none" && f.link === "Connected";
      let h = head("BOOT (F15b)");
      h += row("Status", lines.boot ? lines.boot.replace(/, reset: .*/, "") : "", "").replace("<b></b>", NA(linked ? "waiting for the line" : "no link"));
      const rc = resetCause();
      h += rc ? row("Reset cause (F15d)", rc, /WATCHDOG|BROWNOUT/.test(rc) ? "bad" : "good") : row("Reset cause (F15d)", NA());
      if (rc && /WATCHDOG|BROWNOUT/.test(rc)) h += src("Arming is refused (UnexpectedReset) until a deliberate restart.");
      h += row("Heartbeat state", f && linked ? (f.vehicle_critical ? "CRITICAL" : "standby") : "", f && f.vehicle_critical ? "bad" : "").replace("<b></b>", NA());
      h += head("FIRMWARE (F15h)");
      const fw = lines.firmware;
      h += fw ? row("Integrity stamp", fw.replace(/^firmware /i, ""), /MISMATCH/.test(fw) ? "bad" : /not stamped/.test(fw) ? "warn" : "good") : row("Integrity stamp", NA());
      h += row("Version", NA("awaiting AUTOPILOT_VERSION"));
      h += head("BOARD (F15a image)");
      h += row("Board / MCU / UID", NA("awaiting a board-info message"));
      h += src("The board image (pins, buses, sensors, motor timers) is on the board; it is not sent over MAVLink.");
      h += row("Baro (F15f)", lines.baro ? lines.baro.replace(/^baro:? ?/, "") : "", "").replace("<b></b>", NA());
      h += lines.ports ? row("Serial ports (ADR-0014)", lines.ports, /^port \d/.test(lines.ports) ? "bad" : "") : row("Serial ports (ADR-0014)", NA());
      h += row("Parameter storage (F15g)", lines.params ? lines.params.replace(/^params: /, "") : "", lines.params && /FAILED|corrupt/.test(lines.params) ? "bad" : "").replace("<b></b>", NA());
      h += head("CONTROL LOOP (1 kHz)");
      const lp = /last (\d+) max (\d+) overruns (\d+)(?: imu err (\d+))?/.exec(lines.loop || "");
      if (lp) {
        h += row("Step last / worst", lp[1] + " / " + lp[2] + " µs", Number(lp[2]) > 1000 ? "bad" : Number(lp[2]) > 800 ? "warn" : "");
        h += row("Overruns", lp[3], lp[3] !== "0" ? "bad" : "good");
        if (lp[4] != null) h += row("IMU errors", lp[4], lp[4] !== "0" ? "warn" : "");
        h += '<div class="bar"><i style="width:' + Math.min(100, Number(lp[2]) / 10) + "%;background:" +
          (Number(lp[2]) > 800 ? "var(--warn)" : "var(--ok)") + '"></i></div>' + src("worst step against the 1000 µs period");
      } else h += row("Step timing", NA());
      if (lines.est) h += row("Estimator", lines.est.replace(/^est us /, ""));
      if (lines.step) h += row("Worst step", lines.step.replace(/^step max us /, ""));
      h += src("Source: STATUSTEXT lines the firmware rotates at 1 Hz. Watchdog: IWDG 50 ms, fed after each step (F15d).");
      return h;
    }

    function armChecks() {
      const f = frame;
      const linked = f && f.source !== "none" && f.link === "Connected";
      const rc = resetCause();
      const item = (name, state, cls, note) => row(name, state, cls) + (note ? src(note) : "");
      let h = head("OXIDECK");
      h += item("Link to the vehicle", linked ? "up" : "down", linked ? "good" : "bad");
      h += item("GCS log recording", f && f.logging ? "recording" : "not recording", f && f.logging ? "good" : "bad",
        f && f.logging ? "" : "OxiDeck refuses to send Arm without its log.");
      h += head("CONTROLLER (core order)");
      h += item("1 · No unexpected reset", rc ? (/WATCHDOG|BROWNOUT/.test(rc) ? "blocking" : "clear") : "", rc ? (/WATCHDOG|BROWNOUT/.test(rc) ? "bad" : "good") : "",
        rc ? "Read from the boot STATUSTEXT (reset cause)." : "").replace("<b></b>", NA());
      h += item("2 · Estimator ready (attitude)", NA());
      h += item("3 · Compliance (Remote ID, fence)", NA(), "", "Firmware requires Remote ID; without a transmitter the board cannot arm (bench profile planned).");
      h += item("4 · RC present", NA(), "", "No RC input on the board yet (ELRS/CRSF planned).");
      h += item("5 · Throttle low", NA());
      h += '<div class="pnote">The core reports the first failing check as ArmRejected{reason}; over MAVLink OxiDeck only gets COMMAND_ACK DENIED. Awaiting controller support: a reason (e.g. STATUSTEXT per rejection) and a pre-arm status message.</div>';
      return h;
    }

    function pv(name, unit) {
      const v = params[name];
      return v == null ? '<span class="pv na">' + name + " ?</span>" : '<span class="pv">' + name + " " + (+v.toFixed(2)) + " " + unit + "</span>";
    }
    function failsafe() {
      const n = (title, body, extra) => '<div class="fs-node' + (extra || "") + '"><b>' + title + "</b><small>" + body + "</small></div>";
      const a = (t) => '<div class="fs-arrow">' + t + "</div>";
      let h = head("RC LOSS (F7, F10)") + '<div class="chain">';
      h += n("RC lost", "no RC frames for " + pv("RC_TIMEOUT_T", "s"), " fs-trig");
      h += a("immediately");
      h += n("Hold", "holds position for " + pv("FS_HOLD_T", "s") + "; RC back in time → the previous mode returns");
      h += a("hold time over, home and position known");
      h += n("Return", "climbs at " + pv("RTL_CLIMB_VEL", "m/s") + " to " + pv("RTL_RETURN_ALT", "m") + ", flies home, loiters " + pv("RTL_LOITER_T", "s"));
      h += a("no home or no position");
      h += n("Land", "lands in place at " + pv("FS_DESCENT_VEL", "m/s"));
      h += a("no height or attitude estimate");
      h += n("Descend", "open-loop descent without position or height");
      h += a("on the ground");
      h += n("Disarm", "operator modes after " + pv("DISARM_IDLE_T", "s") + " idle; failsafe after 1 s");
      h += "</div>" + head("OTHER TRIGGERS") + '<div class="fs-rows">';
      h += row("Position lost (PositionHold)", "AltHold");
      h += row("Height lost (AltHold)", "Stabilize");
      h += row("Attitude lost", "Descend at once");
      h += row("Position lost (Return, Mission)", "Land in place");
      h += row("Geofence breach (F13)", "Return, else Land");
      h += row("GCS link, low battery", NA("none in the core yet"));
      h += "</div>";
      const have = Object.keys(params).length > 0;
      h += '<div class="pnote">' + (have ? "Values are the vehicle's parameters." : "Parameter values appear after FLIGHT → Parameters → Refresh.") +
        " The active failsafe stage is not sent over MAVLink: awaiting controller support.</div>";
      return h;
    }

    function estimator() {
      const f = frame;
      let h = head("INEKF FLAGS (core-types StateFlags)");
      for (const k of ["Initialised", "Attitude", "Heading", "Vertical", "Horizontal velocity", "Horizontal position"]) h += row(k, NA());
      h += head("SENSORS");
      h += row("IMU", f && f.source !== "none" && /^Oxipilot /.test(lines.boot || "") ? "answered at boot" : "", "good").replace("<b></b>", NA());
      h += row("Baro", lines.baro ? lines.baro.replace(/^baro:? ?/, "") : "", "").replace("<b></b>", NA());
      h += row("GNSS", f && f.reported && f.reported.gnss ? f.gnss_sats + " satellites" : "", "").replace("<b></b>", NA("not used by the firmware yet"));
      h += row("Mag", NA());
      h += '<div class="pnote">Awaiting controller support: StateFlags, innovation ratios and per-sensor health over MAVLink (e.g. ESTIMATOR_STATUS, SYS_STATUS sensor bits); oxi-mavlink has none of them yet.</div>';
      return h;
    }

    function coreEvents() {
      const cat = (cls, title, list) => '<div class="evcat ' + cls + '"><b>' + title + "</b><div>" + list.join(" · ") + "</div></div>";
      let h = head("CATEGORIES (core-types Event::severity)");
      h += cat("crit", "CRITICAL", ["SensorTimeout", "GeofenceBreach", "EstimatorDiverged", "LoopOverrun", "TimeRegression", "RcLost", "RemoteIdFailed"]);
      h += cat("warn", "WARNING", ["ArmRejected", "CommandRejected", "SensorRejected", "ParamRejected", "ActuatorSaturated", "HeadingReset", "MissionRejected"]);
      h += cat("info", "INFO", ["ModeChanged", "RcRestored", "GeofenceRestored", "MissionAccepted", "MissionItemStarted", "MissionFinished"]);
      h += '<div class="pnote">Today only the mission events reach the GCS (as MISSION_ACK / MISSION_CURRENT). Proposed: each core event as a STATUSTEXT with its severity, so the event log can colour and filter by these categories.</div>';
      return h;
    }

    function compliance() {
      let h = head("GEOFENCE (controller: F13, SITL)");
      h += row("Shape", "cylinder around home");
      h += row("Defaults", "300 m · 120 m · 5 m margin");
      h += row("Breach action", "Return, else Land");
      h += row("Vehicle values", NA("awaiting FENCE_* over MAVLink"));
      h += head("REMOTE ID (controller: F13 gate)");
      h += row("Arming needs", "Broadcasting");
      h += row("Transmitter state", NA("no transmitter on the board"));
      h += head("İHATTYS");
      h += row("Status", NA("planned: adapter in core-compliance, plan Phase 3"));
      h += '<div class="pnote">Placeholder. Editing a fence or showing Remote ID needs MAVLink FENCE_* / OPEN_DRONE_ID_* in the controller first.</div>';
      return h;
    }

    // ADR-0014: the user gives each UART a role (SERn_FUNC); the protocol is
    // a setting of the device (RC_PROTO, in the Radio section). What a UART
    // can carry comes from the vehicle (SERn_ALLOW, a bit per protocol:
    // 1 MAVLink 2, 2 CRSF, 3 SBUS, 4 UBX, 5 SmartAudio); a role is offered
    // when one of its protocols fits. Applied at the vehicle's next boot.
    const RC_ROLE = 2;
    const RC_BITS = (1 << 2) | (1 << 3);
    // [SERn_FUNC code, label, SERn_ALLOW bits of the role's protocols]
    const ROLES = [[0, "None", 1], [1, "Telemetry (MAVLink 2)", 1 << 1],
      [RC_ROLE, "RC receiver", RC_BITS], [3, "GPS", 1 << 4], [4, "VTX control", 1 << 5]];
    // [RC_PROTO code, label, SERn_ALLOW bit]
    const RC_PROTOS = [[1, "CRSF / ExpressLRS", 1 << 2], [2, "SBUS", 1 << 3]];
    const pending = {};       // parameter name -> chosen value, not yet sent
    let portMsg = "";

    function ports() {
      const n = [1, 2, 3, 4, 5, 6].filter((i) => params["SER" + i + "_ALLOW"] > 0);
      if (n.length === 0) {
        // Parameters are read on connect; progress is in the status bar.
        return row("Ports", NA("no SERn_ALLOW from the vehicle (yet)"));
      }
      let h = '<div class="ports">';
      for (const i of n) {
        const name = "SER" + i + "_FUNC";
        const allow = params["SER" + i + "_ALLOW"];
        const cur = name in pending ? pending[name] : params[name];
        let opts = '<option value="-1"' + (cur === -1 ? " selected" : "") + ">Board default</option>";
        for (const [code, label, bits] of ROLES) {
          if (allow & bits) {
            opts += '<option value="' + code + '"' + (cur === code ? " selected" : "") + ">" + esc(label) + "</option>";
          }
        }
        h += '<div class="prow"><span>UART' + i + (name in pending ? " *" : "") +
          '</span><select class="portsel" data-name="' + name + '">' + opts + "</select></div>";
      }
      h += "</div>";
      h += saveRow();
      h += '<div class="pnote">Choose what is plugged into each port; only what the port can carry is listed (pins on the board, inverter, MCU). The receiver protocol is in the Radio section. Choices apply after the vehicle restarts; the vehicle is refused if it is armed. The vehicle reports the result as STATUSTEXT "ports ..." on the BOARD AND FIRMWARE card.</div>';
      return h;
    }

    function saveRow() {
      const dirty = Object.keys(pending).length > 0;
      return '<div class="porthead"><button class="btn primary ports-save"' + (dirty ? "" : " disabled") +
        ">Save and reboot</button> <span>" + esc(portMsg) + "</span></div>";
    }

    // The receiver protocol, limited to what the port with the RC role can
    // carry (every port, while the role is still the board's default: the
    // ground station does not know the board file).
    function rcProtocol() {
      if (!("RC_PROTO" in params)) return row("Protocol", NA("no RC_PROTO from the vehicle (yet)"));
      const val = (n) => (n in pending ? pending[n] : params[n]);
      let allow = 0, any = 0;
      for (let i = 1; i <= 6; i++) {
        const a = params["SER" + i + "_ALLOW"] || 0;
        any |= a;
        if (val("SER" + i + "_FUNC") === RC_ROLE) allow |= a;
      }
      if (allow === 0) allow = any;
      const cur = val("RC_PROTO");
      let opts = '<option value="0"' + (cur === 0 ? " selected" : "") + ">Board default</option>";
      for (const [code, label, bit] of RC_PROTOS) {
        if (allow & bit || cur === code) {
          opts += '<option value="' + code + '"' + (cur === code ? " selected" : "") + ">" + esc(label) + "</option>";
        }
      }
      return '<div class="ports"><div class="prow"><span>Protocol' + ("RC_PROTO" in pending ? " *" : "") +
        '</span><select class="portsel" data-name="RC_PROTO">' + opts + "</select></div></div>" + saveRow() +
        '<div class="pnote">Which port the receiver is on is chosen in the Ports section. Only protocols that port can carry are listed (SBUS needs an inverted input). Applies after the vehicle restarts.</div>';
    }

    async function savePorts() {
      portMsg = "sending...";
      render();
      for (const [name, v] of Object.entries(pending)) {
        const err = await window.OxiBridge.setParam(name, v);
        if (err) { portMsg = err; render(); return; }
      }
      const err = await window.OxiBridge.saveParams();
      portMsg = err || "saved; the vehicle restarts and applies them";
      for (const k of Object.keys(pending)) delete pending[k];
      render();
    }

    document.addEventListener("change", (e) => {
      const s = e.target;
      if (!s.classList || !s.classList.contains("portsel")) return;
      const v = Number(s.value);
      if (v === params[s.dataset.name]) delete pending[s.dataset.name];
      else pending[s.dataset.name] = v;
      key = "";
      render();
    });
    document.addEventListener("click", (e) => {
      if (e.target && e.target.classList && e.target.classList.contains("ports-save")) savePorts();
    });

    // CRSF/ExpressLRS default order (AETR) and the arm switch on AUX1, as
    // the board had it in Betaflight.
    const RC_NAMES = ["Roll", "Pitch", "Throttle", "Yaw", "AUX1 (arm)", "AUX2 (mode)", "AUX3", "AUX4"];

    function rcInput() {
      if (!frame || !frame.reported || !frame.reported.rc) {
        return row("Receiver", NA("vehicle sends no RC_CHANNELS")) +
          '<div class="pnote">Oxipilot firmware sends RC_CHANNELS from F15 on; the simulator does not.</div>';
      }
      let h = "";
      if (frame.rc_count === 0) {
        h += row("Receiver", "no channel frames (not bound, or the link is down)", "warn");
      } else {
        h += row("Receiver", frame.rc_count + " channels");
        h += row("Link quality", frame.rc_lq_pct === 255 ? "" : frame.rc_lq_pct + " %");
      }
      h += '<div class="rcbars">';
      for (let i = 0; i < 16; i++) {
        const us = frame.rc_channels[i];
        const live = frame.rc_count > 0 && us !== 65535;
        // 1000..2000 us shown as 0..100 %, clamped (CRSF spans ~988..2012).
        const pct = live ? Math.max(0, Math.min(100, (us - 1000) / 10)) : 0;
        const name = RC_NAMES[i] || "AUX" + (i - 3);
        h += '<div class="rcbar' + (live ? "" : " off") + '"><span class="rcn">CH' + (i + 1) +
          " " + esc(name) + '</span><span class="rct"><i style="width:' + pct.toFixed(0) +
          '%"></i></span><b>' + (live ? us : "-") + "</b></div>";
      }
      h += "</div>";
      h += '<div class="pnote">Shown as the vehicle receives them. The core does not use RC yet: no arming from the radio until the next step.</div>';
      return h;
    }

    function render() {
      const k = JSON.stringify([lines, params, pending, portMsg, frame && [frame.link, frame.source, frame.logging, frame.vehicle_critical, frame.gnss_sats, frame.reported, frame.rc_channels, frame.rc_count, frame.rc_lq_pct]]);
      if (k === key) return;
      key = k;
      // Only touch a card whose content changed: live RC bars must not
      // rebuild (and close) a select the user has open in another card.
      const put = (id, html) => {
        if (shownHtml[id] === html) return;
        shownHtml[id] = html;
        $(id).innerHTML = html.split("<b></b>").join(NA());
      };
      put("vh-board", board());
      put("vh-ports", ports());
      put("vh-rcproto", rcProtocol());
      put("vh-rc", rcInput());
      put("vh-arm", armChecks());
      put("vh-failsafe", failsafe());
      put("vh-est", estimator());
      put("vh-events", coreEvents());
      put("vh-compliance", compliance());
    }

    // ---------- sections ----------
    let section = "summary";
    try { section = localStorage.getItem("oxideck.vehicle.section") || section; } catch (e) { /* optional */ }
    function showSection(name) {
      if (!document.querySelector('.vsec[data-sec="' + name + '"]')) name = "summary";
      section = name;
      for (const b of document.querySelectorAll("#vnav button[data-sec]")) b.classList.toggle("active", b.dataset.sec === name);
      for (const d of document.querySelectorAll(".vsec")) d.hidden = d.dataset.sec !== name;
      try { localStorage.setItem("oxideck.vehicle.section", name); } catch (e) { /* optional */ }
      key = "";
      pkey = "";
      render();
    }
    for (const b of document.querySelectorAll("#vnav button[data-sec]")) {
      b.addEventListener("click", () => showSection(b.dataset.sec));
    }

    // ---------- parameters ----------
    // Re-rendered only when the list or the filter changes, never while a
    // value is being edited (Enter sends it, Escape restores it).
    let plist = [];
    let pkey = "";
    function renderParams() {
      const body = $("vh-params");
      if (body.querySelector("input.pval:focus")) return;
      const filter = $("vh-pfilter").value.trim().toUpperCase();
      const k = JSON.stringify(plist) + "|" + filter;
      if (k === pkey) return;
      pkey = k;
      const shown = plist.filter((p) => !filter || p.name.toUpperCase().includes(filter));
      if (!plist.length) {
        body.innerHTML = row("Parameters", NA("not read yet; they are read on connect (status bar: Params)"));
        return;
      }
      let h = '<div class="ptable">';
      for (const p of shown) {
        h += '<div class="prow"><span title="index ' + p.index + '">' + esc(p.name) + "</span>" +
          '<input class="pval" data-name="' + esc(p.name) + '" value="' + Number(p.value).toPrecision(6).replace(/\.?0+$/, "") + '"></div>';
      }
      h += "</div>";
      h += '<div class="pnote">' + shown.length + " of " + plist.length + " shown. Enter sends a value; the vehicle answers with the value in effect. Save params (ribbon) keeps them across a restart.</div>";
      body.innerHTML = h;
    }
    const pnote = (t) => { $("vh-pnote").textContent = t; };
    $("vh-pfilter").addEventListener("input", renderParams);
    $("vh-preload").addEventListener("click", async () => {
      const err = await window.OxiBridge.requestParams();
      pnote(err || "reading the list again");
    });
    $("btn-save-params").addEventListener("click", async () => {
      const err = await window.OxiBridge.saveParams();
      pnote(err || "saved; Oxipilot restarts to store them");
    });
    $("vh-params").addEventListener("keydown", async (e) => {
      const inp = e.target;
      if (!inp.classList.contains("pval")) return;
      if (e.key === "Escape") { pkey = ""; inp.blur(); renderParams(); return; }
      if (e.key !== "Enter") return;
      const val = Number(inp.value);
      if (!Number.isFinite(val)) { pnote(inp.dataset.name + ": not a number"); return; }
      const err = await window.OxiBridge.setParam(inp.dataset.name, val);
      pnote(err || inp.dataset.name + " sent");
      inp.blur();
      pkey = "";
      renderParams();
    });

    showSection(section);
    return {
      update(f) {
        if (frame && f.source !== frame.source) for (const k of Object.keys(lines)) delete lines[k];
        frame = f;
        if (f.status_text) lines[kindOf(f.status_text)] = f.status_text;
        if (document.getElementById("vehicle-view").hidden) return;
        render();
      },
      params(list) {
        params = {};
        for (const p of list) params[p.name] = Number(p.value);
        plist = list;
        render();
        renderParams();
      },
      shown() { key = ""; render(); },
    };
  }

  return { create };
})();

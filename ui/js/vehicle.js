// SPDX-License-Identifier: GPL-3.0-or-later
// SETUP tab (the "vehicle" view): board and firmware, pre-flight checklist,
// estimator, core events, compliance and the setup pages (sensors, radio,
// flight modes, motors, ports, safety, tuning, VTX, parameters); and the
// flight logs on the vehicle, a card shown in ANALYZE.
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
    // Alternates with the store's outcome (ADR-0043): kept apart.
    ["paramskip", /^params: \d+ stored values not applied/],
    ["params", /^params: /],
    ["baro", /^baro/],
    ["loop", /^loop us /],
    ["est", /^est us /],
    ["step", /^step max us /],
    ["ports", /^(ports|port \d)/],
    // The timer groups' protocols in use: "OUT_TIM D600 P400" (Oxipilot outputs.md).
    ["outtim", /^OUT_TIM /],
    ["vtxlv", /^vtx levels/],
    ["vtx", /^vtx/],
    ["refusal", /^(arm refused|refused): /],
    ["gyrocal", /^gyro calibration/],
    ["accside", /^accel cal \d\/6/],
    ["acccal", /^accel calibration/],
  ];

  function esc(t) {
    return String(t).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" }[c]));
  }
  // The card save's shared parts (js/cardsave.js): range check, marks, bars.
  const CS = window.OxiCardSave;
  const paramRangeError = CS.rangeError;
  // Trusted HTML travels as { html }; every other value is text and is
  // escaped (STATUSTEXT, parameter names and imported files reach these).
  const NA = (why) => ({ html: '<b class="na">' + esc(why || "not reported") + "</b>" });
  const naHtml = (why) => NA(why).html;
  // An empty value is shown as "not reported", never as a blank or a zero.
  const row = (k, v, cls) => '<div class="prow"><span>' + k + "</span>" +
    (v && typeof v === "object" ? v.html : v === "" ? "<b></b>" : "<b" + (cls ? ' class="' + cls + '"' : "") + ">" + esc(v) + "</b>") + "</div>";
  const head = (t) => '<div class="pgroup-head">' + t + "</div>";
  const src = (t) => '<div class="src">' + t + "</div>";

  function create() {
    const $ = (id) => document.getElementById(id);
    const lines = {};          // kind -> latest text
    let accelBusy = false;     // the six-side calibration is running
    let accelMsg = "";         // why it did not start
    let accelDone = false;     // it finished well: offer Save
    let gyroBusy = false;      // a gyro calibration is running
    let gyroMsg = "";          // why it did not start / no result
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
      h += row("Status", lines.boot ? lines.boot.replace(/[,;] reset: .*/, "") : "", "").replace("<b></b>", naHtml(linked ? "waiting for the line" : "no link"));
      const rc = resetCause();
      h += rc ? row("Reset cause (F15d)", rc, /WATCHDOG|BROWNOUT/.test(rc) ? "bad" : "good") : row("Reset cause (F15d)", NA());
      if (rc && /WATCHDOG|BROWNOUT/.test(rc)) h += src("Arming is refused (UnexpectedReset) until a deliberate restart.");
      h += row("Heartbeat state", f && linked ? (f.vehicle_critical ? "CRITICAL" : "standby") : "", f && f.vehicle_critical ? "bad" : "").replace("<b></b>", naHtml());
      h += head("FIRMWARE (F15h)");
      const fw = lines.firmware;
      h += fw ? row("Integrity stamp", fw.replace(/^firmware /i, "").replace(/; .*/, ""), /MISMATCH/.test(fw) ? "bad" : /not stamped/.test(fw) ? "warn" : "good") : row("Integrity stamp", NA());
      // Where it runs (ADR-0042 OB3): "L1 slot A" under OxiBoot, "slot A,
      // interim" under a shipped bootloader, "at 0x..." without a layout.
      const place = fw && fw.includes("; ") ? fw.slice(fw.indexOf("; ") + 2) : "";
      h += row("Runs from", place, /interim|^at /.test(place) ? "warn" : "good").replace("<b></b>", naHtml(fw ? "not in this firmware's line" : undefined));
      h += head("BOARD (F15a image)");
      // Older firmware does not say who it is: one gap line, not two
      // "awaiting" rows (owner's review of P1).
      const bid = window.OxiBoardId.get();
      h += bid ? idRows(bid, true) : gapRow("Version, board, UID", "not sent by this firmware", "F-2", "Needs AUTOPILOT_VERSION from the vehicle (Oxipilot 0.1.0 and later)");
      h += src("The board image (pins, buses, sensors, motor timers) is on the board; it is not sent over MAVLink.");
      h += row("Baro (F15f)", lines.baro ? lines.baro.replace(/^baro:? ?/, "") : "", "").replace("<b></b>", naHtml());
      h += lines.ports ? row("Serial ports (ADR-0014)", lines.ports, /^port \d/.test(lines.ports) ? "bad" : "") : row("Serial ports (ADR-0014)", NA());
      h += row("Parameter storage (F15g)", lines.params ? lines.params.replace(/^params: /, "") : "", lines.params && /FAILED|corrupt|newer format/.test(lines.params) ? "bad" : "").replace("<b></b>", naHtml());
      if (lines.paramskip) h += row("Stored values not applied", lines.paramskip.replace(/^params: (\d+).*/, "$1"), "warn");
      h += head("CONTROL LOOP (1 kHz)");
      const lp = /last (\d+) max (\d+) overruns (\d+)(?: imu err (\d+))?/.exec(lines.loop || "");
      if (lp) {
        h += row("Step last / worst", lp[1] + " / " + lp[2] + " µs", Number(lp[2]) > 1000 ? "bad" : Number(lp[2]) > 800 ? "warn" : "");
        h += row("Overruns", lp[3], lp[3] !== "0" ? "bad" : "good");
        if (lp[4] != null) h += row("IMU errors", lp[4], lp[4] !== "0" ? "warn" : "");
        h += '<div class="bar"><i style="width:' + Math.min(100, Number(lp[2]) / 10) + "%;background:" +
          (Number(lp[2]) > 800 ? "var(--warn)" : "var(--text-dim)") + '"></i></div>' + src("worst step against the 1000 µs period");
      } else h += row("Step timing", NA());
      if (lines.est) h += row("Estimator", lines.est.replace(/^est us /, ""));
      if (lines.step) h += row("Worst step", lines.step.replace(/^step max us /, ""));
      h += src("Source: STATUSTEXT lines the firmware rotates at 1 Hz. Watchdog: IWDG 50 ms, fed after each step (F15d).");
      return h;
    }

    // Pre-flight checklist (Oxipilot roadmap B7). The back end builds it
    // (src-tauri/src/preflight.rs, unit-tested) from what the vehicle
    // reports; this only draws it. Green only when every item is ready;
    // an item the vehicle does not report is "unknown", never ready.
    let checklist = null;
    const PF_STATE = { Ready: ["ready", "good"], NotReady: ["not ready", "bad"], Unknown: ["unknown", "warn"] };
    function preflightCard() {
      const c = checklist;
      const card = $("card-preflight");
      if (card) card.classList.toggle("pf-green", !!(c && c.ready));
      if (!c) return row("Checklist", NA(window.OxiBridge.kind === "tauri" ? "waiting for the back end" : "needs the OxiDeck app"));
      const n = { Ready: 0, NotReady: 0, Unknown: 0 };
      for (const i of c.items) n[i.state] = (n[i.state] || 0) + 1;
      const title = c.ready ? "READY" : c.state === "NotReady" ? "NOT READY" : "NOT CONFIRMED";
      let h = '<div class="pf-sum pf-' + esc(c.state) + '"><b>' + title + "</b><span>" + n.Ready + " ready · " +
        n.NotReady + " not ready · " + n.Unknown + " unknown</span></div>";
      // The vehicle's own answer ("prearm: <reason>", every 2 s while it would refuse).
      if (c.prearm) h += '<div class="pf-prearm">Vehicle would refuse to arm: <b>' + esc(c.prearm) + "</b></div>";
      for (const i of c.items) {
        const [txt, cls] = PF_STATE[i.state] || PF_STATE.Unknown;
        h += '<div class="pf-item pf-' + esc(i.state) + '" title="from ' + esc(i.source) + '"><i></i><span>' + esc(i.label) +
          '</span><b class="' + cls + '">' + txt + "</b>" + (i.reason ? "<small>" + esc(i.reason) + "</small>" : "") + "</div>";
      }
      h += '<div class="pnote">Green only when every item is ready. <i>Unknown</i> means the vehicle does not report it (yet), or the report is older than its rotation; it never counts as ready. ' +
        "An arming refusal from the vehicle (\"arm refused: ...\") marks its item for 10 s; its pre-arm reason (\"prearm: ...\", every 2 s while it would refuse) marks it until the lines stop. The vehicle's own checks decide when you arm.</div>";
      if (hoverUnlearned()) {
        h += '<div class="pnote">A new vehicle\'s first flight should be in Stabilize, a few seconds of hover above 1 m, so the hover thrust is learned (<i>THR_HOVER</i> is still at its base value) before height hold or a commanded take-off.</div>';
      }
      return h;
    }

    function pv(name, unit) {
      const v = params[name];
      return v == null ? '<span class="pv na">' + name + " ?</span>" : '<span class="pv">' + name + " " + (+v.toFixed(2)) + " " + unit + "</span>";
    }
    // Safety: crash guards, launch control and airmode (configurator-design.md
    // 3.10, phase P4). Each choice is a radio row with its consequence in
    // one line; the vehicle's default is marked. Staged, written by the
    // card's Save (refused while armed: the vehicle takes these disarmed).
    const CRASH_AIR_OPTS = [
      [0, "Off", "No tilt cut-off in the air."],
      [1, "Launch window", "A tilt beyond 60° (or STAB_TILT_MAX + 20) for 0.3 s disarms, from arming until 4 s after the take-off, in the self-levelling modes."],
      [2, "Whole flight", "As 1, for the whole flight in the self-levelling modes."],
      [3, "Whole flight, Manual launch too", "As 2, and in Manual (rate) during the launch window."],
    ];
    const CRASH_GND_OPTS = [
      [0, "Off", "No guards on the ground."],
      [1, "No take-off", "Disarms when no take-off follows within 10 s of arming."],
      [2, "Impact and upside down", "As 1; an impact with the throttle stick down latches landed; lying upside down for 1 s disarms, in every mode."],
      [3, "Impact disarms", "As 2, but an impact disarms instead of latching landed."],
    ];
    const AIRMODE_OPTS = [
      [0, "Thrust only lowered", "Roll and pitch give way at low thrust."],
      [1, "Roll and pitch may raise thrust", "Yaw never raises it."],
      [2, "Yaw too", "Full authority at zero throttle on every axis; a large yaw demand raises the thrust."],
    ];
    const metaDefault = (name) => { const m = (window.OxiParamMeta || {})[name]; return m ? m.d : null; };
    function radioRows(name, opts) {
      if (!(name in params)) return row(name, NA("not on this vehicle's firmware"));
      const cur = Number(val(name));
      const def = metaDefault(name);
      let h = '<div class="pgroup-head">' + name + mark(name) + "</div>";
      for (const [v, label, line] of opts) {
        h += '<label class="sfrow' + (cur === v ? " sel" : "") + '"><input type="radio" class="liveradio" name="r-' + name + '" data-name="' + name + '" value="' + v + '"' +
          (cur === v ? " checked" : "") + "><span><b>" + v + " · " + esc(label) + "</b>" +
          (def === v ? ' <span class="chip">vehicle default</span>' : "") + "<small>" + esc(line) + "</small></span></label>";
      }
      return h;
    }
    function crashGuards() {
      let h = radioRows("CRASH_AIR", CRASH_AIR_OPTS) + radioRows("CRASH_GND", CRASH_GND_OPTS);
      h += '<div class="pnote">PX4 behaves as CRASH_AIR 1 and CRASH_GND 1; the vehicle default (0, 0) is Betaflight\'s. ' +
        "Which guard disarmed is not reported in a fixed form yet (gap F-11): read the vehicle's message in the event log.</div>";
      return h + cardBar("vh-crash");
    }
    function launchAirmode() {
      let h = "";
      if ("LAUNCH_CTL" in params) {
        const on = !!Number(val("LAUNCH_CTL"));
        const def = metaDefault("LAUNCH_CTL");
        h += '<div class="pgroup-head">LAUNCH_CTL' + mark("LAUNCH_CTL") + "</div>";
        h += '<label class="sfrow' + (on ? " sel" : "") + '"><input type="checkbox" class="liveswitch" data-name="LAUNCH_CTL"' + (on ? " checked" : "") +
          "><span><b>Launch control " + (on ? "on" : "off") + "</b>" + (def === (on ? 1 : 0) ? ' <span class="chip">vehicle default</span>' : "") +
          "<small>On: on the ground with a manual throttle (Stabilize, Manual) the sticks can lean or yaw the vehicle at zero throttle. Off: the motors stay at idle with the throttle down, whatever the sticks do.</small></span></label>";
        if (on) h += '<div class="caution sfcaution">&#9670; On: a stick move on the ground can spin the motors up. Keep clear of the propellers.</div>';
      } else h += row("LAUNCH_CTL", NA("not on this vehicle's firmware"));
      h += radioRows("AIRMODE", AIRMODE_OPTS);
      h += '<div class="pnote">On the ground, launch control decides whether airmode applies. Turning launch control on, or airmode to 2, asks first.</div>';
      return h + cardBar("vh-launch");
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
      h += '<div class="pnote">' + (have ? "Values are the vehicle's parameters." : "Parameter values appear once the vehicle's parameters are read (on connect; SETUP → Parameters → Reload reads them again).") +
        " The active failsafe stage is not sent over MAVLink: awaiting controller support.</div>";
      return h;
    }

    function estimator() {
      const f = frame;
      let h = head("ESTIMATOR");
      h += gapRow("Estimator flags", "not reported by the firmware", "F-13", "Initialised, attitude, heading, vertical, horizontal velocity and position: needs ESTIMATOR_STATUS (or STATUSTEXT) from the vehicle");
      h += head("SENSORS");
      h += row("IMU", f && f.source !== "none" && /^Oxipilot /.test(lines.boot || "") ? "answered at boot" : "", "good").replace("<b></b>", naHtml());
      h += row("Baro", lines.baro ? lines.baro.replace(/^baro:? ?/, "") : "", "").replace("<b></b>", naHtml());
      h += row("GNSS", f && f.reported && f.reported.gnss ? f.gnss_sats + " satellites" : "", "").replace("<b></b>", naHtml("not used by the firmware yet"));
      const s = f && f.reported && f.reported.sensors ? f.sensors : null;
      h += row("Compass", !s ? "" : !(s.present & 4) ? "not present" : s.health & 4 ? "healthy" : "not healthy", s && (s.present & 4) && !(s.health & 4) ? "warn" : "").replace("<b></b>", naHtml());
      h += '<div class="pnote">Sensor health is in SYS_STATUS (Overview, Sensors card). The estimator state flags and innovation ratios are not sent over MAVLink yet.</div>';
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
      h += head("UAS COMPLIANCE");
      h += row("Status", NA("planned: adapter in core-compliance, plan Phase 3"));
      h += '<div class="pnote">Placeholder. Editing a fence or showing Remote ID needs MAVLink FENCE_* / OPEN_DRONE_ID_* in the controller first.</div>';
      return h;
    }

    // ADR-0014: the user gives each UART a role (SERn_FUNC); the protocol is
    // a setting of the device (RC_PROTO, in the Radio section). What a UART
    // can carry comes from the vehicle (SERn_ALLOW, a bit per protocol:
    // 1 MAVLink 2, 2 CRSF, 3 SBUS, 4 UBX, 5 SmartAudio, 6 Tramp); a role is offered
    // when one of its protocols fits. Applied at the vehicle's next boot.
    const RC_ROLE = 2;
    const RC_BITS = (1 << 2) | (1 << 3);
    // [SERn_FUNC code, label, SERn_ALLOW bits of the role's protocols]
    const ROLES = [[0, "None", 1], [1, "Telemetry (MAVLink 2)", 1 << 1],
      [RC_ROLE, "RC receiver", RC_BITS], [3, "GPS", 1 << 4], [4, "VTX control", (1 << 5) | (1 << 6)]];
    // [RC_PROTO code, label, SERn_ALLOW bit]
    const RC_PROTOS = [[1, "CRSF / ExpressLRS", 1 << 2], [2, "SBUS", 1 << 3]];
    const pending = {};       // parameter name -> staged value, not yet sent (every editing card)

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
        h += '<div class="prow"><span>UART' + i + mark(name) +
          '</span><select class="portsel" data-name="' + name + '">' + opts + "</select></div>";
      }
      h += "</div>";
      h += cardBar("vh-ports");
      h += '<div class="pnote">Choose what is plugged into each port; only what the port can carry is listed (pins on the board, inverter, MCU). The receiver protocol is in the Radio section. Nothing is sent until <i>Save and reboot</i>: it writes the choices, waits for the vehicle to confirm each, then stores them and the vehicle restarts to apply them; the vehicle refuses them while it is armed. The vehicle reports the result as STATUSTEXT "ports ..." on the BOARD AND FIRMWARE card.</div>';
      return h;
    }

    // ---------- motors (Oxipilot ADR-0015, frames ADR-0016) ----------
    // Each frame (FRAME_TYPE): its motors in the vehicle's order, as
    // [name, forward, right, spin]; spin "ccw" = yaw sign +1. The same
    // tables as core_vehicle::Frame::geometry.
    const H = Math.SQRT1_2, C30 = 0.8660254, C22 = 0.9238795, S22 = 0.3826834;
    const FRAMES = [
      ["Quad X", [["Front right", H, H, "ccw"], ["Rear left", -H, -H, "ccw"], ["Front left", H, -H, "cw"], ["Rear right", -H, H, "cw"]]],
      ["Quad +", [["Rear", -1, 0, "cw"], ["Right", 0, 1, "ccw"], ["Left", 0, -1, "ccw"], ["Front", 1, 0, "cw"]]],
      ["Hexa X", [["Rear right", -C30, 0.5, "ccw"], ["Front right", C30, 0.5, "ccw"], ["Rear left", -C30, -0.5, "cw"],
        ["Front left", C30, -0.5, "cw"], ["Right", 0, 1, "cw"], ["Left", 0, -1, "ccw"]]],
      ["Hexa +", [["Rear right", -0.5, C30, "ccw"], ["Front right", 0.5, C30, "cw"], ["Rear left", -0.5, -C30, "ccw"],
        ["Front left", 0.5, -C30, "cw"], ["Front", 1, 0, "ccw"], ["Rear", -1, 0, "cw"]]],
      ["Octo X", [["Mid-front left", S22, -C22, "ccw"], ["Front right", C22, S22, "ccw"], ["Mid-rear right", -S22, C22, "ccw"],
        ["Rear left", -C22, -S22, "ccw"], ["Front left", C22, -S22, "cw"], ["Mid-front right", S22, C22, "cw"],
        ["Rear right", -C22, S22, "cw"], ["Mid-rear left", -S22, -C22, "cw"]]],
      ["Octo +", [["Front left", H, -H, "ccw"], ["Front right", H, H, "ccw"], ["Rear right", -H, H, "ccw"], ["Rear left", -H, -H, "ccw"],
        ["Front", 1, 0, "cw"], ["Right", 0, 1, "cw"], ["Rear", -1, 0, "cw"], ["Left", 0, -1, "cw"]]],
    ];
    // The tables are a copy of the vehicle's (Oxipilot core_vehicle::Frame,
    // book page "Control and allocation"). A typo here would draw a motor
    // in the wrong place, so check what every frame must satisfy: unit
    // arms, positions and spins that sum to zero, and no net torque from
    // equal thrust.
    const frameErrors = [];
    for (const [name, motors] of FRAMES) {
      let sx = 0, sy = 0, sp = 0, bad = false;
      for (const [, f, r, dir] of motors) {
        sx += f; sy += r; sp += dir === "ccw" ? 1 : -1;
        if (Math.abs(f * f + r * r - 1) > 1e-4) bad = true;
      }
      if (bad || Math.abs(sx) > 1e-4 || Math.abs(sy) > 1e-4 || sp !== 0) frameErrors.push(name);
    }
    // The actuator metadata of the vehicle's image (js/actuators.js,
    // ADR-0048 AO7): the output groups, the functions and the frame presets.
    // Without it (firmware before AO1, files not loaded) the card uses
    // OxiDeck's own FRAMES and outputs OUT1..OUT8, as before.
    const OA = window.OxiActuators;
    let meta = null;          // OxiActuators model, or null
    let metaCrc = 0;          // CRC of the actuators.json in use
    let metaRef = null;       // the vehicle's COMPONENT_METADATA answer
    let metaWhy = "";         // why there is no model
    let metaMsg = "";         // outcome of the last load / ask
    let metaAsked = false;    // asked on this link
    const metaFetched = new Set(); // general-file CRCs already tried over the link (fetchFromVehicle)
    function updateMeta(ref) {
      metaRef = ref || null;
      const r = OA.resolve(metaRef);
      meta = r.model || null;
      metaCrc = r.crc || 0;
      metaWhy = r.why || "";
    }
    async function pollMeta() {
      if (!linked()) { metaAsked = false; return; }
      const ref = await window.OxiBridge.componentMetadata();
      if (!ref && !metaAsked) {
        metaAsked = true;
        const err = await window.OxiBridge.requestComponentMetadata();
        if (err) metaMsg = "COMPONENT_METADATA not answered: " + err + " (firmware before ADR-0048 AO1?)";
      }
      const before = JSON.stringify([metaRef, metaCrc, metaWhy]);
      updateMeta(ref);
      // Files not cached: fetch them from the vehicle once (the MAVLink FTP
      // hook in js/actuators.js; returns null until the firmware serves them).
      if (!meta && ref && OA.resolve(ref).missing && !metaFetched.has(ref.file_crc)) {
        metaFetched.add(ref.file_crc);
        const files = await OA.fetchFromVehicle(ref);
        if (files && files.length) { OA.add(files); updateMeta(ref); }
      }
      if (JSON.stringify([metaRef, metaCrc, metaWhy]) !== before) { key = ""; render(); }
    }
    setInterval(() => { if (section === "motors" && pageShown()) pollMeta(); }, 1000);

    // The frame the vehicle flies: FRAME_TYPE as stored (a change applies
    // after the restart that saving causes).
    const frameCode = () => {
      const f = params.FRAME_TYPE;
      if (meta && meta.frames[f]) return f;
      return f >= 0 && f < FRAMES.length ? f : 0;
    };
    // [value, label] of every frame the select offers.
    const frameList = () => (meta && Object.keys(meta.frames).length
      ? Object.entries(meta.frames).map(([v, f]) => [Number(v), f.label])
      : FRAMES.map(([name], i) => [i, name]));
    // A rotor's place in words, for a geometry OxiDeck's table does not name.
    function placeName(fwd, right) {
      const fb = fwd > 0.2 ? "Front" : fwd < -0.2 ? "Rear" : "";
      const lr = right > 0.2 ? "right" : right < -0.2 ? "left" : "";
      return fb && lr ? fb + " " + lr : fb || (lr ? lr[0].toUpperCase() + lr.slice(1) : "Centre");
    }
    // [name, forward, right, spin] of the frame's rotors, in motor order:
    // the metadata's (mixer_v1, the board's spin applied) when it has the
    // frame, else OxiDeck's table. A rotor in the same place keeps the
    // table's name.
    function rotors() {
      const own = FRAMES[frameCode()] ? FRAMES[frameCode()][1] : [];
      const m = meta && meta.frames[frameCode()];
      if (!m) return own;
      return m.rotors.map((r, i) => {
        const o = own[i];
        const same = o && Math.abs(o[1] - r.forward) < 1e-3 && Math.abs(o[2] - r.right) < 1e-3;
        return [same ? o[0] : placeName(r.forward, r.right), r.forward, r.right, r.spin];
      });
    }
    // [code 1.., name, x, y, spin] for the picture.
    function positions() {
      const motors = rotors();
      const R = motors.length > 4 ? 105 : 95;
      return motors.map(([name, fwd, right, dir], i) => [i + 1, name, 160 + right * R, 150 - fwd * R, dir]);
    }
    // OUTn_FUNC = -1 means the board file's motor order, which OxiDeck cannot
    // read (the metadata has the outputs but not the board file's
    // `positions`). The picture assumes Betaflight's printed numbering for
    // quad X (M1 rear right, M2 front right, M3 rear left, M4 front left)
    // and motor pin n = motor n for the other frames; a servo pin has no
    // motor. A board whose file says otherwise is found out by the motor
    // test, which writes explicit positions.
    function defaultOut(k) {
      let n = k;
      if (meta) {
        const motorPins = meta.groups.flatMap((g) => g.channels).filter((c) => c.group === "motor").map((c) => c.output).sort((a, b) => a - b);
        n = motorPins.indexOf(k) + 1;
        if (n < 1) return 0;
      }
      const count = rotors().length;
      return frameCode() === 0 && count === 4 ? [4, 1, 2, 3][n - 1] || 0 : n <= count ? n : 0;
    }
    let propsOff = false;     // the safety switch; reset when the section is left
    let propsConfirmed = false; // "propellers off" confirmed once this session
    const THR_CAPS = [8, 15, 25];
    let throttleCap = 8;      // the slider's top, percent
    let throttlePct = 8;
    let spinning = 0;         // output being spun (1-based), 0 none
    let spinTimer = null;
    let lastSpun = 0;         // output spun last: the picture assigns it on click
    let motorMsg = "";
    // Motor check (configurator-design.md 3.4): a level per output, set by
    // its slider; a slider only sets the level, the hold button runs it.
    const levels = {};        // output -> percent
    let levelDrag = false;    // a level slider is being dragged: do not redraw under it
    const levelOf = (k) => Math.min(throttleCap, levels[k] || throttlePct);

    const val = (n) => (n in pending ? pending[n] : params[n]);
    const outCode = (k) => { const v = val("OUT" + k + "_FUNC"); return v === -1 ? defaultOut(k) : v; };

    function motorOutputs() {
      if (meta) {
        return meta.groups.flatMap((g) => g.channels.map((c) => c.output)).filter((k) => ("OUT" + k + "_FUNC") in params);
      }
      const m = Math.max(4, FRAMES[frameCode()][1].length);
      const n = [1, 2, 3, 4, 5, 6, 7, 8].filter((k) => k <= m || params["OUT" + k + "_FUNC"] > 0);
      return n.filter((k) => ("OUT" + k + "_FUNC") in params);
    }
    // The metadata's name for output k ("PA8", "AUX1"), "" without it.
    const outLabel = (k) => {
      if (!meta) return "";
      for (const g of meta.groups) for (const c of g.channels) if (c.output === k) return c.label;
      return "";
    };

    // Picture of the frame, seen from above, nose up, numbered like the
    // mockup and QGC: each rotor shows its MOTOR number big with the
    // output(s) driving it small under it, the expected spin as an arrow
    // round the rotor and only "CW" / "CCW" under it (one numbering in the
    // picture; the position's name is in the tooltip and the output
    // table). After a test, the rotors are buttons: click the one that
    // turned.
    function frameSvg(byPos) {
      const pick = lastSpun && propsOff;
      const pos = positions();
      const rr = pos.length > 6 ? 22 : pos.length > 4 ? 28 : 36;
      let g = '<svg class="mframe" viewBox="-10 -10 340 330">';
      for (const [, , x, y] of pos) g += '<line class="arm" x1="160" y1="150" x2="' + x + '" y2="' + y + '"/>';
      g += '<rect class="body" x="132" y="122" width="56" height="56" rx="8"/>';
      g += '<path class="nose" d="M160 104l-10 14h20z"/><text class="lbl" x="160" y="150">FRONT</text>';
      for (const [code, name, x, y, dir] of pos) {
        const outs = byPos[code] || [];
        const spin = outs.includes(spinning);
        const cw = dir === "cw";
        g += '<g class="mpos' + (pick ? " pick" : "") + '" data-pos="' + code + '"><title>Motor ' + code + " · " + esc(name) + " · " +
          (cw ? "clockwise" : "counter-clockwise") + " · " + (outs.length ? outs.map((k) => "OUT" + k).join(" + ") : "no output") + "</title>";
        g += '<circle class="rotor' + (spin ? " spin" : "") + (outs.length ? "" : " none") + '" cx="' + x + '" cy="' + y + '" r="' + rr + '"/>';
        // Expected spin: three quarters of a ring just outside the rotor,
        // from the top round to the side moving upwards, with an arrow head.
        const r = rr + 6, sx = x, sy = y - r, ex = cw ? x - r : x + r, ey = y;
        g += '<path class="dir" d="M' + sx + " " + sy + " A" + r + " " + r + " 0 1 " + (cw ? 1 : 0) + " " + ex + " " + ey + '"/>';
        g += '<path class="dirhead" d="M' + (ex - 5) + " " + (ey + 7) + "L" + ex + " " + ey + "L" + (ex + 5) + " " + (ey + 7) + '"/>';
        g += '<text class="mnum" x="' + x + '" y="' + (y - rr * 0.12) + '" style="font-size:' + Math.round(rr * 0.95) + 'px">' + code + "</text>";
        const ol = outs.length ? outs.map((k) => "OUT" + k).join("+") : "no OUT";
        g += '<text class="out" x="' + x + '" y="' + (y + rr * 0.55) + '" style="font-size:' + Math.max(9, Math.round(rr * (ol.length > 5 ? 0.3 : 0.38))) + 'px">' + ol + "</text>";
        g += '<text class="lbl" x="' + x + '" y="' + (y + rr + 18) + '">' + (cw ? "CW" : "CCW") + "</text>";
        g += "</g>";
      }
      return g + "</svg>";
    }

    // Where the card's outputs and frames come from (ADR-0048 AO7).
    function metaBlock() {
      // The user page: one neutral line, no warning, no buttons.
      if (!OA.developer()) {
        return '<div class="pnote">' + (meta ? "Outputs and frames from the vehicle (" + esc(meta.board.name || meta.board.uid || "its board") + ")."
          : "Outputs and frames from OxiDeck's own tables.") + "</div>";
      }
      let h = '<div class="mmeta"><span>Output metadata</span>';
      if (meta) {
        h += '<b class="good">actuators.json of ' + esc(meta.board.name || meta.board.uid || "the board") + " (CRC " + OA.hex(metaCrc) + ")</b>";
      } else {
        h += '<b class="' + (metaRef ? "warn" : "na") + '">' + esc(metaWhy || "not asked yet") + "</b>";
      }
      h += '<button class="btn" id="m-meta-load" title="Pick general.json and actuators.json, written beside the firmware by its build">Load metadata files</button>' +
        '<button class="btn" id="m-meta-ask"' + (linked() ? "" : " disabled") + ' title="Send MAV_CMD_REQUEST_MESSAGE for COMPONENT_METADATA (397)">Ask the vehicle again</button>' +
        '<input type="file" id="m-meta-file" accept=".json,application/json" multiple hidden></div>';
      if (metaMsg) h += '<div class="pnote">' + esc(metaMsg) + "</div>";
      if (!meta) h += "<div class=\"pnote\">Without the metadata the card shows OxiDeck's own frame tables and outputs OUT1..OUT8, as before ADR-0048.</div>";
      return h;
    }

    // One output row: test button, function, direction.
    function outRow(k, pos, rev, canSpin, dup) {
      const name = "OUT" + k + "_FUNC";
      const raw = val(name);
      const cur = outCode(k);
      const posName = (c) => (pos.find(([p]) => p === c) || [0, ""])[1];
      let opts = "";
      const fns = meta ? meta.functions : [[-1, "Board default"], [0, "None"]].concat(pos.map(([c]) => [c, "Motor " + c]));
      for (const [code, label] of fns) {
        let text = label;
        if (code === -1) text += defaultOut(k) > 0 ? " (picture assumes motor " + defaultOut(k) + " " + posName(defaultOut(k)) + ")" : " (no motor)";
        else if (code > 0 && code <= 12) {
          if (!posName(code) && raw !== code) continue;   // not a rotor of this frame
          text += posName(code) ? " · " + posName(code) : " · not in this frame";
        }
        opts += '<option value="' + code + '"' + (raw === code ? " selected" : "") + ">" + esc(text) + "</option>";
      }
      const lbl = outLabel(k);
      return '<div class="mrow' + (lastSpun === k ? " last" : "") + '"><b>OUT' + k + (lbl ? " <small>" + esc(lbl) + "</small>" : "") + mark(name) + "</b>" +
        '<select class="mselect" data-out="' + k + '" data-name="' + name + '">' + opts + "</select>" +
        (k <= 8 ? '<label class="mrev"><input type="checkbox" class="revbox" data-bit="' + (k - 1) + '"' + (rev & (1 << (k - 1)) ? " checked" : "") + "> reversed</label>"
          : '<span class="na">no MOT_REV bit</span>') +
        (dup && cur > 0 ? '<span class="mdup">motor ' + cur + " also on " + dup + "</span>" : "") + "</div>";
    }

    // ---------- Actuators (owner's redesign after the bench, 2026-11-29) ----------
    // One page modelled on the layout and behaviour of PX4's Actuators page
    // (configurator-design.md 8.2): (a) geometry with Identify & assign,
    // (b) actuator outputs by timer group with a function per output,
    // (c) actuator testing with each motor's spin direction and the idle;
    // what the firmware lacks is listed at the bottom. Every Motor check
    // rule stays: the propellers-off acknowledgement, a motor turns only
    // while its button is held, release stops, STOP ALL, disabled while armed.
    let actTab = 0;           // the output group shown
    let ident = null;         // Identify & assign: { list: [outputs], i }
    let identMsg = "";
    const PROTOCOLS = [[0, "Board default"], [-5, "DShot150"], [-4, "DShot300"], [-3, "DShot600"], [-1, "OneShot125"], [50, "PWM 50 Hz"], [400, "PWM 400 Hz"], [490, "PWM 490 Hz"]];
    const motorOuts = () => motorOutputs().filter((k) => outCode(k) > 0).sort((a, b) => outCode(a) - outCode(b) || a - b);

    function geometry(byPos, pos) {
      const fcur = val("FRAME_TYPE") >= 0 ? val("FRAME_TYPE") : 0;
      let fopts = "";
      frameList().forEach(([i, name]) => { fopts += '<option value="' + i + '"' + (fcur === i ? " selected" : "") + ">" + esc(name) + "</option>"; });
      let h = '<div class="actgeo"><div><div class="mthr"><span>Frame' + mark("FRAME_TYPE") + '</span><select id="m-frame" class="mselect-frame">' + fopts + "</select></div>" +
        frameSvg(byPos) + "</div><div class=\"actident\">";
      const armed = linked() && !!frame.armed;
      if (!ident) {
        const why = !linked() ? "needs the vehicle connected" : armed ? "the vehicle is armed" : !propsOff ? "switch PROPELLERS ARE OFF on in Actuator testing below first" : "";
        h += '<button class="btn primary" id="act-ident"' + (why ? " disabled" : "") + ">Identify &amp; assign motors…</button>" +
          '<div class="pnote">' + esc(why || "Spins each output in turn while you hold the button; you click the motor that turned on the picture. The outputs are assigned for you (Save and reboot keeps them).") + "</div>";
      } else {
        const k = ident.list[ident.i];
        const on = spinning === k;
        h += "<b>Output " + (ident.i + 1) + " of " + ident.list.length + ": OUT" + k + "</b>" +
          '<div class="pnote">Hold the button, watch which motor turns, let go, then click that motor on the picture.</div>' +
          '<div class="mstop"><button class="spinbtn mhold' + (on ? " on" : "") + '" data-out="' + k + '"' + (propsOff && linked() && !armed ? "" : " disabled") + ">" + (on ? "SPINNING OUT" + k : "HOLD TO SPIN OUT" + k) + "</button>" +
          '<button class="btn" id="act-ident-skip">Skip</button><button class="btn" id="act-ident-stop">Stop identifying</button></div>' +
          (lastSpun === k ? '<div class="pnote"><b>Now click the motor that turned.</b></div>' : "");
      }
      if (identMsg) h += '<div class="pnote">' + esc(identMsg) + "</div>";
      const bad = pos.filter(([c]) => (byPos[c] || []).length !== 1).map(([c, n]) => c + " " + n);
      if (bad.length) h += '<div class="mbad">Arming is refused until each motor has exactly one output: ' + esc(bad.join(", ")) + ".</div>";
      return h + "</div></div>";
    }

    function outputsSection(pos) {
      // Tabs: the board's timer groups (metadata), else one list.
      const groups = meta ? meta.groups.map((g, i) => ({ label: g.label || "Group " + (i + 1), outs: g.channels.map((c) => c.output).filter((k) => ("OUT" + k + "_FUNC") in params), proto: g.protocol }))
        : [{ label: "Outputs", outs: boardOutputs().filter((k) => ("OUT" + k + "_FUNC") in params) }];
      if (actTab >= groups.length) actTab = 0;
      let h = '<div class="acttabs" role="tablist">' + groups.map((g, i) => '<button class="acttab' + (i === actTab ? " sel" : "") + '" role="tab" aria-selected="' + (i === actTab) + '" data-tab="' + i + '">' +
        esc(g.label) + (g.outs.length ? " · OUT" + g.outs[0] + (g.outs.length > 1 ? "–" + g.outs[g.outs.length - 1] : "") : "") + "</button>").join("") + "</div>";
      const g = groups[actTab];
      const inUse = outtimInUse()[actTab];
      const tim = "OUT_TIM" + (actTab + 1);
      if (meta && tim in params) {
        const cur = Number(val(tim));
        let po = "";
        for (const [v, l] of PROTOCOLS.concat(PROTOCOLS.some(([v]) => v === cur) ? [] : [[cur, timName(cur)]])) po += '<option value="' + v + '"' + (v === cur ? " selected" : "") + ">" + esc(l) + "</option>";
        h += '<div class="mthr"><span>Protocol' + mark(tim) + '</span><select class="livesel" data-name="' + tim + '">' + po + "</select>" +
          "<span>all outputs of the group share it" + (inUse ? "; running now: " + esc(inUse.name) + (inUse.bad ? " (refused, board protocol kept)" : "") : "") + "</span></div>";
      }
      for (const k of g.outs) {
        const name = "OUT" + k + "_FUNC";
        const raw = val(name);
        const posName = (c) => (pos.find(([p]) => p === c) || [0, ""])[1];
        let opts = "";
        const fns = meta ? meta.functions : [[-1, "Board default"], [0, "None"]].concat(pos.map(([c]) => [c, "Motor " + c]));
        for (const [code, label] of fns) {
          let text = label;
          if (code === -1) text += defaultOut(k) > 0 ? " (motor " + defaultOut(k) + ")" : " (none)";
          else if (code > 0 && code <= 12 && !posName(code) && raw !== code) continue;
          opts += '<option value="' + code + '"' + (raw === code ? " selected" : "") + ">" + esc(text) + "</option>";
        }
        const m = outCode(k);
        const p = pos.find(([c]) => c === m);
        const lbl = outLabel(k);
        h += '<div class="actrow"><b>OUT' + k + (lbl ? " <small>" + esc(lbl) + "</small>" : "") + "</b>" +
          '<select class="mselect" data-out="' + k + '" data-name="' + name + '" aria-label="Function of OUT' + k + '">' + opts + "</select>" + mark(name) +
          '<span class="note">' + (p ? esc(p[1]) + " · " + (p[4] === "cw" ? "CW" : "CCW") : "") + "</span></div>";
      }
      h += '<details class="actadv"><summary>Advanced: disarmed / min / max values</summary><div class="pnote">Not in this firmware yet (see the list at the bottom).</div></details>';
      return h;
    }

    function testingSection() {
      const outs = motorOuts();
      const pos = positions();
      const rev = val("MOT_REV") || 0;
      const armed = linked() && !!frame.armed;
      const canSpin = propsOff && linked() && !armed;
      let h = '<label class="mprops' + (propsOff ? " on" : "") + '"><input type="checkbox" id="m-props"' + (propsOff ? " checked" : "") + "> PROPELLERS ARE OFF · enable testing</label>";
      if (!linked()) h += '<div class="mbad">No link to the vehicle: the motors cannot be tested.</div>';
      else if (armed) h += '<div class="mbad"><b>The vehicle is armed.</b> Testing is refused while armed; disarm first.</div>';
      let copts = "";
      for (const c of THR_CAPS) copts += '<option value="' + c + '"' + (c === throttleCap ? " selected" : "") + ">" + c + " %</option>";
      h += '<div class="mthr"><span>Test limit</span><select id="m-cap" title="Highest test level for every motor">' + copts + "</select>" +
        "<span>A slider sets the level; a motor turns only while its button is held, one at a time.</span></div>";
      h += '<div class="mcols">';
      for (const k of outs) {
        const m = outCode(k);
        const pn = (pos.find(([c]) => c === m) || [0, ""])[1];
        const lv = levelOf(k);
        const us = linked() && frame.motor_out ? frame.motor_out[k - 1] || 0 : 0;
        const live = us > 0 ? Math.max(0, Math.min(100, (us - 1000) / 10)) : 0;
        const on = spinning === k && spinPct == null;
        const bit = k <= 16 ? 1 << (k - 1) : 0;
        h += '<div class="mcol' + (on ? " on" : "") + '">' +
          "<b>Motor " + m + "</b><small>OUT" + k + (pn ? " · " + esc(pn) : "") + "</small>" +
          '<span class="mlv" id="m-lv-' + k + '">' + lv + " %</span>" +
          '<div class="mbars"><input type="range" class="mlevel" data-out="' + k + '" min="1" max="' + throttleCap + '" value="' + lv + '"' +
          (canSpin && !spinning ? "" : " disabled") + ' aria-label="Test level of motor ' + m + '">' +
          '<span class="mout" title="What the output gets now"><i style="height:' + live.toFixed(0) + '%"></i></span></div>' +
          '<button class="spinbtn mhold' + (on ? " on" : "") + '" data-out="' + k + '"' + (canSpin ? "" : " disabled") + ">" + (on ? "SPINNING" : "HOLD TO SPIN") + "</button>" +
          (bit ? '<label class="mspinlbl">Spin<select class="mspin" data-bit="' + (k - 1) + '" aria-label="Spin direction of motor ' + m + '">' +
            '<option value="0"' + (rev & bit ? "" : " selected") + ">Normal</option><option value=\"1\"" + (rev & bit ? " selected" : "") + ">Reversed</option></select></label>" : "") +
          "</div>";
      }
      h += "</div>";
      // Motor idle, here as in the hobby configurators' motor pages.
      if ("MOT_IDLE" in params) {
        const pct = idlePct();
        if (!outs.includes(idleOut)) idleOut = outs[0] || 0;
        const why = !canSpin ? "" : !(pct > 0) ? "MOT_IDLE is not a number" : pct > throttleCap ? "idle " + pct + " % is above the test limit " + throttleCap + " %" : "";
        let mo = "";
        for (const k of outs) mo += '<option value="' + k + '"' + (k === idleOut ? " selected" : "") + ">Motor " + outCode(k) + "</option>";
        const on = spinning && spinPct != null;
        h += '<div class="prow idlerow"><span>Motor idle' + mark("MOT_IDLE") + '</span><label><input type="number" class="idlepct" min="2" max="20" step="0.5" value="' +
          (pct == null ? "" : pct) + '"' + (armed ? " disabled" : "") + "> %</label></div>";
        h += '<div class="idlespin"><select id="idle-out"' + (spinning ? " disabled" : "") + ' aria-label="Motor to spin at idle">' + mo + "</select>" +
          '<button class="spinbtn mhold idlebtn' + (on ? " on" : "") + '" data-out="' + idleOut + '" data-idle="1"' + (!canSpin || why || !idleOut ? " disabled" : "") + ">" +
          (on ? "SPINNING AT IDLE" : "HOLD: SPIN AT IDLE") + "</button><span>" + esc(why || "Too low and a motor can stop in a fast descent; too high and the vehicle will not come down at low throttle.") + "</span></div>";
      }
      h += '<div class="mstop"><button class="btn mstopall" id="m-stopall"' + (propsOff && linked() ? "" : " disabled") + ">STOP ALL</button>" +
        "<span>Release stops a motor; Escape and Space do too. Disabled while armed.</span></div>";
      if (motorMsg) h += '<div class="pnote">' + esc(motorMsg) + "</div>";
      return h;
    }

    function gapsSection() {
      let h = gapLine("Spin all motors together", "the vehicle tests one output at a time", "F-5", "DO_MOTOR_TEST with a motor count (param5)");
      h += gapLine("Servo functions, min / max / disarmed / fail values, reverse", "not in this firmware yet", "F-14", "OUTn_DIS / MIN / MAX / FAIL, OUT_REV and the servo codes (ADR-0048 AO4)");
      h += gapLine("Servo test slider", "no test command for a non-motor output", "F-15", "DO_SET_SERVO, or a servo mode of DO_MOTOR_TEST");
      h += gapLine("Dynamic idle (held by motor rpm)", "not in this firmware", "F-17", "bidirectional DShot rpm in the idle rule");
      if (meta && /cube/i.test(String(meta.board.name || meta.board.uid || ""))) h += gapLine("MAIN 1..8 (IO co-processor)", "not driven by this firmware", "F-16", "ADR-0048 AO8");
      if (!meta) h += gapLine("Output groups and pin names", "need the board's metadata from the vehicle", "F-3", "MAVLink FTP for actuators.json");
      return h;
    }

    // The vehicle class (js/vehicleclass.js). Pages that only make sense
    // for a multirotor say so for a plane instead of showing a quad's frame,
    // motor test or rate gains (Oxipilot ADR-0052: no plane setup pages yet).
    const VC = window.OxiVehicleClass;
    const plane = () => VC.isPlane(VC.get());
    function multirotorOnly(what) {
      return '<div class="classnote"><b>Multirotor page: not shown for a plane.</b> ' + what +
        " The vehicle reports itself as a plane (MAV_TYPE " + esc(String(frame ? frame.mav_type : "?")) + "). " +
        "Plane setup pages come with Oxipilot's plane stages (ADR-0052); until then use Parameters.</div>";
    }
    function motors() {
      if (plane()) return multirotorOnly("Its frame picture, motor order and spin directions and the motor test are for a multirotor's motors, not a plane's servos and motor.");
      if (!("OUT1_FUNC" in params)) {
        return metaBlock() + row("Outputs", NA("no OUTn_FUNC from the vehicle (firmware before ADR-0015, or parameters still loading)"));
      }
      if (frameErrors.length) {
        return row("Actuators", "frame table error in this OxiDeck build (" + frameErrors.join(", ") + "): motor setup disabled", "bad");
      }
      const byPos = {};
      for (const k of motorOutputs()) { const c = outCode(k); (byPos[c] = byPos[c] || []).push(k); }
      const pos = positions();
      let h = '<h3 class="acthead">Geometry</h3>' + geometry(byPos, pos);
      h += '<h3 class="acthead">Actuator outputs</h3>' + outputsSection(pos);
      h += '<h3 class="acthead">Actuator testing</h3>' + testingSection();
      h += '<h3 class="acthead">Not in this firmware yet</h3>' + gapsSection();
      h += metaBlock();
      h += cardBar("vh-motors");
      return h;
    }

    // ---------- Outputs (Motor check grown, owner's decision 2026-11-29) ----------
    // Every output the board drives, its function and its timer group.
    // The board's outputs come from the metadata when it is loaded, else
    // from SERVO_OUTPUT_RAW (an output the board does not drive reads 0).
    function boardOutputs() {
      if (meta) return meta.groups.flatMap((g) => g.channels.map((c) => c.output)).sort((a, b) => a - b);
      const mo = linked() && frame.motor_out ? frame.motor_out : [];
      let top = 0;
      // The frame carries outputs 1..8 (SERVO_OUTPUT_RAW without its extension fields).
      for (let k = 1; k <= mo.length; k++) if (mo[k - 1] > 0) top = k;
      if (top) return Array.from({ length: top }, (_, i) => i + 1);
      return motorOutputs();
    }
    const metaChannel = (k) => {
      if (!meta) return null;
      for (let gi = 0; gi < meta.groups.length; gi++) for (const c of meta.groups[gi].channels) if (c.output === k) return { group: gi + 1, ch: c };
      return null;
    };
    // OUT_TIMk values (Oxipilot parameters.md).
    const timName = (v) => (v === 0 ? "board file's protocol" : v === -5 ? "DShot150" : v === -4 ? "DShot300" : v === -3 ? "DShot600" : v === -1 ? "OneShot125" : v >= 50 ? "PWM " + v + " Hz" : "value " + v);
    // The vehicle's line, one token per group: D600, P400, O125, B328k, - (silent), ! after a refused one.
    function outtimInUse() {
      const m = /^OUT_TIM (.*)$/.exec(lines.outtim || "");
      if (!m) return [];
      return m[1].trim().split(/\s+/).map((t) => {
        const bad = t.endsWith("!"), x = t.replace(/!$/, "");
        const name = x === "-" ? "silent" : x[0] === "D" ? "DShot" + x.slice(1) : x[0] === "P" ? "PWM " + x.slice(1) + " Hz" : x[0] === "O" ? "OneShot" + x.slice(1) : x[0] === "B" ? "brushed " + x.slice(1) + "Hz" : x;
        return { name, bad };
      });
    }
    function funcText(k) {
      const raw = val("OUT" + k + "_FUNC");
      const mc = metaChannel(k);
      if (raw === -1) {
        if (mc && mc.ch.group === "servo") return { text: "Board default · servo", kind: "servo" };
        const d = defaultOut(k);
        return d > 0 ? { text: "Board default · motor " + d, kind: "motor" } : { text: "Board default · none", kind: "none" };
      }
      if (raw === 0) return { text: "None", kind: "none" };
      if (raw >= 1 && raw <= 12) return { text: "Motor " + raw, kind: "motor" };
      const named = meta && meta.functions.find(([c]) => c === raw);
      return { text: named ? named[1] : "function " + raw, kind: raw >= 33 ? "servo" : "other" };
    }
    function gapLine(k, text, gap, why) {
      return '<div class="otgap"><span>' + esc(k) + "</span><span>" + esc(text) + '</span><span class="chip gap" title="' + esc(why) + '">GAP ' + esc(gap) + "</span></div>";
    }

    // Motor idle (owner's request, as a hobby configurator's motors page):
    // MOT_IDLE as a percent of full command (0.055 = 5.5 %, 2..20 %),
    // staged and saved by its own card (the vehicle takes it disarmed), and
    // SPIN AT IDLE: one motor held at that level through the same motor
    // test, with every Motor check rule (acknowledgement, release stops,
    // never above the test limit, disabled while armed).
    const idlePct = () => { const v = Number(val("MOT_IDLE")); return Number.isFinite(v) ? Math.round(v * 1000) / 10 : null; };
    let idleOut = 0;          // the output SPIN AT IDLE runs (0: the first motor)
    // ---------- card edits: staged, written by the card's Save ----------
    // A card control only stages its value in `pending` (MIL-STD-1472H
    // 5.1.3.11.1.1 user pacing, 5.1.3.11.1.4 explicit completion action);
    // nothing goes to the vehicle on change. The card's Save checks every
    // staged value against its range first (5.1.3.11.1.5) and is disabled
    // while one is invalid; then it writes each (PARAM_SET), waits for the
    // vehicle's PARAM_VALUE answer and shows, per parameter, "confirmed",
    // "refused" or "no answer" (5.1.3.11.1.2). Revert drops the card's
    // staged values (5.1.3.11.1.9). A confirmed value is live on the
    // vehicle but not stored (`unsaved`, "*"): "Store and restart" stores.
    const unsaved = new Set();
    const liveReq = {};       // name -> { want, base, at }: written, answer awaited
    const results = {};       // name -> { s: "ok" | "refused" | "noanswer" | "error", t }
    const cardMsg = {};       // card id -> outcome of its last Save / Revert
    const busyCard = {};      // card id -> true while its Save runs
    let liveMsg = "";
    const LIVE_WAIT_MS = 2500;
    // Which parameters each card edits (its Save and Revert act on these).
    const CARD_PARAMS = {
      "vh-ports": (n) => /^SER\d_FUNC$/.test(n),
      "vh-rcproto": (n) => n === "RC_PROTO",
      "vh-modes": (n) => /^RC_(ARM|MODE|RTL|KILL)_CH$|^RC_MAP_|^RC_MODE\d$|^RC_(RTL|KILL)_(LO|HI)$/.test(n),
      "vh-rates": (n) => /^ACRO_/.test(n),
      "vh-tuning": (n) => TUNING_FIELDS.some(([f]) => f === n),
      "vh-motors": (n) => /^(FRAME_TYPE|MOT_REV|MOT_IDLE|OUT\d+_FUNC|OUT_TIM\d)$/.test(n),
      "vh-vtx": (n) => /^VTX_/.test(n),
      "vh-crash": (n) => n === "CRASH_AIR" || n === "CRASH_GND",
      "vh-launch": (n) => n === "AIRMODE" || n === "LAUNCH_CTL",
    };
    // Applied only at the next boot: Save also stores, and the vehicle restarts.
    // OUTn_FUNC and FRAME_TYPE apply at the next boot (ADR-0048 3.3 rule 2).
    const REBOOT_CARDS = { "vh-ports": true, "vh-rcproto": true, "vh-motors": true };
    // A card needs the restart only when a staged value applies at boot:
    // on Actuators the idle alone applies at once.
    const needsReboot = (id) => !!REBOOT_CARDS[id] && (id !== "vh-motors" || cardPending(id).some((n) => n !== "MOT_IDLE"));
    const updatesOf = (name) => { const p = plist.find((x) => x.name === name); return p ? p.updates || 0 : 0; };
    const same = CS.same;
    // Stages a value; one equal to the vehicle's is no change.
    function stage(name, v) {
      if (name in params && same(v, params[name])) delete pending[name];
      else pending[name] = v;
      delete results[name];
    }
    const cardPending = (id) => Object.keys(pending).filter((n) => CARD_PARAMS[id](n));
    const cardErrors = (id) => cardPending(id).map((n) => paramRangeError(n, Number(pending[n]))).filter(Boolean)
      .concat(id === "vh-modes" ? bandErrors() : []);
    // After a field's label: "changed" in words (not only colour,
    // 5.1.3.1.16), the reason a value cannot be saved, the vehicle's answer.
    // (markup shared with boardalign.js and osd.js: js/cardsave.js).
    const mark = (name) => CS.markHtml({
      unsaved: unsaved.has(name), changed: name in pending,
      error: name in pending ? paramRangeError(name, Number(pending[name])) : "",
      waiting: name in liveReq, result: results[name],
    });
    // Save / Revert and the pending count, once per editing card.
    const cardBar = (id) => CS.barHtml({
      id, n: cardPending(id).length, bad: cardErrors(id).length, busy: !!busyCard[id], linked: linked(),
      label: needsReboot(id) ? "Save and reboot" : "Save", msg: cardMsg[id],
      why: (id === "vh-motors" || id === "vh-crash" || id === "vh-launch") && linked() && frame.armed ? "Disarm first: the vehicle refuses these while armed" : "",
    });
    async function saveCard(id) {
      const names = cardPending(id);
      if (!names.length || busyCard[id] || cardErrors(id).length || !linked()) return false;
      if (id === "vh-motors") stopSpin();
      busyCard[id] = true;
      cardMsg[id] = "";
      key = ""; render();
      for (const name of names) {
        const v = Number(pending[name]);
        delete results[name];
        liveReq[name] = { want: v, base: updatesOf(name), at: Date.now() };
        const err = await window.OxiBridge.setParam(name, v);
        if (err) { delete liveReq[name]; results[name] = { s: "error", t: "not sent: " + err }; }
      }
      key = ""; render();
      // settleLive() files the answers (every new list, twice a second); a
      // dropped link empties liveReq.
      while (names.some((n) => n in liveReq)) await new Promise((r) => setTimeout(r, 100));
      busyCard[id] = false;
      const ok = names.filter((n) => results[n] && results[n].s === "ok").length;
      cardMsg[id] = ok + " of " + names.length + " confirmed by the vehicle";
      if (needsReboot(id)) {
        if (ok < names.length) cardMsg[id] += "; nothing stored, no restart";
        else {
          const err = await window.OxiBridge.saveParams();
          if (err) cardMsg[id] += "; not stored: " + err;
          else {
            cardMsg[id] = "saved; the vehicle restarts and applies them";
            unsaved.clear(); accelDone = false; accelBusy = false; gyroBusy = false;
          }
        }
      }
      key = ""; shownHtml["vh-rates"] = null; shownHtml["vh-tuning"] = null; render();
      return cardPending(id).length === 0;
    }
    function revertCard(id) {
      for (const n of cardPending(id)) delete pending[n];
      for (const n of Object.keys(results)) if (CARD_PARAMS[id](n)) delete results[n];
      cardMsg[id] = "reverted to the vehicle's values";
      key = ""; shownHtml["vh-rates"] = null; shownHtml["vh-tuning"] = null; render();
    }
    document.addEventListener("click", (e) => {
      const t = e.target;
      if (!t || !t.classList) return;
      if (!CARD_PARAMS[t.dataset.card]) return;   // boardalign.js and osd.js handle their own
      if (t.classList.contains("csave")) saveCard(t.dataset.card);
      if (t.classList.contains("crevert")) revertCard(t.dataset.card);
    });
    // Files the vehicle's answers to a Save; called with each new
    // parameter list and twice a second (for the ones never answered).
    // `params` always holds the vehicle's values; staged ones are in `pending`.
    function settleLive() {
      let changed = false;
      for (const [name, r] of Object.entries(liveReq)) {
        const p = plist.find((x) => x.name === name);
        if (p && (p.updates || 0) - r.base >= 1) {
          delete liveReq[name];
          changed = true;
          if (same(p.value, r.want)) { unsaved.add(name); results[name] = { s: "ok", t: "confirmed by the vehicle" }; }
          else results[name] = { s: "refused", t: "refused by the vehicle: it keeps " + fmt(p.value) };
          // The vehicle has answered: its value is shown again.
          if (name in pending && same(pending[name], r.want)) delete pending[name];
        } else if (Date.now() - r.at > LIVE_WAIT_MS) {
          delete liveReq[name];
          changed = true;
          results[name] = { s: "noanswer", t: "no answer from the vehicle; still pending" };
        }
      }
      return changed;
    }
    setInterval(() => { if (settleLive()) { key = ""; render(); } }, 500);
    const linked = () => !!frame && frame.source !== "none" && frame.link === "Connected";
    // The store row under every editing card: values the vehicle confirmed
    // are live there but not stored; storing restarts it.
    const liveSave = () => CS.storeHtml({ cls: "vsave", count: unsaved.size, enabled: unsaved.size > 0, msg: liveMsg });

    function assignMotor(k, pos) {
      const old = outCode(k);
      // Staged as an explicit position: the board default is never kept
      // implicit once the user has checked the motors.
      const set = (n, v) => stage("OUT" + n + "_FUNC", v);
      // A motor taken from another output: that one gets k's old motor.
      if (pos > 0) for (const j of motorOutputs()) if (j !== k && outCode(j) === pos) set(j, old);
      set(k, pos);
      key = "";
      render();
    }

    async function spinSend() {
      if (!spinning) return;
      if (!linked() || frame.armed) { motorMsg = linked() ? "Stopped: the vehicle armed" : "Stopped: no link to the vehicle"; stopSpin(); return; }
      const err = await window.OxiBridge.motorTest(spinning, spinPct != null ? spinPct : levelOf(spinning), 0.5);
      if (err) { motorMsg = err; stopSpin(); }
    }
    let spinPct = null;       // a fixed level for this run (Spin at idle), else the motor's slider
    function startSpin(k, pct) {
      if (!propsOff || spinning || !linked() || frame.armed) return;
      if (pct != null && !(pct > 0 && pct <= throttleCap)) return;   // never above the test limit
      spinPct = pct != null ? pct : null;
      spinning = k;
      lastSpun = k;
      motorMsg = "";
      spinSend();
      // Repeated while held: a lost link ends the test within 0.5 s.
      spinTimer = setInterval(spinSend, 250);
      shownHtml["vh-motors"] = null;
      shownHtml["vh-motors"] = null;
      render();
    }
    function stopSpin() {
      if (spinTimer) { clearInterval(spinTimer); spinTimer = null; }
      if (spinning) window.OxiBridge.motorTest(spinning, 0, 0.5);
      spinning = 0;
      spinPct = null;
      key = "";
      render();
    }
    document.addEventListener("pointerdown", (e) => {
      const b = e.target.closest && e.target.closest(".spinbtn");
      if (b && !b.disabled) { try { b.setPointerCapture(e.pointerId); } catch (x) { /* synthetic event */ } startSpin(Number(b.dataset.out), b.dataset.idle ? idlePct() : undefined); }
    });
    ["pointerup", "pointercancel"].forEach((ev) => document.addEventListener(ev, () => { if (spinning) stopSpin(); }));
    window.addEventListener("blur", () => { if (spinning) stopSpin(); });
    // Escape or Space stops a held motor too (one action to a safe state).
    window.addEventListener("keydown", (e) => {
      if (spinning && (e.key === "Escape" || e.key === " ")) { e.preventDefault(); stopSpin(); }
    });
    // A level slider is not redrawn while it is dragged.
    document.addEventListener("pointerdown", (e) => { if (e.target.classList && e.target.classList.contains("mlevel")) levelDrag = true; });
    document.addEventListener("pointerup", () => { if (levelDrag) { levelDrag = false; shownHtml["vh-motors"] = null; key = ""; render(); } });
    document.addEventListener("click", async (e) => {
      if (e.target && e.target.classList && e.target.classList.contains("accelcal")) {
        if (accelBusy || !linked() || frame.armed) return;
        accelBusy = true;
        accelDone = false;
        accelMsg = "";
        delete lines.accside;
        delete lines.acccal;
        render();
        const err = await window.OxiBridge.calibrateAccel();
        if (err) {
          accelBusy = false;
          accelMsg = "Not started: " + err;
          render();
          return;
        }
        // The vehicle ends it (done, failed, or its one-minute timeout
        // per side); stop waiting when the link is gone.
        const wait = setInterval(async () => {
          if (!lines.acccal && linked() && !frame.armed) return;
          clearInterval(wait);
          accelBusy = false;
          accelDone = /done/.test(lines.acccal || "");
          if (accelDone) {
            // The vehicle wrote the result itself: read it back and mark
            // it as not stored yet.
            ACC_PARAMS.forEach((k) => unsaved.add(k));
            await window.OxiBridge.requestParams();
          } else if (!lines.acccal) {
            accelMsg = "Stopped: " + (linked() ? "the vehicle armed" : "no link to the vehicle");
          }
          render();
        }, 200);
        return;
      }
      if (e.target && e.target.classList && e.target.classList.contains("gyrocal")) {
        if (gyroBusy || !linked() || frame.armed) return;
        gyroBusy = true;
        gyroMsg = "";
        delete lines.gyrocal;
        render();
        const err = await window.OxiBridge.calibrateGyro();
        if (err) {
          gyroBusy = false;
          gyroMsg = "Not started: " + err;
          render();
          return;
        }
        // The vehicle reports within about two seconds; give up after five.
        const t0 = Date.now();
        const wait = setInterval(() => {
          if (lines.gyrocal || Date.now() - t0 > 5000) {
            clearInterval(wait);
            gyroBusy = false;
            gyroMsg = lines.gyrocal ? "" : "No result from the vehicle";
            render();
          }
        }, 200);
        return;
      }
      if (e.target && e.target.classList && e.target.classList.contains("vsave")) {
        stopSpin();
        liveMsg = "saving...";
        key = ""; render();
        const err = await window.OxiBridge.saveParams();
        if (err) liveMsg = "not stored: " + err;
        else { unsaved.clear(); liveMsg = "stored; the vehicle restarts"; }
        key = "";
        render();
        return;
      }
      if (e.target && e.target.id === "m-meta-load") { const f = document.getElementById("m-meta-file"); if (f) f.click(); return; }
      if (e.target && e.target.id === "m-meta-ask") {
        metaMsg = "asking the vehicle...";
        key = ""; render();
        const err = await window.OxiBridge.requestComponentMetadata();
        metaMsg = err ? "COMPONENT_METADATA not answered: " + err : "the vehicle answered";
        await pollMeta();
        key = ""; render();
        return;
      }
      if (e.target && e.target.id === "m-stopall") {
        // 0 % to every motor output, whatever runs (a test that outlived its
        // button, another station's test).
        stopSpin();
        for (const k of motorOutputs()) window.OxiBridge.motorTest(k, 0, 0.5);
        motorMsg = "STOP ALL sent: 0 % to every output";
        key = ""; render();
        return;
      }
      const tab = e.target.closest && e.target.closest(".acttab");
      if (tab) { actTab = Number(tab.dataset.tab); key = ""; render(); return; }
      if (e.target && e.target.id === "act-ident") {
        const list = motorOutputs();
        if (!propsOff || !linked() || frame.armed || !list.length) return;
        ident = { list, i: 0 };
        identMsg = "";
        lastSpun = 0;
        key = ""; render();
        return;
      }
      if (e.target && (e.target.id === "act-ident-skip" || e.target.id === "act-ident-stop")) {
        if (!ident) return;
        if (e.target.id === "act-ident-stop" || ident.i + 1 >= ident.list.length) {
          identMsg = e.target.id === "act-ident-stop" ? "Identifying stopped; what was assigned stays staged." : "All outputs gone through; Save and reboot keeps the assignment.";
          ident = null;
        } else ident.i += 1;
        lastSpun = 0;
        key = ""; render();
        return;
      }
      const g = e.target.closest && e.target.closest(".mpos.pick");
      if (g && lastSpun) {
        assignMotor(lastSpun, Number(g.dataset.pos));
        if (ident && ident.list[ident.i] === lastSpun) {
          if (ident.i + 1 >= ident.list.length) { ident = null; identMsg = "All outputs assigned (staged): Save and reboot keeps them."; }
          else ident.i += 1;
          lastSpun = 0;
          key = ""; render();
        }
      }
    });
    document.addEventListener("input", (e) => {
      if (e.target.classList && e.target.classList.contains("mlevel")) {
        const k = Number(e.target.dataset.out);
        levels[k] = Number(e.target.value);
        const lbl = document.getElementById("m-lv-" + k);
        if (lbl) lbl.textContent = levels[k] + " %";
        return;
      }
      if (e.target.id === "m-thr") {
        throttlePct = Number(e.target.value);
        const lbl = document.getElementById("m-thr-v");
        if (lbl) lbl.textContent = throttlePct + " %";
      }
    });
    const devBox = document.getElementById("opt-dev");
    if (devBox) devBox.checked = OA.developer();
    document.addEventListener("change", async (e) => {
      const t = e.target;
      if (t.id === "opt-dev") { OA.setDeveloper(t.checked); key = ""; render(); return; }
      if (t.id === "m-props") {
        let on = t.checked;
        if (on && !propsConfirmed) {
          // Once per OxiDeck session, before the first spin: a dialog that
          // names the danger (MIL-STD-1472H 5.1.2.1.6, 5.16.4).
          t.checked = false;
          const ok = window.OxiDialog && await window.OxiDialog.confirm({
            title: "PROPELLERS OFF?",
            text: "The motor test spins a motor of the disarmed vehicle while you hold its button. A propeller on a spinning motor can cut you or throw the vehicle. Remove every propeller before you go on.",
            rows: [["Vehicle", linked() ? (frame.armed ? "ARMED: the test is refused" : "disarmed") : "no link", linked() && !frame.armed ? "" : "warn"],
              ["Test limit", "at most " + throttleCap + " % on every motor"]],
            confirm: "All propellers are off", danger: true,
          });
          if (!ok) { key = ""; render(); return; }
          propsConfirmed = true;
        }
        propsOff = on;
        if (!propsOff) { stopSpin(); lastSpun = 0; }
        key = ""; shownHtml["vh-motors"] = null; shownHtml["vh-motors"] = null; render();
      }
      if (t.classList && t.classList.contains("idlepct")) {
        const v = t.value.trim() === "" ? NaN : Number(t.value) / 100;
        stage("MOT_IDLE", Number.isFinite(v) ? Math.round(v * 10000) / 10000 : NaN);
        shownHtml["vh-motors"] = null; key = ""; render();
        return;
      }
      if (t.id === "idle-out") { idleOut = Number(t.value); shownHtml["vh-motors"] = null; key = ""; render(); return; }
      if (t.id === "m-cap") {
        throttleCap = Number(t.value);
        shownHtml["vh-motors"] = null;
        throttlePct = Math.min(throttlePct, throttleCap);
        key = ""; render();
      }
      if (t.id === "m-meta-file" && t.files && t.files.length) {
        const got = await OA.addFileList(t.files);
        metaMsg = got.map((g) => g.name + ": " + g.kind + " (CRC " + OA.hex(g.crc) + ")").join("; ");
        t.value = "";
        updateMeta(metaRef);
        key = ""; render();
      }
      if (t.id === "m-frame") { stage("FRAME_TYPE", Number(t.value)); key = ""; render(); }
      if (t.classList && t.classList.contains("mselect")) assignMotor(Number(t.dataset.out), Number(t.value));
      if (t.classList && t.classList.contains("mspin")) {
        const bit = 1 << Number(t.dataset.bit);
        const cur = val("MOT_REV") || 0;
        stage("MOT_REV", t.value === "1" ? cur | bit : cur & ~bit);
        key = ""; render();
        return;
      }
      if (t.classList && t.classList.contains("revbox")) {
        const bit = 1 << Number(t.dataset.bit);
        const cur = val("MOT_REV") || 0;
        stage("MOT_REV", t.checked ? cur | bit : cur & ~bit);
        key = "";
        render();
      }
    });

    const VTX_MW = [25, 100, 200, 400, 600, 800, 1000];
    // ---------- switches (Oxipilot ADR-0015, ADR-0017) ----------
    // PX4 / QGroundControl style: each function gets a channel, found by
    // moving the switch ("Detect"); the mode switch has six slots.
    const MODES = [[1, "Manual (rate)"], [2, "Stabilize"], [3, "AltHold"], [4, "PositionHold"], [5, "Mission"], [6, "Return"]];
    // A plane's slots offer its own modes (Oxipilot ADR-0052 section 4;
    // the numbers of the shared custom_mode contract, the back end's
    // VehicleClass::modes). A slot holding another number shows it as such.
    const PLANE_MODES = [[1, "Manual"], [2, "Stabilize"]];
    // Same bands as the vehicle: midpoints of the common six-position pulses.
    const SLOT_EDGES = [1230, 1360, 1490, 1620, 1750];
    const modePos = (us) => SLOT_EDGES.filter((e) => us >= e).length;
    const SWITCHES = [
      ["RC_ARM_CH", "Arm", "low to high arms (throttle at the bottom); low disarms on the ground"],
      ["RC_MODE_CH", "Flight mode", "six slots, below"],
      ["RC_RTL_CH", "Return", "in its band starts Return; out of it gives the mode switch back"],
      ["RC_KILL_CH", "Kill", "in its band stops the motors at once, also in the air"],
    ];
    const STICKS = [["RC_MAP_ROLL", "Roll"], ["RC_MAP_PITCH", "Pitch"], ["RC_MAP_THR", "Throttle"], ["RC_MAP_YAW", "Yaw"]];
    // Detect: remember the channels when the button is pressed; the first
    // channel that then moves by more than 300 us is the one.
    let detect = null;        // { name, base: [us...], until }
    let detectMsg = "";

    function detectStep() {
      if (!detect) return;
      if (Date.now() > detect.until) { detect = null; key = ""; return; }
      if (!linked() || frame.armed) {
        detect = null;
        detectMsg = linked() ? "Detect stopped: the vehicle armed." : "Detect stopped: no link to the vehicle.";
        key = "";
        return;
      }
      if (!(frame.rc_count > 0)) return;
      for (let i = 0; i < 16; i++) {
        const us = frame.rc_channels[i], was = detect.base[i];
        if (us !== 65535 && was !== 65535 && Math.abs(us - was) > 300) {
          stage(detect.name, i + 1);
          const fn = detect.name === "RC_KILL_CH" ? "KILL" : detect.name === "RC_RTL_CH" ? "RTL" : "";
          if (fn && ("RC_" + fn + "_LO") in params) {
            // The switch was just moved to the position that should act:
            // the band of the three common positions it is in.
            const [lo, hi] = us >= 1700 ? [1700, 2100] : us < 1300 ? [900, 1300] : [1300, 1700];
            stage("RC_" + fn + "_LO", lo);
            stage("RC_" + fn + "_HI", hi);
            detectMsg = "Channel " + (i + 1) + " found; band " + lo + " to " + hi + " µs proposed around the switch position (" + us + " µs). Check it below, then Save.";
          }
          detect = null;
          key = "";
          return;
        }
      }
    }

    function chanSelect(name, allowNone) {
      const cur = val(name);
      let o = allowNone ? '<option value="0"' + (cur === 0 ? " selected" : "") + ">Not used</option>" : "";
      for (let c = 1; c <= 16; c++) o += '<option value="' + c + '"' + (cur === c ? " selected" : "") + ">Channel " + c + "</option>";
      return '<select class="livesel" data-name="' + name + '">' + o + "</select>";
    }

    function switchRow(name, label, state) {
      const detecting = detect && detect.name === name;
      return '<div class="swrow"><b>' + label + mark(name) + "</b>" + chanSelect(name, name.startsWith("RC_MAP") ? false : true) +
        '<button class="spinbtn detect' + (detecting ? " on" : "") + '" data-name="' + name + '"' + (frame && frame.armed ? " disabled" : "") + ">" +
        (detecting ? "Move it now..." : "Detect") + "</button>" +
        "<span>" + state + "</span></div>";
    }

    // Kill and return switch bands (Oxipilot PR 129, DL357; owner's decision,
    // configurator-design.md 7). A function is on while LO <= pulse < HI;
    // HI 2100 also takes pulses at and above 2100. LO >= HI refuses arming.
    // The bar spans 900..2100 µs: the band shaded, its two ends dragged in
    // 25 µs steps (or typed), the live pulse as a cursor, the state in words.
    const BAND_MIN = 900, BAND_MAX = 2100, BAND_STEP = 25;
    const BANDS = [["KILL", "Kill", "stops the motors at once, also in the air"], ["RTL", "Return", "starts Return; out of it the mode switch decides"]];
    const bandPct = (us) => ((Math.max(BAND_MIN, Math.min(BAND_MAX, us)) - BAND_MIN) / (BAND_MAX - BAND_MIN)) * 100;
    const bandOn = (us, lo, hi) => us !== null && (lo <= us && (us < hi || (hi >= BAND_MAX && us >= BAND_MAX)));
    let bandDrag = null;      // { fn, end, lo, hi } while a band end is dragged
    function bandErrors() {
      const e = [];
      for (const [fn, label] of BANDS) {
        const lo = Number(val("RC_" + fn + "_LO")), hi = Number(val("RC_" + fn + "_HI"));
        if (("RC_" + fn + "_LO") in params && lo >= hi) e.push(label + " band: the low end must be below the high end (the vehicle refuses arming)");
      }
      return e;
    }
    function bandRow(fn, label, what, liveUs) {
      const loN = "RC_" + fn + "_LO", hiN = "RC_" + fn + "_HI", ch = Number(params["RC_" + fn + "_CH"]) || 0;
      const lo = Number(val(loN)), hi = Number(val(hiN));
      const us = ch > 0 ? liveUs(ch) : null;
      const on = bandOn(us, lo, hi);
      const state = ch === 0 ? '<span class="bstate">no channel: set one above</span>'
        : us === null ? '<span class="bstate">inactive · no signal (on RC loss both are inactive)</span>'
          : on ? '<span class="bstate on">&#9632; ACTIVE · ' + us + " µs</span>" : '<span class="bstate">&#9633; inactive · ' + us + " µs</span>";
      const ticks = [1000, 1300, 1500, 1700, 2000].map((u) => '<span class="btk' + (u === 1300 || u === 1700 ? " th" : "") + '" style="left:' + bandPct(u).toFixed(2) + '%"></span>').join("");
      const lbls = [900, 1000, 1500, 2000, 2100].map((u) => '<span class="blb" style="left:' + bandPct(u).toFixed(2) + '%">' + u + "</span>").join("");
      let h = '<div class="bandrow"><div class="bandhead"><b>' + label + " band" + mark(loN) + mark(hiN) + "</b><span>" + what + "</span>" + state + "</div>";
      h += '<div class="bandbar" data-fn="' + fn + '">' + ticks +
        '<span class="bband' + (on ? " on" : "") + '" style="left:' + bandPct(lo).toFixed(2) + "%;width:" + Math.max(0, bandPct(hi) - bandPct(lo)).toFixed(2) + '%"></span>' +
        (us !== null ? '<span class="bcur" style="left:' + bandPct(us).toFixed(2) + '%" title="Live pulse"></span>' : "") +
        '<button class="bh" data-fn="' + fn + '" data-end="lo" style="left:' + bandPct(lo).toFixed(2) + '%" aria-label="' + label + ' band low end, ' + lo + ' µs"' + (frame && frame.armed ? " disabled" : "") + "></button>" +
        '<button class="bh" data-fn="' + fn + '" data-end="hi" style="left:' + bandPct(hi).toFixed(2) + '%" aria-label="' + label + ' band high end, ' + hi + ' µs"' + (frame && frame.armed ? " disabled" : "") + "></button>" +
        "</div><div class=\"bandlbl\">" + lbls + "</div>";
      h += '<div class="bandnums"><label>From <input type="number" class="livenum" data-name="' + loN + '" min="900" max="2100" step="25" value="' + lo + '"> µs (on)</label>' +
        '<label>below <input type="number" class="livenum" data-name="' + hiN + '" min="900" max="2100" step="25" value="' + hi + '"> µs' + (hi >= BAND_MAX ? " (2100 takes every pulse above too)" : "") + "</label></div></div>";
      return h;
    }
    // Drag a band end: snapped to 25 µs, kept 25 µs inside the other end;
    // drawn on the spot and staged on release (the card is not redrawn
    // under the pointer). Arrow keys on a focused end move it by 25 µs.
    function bandFromX(bar, x) {
      const r = bar.getBoundingClientRect();
      const us = BAND_MIN + ((x - r.left) / r.width) * (BAND_MAX - BAND_MIN);
      return Math.round(us / BAND_STEP) * BAND_STEP;
    }
    function bandMove(d, us) {
      if (d.end === "lo") d.lo = Math.max(BAND_MIN, Math.min(d.hi - BAND_STEP, us));
      else d.hi = Math.min(BAND_MAX, Math.max(d.lo + BAND_STEP, us));
    }
    function bandDrawDrag(d) {
      const bar = document.querySelector('.bandbar[data-fn="' + d.fn + '"]');
      if (!bar) return;
      bar.querySelector('.bh[data-end="lo"]').style.left = bandPct(d.lo) + "%";
      bar.querySelector('.bh[data-end="hi"]').style.left = bandPct(d.hi) + "%";
      const b = bar.querySelector(".bband");
      b.style.left = bandPct(d.lo) + "%"; b.style.width = (bandPct(d.hi) - bandPct(d.lo)) + "%";
      const row = bar.closest(".bandrow");
      row.querySelector('input[data-name="RC_' + d.fn + '_LO"]').value = d.lo;
      row.querySelector('input[data-name="RC_' + d.fn + '_HI"]').value = d.hi;
    }
    function bandStage(d) {
      stage("RC_" + d.fn + "_LO", d.lo);
      stage("RC_" + d.fn + "_HI", d.hi);
    }
    document.addEventListener("pointerdown", (e) => {
      const h = e.target.closest && e.target.closest(".bh");
      if (!h || h.disabled) return;
      try { h.setPointerCapture(e.pointerId); } catch (x) { /* synthetic event */ }
      bandDrag = { fn: h.dataset.fn, end: h.dataset.end, lo: Number(val("RC_" + h.dataset.fn + "_LO")), hi: Number(val("RC_" + h.dataset.fn + "_HI")) };
      e.preventDefault();
    });
    document.addEventListener("pointermove", (e) => {
      if (!bandDrag) return;
      const bar = document.querySelector('.bandbar[data-fn="' + bandDrag.fn + '"]');
      if (!bar) return;
      bandMove(bandDrag, bandFromX(bar, e.clientX));
      bandDrawDrag(bandDrag);
    });
    document.addEventListener("pointerup", () => {
      if (!bandDrag) return;
      bandStage(bandDrag);
      bandDrag = null;
      shownHtml["vh-modes"] = null; key = ""; render();
    });
    document.addEventListener("keydown", (e) => {
      const h = e.target.classList && e.target.classList.contains("bh") ? e.target : null;
      if (!h || h.disabled || !["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown"].includes(e.key)) return;
      e.preventDefault();
      const d = { fn: h.dataset.fn, end: h.dataset.end, lo: Number(val("RC_" + h.dataset.fn + "_LO")), hi: Number(val("RC_" + h.dataset.fn + "_HI")) };
      const up = e.key === "ArrowRight" || e.key === "ArrowUp";
      bandMove(d, (d.end === "lo" ? d.lo : d.hi) + (up ? BAND_STEP : -BAND_STEP));
      bandStage(d);
      shownHtml["vh-modes"] = null; key = ""; render();
      const again = document.querySelector('.bh[data-fn="' + d.fn + '"][data-end="' + d.end + '"]');
      if (again) again.focus();
    });

    function modes() {
      if (!("RC_ARM_CH" in params)) return row("Switches", NA("no RC_ARM_CH from the vehicle (yet)"));
      const live = linked() && frame.rc_count > 0;
      const us = (ch) => (live && ch > 0 && frame.rc_channels[ch - 1] !== 65535 ? frame.rc_channels[ch - 1] : null);
      const hl = (v) => (v === null ? '<i class="na">no signal</i>' : v >= 1700 ? "<b>high</b> · " + v : v < 1300 ? "low · " + v : "middle · " + v);
      let h = "";
      const armCh = params.RC_ARM_CH;
      h += '<div class="mwarn"><b>Remove the propellers before using Detect.</b> Detect asks you to move switches while the receiver is live: flipping the arm switch' +
        (armCh > 0 ? " (now channel " + armCh + ")" : "") + " can arm the vehicle and start the motors. Detect is refused while the vehicle is armed.</div>";
      if (detectMsg) h += '<div class="mbad">' + esc(detectMsg) + "</div>";
      if (!linked()) h += '<div class="pnote">No link to the vehicle: Detect needs live channels.</div>';
      else if (!live) h += '<div class="pnote">The transmitter is not connected: Detect needs live channels.</div>';
      h += head("SWITCHES");
      const banded = (name) => (name === "RC_KILL_CH" || name === "RC_RTL_CH") && (name.replace("_CH", "_LO") in params);
      for (const [name, label] of SWITCHES) {
        if (!(name in params)) continue;
        let st = params[name] > 0 ? hl(us(params[name])) : "";
        if (banded(name) && params[name] > 0) {
          const fn = name === "RC_KILL_CH" ? "KILL" : "RTL", v = us(params[name]);
          st = v === null ? '<i class="na">no signal</i>' : (bandOn(v, Number(val("RC_" + fn + "_LO")), Number(val("RC_" + fn + "_HI"))) ? "<b>ACTIVE</b> · " : "inactive · ") + v;
        }
        h += switchRow(name, label, st);
      }
      if (BANDS.some(([fn]) => ("RC_" + fn + "_LO") in params)) {
        h += head("KILL AND RETURN BANDS");
        for (const [fn, label, what] of BANDS) if (("RC_" + fn + "_LO") in params) h += bandRow(fn, label, what, us);
        for (const e of bandErrors()) h += '<div class="mbad">' + esc(e) + ".</div>";
        h += '<div class="pnote">The function is on while the pulse is in the shaded band (from the low end, below the high end). Drag an end (25 µs steps), use the arrow keys on it, or type the value. Settable only while disarmed; the vehicle refuses arming while the low end is not below the high end.</div>';
      }
      h += head("FLIGHT MODE SLOTS");
      const modeUs = us(params.RC_MODE_CH);
      const pos = modeUs === null ? -1 : modePos(modeUs);
      for (let i = 1; i <= 6; i++) {
        const name = "RC_MODE" + i;
        const cur = val(name);
        let o = "";
        const list = plane() ? PLANE_MODES : MODES;
        if (cur != null && !list.some(([code]) => code === cur)) o += '<option value="' + cur + '" selected>' + esc(String(cur)) + " (not a mode of this vehicle)</option>";
        for (const [code, label] of list) o += '<option value="' + code + '"' + (cur === code ? " selected" : "") + ">" + label + "</option>";
        const lo = i === 1 ? "" : SLOT_EDGES[i - 2], hi = i === 6 ? "" : SLOT_EDGES[i - 1] - 1;
        h += '<div class="swrow slot' + (pos === i - 1 ? " live" : "") + '"><b>Slot ' + i + mark(name) + "</b>" +
          '<select class="livesel" data-name="' + name + '">' + o + "</select><span>" +
          (i === 1 ? "below " + SLOT_EDGES[0] : i === 6 ? "from " + SLOT_EDGES[4] : lo + " - " + hi) + " us</span><span>" +
          (pos === i - 1 ? "switch is here" : "") + "</span></div>";
      }
      h += head("STICKS");
      for (const [name, label] of STICKS) h += switchRow(name, label, hl(us(params[name])).replace(/<b>high<\/b>|low|middle/, "").replace(/^ · /, ""));
      const used = {};
      let clash = "";
      for (const [n] of SWITCHES.concat(STICKS)) {
        const c = params[n];
        if (c > 0 && used[c]) clash = used[c] + " and " + n + " both use channel " + c;
        if (c > 0) used[c] = n;
      }
      if (clash) h += '<div class="mbad">Arming is refused: ' + esc(clash) + ".</div>";
      h += cardBar("vh-modes") + liveSave();
      h += '<div class="pnote">Press <i>Detect</i> and move the switch or stick on the transmitter: its channel is found. A 3-position mode switch lands on slots 1, 4 and 6; the slot the switch is in is highlighted. ' +
        "A switch already high when the vehicle starts must be cycled before it arms. A found channel or a chosen slot is only staged: <i>Save</i> sends the changes, <i>Store and restart</i> keeps them across a restart.</div>";
      return h;
    }
    document.addEventListener("change", (e) => {
      const t = e.target;
      if (t.classList && t.classList.contains("livesel")) { stage(t.dataset.name, Number(t.value)); key = ""; render(); }
    });
    document.addEventListener("click", (e) => {
      const b = e.target.closest && e.target.closest(".detect");
      if (!b) return;
      if (detect && detect.name === b.dataset.name) detect = null;
      else if (frame && frame.armed) detectMsg = "Detect is refused while the vehicle is armed: disarm first.";
      else if (linked() && frame.rc_count > 0) {
        detectMsg = "";
        detect = { name: b.dataset.name, base: frame.rc_channels.slice(), until: Date.now() + 15000 };
      }
      key = "";
      render();
    });

    // ---------- rates and expo (Manual mode) ----------
    // The vehicle's curve (Oxipilot core `expo`): rate = max * ((1 - e) x + e x^3).
    const expoCurve = (x, e) => (1 - e) * x + e * x * x * x;
    function curveSvg(maxRate, e, live) {
      let d = "";
      for (let i = 0; i <= 40; i++) {
        const x = -1 + i / 20, y = expoCurve(x, e);
        d += (i ? "L" : "M") + (60 + x * 55).toFixed(1) + " " + (60 - y * 55).toFixed(1);
      }
      let dot = "";
      if (live !== null && Number.isFinite(live)) {
        const y = expoCurve(live, e);
        dot = '<circle cx="' + (60 + live * 55).toFixed(1) + '" cy="' + (60 - y * 55).toFixed(1) + '" r="3.5" class="cdot"/>';
      }
      return '<svg class="rcurve" viewBox="0 0 120 120"><line x1="5" y1="60" x2="115" y2="60" class="cax"/><line x1="60" y1="5" x2="60" y2="115" class="cax"/>' +
        '<path d="' + d + '" class="cline"/>' + dot + '<text x="62" y="12">' + Math.round(maxRate) + " deg/s</text></svg>";
    }
    function numField(name, label, step) {
      const v = val(name);
      return '<label class="rnum' + (name in pending ? " changed" : "") + '"><span>' + label + mark(name) + '</span><input type="number" class="livenum" data-name="' + name +
        '" step="' + step + '" value="' + (Number.isFinite(v) ? v : "") + '"></label>';
    }
    // Six-side accelerometer calibration, as PX4/QGC, ArduPilot and INAV
    // do it. The vehicle decides which side it is resting on and reports
    // each one ("accel cal 3/6: nose up done [x-x--x]", flags in the
    // order of ACC_SIDES); the result lands in ACC_OFF_* / ACC_SCALE_*.
    const ACC_SIDES = [
      ["Level", "upright, as it flies", 0, false],
      ["Upside down", "on its back", 180, false],
      ["Nose up", "tail on the table", -90, true],
      ["Nose down", "nose on the table", 90, true],
      ["Left side down", "resting on its left side", -90, false],
      ["Right side down", "resting on its right side", 90, false],
    ];
    const ACC_PARAMS = ["ACC_OFF_X", "ACC_OFF_Y", "ACC_OFF_Z", "ACC_SCALE_X", "ACC_SCALE_Y", "ACC_SCALE_Z"];
    // The vehicle seen from the side (nose marked) or from behind, turned
    // to the pose; the line is the table.
    function sideSvg(deg, fromSide) {
      const body = fromSide
        ? '<rect class="body" x="16" y="17" width="26" height="8" rx="3"/><path class="nose" d="M42 14 L51 21 L42 28 Z"/>'
        : '<rect class="body" x="12" y="18" width="40" height="6" rx="3"/><rect class="body" x="27" y="11" width="10" height="7" rx="2"/>';
      return '<svg viewBox="0 0 64 44"><g transform="rotate(' + deg + ' 32 21)">' + body + '</g><line class="gnd" x1="4" y1="42" x2="60" y2="42"/></svg>';
    }
    function accel() {
      if (!("ACC_OFF_X" in params)) return row("Accelerometer", NA("no ACC_OFF_X from the vehicle (yet)"));
      const live = linked();
      const m = /\[([x-]{6})\]/.exec(lines.accside || "");
      const flags = accelBusy && m ? m[1] : accelDone ? "xxxxxx" : "------";
      const n = flags.split("x").length - 1;
      let h = '<div class="pnote">Hold the vehicle still on each of its six sides, in any order, about two seconds each; a table edge or a wall helps. ' +
        "It need not be exact (within about 20 degrees). The vehicle notices each side by itself and ticks it off; it gives up after a minute without a new side. Remove the propellers and the battery; USB power is enough.</div>";
      h += '<div class="sides">';
      ACC_SIDES.forEach(([name, how, deg, fromSide], i) => {
        const ok = flags[i] === "x";
        h += '<div class="side' + (ok ? " done" : "") + '">' + sideSvg(deg, fromSide) + "<b>" + name + "</b><span>" + (ok ? "measured" : how) + "</span></div>";
      });
      h += "</div>";
      const blocked = !live ? "no link to the vehicle" : frame.armed ? "disarm first" : "";
      const state = blocked || accelMsg || (accelBusy ? n + " of 6 sides measured: turn it to the next side" : lines.acccal ? "Vehicle: " + lines.acccal : "");
      h += '<div class="porthead"><button class="btn primary accelcal"' + (blocked || accelBusy ? " disabled" : "") + ">" +
        (accelBusy ? "Calibrating..." : "Start calibration") + "</button><span>" + esc(state) + "</span></div>";
      const f3 = (a, b, c) => [a, b, c].map((k) => (params[k] === undefined ? "?" : Number(params[k]).toFixed(3))).join(", ");
      h += row("Offsets x, y, z (m/s^2)", esc(f3("ACC_OFF_X", "ACC_OFF_Y", "ACC_OFF_Z")));
      h += row("Scales x, y, z", esc(f3("ACC_SCALE_X", "ACC_SCALE_Y", "ACC_SCALE_Z")));
      if (ACC_PARAMS.every((k) => k.startsWith("ACC_OFF") ? params[k] === 0 : params[k] === 1)) {
        h += '<div class="pnote">Not calibrated yet (offsets 0, scales 1): the vehicle flies on the raw sensor and the estimator absorbs small offsets by itself.</div>';
      }
      if (accelDone) h += '<div class="pnote">The new values are in effect now. <b>Store and restart</b> keeps them across a restart.</div>' + liveSave();
      return h;
    }
    // Gyro calibration: the vehicle measures the gyro bias by itself at
    // every start and tracks it in flight; the button repeats that
    // measurement (disarmed, still, about two seconds). Nothing is stored.
    function gyro() {
      const live = linked();
      const dps = (i) => (live && frame.rate_rps ? (frame.rate_rps[i] * 180 / Math.PI) : null);
      const names = ["Roll", "Pitch", "Yaw"];
      let h = '<div class="pnote">The vehicle measures the gyro offset by itself every time it starts and keeps tracking it, so this is not a setup step. ' +
        "Use it when the rates below do not read zero with the vehicle at rest (it was moved while starting, or it warmed up). " +
        "Put the vehicle down, do not touch it, press the button: it averages the gyro for two seconds and refuses the result if the vehicle moved. Nothing is stored; the next start measures again.</div>";
      h += '<div class="rcbars">';
      for (let i = 0; i < 3; i++) {
        const d = dps(i);
        // Bar: +-5 deg/s full scale around the centre.
        const pct = d === null ? 50 : Math.max(0, Math.min(100, 50 + d * 10));
        const lo = Math.min(50, pct), w = Math.abs(pct - 50);
        h += '<div class="rcbar"><span class="rcn">' + names[i] + ' rate</span><span class="rct"><i style="margin-left:' + lo.toFixed(1) + "%;width:" +
          Math.max(1, w).toFixed(1) + '%"></i></span><b>' + (d === null ? "-" : d.toFixed(2) + " deg/s") + "</b></div>";
      }
      h += "</div>";
      const blocked = !live ? "no link to the vehicle" : frame.armed ? "disarm first" : "";
      h += '<div class="porthead"><button class="btn primary gyrocal"' + (blocked || gyroBusy ? " disabled" : "") + ">" +
        (gyroBusy ? "Calibrating, keep it still..." : "Calibrate gyro") + "</button>" +
        "<span>" + esc(blocked || gyroMsg || (lines.gyrocal ? "Vehicle: " + lines.gyrocal : "")) + "</span></div>";
      return h;
    }
    // Tuning: the rate loop's gains, the two gyro filter cut-offs and the
    // hover thrust, shown as "parameters to look at if the base values do
    // not hold" (the vehicle flies the autopilot's base values as they are).
    // Organised like the autopilot's tuning page: symptom, parameter,
    // direction. Nothing here knows a vehicle: the hints are generic.
    const TUNING_FIELDS = [
      ["RATE_RP_P", "Roll/pitch rate P", 0.01],
      ["RATE_RP_I", "Roll/pitch rate I", 0.01],
      ["RATE_RP_D", "Roll/pitch rate D", 0.0005],
      ["RATE_Y_P", "Yaw rate P", 0.01],
      ["RATE_Y_I", "Yaw rate I", 0.01],
      ["GYRO_LPF_HZ", "Gyro cut-off, Hz", 5],
      ["GYRO_DLPF_HZ", "D-term cut-off, Hz", 5],
      ["THR_HOVER", "Hover thrust", 0.01],
    ];
    const TUNING_HINTS = [
      ["Fast wobble or buzz on roll/pitch, motors hot", "RATE_RP_P, RATE_RP_D", "lower, in steps of about 20 %"],
      ["The same, and the log shows the noise passing the filters", "GYRO_LPF_HZ, GYRO_DLPF_HZ", "a small, stiff frame wants higher cut-offs (less lag), a large or flexible one lower"],
      ["Slow, mushy response, overshoot after a stick release", "RATE_RP_P, RATE_RP_I", "higher, in steps of about 20 %"],
      ["Leans after lift-off and slides", "RATE_RP_I", "higher (balance the battery first)"],
      ["Turns slowly in yaw, heading drifts", "RATE_Y_I, RATE_Y_P", "higher"],
      ["Yaw oscillates", "RATE_Y_P", "lower"],
      ["Height hold or a commanded take-off sits on the ground, then jumps", "THR_HOVER", "set it near the motor command that hovers, or fly a first Stabilize hover"],
      ["Height hold climbs hard after take-off", "THR_HOVER", "lower"],
    ];
    // PX4's default hover thrust. Still at it after a flight means nothing
    // was learned yet (the vehicle writes the learned value at disarm).
    const HOVER_DEFAULT = 0.5;
    const hoverUnlearned = () => typeof params.THR_HOVER === "number" && Math.abs(params.THR_HOVER - HOVER_DEFAULT) < 1e-4;
    function tuning() {
      if (plane()) return multirotorOnly("The rate-loop gains, filters and hover thrust here are a multirotor's; a plane's are the FW_* parameters.");
      const have = TUNING_FIELDS.filter(([n]) => n in params);
      if (!have.length) return row("Tuning", NA("no rate-loop parameters from the vehicle (firmware before ADR-0030, or parameters still loading)"));
      let h = '<div class="pnote">The vehicle flies the autopilot\'s base values as they are. These are the parameters to look at <b>if the base values do not hold</b>; ' +
        "change one at a time, a step of about 20 %, and fly again.</div>";
      h += '<div class="rates"><div class="rcol"><b>Rate loop</b>';
      for (const [n, label, step] of have.slice(0, 5)) h += numField(n, label, step);
      h += '</div><div class="rcol"><b>Filters and hover</b>';
      for (const [n, label, step] of have.slice(5)) h += numField(n, label, step);
      h += "</div></div>";
      if ("THR_HOVER" in params) {
        h += '<div class="pnote">Hover thrust is the motor command that holds the vehicle in a hover. The vehicle learns it in flight and writes it at disarm; ' +
          (hoverUnlearned() ? "it is still at the base value (<b>" + HOVER_DEFAULT + "</b>), so nothing has been learned yet." : "now <b>" + fmt(params.THR_HOVER) + "</b>, not the base value, so it was set or learned.") + "</div>";
      }
      h += cardBar("vh-tuning") + liveSave();
      h += '<table class="thints"><thead><tr><th>Symptom</th><th>Parameter</th><th>Direction</th></tr></thead><tbody>';
      for (const [sym, par, dir] of TUNING_HINTS) h += "<tr><td>" + esc(sym) + "</td><td>" + esc(par) + "</td><td>" + esc(dir) + "</td></tr>";
      h += "</tbody></table>";
      h += '<div class="pnote">Nothing is sent until <i>Save</i>. The rate gains act once saved; the filter cut-offs take effect at the next start and are refused while armed. <i>Store and restart</i> keeps a change across a restart. ' +
        "The autopilot's tuning page lists typical values for several vehicle classes.</div>";
      return h;
    }
    function rates() {
      if (plane()) return multirotorOnly("These are a multirotor's stick rates (ACRO_RATE / ACRO_EXPO).");
      if (!("ACRO_RATE" in params)) return row("Rates", NA("no ACRO_RATE from the vehicle (yet)"));
      const live = linked() && frame.rc_count > 0;
      const stick = (n) => {
        const ch = params[n];
        const us = live && ch > 0 ? frame.rc_channels[ch - 1] : 65535;
        return us === 65535 ? null : Math.max(-1, Math.min(1, (us - 1500) / 500));
      };
      let h = '<div class="rates">';
      h += '<div class="rcol"><b>Roll and pitch</b>' + curveSvg(val("ACRO_RATE"), val("ACRO_EXPO") || 0, stick("RC_MAP_ROLL")) +
        numField("ACRO_RATE", "Rate at full stick, deg/s", 10) + numField("ACRO_EXPO", "Expo, 0..1", 0.05) + "</div>";
      if ("ACRO_YAW_RATE" in params) {
        h += '<div class="rcol"><b>Yaw</b>' + curveSvg(val("ACRO_YAW_RATE"), val("ACRO_EXPO_Y") || 0, stick("RC_MAP_YAW")) +
          numField("ACRO_YAW_RATE", "Rate at full stick, deg/s", 10) + numField("ACRO_EXPO_Y", "Expo, 0..1", 0.05) + "</div>";
      }
      h += "</div>";
      h += cardBar("vh-rates") + liveSave();
      h += '<div class="pnote">Manual mode turns the sticks into rotation rates: the curve shows the rate for each stick position (the dot is the stick now; a changed value is drawn before it is saved). ' +
        "Expo softens the centre for fine control and keeps the full rate at the end of the stick. Stabilize is set by STAB_TILT_MAX and STAB_YAW_RATE.</div>";
      return h;
    }
    document.addEventListener("change", (e) => {
      const t = e.target;
      if (t.classList && t.classList.contains("livenum")) {
        // An empty or invalid field is staged too: Save stays blocked and the reason is shown.
        const v = t.value.trim() === "" ? NaN : Number(t.value);
        stage(t.dataset.name, v); key = ""; shownHtml["vh-rates"] = null; shownHtml["vh-tuning"] = null; render();
      }
    });

    // ---------- video transmitter (ADR-0017) ----------
    // The vehicle reports what the transmitter says:
    //   "vtx sa2.1 A1 5865MHz 25mW L1/4 [pit] q N bad B"
    //   "vtx levels 25 100 400 800 mW"
    // The VTX table (bands, frequencies, power labels) lives here, in the
    // ground station: the standard five bands, or a Betaflight VTX table
    // file (the community publishes one for nearly every transmitter).
    const STANDARD_TABLE = {
      name: "Standard 5.8 GHz (A B E F R)",
      bands: [
        { name: "Boscam A", letter: "A", factory: true, freqs: [5865, 5845, 5825, 5805, 5785, 5765, 5745, 5725] },
        { name: "Boscam B", letter: "B", factory: true, freqs: [5733, 5752, 5771, 5790, 5809, 5828, 5847, 5866] },
        { name: "Boscam E", letter: "E", factory: true, freqs: [5705, 5685, 5665, 5645, 5885, 5905, 5925, 5945] },
        { name: "Fatshark", letter: "F", factory: true, freqs: [5740, 5760, 5780, 5800, 5820, 5840, 5860, 5880] },
        { name: "Raceband", letter: "R", factory: true, freqs: [5658, 5695, 5732, 5769, 5806, 5843, 5880, 5917] },
      ],
      labels: [],
    };
    const STD_LETTERS = "ABEFR";
    let vtxTable = STANDARD_TABLE;
    let vtxMsg = "";
    try {
      const t = JSON.parse(localStorage.getItem("oxideck.vtx.table") || "null");
      if (t && Array.isArray(t.bands) && t.bands.length) vtxTable = t;
    } catch (e) { /* storage off or damaged: the standard table */ }

    // A Betaflight VTX table file ({ vtx_table: { bands_list, powerlevels_list } }).
    function importVtxTable(text, fileName) {
      const j = JSON.parse(text);
      const src = j.vtx_table || j;
      const bands = (src.bands_list || []).map((b) => ({
        name: String(b.name || b.letter || "?").slice(0, 16),
        letter: String(b.letter || "?").slice(0, 1),
        factory: !!b.is_factory_band,
        freqs: (b.frequencies || []).slice(0, 8).map((f) => Number(f) || 0),
      })).filter((b) => b.freqs.some((f) => f > 0));
      if (!bands.length) throw new Error("no bands in this file");
      const labels = (src.powerlevels_list || []).map((p) => String(p.label || p.value).trim());
      return { name: String(j.description || fileName || "Imported table").slice(0, 60), bands, labels };
    }

    // What the standard table index of a band is, when it is one of the
    // five the vehicle can select by channel number.
    function stdBand(b) {
      const i = STD_LETTERS.indexOf(b.letter);
      return b.factory && i >= 0 && b.freqs.join() === STANDARD_TABLE.bands[i].freqs.join() ? i + 1 : 0;
    }

    function vtx() {
      if (!("VTX_POWER" in params)) return row("VTX", NA("no VTX_POWER from the vehicle (yet)"));
      const line = lines.vtx || "";
      const m = /^vtx (sa[\d.]+|tramp) (?:([A-Z]\d) )?(\d+)MHz (\S+)mW L(\S+)\/(\d+)( pit)?/.exec(line);
      const lv = /^vtx levels ((?:\d+ )+)mW/.exec(lines.vtxlv || "");
      const levels = lv ? lv[1].trim().split(" ").map(Number) : [];
      let h = head("TRANSMITTER");
      if (m) {
        h += row("Protocol", m[1] === "tramp" ? "IRC Tramp" : "SmartAudio " + m[1].slice(2), "good");
        h += row("Channel now", (m[2] ? m[2] + " · " : "") + m[3] + " MHz");
        h += row("Power now", m[7] ? "pit mode" : m[4] + " mW (level " + m[5] + " of " + m[6] + ")");
      } else if (/no answer|no SmartAudio answer/.test(line)) {
        h += row("Transmitter", "no answer (not powered, wrong protocol, or not on the VTX port)", "warn");
        h += '<div class="pnote">An analog VTX is usually powered from the battery, not from USB. Its port is chosen in the Ports section (role: VTX), its protocol below.</div>';
      } else {
        h += row("Transmitter", NA("waiting for the vehicle's vtx line"));
      }
      const star = mark;
      h += head("SETTINGS");
      h += '<div class="ports">';
      if ("VTX_PROTO" in params) {
        const p = val("VTX_PROTO");
        h += '<div class="prow"><span>Protocol' + star("VTX_PROTO") + '</span><select class="livesel" data-name="VTX_PROTO">' +
          [[0, "Board default"], [1, "SmartAudio"], [2, "IRC Tramp"]].map(([v, l]) => '<option value="' + v + '"' + (p === v ? " selected" : "") + ">" + l + "</option>").join("") +
          "</select></div>";
      }
      if ("VTX_BAND" in params) {
        // The selection as band and channel of the table in use.
        const freq = val("VTX_FREQ") > 0 ? val("VTX_FREQ")
          : val("VTX_BAND") > 0 ? (STANDARD_TABLE.bands[val("VTX_BAND") - 1] || { freqs: [] }).freqs[val("VTX_CHANNEL") - 1] || 0 : 0;
        let bi = -1, ci = -1;
        vtxTable.bands.forEach((b, i) => { const c = b.freqs.indexOf(freq); if (freq > 0 && bi < 0 && c >= 0) { bi = i; ci = c; } });
        if (vtxSel.band >= 0 && vtxSel.band < vtxTable.bands.length && freq === 0) bi = vtxSel.band;
        let bo = '<option value="-1"' + (freq === 0 && bi < 0 ? " selected" : "") + ">Leave as it is</option>";
        vtxTable.bands.forEach((b, i) => { bo += '<option value="' + i + '"' + (bi === i ? " selected" : "") + ">" + esc(b.letter + " · " + b.name) + "</option>"; });
        if (freq > 0 && bi < 0) bo += '<option value="-2" selected>' + freq + " MHz (not in this table)</option>";
        h += '<div class="prow"><span>Band' + star("VTX_BAND") + star("VTX_FREQ") + '</span><select id="vtx-band">' + bo + "</select></div>";
        let co = bi >= 0 && ci < 0 ? '<option value="-1" selected>Choose...</option>' : "";
        if (bi >= 0) vtxTable.bands[bi].freqs.forEach((f, c) => { if (f > 0) co += '<option value="' + c + '"' + (ci === c ? " selected" : "") + ">" + (c + 1) + " · " + f + " MHz</option>"; });
        h += '<div class="prow"><span>Channel' + star("VTX_CHANNEL") + '</span><select id="vtx-chan"' + (bi < 0 ? " disabled" : "") + ">" + co + "</select></div>";
      }
      if ("VTX_LEVEL" in params) {
        const cur = val("VTX_LEVEL");
        const n = levels.length || vtxTable.labels.length;
        let po = '<option value="0"' + (cur === 0 ? " selected" : "") + ">By power: at most " + val("VTX_POWER") + " mW</option>";
        for (let i = 1; i <= Math.max(n, cur); i++) {
          const mw = levels[i - 1], label = vtxTable.labels[i - 1];
          po += '<option value="' + i + '"' + (cur === i ? " selected" : "") + ">Level " + i +
            (mw ? " · " + mw + " mW" : "") + (label && String(mw) !== label ? " (" + esc(label) + ")" : "") + "</option>";
        }
        h += '<div class="prow"><span>Power when armed' + star("VTX_LEVEL") + '</span><select class="livesel" data-name="VTX_LEVEL">' + po + "</select></div>";
      }
      // The transmitter's own levels when it reported them ("vtx levels"),
      // else the common list: a fixed list offers powers this VTX lacks.
      const cur = val("VTX_POWER");
      const choices = levels.length ? levels : VTX_MW;
      let opts = "";
      for (const mw of choices.includes(cur) ? choices : [cur].concat(choices).sort((a, b) => a - b)) {
        opts += '<option value="' + mw + '"' + (cur === mw ? " selected" : "") + ">" + mw + " mW</option>";
      }
      h += '<div class="prow"><span>Power limit (by power)' + star("VTX_POWER") + '</span><select class="livesel" data-name="VTX_POWER"' +
        (val("VTX_LEVEL") > 0 ? " disabled" : "") + ">" + opts + "</select></div>";
      h += '<div class="prow"><span>Lowest power while disarmed' + star("VTX_LOW_DISARM") +
        '</span><label class="mrev"><input type="checkbox" class="livebox" data-name="VTX_LOW_DISARM"' + (val("VTX_LOW_DISARM") ? " checked" : "") + "> on</label></div>";
      if ("VTX_PIT" in params) {
        h += '<div class="prow"><span>Pit mode while disarmed' + star("VTX_PIT") +
          '</span><label class="mrev"><input type="checkbox" class="livebox" data-name="VTX_PIT"' + (val("VTX_PIT") ? " checked" : "") + "> on</label></div>";
      }
      h += "</div>";
      h += cardBar("vh-vtx") + liveSave();
      h += head("VTX TABLE");
      h += row("In use", vtxTable.name + " · " + vtxTable.bands.length + " bands" + (vtxTable.labels.length ? " · " + vtxTable.labels.length + " power labels" : ""));
      h += '<div class="porthead"><button class="btn" id="vtx-import">Import a Betaflight VTX table...</button>' +
        '<button class="btn" id="vtx-std"' + (vtxTable === STANDARD_TABLE ? " disabled" : "") + ">Use the standard table</button> <span>" + esc(vtxMsg) + '</span><input type="file" id="vtx-file" accept=".json,application/json" hidden></div>';
      h += '<div class="pnote">Nothing is sent until <i>Save</i>; the vehicle applies saved values at once. <i>Store and restart</i> keeps them (a protocol change needs that restart). ' +
        "The power levels are the ones the transmitter reports; SmartAudio 1 and 2 have the four classic levels. Pit mode works on SmartAudio 2.1 and Tramp; elsewhere the lowest power is used. " +
        "A band of the standard table is selected by its channel number (works on transmitters with locked frequencies); any other band by frequency, which some transmitters allow only when unlocked. " +
        "25 mW is the 5.8 GHz limit without a licence in Turkey and the EU; check that the frequency is allowed where you fly.</div>";
      return h;
    }
    const vtxSel = { band: -1 };
    function setVtxChannel(bi, ci) {
      const b = vtxTable.bands[bi];
      const std = stdBand(b);
      if (std) {
        stage("VTX_FREQ", 0); stage("VTX_BAND", std); stage("VTX_CHANNEL", ci + 1);
      } else {
        stage("VTX_BAND", 0); stage("VTX_FREQ", b.freqs[ci]);
      }
    }
    document.addEventListener("change", async (e) => {
      const t = e.target;
      if (t.id === "vtx-band") {
        const v = Number(t.value);
        vtxSel.band = v;
        if (v === -1) { stage("VTX_BAND", 0); stage("VTX_FREQ", 0); }
        else if (v >= 0) {
          // Keep the channel number when the new band has it.
          const c = Math.max(0, (val("VTX_CHANNEL") || 1) - 1);
          if (vtxTable.bands[v].freqs[c] > 0) setVtxChannel(v, c);
        }
        key = ""; render();
      }
      if (t.id === "vtx-chan" && Number(t.value) >= 0) {
        const bsel = document.getElementById("vtx-band");
        setVtxChannel(Number(bsel.value), Number(t.value));
        key = ""; render();
      }
      if (t.classList && t.classList.contains("livebox")) { stage(t.dataset.name, t.checked ? 1 : 0); key = ""; render(); }
      // Safety choices; the two that let the motors spin at zero throttle
      // ask first (MIL-STD-1472H 5.7.19.3.1).
      if (t.classList && (t.classList.contains("liveradio") || t.classList.contains("liveswitch"))) {
        const name = t.dataset.name;
        const v = t.classList.contains("liveswitch") ? (t.checked ? 1 : 0) : Number(t.value);
        const risky = (name === "LAUNCH_CTL" && v === 1) || (name === "AIRMODE" && v === 2);
        if (risky && Number(params[name]) !== v && window.OxiDialog) {
          const ok = await window.OxiDialog.confirm({
            title: name === "LAUNCH_CTL" ? "LAUNCH CONTROL ON?" : "AIRMODE 2?",
            text: name === "LAUNCH_CTL"
              ? "With launch control on, a stick move on the ground can spin the motors up at zero throttle. Keep clear of the propellers whenever the vehicle is armed."
              : "Airmode 2 gives full authority at zero throttle on every axis: a large yaw demand raises the thrust, and with launch control on the motors can spin up on the ground.",
            rows: [[name, fmt(params[name]) + " -> " + v], ["Vehicle", linked() ? (frame.armed ? "ARMED: Save is refused until disarmed" : "disarmed") : "no link", linked() && !frame.armed ? "" : "warn"]],
            confirm: name === "LAUNCH_CTL" ? "Turn it on" : "Set airmode 2", danger: true,
          });
          if (!ok) { shownHtml[name === "LAUNCH_CTL" || name === "AIRMODE" ? "vh-launch" : "vh-crash"] = null; key = ""; render(); return; }
        }
        stage(name, v);
        key = ""; render();
        return;
      }
      if (t.id === "vtx-file" && t.files && t.files[0]) {
        const file = t.files[0];
        const rd = new FileReader();
        rd.onload = () => {
          try {
            vtxTable = importVtxTable(String(rd.result), file.name);
            try { localStorage.setItem("oxideck.vtx.table", JSON.stringify(vtxTable)); } catch (x) { /* optional */ }
            vtxMsg = "imported";
          } catch (err) { vtxMsg = "not a VTX table: " + err.message; }
          key = ""; shownHtml["vh-vtx"] = null; render();
        };
        rd.readAsText(file);
      }
    });
    document.addEventListener("click", (e) => {
      if (e.target.id === "vtx-import") document.getElementById("vtx-file").click();
      if (e.target.id === "vtx-std") {
        vtxTable = STANDARD_TABLE; vtxMsg = "";
        try { localStorage.removeItem("oxideck.vtx.table"); } catch (x) { /* optional */ }
        key = ""; render();
      }
    });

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
      return '<div class="ports"><div class="prow"><span>Protocol' + mark("RC_PROTO") +
        '</span><select class="portsel" data-name="RC_PROTO">' + opts + "</select></div></div>" + cardBar("vh-rcproto") +
        '<div class="pnote">Which port the receiver is on is chosen in the Ports section. Only protocols that port can carry are listed (SBUS needs an inverted input). Applies after the vehicle restarts.</div>';
    }

    document.addEventListener("change", (e) => {
      const s = e.target;
      if (!s.classList || !s.classList.contains("portsel")) return;
      stage(s.dataset.name, Number(s.value));
      key = "";
      render();
    });

    // A channel's name: the function the vehicle maps to it (RC_MAP_*,
    // RC_*_CH), else its AUX number (CRSF / ExpressLRS order AETR).
    function rcName(i) {
      for (const [n, label] of STICKS.concat(SWITCHES)) if (params[n] === i + 1) return label;
      return i < 4 ? "" : "AUX" + (i - 3);
    }

    // Two stick squares from the mapped channels (configurator-design.md
    // 3.3), drawn as on a mode 2 transmitter: throttle and yaw left, pitch
    // and roll right. Up is more throttle and nose down (pitch stick forward).
    function sticksCard() {
      if (!linked()) return row("Sticks", NA("no link to the vehicle"));
      if (!frame.reported || !frame.reported.rc || frame.rc_count === 0) return row("Sticks", NA("no channel frames from the receiver"));
      const ch = (n) => { const c = params[n]; const u = c >= 1 && c <= 16 ? frame.rc_channels[c - 1] : 65535; return u === 65535 ? null : u; };
      const nx = (u) => (u === null ? null : Math.max(-1, Math.min(1, (u - 1500) / 500)));
      const pad = (x, y, label, xl, yl) => {
        const ok = x !== null && y !== null;
        const cx = ok ? 75 + x * 60 : 75, cy = ok ? 75 - y * 60 : 75;
        return '<figure class="stick"><svg viewBox="0 0 150 150" width="150" height="150" role="img" aria-label="' + label + '">' +
          '<rect x="1" y="1" width="148" height="148" rx="6" class="st-frame"/><path d="M75 12V138M12 75H138" class="st-axis"/>' +
          (ok ? '<circle cx="' + cx.toFixed(1) + '" cy="' + cy.toFixed(1) + '" r="9" class="st-dot"/>' : "") + "</svg>" +
          "<figcaption>" + label + "<br><span>" + xl + " · " + yl + "</span></figcaption></figure>";
      };
      const thr = ch("RC_MAP_THR"), yaw = ch("RC_MAP_YAW"), roll = ch("RC_MAP_ROLL"), pitch = ch("RC_MAP_PITCH");
      const n = (u) => (u === null ? "-" : u + " µs");
      // Throttle 1000..2000 bottom to top; the others centred at 1500.
      const t = thr === null ? null : Math.max(-1, Math.min(1, (thr - 1500) / 500));
      let h = '<div class="sticks">' + pad(nx(yaw), t, "Left stick", "Yaw " + n(yaw), "Throttle " + n(thr)) +
        pad(nx(roll), nx(pitch), "Right stick", "Roll " + n(roll), "Pitch " + n(pitch)) + "</div>";
      h += '<div class="pnote">Drawn as a mode 2 transmitter (throttle on the left). The channels come from RC_MAP_*; set them with Detect on the Flight modes page.</div>';
      return h;
    }

    // One line for what the firmware does not send yet, with its gap
    // (configurator-design.md 4), instead of rows of "not reported".
    // The board and firmware the vehicle reports (AUTOPILOT_VERSION and its
    // version line; null with older firmware: the gap row stays).
    function idRelease(i) {
      return !i.release || i.release === "official" ? "" : { dev: "development build", alpha: "alpha", beta: "beta", rc: "release candidate" }[i.release] || i.release;
    }
    function idRows(i, details) {
      const BI = window.OxiBoardId;
      // Trusted HTML (escaped parts) as one value; "" when not known.
      const val = (html, cls) => (html ? { html: "<b" + (cls ? ' class="' + cls + '"' : "") + ">" + html + "</b>" } : "");
      const name = i.board ? BI.boardName(i.board) : "";
      let h = row("Board", i.board ? val(esc(name) + (details && name !== i.board ? ' <span class="muted">(' + esc(i.board) + ")</span>" : ""))
        : i.no_board_image ? val("no board image on the board", "warn") : "").replace("<b></b>", naHtml("waiting for the version line"));
      // The release kind (development build...) on Vehicle details only:
      // the Overview card is narrow.
      const rel = details ? idRelease(i) : "";
      h += row("Version", val(i.version ? "Oxipilot " + esc(i.version) + (rel ? ' <span class="muted">· ' + esc(rel) + "</span>" : "") : "")).replace("<b></b>", naHtml());
      h += row("Commit", val(i.commit ? '<span class="mono">' + esc(i.commit) + "</span>" + (i.dirty ? " · built with local changes" : "") : "", i.dirty ? "warn" : "")).replace("<b></b>", naHtml());
      if (details) {
        if (i.uid) h += row("Chip unique id", val('<span class="mono">' + esc(i.uid) + "</span>"));
        if (i.vendor_id || i.product_id) h += row("Vendor / product id", val('<span class="mono">' + i.vendor_id + " / " + i.product_id + "</span>"));
      }
      return h;
    }

    function gapRow(k, text, gap, why) {
      return '<div class="prow gaprow"><span>' + esc(k) + '</span><b class="na">' + esc(text) +
        ' <span class="chip gap" title="' + esc(why) + '">GAP ' + esc(gap) + "</span></b></div>";
    }
    const goBtn = (sec, label) => '<button class="btn" data-goto="' + sec + '">' + esc(label) + "</button>";

    // Overview: what blocks arming, short (configurator-design.md 3.1):
    // the verdict, the items not ready with their reason, the vehicle's own
    // pre-arm reason, then counts and a way to the full list.
    function ovCheck() {
      const c = checklist;
      const open = '<div class="ovfoot">' + goBtn("checklist", "Open full checklist") + "</div>";
      if (!linked()) return row("Checklist", NA("no link to the vehicle")) + open;
      if (!c) return row("Checklist", NA(window.OxiBridge.kind === "tauri" ? "waiting for the back end" : "needs the OxiDeck app")) + open;
      const n = { Ready: 0, NotReady: 0, Unknown: 0 };
      for (const i of c.items) n[i.state] = (n[i.state] || 0) + 1;
      const title = c.ready ? "READY" : c.state === "NotReady" ? "NOT READY" : "NOT CONFIRMED";
      let h = '<div class="pf-sum pf-' + esc(c.state) + '"><b>' + title + "</b></div>";
      if (c.prearm) h += '<div class="pf-prearm">Vehicle would refuse to arm: <b>' + esc(c.prearm) + "</b></div>";
      const block = c.items.filter((i) => i.state === "NotReady");
      for (const i of block) {
        h += '<div class="pf-item pf-NotReady"><i></i><span>' + esc(i.label) + '</span><b class="bad">not ready</b>' + (i.reason ? "<small>" + esc(i.reason) + "</small>" : "") + "</div>";
      }
      if (!block.length) h += '<div class="pnote">' + (c.ready ? "Nothing blocks arming." : "Nothing is reported as blocking; some items are not confirmed by the vehicle.") + "</div>";
      h += '<div class="ovfoot"><span>' + n.Ready + " ready · " + n.Unknown + " not confirmed</span>" + goBtn("checklist", "Open full checklist") + "</div>";
      return h;
    }

    // Overview: board and firmware in four rows; the rest is on Vehicle details.
    function ovBoard() {
      const rc = resetCause();
      const boot = lines.boot ? lines.boot.replace(/[,;] reset: .*/, "") : "";
      let h = row("Status", boot, "").replace("<b></b>", naHtml("waiting for the boot line"));
      if (VC.get() !== "Unknown") h += row("Vehicle type", { html: '<b class="veh">' + VC.svg(VC.get(), 20) + esc(VC.LABEL[VC.get()]) + "</b>" });
      h += rc ? row("Reset cause", rc, /WATCHDOG|BROWNOUT/.test(rc) ? "bad" : "good") : row("Reset cause", NA("with the boot line"));
      const fw = lines.firmware;
      const stamp = fw ? fw.replace(/^firmware /i, "").replace(/; .*/, "") : "";
      const place = fw && fw.includes("; ") ? fw.slice(fw.indexOf("; ") + 2) : "";
      const fwCls = !fw ? "" : /MISMATCH/.test(fw) ? "bad" : /not stamped/.test(fw) || /interim|^at /.test(place) ? "warn" : "good";
      const bid = window.OxiBoardId.get();
      if (bid) h += idRows(bid, false);
      h += row("Firmware check", stamp ? stamp + (place ? " · " + place : "") : "", fwCls).replace("<b></b>", naHtml("waiting for the firmware line"));
      if (!bid) h += gapRow("Version", "not sent by this firmware", "F-2", "Version, board and UID need AUTOPILOT_VERSION from the vehicle (Oxipilot 0.1.0 and later)");
      if (rc && /WATCHDOG|BROWNOUT/.test(rc)) h += src("Arming is refused (UnexpectedReset) until a deliberate restart.");
      h += '<div class="ovfoot">' + goBtn("details", "Vehicle details") + "</div>";
      return h;
    }

    // Overview: the setup steps OxiDeck can judge today, each with its page.
    // The guided Setup flow replaces this card later (P5).
    function ovSteps() {
      const st = markState();
      const word = { done: ["✓ done", "good"], att: ["! check", "warn"] };
      let h = "";
      for (const [sec, label] of [["sensors", "Sensors and calibration"], ["radio", "Radio"], ["checklist", "Pre-flight checklist"]]) {
        const w = word[st[sec]];
        h += '<div class="prow ovstep"><span>' + esc(label) + "</span>" + (w ? '<b class="' + w[1] + '">' + w[0] + "</b>" : naHtml("not known yet")) + goBtn(sec, "Open") + "</div>";
      }
      h += src("Frame, motors, flight modes and failsafe have no check yet: see their pages.");
      return h;
    }

    // Overview: the vehicle's sensors from SYS_STATUS, in words
    // (configurator-design.md 3.1); the same codes as the title bar lamps.
    const TILES = [["Gyro", 0x1], ["Accelerometer", 0x2], ["Compass", 0x4], ["Barometer", 0x8], ["GNSS", 0x20], ["Receiver", 0x10000], ["Battery", 0x2000000]];
    function sensorTiles() {
      if (!linked()) return row("Sensors", NA("no link to the vehicle"));
      if (!frame.reported || !frame.reported.sensors) return row("Sensors", NA("the vehicle has sent no SYS_STATUS yet"));
      if (frame.time_us - frame.sensors_us > 3e6) return row("Sensors", NA("no SYS_STATUS for more than 3 s"));
      const s = frame.sensors;
      let h = "";
      for (const [name, bit] of TILES) {
        let extra = "";
        if (bit === 0x20 && frame.reported.gnss) extra = ", " + frame.gnss_sats + " satellites";
        if (bit === 0x10000 && frame.reported.rc) extra = frame.rc_count ? ", " + frame.rc_count + " ch" + (frame.rc_lq_pct !== 255 ? ", link " + frame.rc_lq_pct + " %" : "") : ", no frames";
        if (bit === 0x2000000 && frame.reported.battery) extra = ", " + frame.battery_v.toFixed(1) + " V";
        if (!(s.present & bit)) h += row(name, "– not present" + extra, "");
        else if ((s.health & bit) && (s.enabled & bit)) h += row(name, "✓ healthy" + extra, "good");
        else h += row(name, "! " + (s.enabled & bit ? "not healthy" : "not enabled") + extra, "warn");
      }
      h += src("From SYS_STATUS (present, enabled, healthy), once a second.");
      return h;
    }

    function rcInput() {
      if (!linked()) return row("Receiver", NA("no link to the vehicle"));
      if (!frame.reported || !frame.reported.rc) {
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
      // One bar per channel, 900..2100 us so the ends of a CRSF range show
      // (configurator-design.md 3.3): ticks at 1000, 1500, 2000 and the
      // switch thresholds 1300 / 1700 (dashed); the value in digits and, for
      // a switch or AUX channel, its position in words (low / mid / high;
      // the mode switch: its slot).
      const SPAN = (us) => Math.max(0, Math.min(100, (us - 900) / 12));
      const ticks = [1000, 1500, 2000].map((u) => '<span class="tk" style="left:' + SPAN(u).toFixed(2) + '%"></span>').join("") +
        [1300, 1700].map((u) => '<span class="tk th" style="left:' + SPAN(u).toFixed(2) + '%"></span>').join("");
      const sticks = STICKS.map(([n]) => params[n]);
      h += '<div class="rcbars rcwide">';
      for (let i = 0; i < 16; i++) {
        const us = frame.rc_channels[i];
        const live = frame.rc_count > 0 && us !== 65535;
        const name = rcName(i);
        let pos = "";
        if (live && !sticks.includes(i + 1)) {
          pos = params.RC_MODE_CH === i + 1 ? "slot " + (modePos(us) + 1) : us < 1300 ? "low" : us >= 1700 ? "high" : "mid";
        }
        h += '<div class="rcbar' + (live ? "" : " off") + '"><span class="rcn">CH' + (i + 1) + " " + esc(name) +
          '</span><span class="rct">' + ticks + (live ? '<i style="left:' + SPAN(us).toFixed(2) + '%"></i>' : "") +
          "</span><b>" + (live ? us + " µs" : "-") + '</b><span class="rcp">' + esc(pos) + "</span></div>";
      }
      h += "</div>";
      h += '<div class="pnote">Shown as the vehicle receives them. The core flies on them: sticks by RC_MAP_*, arm, mode, Return and kill switches by RC_*_CH (Switches section, ADR-0017); RC loss starts the failsafe after RC_TIMEOUT_T.</div>';
      return h;
    }

    function render() {
      const k = JSON.stringify([window.OxiBoardId.get(), lines, params, pending, results, cardMsg, busyCard, frame && frame.motor_out, gyroBusy, gyroMsg, accelBusy, accelMsg, accelDone, frame && frame.rate_rps && frame.rate_rps.map((r) => r.toFixed(3)), detect && detect.name, detectMsg, checklist, logState, logMsg, vtxTable.name, vtxMsg, vtxSel.band, propsOff, spinning, lastSpun, motorMsg, throttleCap, levels, idleOut, actTab, ident, identMsg, OA.developer(), metaRef, metaCrc, metaWhy, metaMsg, liveMsg, Object.keys(liveReq), [...unsaved], VC.get(), frame && [frame.link, frame.source, frame.armed, frame.logging, frame.vehicle_critical, frame.gnss_sats, frame.reported, frame.rc_channels, frame.rc_count, frame.rc_lq_pct, frame.sensors, frame.time_us - frame.sensors_us > 3e6, frame.battery_v.toFixed(1)]]);
      if (k === key) return;
      key = k;
      for (const m of document.querySelectorAll("#vnav .mronly")) m.hidden = !plane();
      // Only touch a card whose content changed: live RC bars must not
      // rebuild (and close) a select the user has open in another card.
      const put = (id, html) => {
        if (shownHtml[id] === html) return;
        if (id === "vh-modes" && bandDrag) return;
        if (id === "vh-motors" && levelDrag) return;
        shownHtml[id] = html;
        $(id).innerHTML = html.split("<b></b>").join(naHtml());
      };
      put("vh-board", board());
      put("vh-ports", ports());
      put("vh-rcproto", rcProtocol());
      put("vh-rc", rcInput());
      put("vh-sticks", sticksCard());
      put("vh-sensortiles", sensorTiles());
      put("vh-ovcheck", ovCheck());
      put("vh-ovboard", ovBoard());
      put("vh-ovsteps", ovSteps());
      put("vh-modes", modes());
      put("vh-rates", rates());
      put("vh-tuning", tuning());
      put("vh-gyro", gyro());
      put("vh-accel", accel());
      put("vh-motors", motors());
      put("vh-vtx", vtx());
      put("vh-preflight", preflightCard());
      put("vh-logs", logsCard());
      put("vh-failsafe", failsafe());
      put("vh-crash", crashGuards());
      put("vh-launch", launchAirmode());
      put("vh-est", estimator());
      put("vh-events", coreEvents());
      put("vh-compliance", compliance());
      marks();
    }

    // Menu marks (docs/configurator-design.md 1.4): a word after the entry,
    // never colour alone (MIL-STD-1472H 5.1.3.1.16). Only where the state
    // is known; otherwise no mark (not "done").
    const MARK = { done: ["✓", "done", "Done"], att: ["! check", "att", "Needs attention"] };
    function markState() {
      const want = {};
      if (checklist && linked()) want.summary = want.checklist = checklist.ready ? "done" : checklist.state === "NotReady" ? "att" : "";
      if ("ACC_OFF_X" in params) {
        const raw = ["X", "Y", "Z"].every((a) => params["ACC_OFF_" + a] === 0 && params["ACC_SCALE_" + a] === 1);
        want.sensors = raw ? "att" : "done";
      }
      if (frame && linked() && frame.reported && frame.reported.rc) want.radio = frame.rc_count > 0 ? "done" : "att";
      return want;
    }
    function marks() {
      const want = markState();
      for (const el of document.querySelectorAll("#vnav .mk[data-mk]")) {
        const m = MARK[want[el.dataset.mk] || ""];
        el.textContent = m ? m[0] : "";
        el.className = "mk" + (m ? " " + m[1] : "");
        el.title = m ? m[2] : "";
      }
    }

    // ---------- flight logs on the vehicle (MAVLink LOG_*) ----------
    // The back end runs the transfer (src-tauri/src/vehicle_logs.rs); this
    // shows its state, polled while the Logs section is open.
    let logState = null;
    let logMsg = "";
    const kb = (b) => (b >= 1048576 ? (b / 1048576).toFixed(2) + " MB" : (b / 1024).toFixed(1) + " KB");
    const LOG_BUSY = ["Listing", "Downloading", "Saving"];
    function logsCard() {
      const s = logState;
      const busy = !!(s && LOG_BUSY.includes(s.phase));
      const armed = !!(frame && frame.armed && linked());
      const can = linked() && !busy && !armed;
      let h = "";
      if (armed || (s && s.armed_refusal && !busy)) {
        h += '<div class="alert bad"><b>The vehicle is armed.</b> Logs can be listed and downloaded only while it is disarmed: the vehicle refuses the request, and arming ends a transfer. Disarm, then try again.</div>';
      }
      h += '<div class="lgtools"><button class="btn" id="lg-list"' + (can ? "" : " disabled") + ">List logs</button>" +
        (busy ? '<button class="btn" id="lg-cancel">Cancel</button>' : "") +
        "<span>" + esc(logMsg || (s ? s.message : "")) + "</span></div>";
      if (!linked()) h += row("Logs on the vehicle", NA("no link"));
      else if (!s || s.entries == null) h += row("Logs on the vehicle", NA("not listed yet: press List logs"));
      else if (!s.entries.length) h += row("Logs on the vehicle", "none");
      else {
        const last = Math.max(...s.entries.map((e) => e.id));
        h += '<div class="lgrow lghead"><span>Log</span><span>Size</span><span>Recorded</span><span></span></div>';
        for (const e of s.entries) {
          const when = e.time_utc ? new Date(e.time_utc * 1000).toISOString().replace("T", " ").slice(0, 16) + " UTC" : "-";
          h += '<div class="lgrow' + (s.id === e.id && s.phase !== "Idle" ? " sel" : "") + '"><b>' + e.id + (e.id === last ? " · this boot" : "") + "</b><span>" + kb(e.size) +
            "</span><span>" + esc(when) + '</span><button class="btn lg-get" data-id="' + e.id + '"' + (can ? "" : " disabled") + ">Download</button></div>";
        }
      }
      if (s && s.id != null && s.size > 0 && ["Downloading", "Saving", "Done", "Failed", "Cancelled"].includes(s.phase)) {
        const pct = Math.min(100, (100 * s.received) / s.size);
        const left = s.bytes_per_s > 0 ? Math.max(0, (s.size - s.received) / s.bytes_per_s) : null;
        h += head("LOG " + s.id);
        h += '<div class="bar lgbar"><i style="width:' + pct.toFixed(1) + "%;background:" + (s.phase === "Failed" || s.phase === "Cancelled" ? "var(--bad)" : "var(--text-dim)") + '"></i></div>';
        h += row("Received", kb(s.received) + " of " + kb(s.size) + " (" + pct.toFixed(0) + " %)");
        h += row("Speed", s.bytes_per_s > 0 ? kb(s.bytes_per_s) + "/s" + (busy && left != null ? ", about " + Math.ceil(left) + " s left" : "") : "", "").replace("<b></b>", naHtml("-"));
        h += row("Requests", s.requests + (s.re_requests ? " (" + s.re_requests + " asked again for missing pieces)" : "") + (s.ignored ? ", " + s.ignored + " repeated pieces ignored" : ""));
      }
      if (s && s.phase === "Done" && s.path) {
        h += row("Saved to", s.path, "good");
        h += '<div class="lgtools"><button class="btn" id="lg-reveal">Show in folder</button> <button class="btn" id="lv-open-saved" title="Open this log in ANALYZE → Flight log">Open in the viewer</button></div>';
      }
      h += '<div class="pnote">One log per boot, oldest first; the last one is this boot. While a list or a download runs the vehicle logs nothing (this boot\'s log is frozen, so its size stays true), and every transfer ends the session so logging resumes. ' +
        "Missing pieces are asked for again until the log is complete. The file is the vehicle's <i>.oxl</i> as stored; look at it in ANALYZE &rarr; Flight log, or decode or replay it with Oxipilot's <i>logdec</i> / <i>replay</i>.</div>";
      return h;
    }
    async function pollLogs() {
      const s = await window.OxiBridge.logStatus();
      if (JSON.stringify(s) !== JSON.stringify(logState)) { logState = s; key = ""; render(); }
    }
    document.addEventListener("click", async (e) => {
      const t = e.target;
      if (!(t instanceof HTMLElement)) return;
      if (t.id === "lg-list") {
        logMsg = (await window.OxiBridge.logList()) || "";
      } else if (t.id === "lg-cancel") {
        logMsg = (await window.OxiBridge.logCancel()) || "";
      } else if (t.id === "lg-reveal") {
        logMsg = (await window.OxiBridge.logReveal()) || "";
      } else if (t.classList.contains("lg-get")) {
        const ent = logState && logState.entries && logState.entries.find((x) => x.id === Number(t.dataset.id));
        if (!ent) return;
        t.disabled = true;
        logMsg = (await window.OxiBridge.logDownload(ent)) || "";
      } else return;
      await pollLogs();
      key = ""; render();
    });
    setInterval(() => {
      if (logsShown()) pollLogs();
    }, 250);
    setInterval(async () => {
      // The whole SETUP tab polls: the Overview mark in the menu shows it too.
      if (document.getElementById("vehicle-view").hidden) return;
      const c = await window.OxiBridge.preflight();
      if (JSON.stringify(c) !== JSON.stringify(checklist)) { checklist = c; key = ""; render(); }
    }, 500);

    // ---------- sections ----------
    // The flight logs card lives in ANALYZE -> Logs on the vehicle; the
    // other cards in SETUP. Cards render only while one of them is shown.
    function logsShown() {
      return !document.getElementById("log-view").hidden && !document.querySelector('.asec[data-asec="vehicle-logs"]').hidden;
    }
    function pageShown() { return !document.getElementById("vehicle-view").hidden || logsShown(); }
    let section = "summary";
    try { section = localStorage.getItem("oxideck.vehicle.section") || section; } catch (e) { /* optional */ }
    function showSection(name) {
      if (!document.querySelector('.vsec[data-sec="' + name + '"]')) name = "summary";
      // The motor test's safety switch never outlives the section.
      if (name === "vtx" || name === "motors") shownHtml["vh-" + name] = null;
      if (section === "motors" && name !== "motors") { propsOff = false; lastSpun = 0; ident = null; identMsg = ""; stopSpin(); }
      section = name;
      for (const b of document.querySelectorAll("#vnav button[data-sec]")) b.classList.toggle("active", b.dataset.sec === name);
      for (const d of document.querySelectorAll(".vsec")) d.hidden = d.dataset.sec !== name;
      try { localStorage.setItem("oxideck.vehicle.section", name); } catch (e) { /* optional */ }
      key = "";
      pkey = "";
      render();
    }
    // Leaving a section (or the SETUP tab) with staged card edits asks
    // first: Stay, Discard or Save (MIL-STD-1472H 5.16.4.2 a: warn of a
    // probable loss of entered data before it happens).
    // The cards of boardalign.js and osd.js answer through OxiCardSave.card(id).
    async function leaveOk() {
      const bodies = [...document.querySelectorAll('.vsec[data-sec="' + section + '"] .card-body')].map((b) => b.id);
      const ids = bodies.filter((id) => CARD_PARAMS[id] && cardPending(id).length);
      const others = bodies.map((id) => CS.card(id)).filter((c) => c && c.rows().length);
      if ((!ids.length && !others.length) || !window.OxiDialog) return true;
      const names = ids.flatMap(cardPending);
      const rows = names.map((n) => [n, fmt(params[n]) + " -> " + (Number.isFinite(Number(pending[n])) ? fmt(pending[n]) : "not a number"),
        paramRangeError(n, Number(pending[n])) ? "bad" : ""]).concat(...others.map((c) => c.rows()));
      const why = (ids.length && !linked() ? "no link to the vehicle" : ids.some((id) => cardErrors(id).length) ? "a value is not valid" : "") ||
        others.map((c) => c.blocked()).find(Boolean) || "";
      const labels = ids.filter((id) => needsReboot(id)).map(() => "Save and reboot").concat(others.map((c) => c.label)).filter((l) => l && l !== "Save");
      const buttons = [["stay", "Stay", false], ["discard", "Discard changes", false]];
      if (!why) buttons.push(["save", labels[0] || "Save", true]);
      const a = await window.OxiDialog.choose({
        title: "UNSAVED CHANGES",
        text: rows.length + (rows.length > 1 ? " changes are" : " change is") + " not sent to the vehicle yet (vehicle value -> changed value)." +
          (why ? " They cannot be saved now (" + why + ")." : ""),
        rows, buttons,
      });
      if (a === "discard") { ids.forEach(revertCard); others.forEach((c) => c.revert()); return true; }
      if (a === "save") {
        let ok = true;
        for (const id of ids) ok = (await saveCard(id)) && ok;
        for (const c of others) ok = (await c.save()) && ok;
        return ok;   // a refused or unanswered value keeps the user here
      }
      return false;
    }
    // Buttons inside a card that open another page ("Open full checklist").
    document.getElementById("vehicle-view").addEventListener("click", async (e) => {
      const b = e.target.closest("[data-goto]");
      if (!b) return;
      if (b.dataset.goto === section || (await leaveOk())) showSection(b.dataset.goto);
    });
    for (const b of document.querySelectorAll("#vnav button[data-sec]")) {
      b.addEventListener("click", async () => {
        if (b.dataset.sec === section || (await leaveOk())) showSection(b.dataset.sec);
      });
    }

    // ---------- parameters ----------
    // Metadata (js/parammeta.js, a snapshot of the Oxipilot definitions):
    // unit, range, default, a one-line meaning; and which parameters feed a
    // failsafe (marked in the table).
    const META = window.OxiParamMeta || {};
    const FAILSAFE_PARAM = /^(RC_TIMEOUT_T|FS_|RTL_|BAT_WARN_V|BAT_CRIT_V|BAT_CRIT_ACT|BAT_CELLS|DISARM_IDLE_T|GF_|FENCE_)/;
    function paramInfo(name) {
      const m = META[name];
      if (!m) return '<small class="pmeta">no metadata for this parameter</small>';
      const bits = [];
      if (m.lo != null) bits.push("range " + m.lo + " .. " + m.hi + (m.u ? " " + m.u : ""));
      else if (m.u) bits.push(m.u);
      if (m.d != null) bits.push("default " + m.d + (m.u ? " " + m.u : ""));
      if (m.disarmed) bits.push("only while disarmed");
      return '<small class="pmeta">' + (m.m ? esc(m.m) + ". " : "") + esc(bits.join(" · ")) + "</small>";
    }
    // Edits are kept here until "Save" writes them to the vehicle
    // (PARAM_SET each) and stores them (PREFLIGHT_STORAGE; Oxipilot
    // restarts to do that). Re-rendered only when the list, the filter or
    // the edits change, never while a value is being typed.
    let plist = [];
    let pkey = "";
    const pedits = {};        // name -> edited text, not yet written
    const fmt = (v) => Number(v).toPrecision(6).replace(/\.?0+$/, "");
    function editCount() { return Object.keys(pedits).length; }
    function paramButtons() {
      const n = editCount();
      $("vh-psave").disabled = n === 0;
      $("vh-psave").textContent = n ? "Save " + n + " change" + (n > 1 ? "s" : "") + " to the vehicle" : "Save to the vehicle";
      $("vh-pdiscard").disabled = n === 0;
    }
    function renderParams() {
      const body = $("vh-params");
      paramButtons();
      if (body.querySelector("input.pval:focus")) return;
      const filter = $("vh-pfilter").value.trim().toUpperCase();
      const k = JSON.stringify(plist) + "|" + filter + "|" + JSON.stringify(pedits);
      if (k === pkey) return;
      pkey = k;
      const shown = plist.filter((p) => !filter || p.name.toUpperCase().includes(filter));
      if (!plist.length) {
        body.innerHTML = row("Parameters", NA("not read yet; they are read on connect (status bar: Params)"));
        return;
      }
      let h = '<div class="ptable">';
      for (const p of shown) {
        const edited = p.name in pedits;
        const m = META[p.name] || {};
        const fs = FAILSAFE_PARAM.test(p.name);
        const bad = edited ? paramRangeError(p.name, Number(pedits[p.name])) : "";
        h += '<div class="prow pmrow' + (edited ? " changed" : "") + (bad ? " invalid" : "") + '"><span title="index ' + p.index + (edited ? ", on the vehicle: " + fmt(p.value) : "") + '">' +
          esc(p.name) + (edited ? " *" : "") + (fs ? ' <b class="pfs" title="Feeds a failsafe">FAILSAFE</b>' : "") + "</span>" +
          '<span class="punit">' + esc(m.u || "") + "</span>" +
          '<input class="pval" data-name="' + esc(p.name) + '" value="' + esc(edited ? pedits[p.name] : fmt(p.value)) + '"' +
          (m.lo != null ? ' title="' + m.lo + " .. " + m.hi + (m.u ? " " + esc(m.u) : "") + '"' : "") + ">" +
          paramInfo(p.name) + (bad ? '<small class="perr">' + esc(bad) + "</small>" : "") + "</div>";
      }
      h += "</div>";
      h += '<div class="pnote">Unit, range, default and meaning come from a snapshot of the Oxipilot parameter definitions shipped with OxiDeck (the vehicle sends only names and values); a value outside the range is refused here and not sent. FAILSAFE marks the parameters a failsafe uses.</div>';
      h += '<div class="pnote">' + shown.length + " of " + plist.length + " shown. Change values, then <i>Save to the vehicle</i>: it writes them and stores them; Oxipilot restarts to store, and the link comes back by itself. " +
        "The vehicle answers with the value in effect, so a refused change (out of range, or a disarmed-only parameter while armed) shows the old value again. Escape drops the edit in the field.</div>";
      body.innerHTML = h;
    }
    const pnote = (t) => { $("vh-pnote").textContent = t; };
    $("vh-pfilter").addEventListener("input", renderParams);
    $("vh-preload").addEventListener("click", async () => {
      const err = await window.OxiBridge.requestParams();
      pnote(err || "reading the list again");
    });
    // Writes every edit, then stores. Used by the page's button and the
    // ribbon's "Save params".
    async function saveParamEdits() {
      for (const [name, text] of Object.entries(pedits)) {
        const bad = paramRangeError(name, Number(text));
        if (bad) { pnote(bad); return; }
      }
      const names = Object.keys(pedits);
      for (const name of names) {
        const err = await window.OxiBridge.setParam(name, Number(pedits[name]));
        if (err) { pnote(name + ": " + err); return; }
      }
      pnote("saving...");
      const err = await window.OxiBridge.saveParams();
      if (err) { pnote("not stored: " + err); return; }
      for (const name of names) delete pedits[name];
      unsaved.clear();
      pnote((names.length ? names.length + " written and " : "") + "stored; the vehicle restarts");
      pkey = "";
      renderParams();
    }
    $("vh-psave").addEventListener("click", saveParamEdits);
    $("btn-save-params").addEventListener("click", saveParamEdits);
    $("vh-pdiscard").addEventListener("click", () => {
      for (const k of Object.keys(pedits)) delete pedits[k];
      pnote("");
      pkey = "";
      renderParams();
    });
    $("vh-params").addEventListener("input", (e) => {
      const inp = e.target;
      if (!inp.classList.contains("pval")) return;
      const p = plist.find((x) => x.name === inp.dataset.name);
      if (p && inp.value.trim() !== "" && Number(inp.value) === Number(p.value)) delete pedits[inp.dataset.name];
      else pedits[inp.dataset.name] = inp.value.trim();
      const row = inp.closest(".prow");
      row.classList.toggle("changed", inp.dataset.name in pedits);
      // The range is checked when the field is left or Enter is pressed
      // (MIL-STD-1472H 5.1.2.1.7.4), not per keystroke: typing 15 into a
      // 5 .. 20 field does not flag the "1". While typing, a shown error
      // only goes away once the value is valid.
      if (row.classList.contains("invalid") && !fieldError(inp)) showFieldError(inp, "");
      paramButtons();
    });
    const fieldError = (inp) => (inp.dataset.name in pedits ? paramRangeError(inp.dataset.name, Number(inp.value)) : "");
    function showFieldError(inp, bad) {
      const row = inp.closest(".prow");
      row.classList.toggle("invalid", !!bad);
      let err = row.querySelector(".perr");
      if (bad && !err) { err = document.createElement("small"); err.className = "perr"; row.appendChild(err); }
      if (err) { if (bad) err.textContent = bad; else err.remove(); }
    }
    $("vh-params").addEventListener("change", (e) => {
      if (e.target.classList.contains("pval")) showFieldError(e.target, fieldError(e.target));
    });
    $("vh-params").addEventListener("keydown", (e) => {
      const inp = e.target;
      if (!inp.classList.contains("pval")) return;
      if (e.key === "Escape") { delete pedits[inp.dataset.name]; pkey = ""; inp.blur(); renderParams(); }
      if (e.key === "Enter") { inp.blur(); pkey = ""; renderParams(); }
    });

    showSection(section);
    return {
      update(f) {
        const was = linked();
        const now = f.source !== "none" && f.link === "Connected";
        if (frame && (f.source !== frame.source || (was && !now))) {
          // The link dropped (or the source changed): what was shown about
          // the vehicle is stale, and live changes not stored are gone
          // once it restarts.
          for (const k of Object.keys(lines)) delete lines[k];
          for (const k of Object.keys(pending)) delete pending[k];
          for (const k of Object.keys(liveReq)) delete liveReq[k];
          for (const k of Object.keys(results)) delete results[k];
          unsaved.clear();
          detect = null;
          if (spinning) { frame = f; stopSpin(); }
        }
        frame = f;
        detectStep();
        if (!pageShown()) return;
        render();
      },
      // Every STATUSTEXT, in order ([{time_us, severity, text}]): a burst
      // (a calibration side and the result) files each line, not only the
      // last one the frame carries. Only while live.
      status(list) {
        if (!linked()) return;
        for (const t of list || []) if (t && t.text) lines[kindOf(t.text)] = t.text;
        if (!pageShown()) return;
        render();
      },
      params(list) {
        params = {};
        for (const p of list) params[p.name] = Number(p.value);
        plist = list;
        settleLive();
        render();
        renderParams();
      },
      shown() { key = ""; render(); },
      // Before the SETUP tab is left: true when there is nothing staged,
      // or the user chose Save (and it went through) or Discard.
      leaveOk,
      // Opens a section by name (deep link #vehicle/<section>).
      show(name) { showSection(name); },
      // The vehicle as far as OxiDeck can tell it apart today: its firmware
      // stamp line ("" until it arrives). AUTOPILOT_VERSION's UID replaces
      // it once the firmware sends one (gap F-2).
      identity() { return lines.firmware || ""; },
      section() { return section; },
    };
  }

  return { create };
})();

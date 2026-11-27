// SPDX-License-Identifier: GPL-3.0-or-later
// VEHICLE > Sensors > Board alignment: how the flight controller board
// sits in the vehicle (Oxipilot ADR-0045): BRD_ROT (one of eight coarse
// turns) and the fine BRD_ROLL_OFF / BRD_PITCH_OFF / BRD_YAW_OFF, degrees.
// The vehicle reads them at boot and accepts a change only while disarmed.
//
// Two ways to set them, both staging the values in the form (the card save
// of the other SETUP cards, js/cardsave.js): nothing is sent until the
// card's "Save and restart". It checks the staged values against
// js/parammeta.js and the back end's board_mounting_check
// (src-tauri/src/board_align.rs), writes each changed one and waits for
// its PARAM_VALUE answer (shown per parameter), and only when every one
// is confirmed sends MAV_CMD_PREFLIGHT_STORAGE; then a restart on the
// user's yes.
// - By hand: the four values typed or chosen.
// - Two poses: the back end averages ATTITUDE over a still second level
//   and nose up and solves (src-tauri/src/align_session.rs, unit-tested in
//   tests/board_align.rs); this page only drives it, shows the result and
//   stages it with "Use these values" (behind the nose-direction box when
//   the forward direction moves).
"use strict";

window.OxiBoardAlign = (function () {
  const NAMES = ["BRD_ROT", "BRD_ROLL_OFF", "BRD_PITCH_OFF", "BRD_YAW_OFF"];
  const CARD = "vh-align";
  const CS = window.OxiCardSave;
  // BRD_ROT codes as the book names them, for the board in the vehicle.
  const ROTATIONS = [
    ["cw0", "as the maker intends: top up, arrow forward"],
    ["cw90", "top up, arrow to the right"],
    ["cw180", "top up, arrow backward"],
    ["cw270", "top up, arrow to the left"],
    ["cw0_flip", "upside down, arrow backward"],
    ["cw90_flip", "upside down, arrow to the left"],
    ["cw180_flip", "upside down, arrow forward"],
    ["cw270_flip", "upside down, arrow to the right"],
  ];
  const ECHO_WAIT_MS = 2500;   // each PARAM_SET's PARAM_VALUE answer
  const LEVEL_OK_DEG = 1;      // after the restart, level reads within this

  const esc = (t) => String(t).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" }[c]));
  const deg = (r) => (r * 180) / Math.PI;
  const f1 = (v) => (v === undefined || v === null || !isFinite(v) ? "?" : Number(v).toFixed(1));
  const rotName = (c) => (ROTATIONS[c] ? c + " " + ROTATIONS[c][0] : String(c));
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

  function create() {
    const root = document.getElementById("vh-align");
    const B = window.OxiBridge;
    let frame = null;
    let plist = [];
    let status = null;          // the back end's AlignStatus
    const pending = {};         // name -> staged value (NaN for an empty field), not sent yet
    const results = {};         // name -> { s: "ok" | "refused" | "noanswer" | "error", t }
    const waiting = {};         // name -> true while its answer is awaited
    let cardMsg = "";           // outcome of the last Save / Revert
    let confirmForward = false; // the user ticked the nose-direction box
    // The write: null, or { phase: "writing" | "saving" | "saved" |
    // "rebooting" | "restarted" | "later" | "failed", msg, values, rotChanged }.
    let job = null;
    let key = "";

    const vehicle = (name) => { const p = plist.find((x) => x.name === name); return p ? Number(p.value) : undefined; };
    const updatesOf = (name) => { const p = plist.find((x) => x.name === name); return p ? p.updates || 0 : 0; };
    const current = () => {
      const v = NAMES.map(vehicle);
      return v.some((x) => x === undefined) ? null : v;
    };
    const linked = () => !!frame && frame.source !== "none" && frame.link === "Connected";
    const blocked = () => (!linked() ? "no link to the vehicle" : frame.armed ? "Disarm first" : !current() ? "waiting for BRD_ROT and the BRD_*_OFF parameters" : "");
    const visible = () => !!root && root.offsetParent !== null;

    // ---------- staged values (card save) ----------
    // Stages a value; one equal to the vehicle's is no change.
    function stage(name, v) {
      const cur = vehicle(name);
      if (cur !== undefined && CS.same(v, cur)) delete pending[name];
      else pending[name] = v;
      delete results[name];
      cardMsg = "";
    }
    const staged = () => NAMES.filter((n) => n in pending);
    const errorOf = (n) => (n in pending ? CS.rangeError(n, Number(pending[n])) : "");
    const errors = () => staged().map(errorOf).filter(Boolean);
    const busy = () => !!job && ["writing", "saving", "rebooting"].includes(job.phase);
    // The form: the staged value, else the vehicle's.
    const shownValue = (i) => (NAMES[i] in pending ? pending[NAMES[i]] : (current() || [0, 0, 0, 0])[i]);
    const mark = (n) => CS.markHtml({ changed: n in pending, error: errorOf(n), waiting: !!waiting[n], result: results[n] });
    const words = (n, v) => (v === undefined ? "not reported" : !Number.isFinite(Number(v)) ? "not a number" : n === "BRD_ROT" ? rotName(Number(v)) : f1(v) + " deg");

    // ---------- the write (both paths) ----------
    // One PARAM_SET and its answer: the result for the parameter's mark.
    async function setAndCheck(name, value) {
      const base = updatesOf(name);
      const err = await B.setParam(name, value);
      if (err) return { s: "error", t: "not sent: " + err };
      const t0 = Date.now();
      while (Date.now() - t0 < ECHO_WAIT_MS) {
        await sleep(100);
        plist = await B.params();
        const p = plist.find((x) => x.name === name);
        if (p && (p.updates || 0) > base) {
          return CS.same(p.value, value) ? { s: "ok", t: "confirmed by the vehicle" }
            : { s: "refused", t: "refused by the vehicle: it keeps " + words(name, p.value) };
        }
      }
      return { s: "noanswer", t: "no answer from the vehicle; still pending" };
    }
    // The card's Save and restart: true once every value is confirmed and stored.
    async function save() {
      const names = staged();
      if (!names.length || busy() || errors().length || blocked()) return false;
      const before = current();
      const v = NAMES.map((n, i) => Number(shownValue(i)));
      const r = await B.boardMountingCheck(v[0], v[1], v[2], v[3]);
      if (r.error) { cardMsg = "not sent: " + r.error; render(true); return false; }
      const values = [r.value.rot, r.value.roll_deg, r.value.pitch_deg, r.value.yaw_deg];
      // The staged ones, and any the check normalised.
      const write = NAMES.filter((n, i) => n in pending || !CS.same(values[i], before[i]));
      job = { phase: "writing", msg: "", values, rotChanged: !CS.same(before[0], values[0]) };
      cardMsg = "";
      for (const n of write) { delete results[n]; waiting[n] = true; }
      render(true);
      for (const n of write) {
        const res = await setAndCheck(n, values[NAMES.indexOf(n)]);
        delete waiting[n];
        results[n] = res;
        // Answered: the vehicle's value is shown again; no answer keeps it staged.
        if (res.s === "ok" || res.s === "refused") delete pending[n];
        render(true);
      }
      const ok = write.filter((n) => results[n].s === "ok").length;
      cardMsg = ok + " of " + write.length + " confirmed by the vehicle";
      if (ok < write.length) {
        cardMsg += "; nothing stored, no restart";
        job.phase = "failed"; job.msg = cardMsg; render(true); return false;
      }
      job.phase = "saving"; render(true);
      const err = await B.saveParams();
      if (err) { job.phase = "failed"; job.msg = "Saving failed: " + err; cardMsg += "; not stored: " + err; render(true); return false; }
      job.phase = "saved";
      cardMsg += "; stored";
      if (status && status.stage === "Solved") await B.alignCancel();
      render(true);
      return true;
    }
    function revert() {
      for (const n of NAMES) { delete pending[n]; delete results[n]; }
      cardMsg = "reverted to the vehicle's values";
      render(true);
    }
    // For the leave dialog (vehicle.leaveOk).
    CS.register(CARD, {
      rows: () => staged().map((n) => [n, words(n, vehicle(n)) + " -> " + words(n, pending[n]), errorOf(n) ? "bad" : ""]),
      blocked: () => blocked() || (errors().length ? "a value is not valid" : busy() ? "a save is running" : ""),
      label: "Save and restart",
      save,
      revert,
    });
    async function reboot() {
      if (!job || job.phase !== "saved") return;
      job.phase = "rebooting"; render(true);
      const err = await B.reboot();
      // Oxipilot already restarts to store the parameters: a restart that
      // found no vehicle to answer is that one.
      job.phase = "restarted";
      job.msg = err ? "Restart: " + err + " (the save may already have restarted it)" : "";
      render(true);
    }

    // ---------- drawing ----------
    function manual() {
      const cur = current();
      const v = [0, 1, 2, 3].map(shownValue);
      const off = busy() ? " disabled" : "";
      let h = '<div class="pnote">Mount the board as its maker intends (top up, arrow forward) and these stay 0. Otherwise pick the coarse turn of the board in the vehicle, then the small angles left after it. ' +
        "A change is only staged, marked <i>changed</i>; <i>Save and restart</i> writes it, waits for the vehicle to confirm each value, stores them and then offers the restart; <i>Revert</i> drops it. " +
        "<b>The vehicle reads them when it starts</b>: they apply after the restart, and it accepts a change only while disarmed. " +
        "After a change of the coarse turn, repeat the accelerometer and compass calibrations.</div>";
      h += '<div class="prow"><span>In the vehicle now</span><b>' + (cur ? esc(rotName(cur[0]) + " · roll " + f1(cur[1]) + " · pitch " + f1(cur[2]) + " · yaw " + f1(cur[3]) + " deg") : "not reported") + "</b></div>";
      h += '<div class="ba-form"><label class="rnum ba-rot' + ("BRD_ROT" in pending ? " changed" : "") + '"><span>BRD_ROT' + mark("BRD_ROT") + '</span><select class="ba-in" data-i="0"' + off + ">";
      ROTATIONS.forEach(([n, how], c) => {
        h += '<option value="' + c + '"' + (Number(v[0]) === c ? " selected" : "") + ">" + c + " " + n + " (" + esc(how) + ")</option>";
      });
      h += "</select></label>";
      [["BRD_ROLL_OFF", "Roll offset, deg"], ["BRD_PITCH_OFF", "Pitch offset, deg"], ["BRD_YAW_OFF", "Yaw offset, deg"]].forEach(([n, label], j) => {
        const x = v[j + 1];
        h += '<label class="rnum' + (n in pending ? " changed" : "") + '"><span>' + label + ' <i>' + n + '</i>' + mark(n) + '</span><input type="number" class="ba-in" data-i="' + (j + 1) +
          '" min="-180" max="180" step="0.1" value="' + (Number.isFinite(Number(x)) ? esc(x) : "") + '"' + off + "></label>";
      });
      h += "</div>";
      h += CS.barHtml({ id: CARD, n: staged().length, bad: errors().length, busy: busy(), linked: linked(), label: "Save and restart",
        msg: cardMsg, why: linked() ? blocked() : "" });
      return h;
    }

    function poseBar() {
      const s = status;
      const pct = Math.round((s.progress || 0) * 100);
      return '<div class="bar"><i style="width:' + pct + '%"></i></div>' +
        '<div class="pnote">Hold it still: ' + pct + " % of the still second, " + Math.ceil(s.seconds_left || 0) + " s left.</div>";
    }
    function auto() {
      const s = status || { stage: "Idle", message: "" };
      const live = linked() && frame.rate_rps;
      let h = '<div class="pnote">Two poses: <b>1</b> the vehicle on a level surface, <b>2</b> its nose raised 20 to 60 degrees (a block under the front). ' +
        "Each waits for one still second (roll and pitch steady within 0.5 degrees). OxiDeck works out the four values from the two and shows them before anything is written. " +
        "Restart the vehicle after any earlier change of these values first: the measurement is taken through the values it uses now.</div>";
      if (live) h += '<div class="prow"><span>Attitude now</span><b>roll ' + f1(deg(frame.roll_rad)) + " · pitch " + f1(deg(frame.pitch_rad)) + " deg</b></div>";
      const why = blocked();
      const msg = s.message ? '<div class="pf-prearm"><b>' + esc(s.message) + "</b></div>" : "";
      switch (s.stage) {
        case "Pose1":
        case "Pose2":
          h += '<div class="prow"><span>Measuring</span><b>pose ' + (s.stage === "Pose1" ? "1, level" : "2, nose up") + "</b></div>" + poseBar();
          h += '<div class="porthead"><button class="btn ba-cancel">Cancel</button></div>';
          break;
        case "WaitPose2":
          h += '<div class="prow"><span>Pose 1 (level)</span><b>roll ' + f1(s.pose1_deg && s.pose1_deg[0]) + " · pitch " + f1(s.pose1_deg && s.pose1_deg[1]) + " deg</b></div>" + msg;
          h += '<div class="pnote">Now raise the nose 20 to 60 degrees and hold it there, then measure pose 2. Or set roll and pitch only, keeping the forward direction as it is.</div>';
          h += '<div class="porthead"><button class="btn primary ba-pose2"' + (why ? " disabled" : "") + ">Measure pose 2</button>" +
            '<button class="btn ba-level"' + (why ? " disabled" : "") + '>Level only</button><button class="btn ba-cancel">Cancel</button><span>' + esc(why) + "</span></div>";
          break;
        case "Solved": {
          const sol = s.solution;
          const m = sol.mounting, o = s.old || {};
          h += msg;
          h += '<div class="prow"><span></span><b>now → found</b></div>';
          h += '<div class="prow"><span>BRD_ROT</span><b>' + esc(rotName(o.rot) + " → " + rotName(m.rot)) + "</b></div>";
          h += '<div class="prow"><span>BRD_ROLL_OFF</span><b>' + f1(o.roll_deg) + " → " + f1(m.roll_deg) + " deg</b></div>";
          h += '<div class="prow"><span>BRD_PITCH_OFF</span><b>' + f1(o.pitch_deg) + " → " + f1(m.pitch_deg) + " deg</b></div>";
          h += '<div class="prow"><span>BRD_YAW_OFF</span><b>' + f1(o.yaw_deg) + " → " + f1(m.yaw_deg) + " deg</b></div>";
          h += '<div class="prow"><span>Forward moves by</span><b' + (sol.confirm_forward ? ' class="warn"' : "") + ">" + f1(sol.forward_change_deg) + " deg</b></div>";
          if (sol.confirm_forward) {
            h += '<label class="pnote"><input type="checkbox" class="ba-confirm"' + (confirmForward ? " checked" : "") +
              "> The nose of the vehicle is where pose 2 raised it: write the new forward direction.</label>";
          }
          const off = why || busy() || (sol.confirm_forward && !confirmForward);
          h += '<div class="porthead"><button class="btn primary ba-use"' + (off ? " disabled" : "") + ">Use these values</button>" +
            '<button class="btn ba-cancel">Discard</button><span>' + esc(why || "staged in the form above; nothing is sent until Save and restart") + "</span></div>";
          break;
        }
        default:
          h += msg;
          h += '<div class="porthead"><button class="btn primary ba-start"' + (why ? " disabled" : "") + ">Start: the vehicle stands level</button><span>" + esc(why) + "</span></div>";
      }
      return h;
    }

    function result() {
      if (!job) return "";
      const v = job.values;
      let h = '<div class="pgroup-head">WRITE</div>';
      h += '<div class="prow"><span>Values</span><b>' + esc(rotName(v[0]) + " · " + f1(v[1]) + " / " + f1(v[2]) + " / " + f1(v[3]) + " deg") + "</b></div>";
      const text = {
        writing: "writing the changed parameters, waiting for each answer...",
        saving: "saving...",
        saved: "Saved. Restart to apply.",
        rebooting: "restarting...",
        restarted: "Restart sent: the new values apply from this start.",
        later: "Saved: the new values apply at the next restart.",
        failed: job.msg,
      }[job.phase];
      h += '<div class="prow"><span>State</span><b class="' + (job.phase === "failed" ? "bad" : job.phase === "restarted" ? "good" : "") + '">' + esc(text) + "</b></div>";
      if (job.phase === "saved") {
        h += '<div class="pnote">Oxipilot restarts by itself to store parameters; if the link dropped just now, that restart already applied them.</div>';
        h += '<div class="porthead"><button class="btn primary ba-reboot"' + (linked() && !frame.armed ? "" : " disabled") + '>Restart now</button><button class="btn ba-later">Later</button></div>';
      }
      if (["saved", "restarted", "later"].includes(job.phase)) {
        if (linked()) {
          const r = deg(frame.roll_rad), p = deg(frame.pitch_rad);
          const ok = Math.abs(r) <= LEVEL_OK_DEG && Math.abs(p) <= LEVEL_OK_DEG;
          h += '<div class="prow"><span>Level check (vehicle on the level surface)</span><b class="' + (ok ? "good" : "warn") + '">roll ' + f1(r) + " · pitch " + f1(p) + " deg</b></div>";
          h += '<div class="pnote">Standing level it should read within ' + LEVEL_OK_DEG + " degree; roll right, nose up and clockwise should give positive rates.</div>";
        }
        if (job.rotChanged) {
          h += '<div class="pf-prearm"><b>Repeat the accelerometer and compass calibrations</b> (the coarse turn changed).</div>';
          if (vehicle("MAG_ROT") === -1) h += '<div class="pnote">MAG_ROT is -1 (compass on the board). If the compass is in a GNSS module, set MAG_ROT for the GNSS module.</div>';
        }
      }
      return h;
    }

    // Writes the card; the manual form is left alone while the user is
    // typing in it (unless `force`).
    function render(force) {
      if (!root) return;
      const k = JSON.stringify([status, job, pending, results, waiting, cardMsg, confirmForward, current(), vehicle("MAG_ROT"),
        frame && [frame.link, frame.source, frame.armed, f1(deg(frame.roll_rad)), f1(deg(frame.pitch_rad))]]);
      if (k === key && !force) return;
      key = k;
      if (!root.firstChild) root.innerHTML = '<div class="ba-manual-box"></div><div class="pgroup-head">TWO-POSE ALIGNMENT</div><div class="ba-auto-box"></div><div class="ba-job-box"></div>';
      const box = (c) => root.querySelector(c);
      const typing = root.contains(document.activeElement) && document.activeElement.classList.contains("ba-in");
      if (!typing || force) box(".ba-manual-box").innerHTML = manual();
      box(".ba-auto-box").innerHTML = auto();
      box(".ba-job-box").innerHTML = result();
    }

    async function poll() {
      if (B.kind !== "tauri" || !visible()) return;
      const s = await B.alignStatus();
      if (s) status = s;
      if (!status || status.stage !== "Solved") confirmForward = false;
      render();
    }
    setInterval(poll, 200);

    if (root) {
      // A field is staged as it is typed (an empty or invalid one too: Save
      // stays blocked and the reason is shown); the card is drawn again
      // when the field is left (change), not under the cursor.
      const stageField = (t) => stage(NAMES[Number(t.dataset.i)], t.value.trim() === "" ? NaN : Number(t.value));
      root.addEventListener("input", (e) => {
        if (e.target.classList.contains("ba-in")) stageField(e.target);
      });
      root.addEventListener("change", (e) => {
        if (e.target.classList.contains("ba-in")) { stageField(e.target); render(true); }
        if (e.target.classList.contains("ba-confirm")) { confirmForward = e.target.checked; render(true); }
      });
      root.addEventListener("click", async (e) => {
        const c = e.target.classList;
        if (!c || e.target.disabled) return;
        const act = async (p) => { const err = await p; if (err) { status = Object.assign({}, status || { stage: "Idle" }, { message: err }); } await poll(); render(true); };
        if (c.contains("ba-start")) { job = null; await act(B.alignStart()); }
        else if (c.contains("ba-pose2")) await act(B.alignPose2());
        else if (c.contains("ba-level")) await act(B.alignLevelOnly());
        else if (c.contains("ba-cancel")) await act(B.alignCancel());
        else if (c.contains("ba-use") && status && status.solution) {
          // The nose-direction box gates this button (auto()).
          const m = status.solution.mounting;
          [m.rot, m.roll_deg, m.pitch_deg, m.yaw_deg].forEach((x, i) => stage(NAMES[i], x));
          job = null;
          cardMsg = staged().length ? "the found values are staged; Save and restart writes them" : "the found values are the vehicle's already";
          render(true);
        } else if (c.contains("csave") && e.target.dataset.card === CARD) await save();
        else if (c.contains("crevert") && e.target.dataset.card === CARD) revert();
        else if (c.contains("ba-reboot")) await reboot();
        else if (c.contains("ba-later")) { job.phase = "later"; render(true); }
      });
    }

    return {
      update(f) {
        if (frame && f.source !== frame.source) {
          // Staged values were relative to a vehicle that may no longer be there.
          job = null;
          for (const n of NAMES) { delete pending[n]; delete results[n]; delete waiting[n]; }
          cardMsg = "";
        }
        frame = f;
        if (visible()) render();
      },
      params(list) { plist = list; if (visible()) render(); },
      shown() { key = ""; render(true); },
    };
  }

  return { create };
})();

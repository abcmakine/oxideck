// SPDX-License-Identifier: GPL-3.0-or-later
// SETUP -> Firmware (the back end's flash.rs, fwimage.rs, dfu.rs).
// Owner's redesign after the bench (configurator-design.md 8.1): as plain
// as a hobby flasher. BOARD says what is connected; 1 LOAD FIRMWARE reads
// the file and says in one line what it is; 2 FLASH runs the whole update
// behind one button with one progress bar and the step in plain words;
// RECOVERY is collapsed at the bottom. Technical values only under
// "Details" and "For developers".
// MIL-STD-1472H: critical dialog before Flash (5.7.19.3.1), refused while
// armed (5.7.19.5.4.1), progress and time left (5.1.2.1.6.8.2), errors
// say why and what to do (5.1.2.1.6.11), outcome (5.1.2.1.6.13).
"use strict";

window.OxiFirmware = (function () {
  const esc = (t) => String(t).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" }[c]));
  const hex = (v) => (v == null ? "-" : "0x" + Number(v).toString(16));
  // The steps in plain words, and their share of the one progress bar.
  const STEPS = [
    ["Restarting", "Restart board", "Restarting the board…", 5],
    ["Finding", "Find bootloader", "Waiting for the bootloader…", 10],
    ["Checking", "Check file fits board", "Checking the file fits this board…", 5],
    ["Writing", "Write", "Writing the firmware…", 75],
    ["Reconnecting", "Start new firmware", "Starting the new firmware…", 5],
  ];
  const ORDER = STEPS.map((s) => s[0]);

  function create(sectionShown, firmwareLine) {
    const $ = (id) => document.getElementById(id);
    let file = null;          // {path, image, error}
    let st = null;            // the back end's flash status
    let frame = null, armedSeen = false;
    let msg = "";             // a refusal before anything was sent
    let usbList = null;
    let shownKey = "";

    const linked = () => !!frame && frame.source !== "none" && frame.link === "Connected";
    const running = () => !!st && ORDER.includes(st.phase);
    const armed = () => !!(frame && frame.armed) || (!linked() && armedSeen);

    function row(k, v, cls) {
      return '<div class="prow"><span>' + esc(k) + '</span><b class="' + (cls || "") + '">' + v + "</b></div>";
    }

    // What the connected board reports about itself (null: not linked, or
    // firmware older than version reporting).
    const BI = window.OxiBoardId;
    const onBoard = () => (linked() ? BI.get() : null);
    // The file against the board, in words: { cmp, text } (cmp null when
    // either version is not known).
    function versus() {
      const i = file && file.image;
      if (!i) return null;
      const fv = BI.plain(i.version);
      const b = onBoard();
      const fileText = fv && fv !== "0.0.0" ? "Oxipilot " + fv : "a file that does not say its version";
      if (!b || !b.version) {
        return { cmp: null, text: "In the file: " + fileText + " · on the board: " + (linked() ? "its firmware does not report a version" : "not known (no link)") };
      }
      const cmp = fv && fv !== "0.0.0" ? BI.compare(fv, b.version) : null;
      const word = cmp == null ? "" : cmp > 0 ? " — the file is newer" : cmp < 0 ? " — the file is older" : " — the same version";
      return { cmp, text: "On the board: Oxipilot " + b.version + " · In the file: " + fileText + word };
    }

    function boardCard() {
      const fw = firmwareLine() || "";
      const b = onBoard();
      let h;
      if (linked()) {
        h = row("Connected board", b && BI.label(b) ? esc(BI.label(b)) + ", running" : "Oxipilot firmware, running", "good");
        h += row("Firmware check", !fw ? "waiting for the board's report" : /MISMATCH/i.test(fw) ? "✗ failed: flash the firmware again" : /crc ok/i.test(fw) ? "✓ OK" : esc(fw.replace(/^firmware /i, "")), /MISMATCH/i.test(fw) ? "bad" : "good");
      } else {
        h = row("Connected board", running() ? "restarting for the update" : "none: connect the board (title bar) to flash it", running() ? "" : "warn");
      }
      // Said above when the board names itself.
      if (!(b && b.board)) h += row("Board name", st && st.board ? esc(BI.boardName(st.board)) : "read from its bootloader when you flash");
      return h;
    }

    function imageCard() {
      let h = '<div class="fwpick"><button class="btn primary fwload" id="fw-open"' + (running() ? " disabled" : "") + ">Load firmware file…</button>" +
        '<span class="mono">' + esc(file ? file.path.split(/[\\/]/).pop() : "no file loaded") + "</span></div>";
      if (!file) return h + '<div class="pnote">The Oxipilot firmware file for your board (.img).</div>';
      if (file.error) return h + '<div class="mbad">This is not a firmware file OxiDeck can flash: ' + esc(file.error) + ". Load another file.</div>";
      const i = file.image;
      const ok = i.kind === "image" && i.stamp_ok && i.sha_ok;
      const kb = Math.round(i.file_len / 1024);
      h += row("Firmware", "Oxipilot " + esc(BI.plain(i.version) || i.version) + " for " + esc(i.mcu) + " boards · " + kb + " KB", "");
      const vs = versus();
      if (vs) h += row("Version", esc(vs.text), vs.cmp == null ? "" : vs.cmp > 0 ? "good" : "warn");
      h += row("File check", ok ? "✓ file OK" : i.kind !== "image" ? "✗ not a flashable image (a bare firmware)" : "✗ the file is damaged: download it again", ok ? "good" : "bad");
      h += '<details class="fwdetails"><summary>Details</summary>' +
        row("Chip", esc(i.mcu) + " (" + hex(i.dev_id) + ")") + row("Flash layout", hex(i.layout_id)) +
        row("Board", i.board_class === 0 ? "any board with this chip" : i.board_class == null ? "-" : "class " + i.board_class) +
        row("Needs bootloader", esc(i.min_oxiboot ? "at least " + i.min_oxiboot : "any")) +
        row("Firmware CRC-32", i.stamp_crc == null ? "none" : (i.stamp_ok ? "✓ " : "✗ ") + i.stamp_crc.toString(16).padStart(8, "0")) +
        row("SHA-256", i.sha256 ? (i.sha_ok ? "✓ " : "✗ ") + '<span class="mono" title="' + esc(i.sha256) + '">' + esc(i.sha256.slice(0, 16)) + "…</span>" : "none") +
        row("File", '<span class="mono">' + esc(file.path) + "</span>") + "</details>";
      return h;
    }

    // Why Flash is not available now, in words (5.1.3.11.4.5), or "".
    function blocked() {
      if (running()) return "";
      if (!file || !file.image) return "load a firmware file first";
      if (file.image.kind !== "image") return "this file is not a flashable firmware image";
      if (!file.image.stamp_ok || !file.image.sha_ok) return "the file is damaged: download it again";
      if (armed()) return "the vehicle is armed: land and disarm first";
      return "";
    }

    function progress() {
      if (!st || st.phase === "Idle") return null;
      if (st.phase === "Done") return { pct: 100, label: "Done: the new firmware runs and your settings are kept.", cls: "good", at: STEPS.length };
      const at = ORDER.indexOf(running() ? st.phase : st.stopped_in);
      let pct = 0;
      for (let k = 0; k < Math.max(0, at); k++) pct += STEPS[k][3];
      if (st.phase === "Writing" && st.total) pct += STEPS[3][3] * (st.sent / st.total);
      pct = Math.min(99, Math.floor(pct));
      if (running()) {
        let label = STEPS[at][2];
        if (st.phase === "Writing" && st.total) label += " " + Math.floor((st.sent / st.total) * 100) + " %";
        if (st.seconds_left != null) label += " · about " + st.seconds_left + " s left";
        return { pct, label, cls: "", at };
      }
      return { pct, label: st.phase === "Cancelled" ? "Stopped." : "Not finished.", cls: "bad", at };
    }

    function flashCard() {
      const why = blocked();
      let h = '<div class="fwgo"><button class="btn fwbtn" id="fw-flash"' + (why || running() ? " disabled" : "") + ">Flash firmware</button>" +
        (running() && st.can_cancel ? '<button class="btn" id="fw-cancel">Stop</button>' : "") +
        '<span class="fwwhy">' + esc(why || (running() ? "do not unplug the board" : "keeps your settings; do not unplug until it says Done")) + "</span></div>";
      if (msg) h += '<div class="mbad">' + esc(msg) + "</div>";
      const p = progress();
      if (p) {
        h += '<div class="fwprog"><div class="fwlabel ' + p.cls + '" aria-live="polite">' + esc(p.label) + "</div>" +
          '<div class="fwbar" role="progressbar" aria-valuemin="0" aria-valuemax="100" aria-valuenow="' + p.pct + '" aria-label="Firmware update"><i style="width:' + p.pct + '%"></i></div>' +
          '<div class="fwmarks">' + STEPS.map(([, name], k) => {
            const done = k < p.at;
            const now = k === p.at && running();
            const bad = k === p.at && !running();
            return '<span class="' + (done ? "good" : now ? "now" : bad ? "bad" : "") + '">' + (done ? "✓ " : now ? "● " : bad ? "✗ " : "– ") + esc(name) + "</span>";
          }).join("") + "</div></div>";
      }
      if (st && st.phase === "Failed" && st.error) h += '<div class="mbad" role="alert">' + esc(st.error) + "</div>";
      if (st && st.phase === "Cancelled" && st.message) h += '<div class="pnote">' + esc(st.message) + "</div>";
      if (st && st.checks && st.checks.length) {
        h += '<details class="fwdetails"' + (st.phase === "Failed" && st.stopped_in === "Checking" ? " open" : "") + "><summary>Details: file against board</summary>" +
          '<table class="fwchecks"><tr><th></th><th>File</th><th>Board' + (st.board ? " (" + esc(st.board) + ")" : "") + "</th><th></th></tr>" +
          st.checks.map((c) => "<tr><td>" + esc(c.item) + '</td><td class="mono">' + esc(c.image) + '</td><td class="mono">' + esc(c.board) + "</td><td>" +
            (c.ok ? '<b class="good">✓</b>' : '<b class="bad">✗ does not match</b>') + "</td></tr>").join("") + "</table></details>";
      }
      return h;
    }

    function recoveryCard() {
      const can = linked() && !armed() && !running();
      const why = !linked() ? "needs the board connected" : armed() ? "the vehicle is armed" : running() ? "an update is running" : "";
      let h = '<ol class="fwrec">' +
        "<li><b>Flash again.</b> After a failed or stopped write the board's bootloader keeps waiting on USB: press <i>Flash firmware</i> above, it is found by itself.</li>" +
        "<li><b>Unplug and plug in.</b> If nothing is found, unplug the USB cable, plug it in again, then press <i>Flash firmware</i>. Use a data cable, not a charge-only one.</li>" +
        "<li><b>Last resort: the chip's built-in loader.</b> If the board does not start at all, its bootloader has to be reinstalled. Hold the board's BOOT button while you plug it in, or restart into the loader here. " +
        "Reinstalling the bootloader is not done from OxiDeck yet: use the tool your board's guide names." +
        '<div class="fwgo"><button class="btn" id="fw-romloader"' + (can ? "" : " disabled") + ">Restart into the chip's loader…</button><span class=\"fwwhy\">" + esc(why) + "</span></div></li></ol>";
      h += '<details class="fwdetails"><summary>For developers</summary>' +
        '<div class="fwdev"><span>Restart into the bootloader and wait on USB (for a command-line tool)</span><button class="btn" id="fw-bootloader"' + (can ? "" : " disabled") + ">Restart into bootloader…</button></div>" +
        '<div class="fwdev"><span>Board image (.oxb)</span><code>dfu-util -d 1209:0001 -a board -D board.oxb</code></div>' +
        '<div class="fwdev"><span>Bootloader itself</span><code>planned behind Developer tools</code></div>' +
        '<div class="fwdev"><span>Cube Orange with its shipped bootloader (.apj)</span><code>oxipilot tools/bench/cube-flash.sh</code></div>' +
        '<div class="fwusb"><button class="btn" id="fw-usb" aria-expanded="' + (usbList ? "true" : "false") + '">' + (usbList ? "Hide USB devices" : "Show USB devices") + "</button>" +
        (usbList ? '<button class="btn" id="fw-usb-again">List again</button>' : "") + "</div>" +
        (usbList ? '<pre class="fwusblist mono">' + esc(usbList.join("\n")) + "</pre>" : "") + "</details>";
      return h;
    }

    function render() {
      if (sectionShown() !== "firmware") return;
      const k = JSON.stringify([file, st, msg, blocked(), running(), usbList, linked(), armed(), firmwareLine(), BI.get()]);
      if (k === shownKey) return;
      shownKey = k;
      $("fw-board").innerHTML = boardCard();
      $("fw-image").innerHTML = imageCard();
      $("fw-flash").innerHTML = flashCard();
      $("fw-recovery").innerHTML = recoveryCard();
    }

    async function poll() {
      const s = await window.OxiBridge.firmwareStatus();
      if (s) st = s;
      render();
    }
    setInterval(() => { if (sectionShown() === "firmware" || running()) poll(); }, 300);

    async function restartInto(kind, title, text) {
      if (armed()) { msg = "Not sent: the vehicle is armed. Land and disarm first."; render(); return; }
      const ok = window.OxiDialog && await window.OxiDialog.confirm({ title, danger: true, confirm: "Restart", text,
        rows: [["Vehicle", linked() ? "disarmed, connected" : "no link", linked() ? "" : "warn"]] });
      if (!ok) return;
      const err = await window.OxiBridge.command({ kind });
      msg = err ? "Not done: " + err : "";
      render();
    }

    document.addEventListener("click", async (e) => {
      const t = e.target;
      if (t.id === "fw-open") {
        msg = "";
        const r = await window.OxiBridge.firmwareOpen();
        if (r) file = r;
        else if (window.OxiBridge.kind !== "tauri") msg = "Loading a file needs the OxiDeck app.";
        render();
      }
      if (t.id === "fw-cancel") { await window.OxiBridge.firmwareCancel(); poll(); }
      if (t.id === "fw-usb") {
        usbList = usbList ? null : await window.OxiBridge.firmwareUsbList();
        render();
        const b = document.getElementById("fw-usb");
        if (b) b.focus();
      }
      if (t.id === "fw-usb-again") { usbList = await window.OxiBridge.firmwareUsbList(); render(); }
      if (t.id === "fw-romloader") {
        restartInto("reboot_rom_loader", "RESTART INTO THE CHIP'S LOADER",
          "Only to reinstall the board's bootloader. The board stops its firmware and waits in the chip's built-in loader; OxiDeck cannot write through it yet. A wrong write there can leave the board unable to start until the bootloader is written again (the BOOT button always reaches the loader).");
      }
      if (t.id === "fw-bootloader") {
        restartInto("reboot_oxiboot", "RESTART INTO THE BOOTLOADER",
          "The board stops its firmware and waits in its bootloader on USB, for a command-line tool. To update the firmware, use Flash firmware instead. Unplug and plug in the board to leave it.");
      }
      if (t.id === "fw-flash") {
        const why = blocked();
        if (why) { msg = "Not sent: " + why + "."; render(); return; }
        const i = file.image;
        // An older or the same version is asked about plainly, not refused.
        const vs = versus() || { cmp: null };
        const b = onBoard();
        const down = vs.cmp != null && vs.cmp < 0, same = vs.cmp === 0;
        const ok = window.OxiDialog && await window.OxiDialog.confirm({
          title: down ? "FLASH AN OLDER VERSION?" : same ? "FLASH THE SAME VERSION AGAIN?" : "FLASH THE FIRMWARE", danger: true,
          confirm: down ? "Flash the older version" : same ? "Flash it again" : "Flash",
          text: (down ? "The file is older than the firmware on the board (Oxipilot " + b.version + "). Flash it only if you mean to go back to it. "
            : same ? "The board already runs this version (Oxipilot " + b.version + "). Flashing it again is only needed to repair it. " : "") +
            "The board restarts, the new firmware is written and checked, then it starts. Your settings are kept. Do not unplug the board until it says Done.",
          rows: [["In the file", "Oxipilot " + (BI.plain(i.version) || i.version) + " for " + i.mcu + " boards"],
            ["On the board", b && b.version ? "Oxipilot " + b.version : "not known", down || same ? "warn" : ""],
            ["Vehicle", linked() ? "disarmed, connected" : "no link (a waiting bootloader is found by itself)", linked() ? "" : "warn"]],
        });
        if (!ok) return;
        msg = await window.OxiBridge.firmwareFlash();
        if (msg && !/^not sent/i.test(msg)) msg = "Not sent: " + msg;
        poll();
      }
    });

    return {
      update(f, armedLatch) { frame = f; armedSeen = !!armedLatch; render(); },
      // A flash is under way: the board is off its serial port meanwhile.
      busy: running,
    };
  }
  return { create };
})();

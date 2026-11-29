// SPDX-License-Identifier: GPL-3.0-or-later
// SETUP -> Firmware update (the back end's flash.rs, fwimage.rs, dfu.rs).
// 1 IMAGE: choose an .img, see what it is (chip, layout, size, CRC).
// 2 FLASH: one press restarts the board into OxiBoot, finds it on USB,
//   checks its identity against the image, writes, and waits for the link.
// Refused while armed; every state and error said in words, with what to
// do (MIL-STD-1472H 5.1.2.1.6.11, 5.1.2.1.6.13); a critical dialog before
// the flash (5.7.19.3.1); progress and the time left (5.1.2.1.6.8.2).
"use strict";

window.OxiFirmware = (function () {
  const esc = (t) => String(t).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" }[c]));
  const hex = (v) => (v == null ? "-" : "0x" + Number(v).toString(16));
  const STEPS = [
    ["Restarting", "Restart into OxiBoot"],
    ["Finding", "Find OxiBoot on USB"],
    ["Checking", "Check the image against the board"],
    ["Writing", "Write the image"],
    ["Reconnecting", "Board restarts, link comes back"],
  ];
  const ORDER = STEPS.map(([p]) => p);

  function create(sectionShown) {
    const $ = (id) => document.getElementById(id);
    let file = null;          // {path, image, error}
    let st = null;            // the back end's flash status
    let frame = null, armedSeen = false;
    let msg = "";             // a refusal before anything was sent
    let usbList = null;       // "Show USB devices": the back end's lines, or null (closed)
    let shownKey = "";

    const linked = () => !!frame && frame.source !== "none" && frame.link === "Connected";
    const running = () => !!st && ORDER.includes(st.phase);

    function row(k, v, cls) {
      return '<div class="prow"><span>' + esc(k) + '</span><b class="' + (cls || "") + '">' + v + "</b></div>";
    }

    function imageCard() {
      let h = '<div class="fwpick"><button class="btn primary" id="fw-open"' + (running() ? " disabled" : "") + ">Choose image…</button>" +
        '<span class="mono">' + esc(file ? file.path : "no file chosen") + "</span></div>";
      if (!file) {
        h += '<div class="pnote">An Oxipilot firmware image (<span class="mono">.img</span>, made by <span class="mono">fwstamp pack</span>) for this board\'s chip and flash layout.</div>';
        return h;
      }
      if (file.error) return h + '<div class="mbad">' + esc(file.error) + ". Choose another file.</div>";
      const i = file.image;
      h += row("Kind", i.kind === "image" ? "firmware image (OxiBoot takes it)" : "bare stamped firmware: OxiBoot takes only a packed image", i.kind === "image" ? "good" : "bad");
      h += row("Version", esc(i.version));
      h += row("Chip", esc(i.mcu) + " (" + hex(i.dev_id) + ")");
      h += row("Flash layout", hex(i.layout_id));
      h += row("Board", i.board_class === 0 ? "any board with this chip (its pins come from the board image)" : i.board_class == null ? "-" : "class " + i.board_class);
      if (i.vehicles.length) h += row("Vehicles", esc(i.vehicles.join(", ")));
      h += row("Needs OxiBoot", esc(i.min_oxiboot ? "at least " + i.min_oxiboot : "any"));
      h += row("Size", i.file_len.toLocaleString("en") + " bytes (firmware " + i.firmware_len.toLocaleString("en") + ")");
      h += row("Firmware CRC-32", i.stamp_crc == null ? "no stamp" : (i.stamp_ok ? "✓ " : "✗ ") + i.stamp_crc.toString(16).padStart(8, "0") + (i.stamp_ok ? " matches" : " does NOT match: the file is damaged"), i.stamp_ok ? "good" : "bad");
      if (i.sha256) h += row("SHA-256", (i.sha_ok ? "✓ " : "✗ ") + '<span class="mono fwsha" title="' + esc(i.sha256) + '">' + esc(i.sha256.slice(0, 16)) + "…</span>" + (i.sha_ok ? " matches" : " does NOT match: the file is damaged"), i.sha_ok ? "good" : "bad");
      return h;
    }

    // Why Flash is not available now, in words (5.1.3.11.4.5), or "".
    function blocked() {
      if (running()) return "";
      if (!file || !file.image) return "choose an image first";
      if (file.image.kind !== "image") return "this file is not a packed image";
      if (!file.image.stamp_ok) return "the image's CRC does not match: the file is damaged";
      if (file.image.kind === "image" && !file.image.sha_ok) return "the image's SHA-256 does not match: the file is damaged";
      if (frame && frame.armed) return "the vehicle is armed: land and disarm first";
      if (!linked() && armedSeen) return "the vehicle was last seen armed: reconnect and disarm first";
      return "";
    }

    function stepMark(p) {
      if (!st || st.phase === "Idle") return ["–", ""];
      const at = ORDER.indexOf(st.phase), me = ORDER.indexOf(p);
      if (st.phase === "Done") return ["✓ done", "good"];
      if (at >= 0) return me < at ? ["✓ done", "good"] : me === at ? ["● now", "now"] : ["–", ""];
      // Failed or cancelled: the back end says in which step.
      const stopAt = ORDER.indexOf(st.stopped_in);
      if (me < stopAt) return ["✓ done", "good"];
      if (me === stopAt) return [st.phase === "Cancelled" ? "■ stopped" : "✗ failed", "bad"];
      return ["–", ""];
    }

    function flashCard() {
      const why = blocked();
      let h = '<div class="fwgo"><button class="btn fwbtn" id="fw-flash"' + (why || running() ? " disabled" : "") + ">Flash</button>" +
        (running() && st.can_cancel ? '<button class="btn" id="fw-cancel">Cancel</button>' : "") +
        '<span class="fwwhy">' + esc(why || (running() ? "running: do not unplug the board" : "restarts the board into OxiBoot, writes, and reconnects")) + "</span></div>";
      if (msg) h += '<div class="mbad">' + esc(msg) + "</div>";
      h += '<ol class="fwsteps" aria-live="polite">';
      for (const [p, label] of STEPS) {
        const [m, cls] = stepMark(p);
        let extra = "";
        if (p === "Writing" && st && st.total && (st.phase === "Writing" || st.sent > 0)) {
          const pct = Math.floor((st.sent / st.total) * 100);
          extra = '<div class="fwbar" role="progressbar" aria-valuemin="0" aria-valuemax="100" aria-valuenow="' + pct + '" aria-label="Written"><i style="width:' + pct + '%"></i></div>' +
            '<small class="mono">' + st.sent.toLocaleString("en") + " / " + st.total.toLocaleString("en") + " bytes · " + pct + " %" +
            (st.phase === "Writing" && st.seconds_left != null ? " · about " + st.seconds_left + " s left" : "") + "</small>";
        }
        if ((p === "Finding" || p === "Reconnecting") && st && st.phase === p && st.seconds_left != null) extra = '<small class="mono">' + st.seconds_left + " s left</small>";
        if (p === "Checking" && st && st.checks && st.checks.length) {
          extra = '<table class="fwchecks"><tr><th>Item</th><th>Image</th><th>Board' + (st.board ? " (" + esc(st.board) + ")" : "") + "</th><th></th></tr>" +
            st.checks.map((c) => "<tr><td>" + esc(c.item) + '</td><td class="mono">' + esc(c.image) + '</td><td class="mono">' + esc(c.board) + "</td><td>" +
              (c.ok ? '<b class="good">✓ fits</b>' : '<b class="bad">✗ does not fit</b>') + "</td></tr>").join("") + "</table>";
        }
        h += '<li class="' + cls + '"><span class="fwmark">' + m + "</span><b>" + esc(label) + "</b>" + extra + "</li>";
      }
      h += "</ol>";
      if (st && st.message && st.phase !== "Idle") h += '<div class="pnote' + (st.phase === "Done" ? " fwdone" : "") + '">' + esc(st.message) + "</div>";
      if (st && st.phase === "Failed" && st.error) h += '<div class="mbad" role="alert"><b>Not finished.</b> ' + esc(st.error) + "</div>";
      h += '<div class="fwusb"><button class="btn" id="fw-usb" aria-expanded="' + (usbList ? "true" : "false") + '">' + (usbList ? "Hide USB devices" : "Show USB devices") + "</button>" +
        (usbList ? '<button class="btn" id="fw-usb-again">List again</button>' : "") + "<span>what OxiDeck sees on USB; each 1209:0001 device says whether it is OxiBoot</span></div>";
      if (usbList) h += '<pre class="fwusblist mono">' + esc(usbList.join("\n")) + "</pre>";
      h += '<div class="pnote">The board\'s parameters are kept. OxiBoot checks the image twice: its identity before erasing anything, its hash after writing; a cut-off write leaves OxiBoot on USB for a new one, never a half-written firmware.</div>';
      return h;
    }

    function laterCard() {
      const line = (k, why) => '<div class="fwlater"><span>' + esc(k) + "</span><span>" + esc(why) + '</span><span class="chip gap">LATER</span></div>';
      return line("Board image (.oxb, DFU alt 1)", "today: dfu-util -d 1209:0001 -a board -D board.oxb") +
        line("OxiBoot itself (DFU alt 2)", "planned behind Developer tools only") +
        line("Cube Orange with its shipped bootloader (.apj)", "today: oxipilot tools/bench/cube-flash.sh") +
        '<div class="pnote">These need their own checks and confirmations; they are not offered here yet.</div>';
    }

    function render() {
      if (sectionShown() !== "firmware") return;
      const k = JSON.stringify([file, st, msg, blocked(), running(), usbList]);
      if (k === shownKey) return;
      shownKey = k;
      $("fw-image").innerHTML = imageCard();
      $("fw-flash").innerHTML = flashCard();
      if (!$("fw-later").innerHTML) $("fw-later").innerHTML = laterCard();
    }

    async function poll() {
      const s = await window.OxiBridge.firmwareStatus();
      if (s) st = s;
      render();
    }
    setInterval(() => { if (sectionShown() === "firmware" || running()) poll(); }, 300);

    document.addEventListener("click", async (e) => {
      const t = e.target;
      if (t.id === "fw-open") {
        msg = "";
        const r = await window.OxiBridge.firmwareOpen();
        if (r) file = r;
        else if (window.OxiBridge.kind !== "tauri") msg = "Choosing a file needs the OxiDeck app.";
        render();
      }
      if (t.id === "fw-usb") {
        usbList = usbList ? null : await window.OxiBridge.firmwareUsbList();
        render();
        const b = document.getElementById("fw-usb");
        if (b) b.focus();
      }
      if (t.id === "fw-usb-again") { usbList = await window.OxiBridge.firmwareUsbList(); render(); }
      if (t.id === "fw-cancel") { await window.OxiBridge.firmwareCancel(); poll(); }
      if (t.id === "fw-flash") {
        const why = blocked();
        if (why) { msg = "Not sent: " + why + "."; render(); return; }
        const i = file.image;
        const ok = window.OxiDialog && await window.OxiDialog.confirm({
          title: "FLASH THE FIRMWARE", danger: true, confirm: "Flash",
          text: "The board restarts into OxiBoot, the image is written and checked, then the new firmware starts. Do not unplug the board until the link is back. The parameters are kept.",
          rows: [["Image", i.version + " · " + i.mcu], ["File", file.path], ["Vehicle", linked() ? (frame.armed ? "ARMED" : "disarmed, connected") : "no link (OxiBoot may already be on USB)", linked() && !frame.armed ? "" : "warn"]],
        });
        if (!ok) return;
        msg = await window.OxiBridge.firmwareFlash();
        if (msg && !/^not sent/i.test(msg)) msg = "Not sent: " + msg;
        poll();
      }
    });

    return {
      update(f, armedLatch) { frame = f; armedSeen = !!armedLatch; render(); },
    };
  }
  return { create };
})();

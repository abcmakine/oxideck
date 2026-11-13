// SPDX-License-Identifier: GPL-3.0-or-later
// Canlı grafik şeridi: irtifa, dikey hız, roll/pitch — son 30 s.
// Bağımlılıksız canvas çizimi; geçmişte gezinirken imleç çizgisi gösterir.
"use strict";

window.OxiCharts = (function () {
  const WINDOW_S = 30;

  function create(canvas) {
    const g = canvas.getContext("2d");
    let w = 0, h = 0, dpr = 1;
    const css = (n) => getComputedStyle(document.documentElement).getPropertyValue(n).trim();

    function resize() {
      dpr = window.devicePixelRatio || 1;
      w = canvas.clientWidth; h = canvas.clientHeight;
      canvas.width = Math.max(1, Math.round(w * dpr));
      canvas.height = Math.max(1, Math.round(h * dpr));
    }
    new ResizeObserver(resize).observe(canvas);
    resize();

    const lanes = [
      { title: "Height (m)", series: [{ key: (f) => -f.pos_ned_m[2], color: "--c-alt" }], min: 0, max: 6 },
      { title: "Climb (m/s)", series: [{ key: (f) => -f.vel_ned_mps[2], color: "--c-vs" }], min: -1.5, max: 1.5, zero: true },
      { title: "Roll / pitch (°)", series: [
        { key: (f) => f.roll_rad * 57.2958, color: "--c-roll" },
        { key: (f) => f.pitch_rad * 57.2958, color: "--c-pitch" }], min: -10, max: 10, zero: true },
    ];

    // frames: zaman sıralı kare dizisi; cursorUs: geçmişte gezinirken seçili an (yoksa null)
    function draw(frames, cursorUs) {
      g.setTransform(dpr, 0, 0, dpr, 0, 0);
      g.clearRect(0, 0, w, h);
      if (!frames.length) return;
      const endUs = frames[frames.length - 1].time_us;
      const startUs = endUs - WINDOW_S * 1e6;
      const padL = 112, padR = 8;
      const laneH = h / lanes.length;
      const x = (t) => padL + (t - startUs) / (WINDOW_S * 1e6) * (w - padL - padR);
      // görünen pencerenin ilk karesi (ikili arama)
      let lo = 0, hi = frames.length - 1;
      while (lo < hi) { const m = (lo + hi) >> 1; if (frames[m].time_us < startUs) lo = m + 1; else hi = m; }

      g.font = "10px Segoe UI, sans-serif";
      lanes.forEach((lane, li) => {
        const top = li * laneH, bot = top + laneH;
        // ölçek: pencere içi en büyük değere göre genişler, varsayılan aralığın altına inmez
        let mn = lane.min, mx = lane.max;
        for (let i = lo; i < frames.length; i++) for (const s of lane.series) {
          const v = s.key(frames[i]); if (v < mn) mn = v; if (v > mx) mx = v;
        }
        const y = (v) => bot - 6 - (v - mn) / (mx - mn || 1) * (laneH - 14);
        g.strokeStyle = css("--line-soft"); g.lineWidth = 1;
        g.beginPath(); g.moveTo(0, bot - 0.5); g.lineTo(w, bot - 0.5); g.stroke();
        if (lane.zero) { g.strokeStyle = css("--line"); g.beginPath(); g.moveTo(padL, y(0)); g.lineTo(w - padR, y(0)); g.stroke(); }
        g.fillStyle = css("--text-dim");
        g.fillText(lane.title, 10, top + 14);
        g.fillStyle = css("--text-faint");
        g.fillText(mx.toFixed(1), 10, top + 28);
        g.fillText(mn.toFixed(1), 10, bot - 6);
        // son değer
        const lf = frames[frames.length - 1];
        lane.series.forEach((s, si) => {
          g.fillStyle = css(s.color);
          g.fillText(s.key(lf).toFixed(2), 60, top + 28 + si * 12);
        });
        for (const s of lane.series) {
          g.strokeStyle = css(s.color); g.lineWidth = 1.4;
          g.beginPath();
          for (let i = lo; i < frames.length; i++) {
            const px = x(frames[i].time_us), py = y(s.key(frames[i]));
            if (i === lo) g.moveTo(px, py); else g.lineTo(px, py);
          }
          g.stroke();
        }
      });
      // saniye işaretleri
      g.fillStyle = css("--text-faint");
      for (let s = 0; s <= WINDOW_S; s += 5) {
        const px = padL + s / WINDOW_S * (w - padL - padR);
        g.fillRect(px, h - 3, 1, 3);
      }
      if (cursorUs != null && cursorUs >= startUs) {
        g.strokeStyle = css("--accent"); g.lineWidth = 1;
        g.beginPath(); g.moveTo(x(cursorUs), 0); g.lineTo(x(cursorUs), h); g.stroke();
      }
    }
    return { draw };
  }
  return { create };
})();

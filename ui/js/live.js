// SPDX-License-Identifier: GPL-3.0-or-later
// Live views of the configurator SETUP pages (docs/configurator-design.md
// 3.1, 3.5, phase P2):
//   - the Overview's 3D attitude (the FLY view's model, the quad or the
//     plane for a fixed wing, turned by the vehicle's ATTITUDE), with
//     roll, pitch and yaw as digits;
//   - the Sensors page's live gyro graph (ATTITUDE roll/pitch/yaw speed,
//     10 s window, pause, fixed scale).
// Each draws only while its page is shown. Missing or old data is said in
// words and the view is dimmed (MIL-STD-1472H 5.12.3.4.15.1).
"use strict";

window.OxiLive = (function () {
  const T = window.THREE;
  const RAD2DEG = 180 / Math.PI;
  const OLD_US = 1e6;         // attitude older than this is not live
  const GRAPH_S = 10;         // gyro graph window
  const css = (n) => getComputedStyle(document.documentElement).getPropertyValue(n).trim();
  const $ = (id) => document.getElementById(id);

  // ---------- 3D attitude ----------
  function attitude(canvas, ui) {
    let renderer = null, scene, camera, model, ok = false;
    try {
      renderer = new T.WebGLRenderer({ canvas, antialias: true, alpha: true });
      scene = new T.Scene();
      camera = new T.PerspectiveCamera(35, 1, 0.1, 100);
      // Behind and above the vehicle, looking at it: the nose points away
      // from the viewer at zero yaw (an egocentric start, 5.2.2.14.1.2).
      camera.position.set(0, 1.8, 3.4);
      camera.lookAt(0, 0, 0);
      scene.add(new T.HemisphereLight(0xdfe6f0, 0x2a2b30, 0.9));
      const sun = new T.DirectionalLight(0xffffff, 1.1);
      sun.position.set(2, 4, 3);
      scene.add(sun);
      // The FLY view's model for this vehicle class: a plane or the quad.
      const VC = window.OxiVehicleClass;
      const makeModel = (cls) => {
        const m = window.OxiViewport.buildModel(cls, new T.Color(css("--accent") || "#3DD6F5"));
        m.scale.setScalar(4);
        m.rotation.order = "YXZ";   // yaw, then pitch, then roll (intrinsic)
        return m;
      };
      model = makeModel(VC.get());
      scene.add(model);
      VC.onChange((cls) => {
        const next = makeModel(cls);
        next.rotation.copy(model.rotation);
        scene.remove(model);
        model = next;
        scene.add(model);
        dirty = true;
      });
      // A level ring under the vehicle: the reference the tilt is read against.
      const ring = new T.Mesh(new T.RingGeometry(1.45, 1.5, 64), new T.MeshBasicMaterial({ color: new T.Color(css("--text-dim") || "#888"), side: T.DoubleSide }));
      ring.rotation.x = -Math.PI / 2;
      ring.position.y = -0.35;
      scene.add(ring);
      if (window.OxiTheme) window.OxiTheme.onChange(() => ring.material.color.set(css("--text-dim") || "#888"));
      ok = true;
    } catch (e) {
      ui.note.textContent = "3D view not available here (WebGL): the digits below still follow the vehicle.";
    }
    let yaw0 = 0, last = null, dirty = true;
    ui.zero.addEventListener("click", () => { if (last) { yaw0 = last.yaw_rad; dirty = true; } });

    function resize() {
      if (!ok) return;
      const w = canvas.clientWidth, h = canvas.clientHeight;
      if (!w || !h) return;
      renderer.setPixelRatio(window.devicePixelRatio || 1);
      renderer.setSize(w, h, false);
      camera.aspect = w / h;
      camera.updateProjectionMatrix();
      dirty = true;
    }
    new ResizeObserver(resize).observe(canvas);

    const fresh = (f) => !!f && f.source !== "none" && f.link === "Connected" && f.attitude_us > 0 && f.time_us - f.attitude_us <= OLD_US;
    function update(f) {
      last = f;
      const on = fresh(f);
      ui.box.classList.toggle("stale", !on);
      const deg = (r) => (r * RAD2DEG).toFixed(1) + "°";
      ui.roll.textContent = on ? deg(f.roll_rad) : "--";
      ui.pitch.textContent = on ? deg(f.pitch_rad) : "--";
      const h = ((f.yaw_rad * RAD2DEG) % 360 + 360) % 360;
      ui.yaw.textContent = on ? String(Math.round(h) % 360).padStart(3, "0") + "°" : "---";
      if (!ok) return;
      ui.note.textContent = on ? "" : !f || f.source === "none" ? "No link: connect to see the vehicle's attitude." : "No current attitude from the vehicle (ATTITUDE older than 1 s).";
      if (on) {
        model.rotation.set(f.pitch_rad, -(f.yaw_rad - yaw0), -f.roll_rad);
        dirty = true;
      }
    }
    function draw() {
      if (!ok || !dirty) return;
      dirty = false;
      renderer.render(scene, camera);
    }
    return { update, draw, resize };
  }

  // ---------- gyro graph ----------
  const AXES = [["Roll", "--c-roll"], ["Pitch", "--c-pitch"], ["Yaw", "--c-vs"]];
  function gyroGraph(canvas, ui) {
    const g = canvas.getContext("2d");
    const pts = [];             // [t_s, roll, pitch, yaw] in deg/s
    let lastAtt = 0, paused = false, scale = 100, w = 0, h = 0, dpr = 1, dirty = true, stale = true;
    function resize() {
      dpr = window.devicePixelRatio || 1;
      w = canvas.clientWidth; h = canvas.clientHeight;
      canvas.width = Math.max(1, Math.round(w * dpr));
      canvas.height = Math.max(1, Math.round(h * dpr));
      dirty = true;
    }
    new ResizeObserver(resize).observe(canvas);
    ui.pause.addEventListener("click", () => {
      paused = !paused;
      ui.pause.textContent = paused ? "Resume" : "Pause";
      ui.pause.setAttribute("aria-pressed", String(paused));
      dirty = true;
    });
    ui.scale.addEventListener("change", () => { scale = Number(ui.scale.value) || 100; dirty = true; });

    function update(f) {
      const live = !!f && f.source !== "none" && f.link === "Connected" && f.attitude_us > 0 && f.time_us - f.attitude_us <= OLD_US;
      if (live !== !stale) { stale = !live; dirty = true; }
      ui.box.classList.toggle("stale", stale);
      ui.note.textContent = live ? "" : "No current gyro data from the vehicle (ATTITUDE older than 1 s, or no link).";
      if (!live || paused || f.attitude_us === lastAtt) return;
      lastAtt = f.attitude_us;
      const t = f.attitude_us / 1e6;
      if (pts.length && t < pts[pts.length - 1][0]) pts.length = 0;   // a new source or a restart
      pts.push([t, f.rate_rps[0] * RAD2DEG, f.rate_rps[1] * RAD2DEG, f.rate_rps[2] * RAD2DEG]);
      while (pts.length && pts[0][0] < t - GRAPH_S) pts.shift();
      const p = pts[pts.length - 1];
      for (let i = 0; i < 3; i++) ui.vals[i].textContent = p[i + 1].toFixed(1);
      dirty = true;
    }

    function draw() {
      if (!dirty || !w || !h) return;
      dirty = false;
      g.setTransform(dpr, 0, 0, dpr, 0, 0);
      g.clearRect(0, 0, w, h);
      const left = 44, right = w - 8, top = 8, bottom = h - 22;
      const y = (v) => top + (bottom - top) * (0.5 - Math.max(-1, Math.min(1, v / scale)) / 2);
      // Grid: zero, half and full scale, labelled with their values.
      g.font = "14px " + (css("--font") || "sans-serif");
      g.textAlign = "right"; g.textBaseline = "middle";
      for (const v of [-scale, -scale / 2, 0, scale / 2, scale]) {
        g.strokeStyle = css(v === 0 ? "--grid-major" : "--grid-fine") || "#444";
        g.lineWidth = 1;
        g.beginPath(); g.moveTo(left, Math.round(y(v)) + 0.5); g.lineTo(right, Math.round(y(v)) + 0.5); g.stroke();
        g.fillStyle = css("--text-dim") || "#999";
        g.fillText(String(v), left - 6, y(v));
      }
      g.textAlign = "center"; g.textBaseline = "alphabetic";
      g.fillText("-" + GRAPH_S + " s", left + 18, h - 4);
      g.fillText("now", right - 14, h - 4);
      if (pts.length < 2) return;
      const t1 = pts[pts.length - 1][0];
      const x = (t) => right - (t1 - t) / GRAPH_S * (right - left);
      for (let i = 0; i < 3; i++) {
        g.strokeStyle = css(AXES[i][1]) || "#ccc";
        g.lineWidth = 2;
        g.setLineDash(i === 2 ? [6, 3] : i === 1 ? [2, 2] : []);   // line style as well as colour (5.1.3.1.16)
        g.beginPath();
        pts.forEach((p, k) => (k ? g.lineTo(x(p[0]), y(p[i + 1])) : g.moveTo(x(p[0]), y(p[i + 1]))));
        g.stroke();
      }
      g.setLineDash([]);
    }
    return { update, draw };
  }

  function create(isShown) {
    const att = attitude($("att-canvas"), { box: $("card-attitude"), roll: $("att-roll"), pitch: $("att-pitch"), yaw: $("att-yaw"), zero: $("att-zero"), note: $("att-note") });
    const gyr = gyroGraph($("gyro-canvas"), { box: $("card-livegyro"), pause: $("gyro-pause"), scale: $("gyro-scale"), note: $("gyro-note"),
      vals: [$("gyro-v0"), $("gyro-v1"), $("gyro-v2")] });
    let pending = false;
    return {
      update(f) {
        const s = isShown();
        if (s === "summary") att.update(f);
        if (s === "sensors") gyr.update(f);
        if (s && !pending) {
          pending = true;
          requestAnimationFrame(() => { pending = false; att.draw(); gyr.draw(); });
        }
      },
      // A page shown again redraws at its own size.
      shown() { att.resize(); },
    };
  }
  return { create };
})();

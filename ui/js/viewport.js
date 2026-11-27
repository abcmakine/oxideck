// SPDX-License-Identifier: GPL-3.0-or-later
// 3D view: ground grid, axes, view cube, X-quad model, trail, height line,
// range rings from home and the mission plan. three.js (MIT, vendor/three)
// with our own orbit control.
//
// Camera modes (setCamera):
//   chase  behind the vehicle, turns with its heading
//   top    straight down, north up, like a map; dragging moves the view
//   free   left drag turns, right/middle (or shift) drag moves
// In every mode the wheel zooms and a double click returns to the vehicle.
// The grid follows the view and changes its cell (1, 10, 100 m) with the
// zoom; the model keeps a minimum size on screen.
//
// Coordinates: telemetry is NED (north, east, down). three.js is Y-up:
//   three.x = east, three.y = up (-down), three.z = -north.
"use strict";

window.OxiViewport = (function () {
  const T = window.THREE;
  const MODEL_SCALE = 4; // visual enlargement so a 450 mm frame is visible at 5 m
  const TRAIL_MAX = 4000;
  const RADIUS_MAX = 3000;
  const CHASE_PHI = 1.13; // camera 25 degrees above the horizon

  const nedToThree = (n) => new T.Vector3(n[1], -n[2], -n[0]);

  function css(name) {
    return getComputedStyle(document.documentElement).getPropertyValue(name).trim();
  }

  // The colour is a custom property of style.css (e.g. "--text"); the
  // sprite repaints itself (userData.repaint) when the theme changes.
  function textSprite(text, colorVar, size) {
    // As wide as the text (a 64 px square cut "1000 m" to "00 n").
    const font = "600 40px Segoe UI, sans-serif";
    const c = document.createElement("canvas");
    const g = c.getContext("2d");
    g.font = font;
    const w = Math.max(64, Math.ceil(g.measureText(text).width) + 12);
    c.width = w; c.height = 64;
    const tex = new T.CanvasTexture(c);
    const paint = () => {
      g.clearRect(0, 0, w, 64);
      g.fillStyle = css(colorVar) || "#888";
      g.font = font;
      g.textAlign = "center"; g.textBaseline = "middle";
      g.fillText(text, w / 2, 34);
      tex.needsUpdate = true;
    };
    paint();
    const s = new T.Sprite(new T.SpriteMaterial({ map: tex, depthTest: false, transparent: true }));
    s.scale.set(size * w / 64, size, 1);
    s.userData.repaint = paint;
    s.userData.label = true;
    return s;
  }
  const color = (name) => new T.Color(css(name) || "#888888");

  // --- X-quad modeli -------------------------------------------------------
  function buildQuad(accent) {
    const g = new T.Group();
    const body = new T.MeshStandardMaterial({ color: 0x6b7480, metalness: 0.2, roughness: 0.6 });
    const dark = new T.MeshStandardMaterial({ color: 0x3a3d42, metalness: 0.1, roughness: 0.8 });
    const acc = new T.MeshStandardMaterial({ color: accent, metalness: 0.1, roughness: 0.5 });
    const edge = new T.LineBasicMaterial({ color: 0x15161a });
    const addEdges = (mesh) => {
      const e = new T.LineSegments(new T.EdgesGeometry(mesh.geometry, 30), edge);
      mesh.add(e);
      return mesh;
    };
    const arm = 0.225; // merkezden motora (m)
    // Body plates
    g.add(addEdges(new T.Mesh(new T.BoxGeometry(0.14, 0.035, 0.18), body)));
    const top = addEdges(new T.Mesh(new T.BoxGeometry(0.1, 0.03, 0.12), dark));
    top.position.y = 0.032; g.add(top);
    // Arms (X): the body's forward direction is three -Z
    for (const a of [Math.PI / 4, -Math.PI / 4]) {
      const m = addEdges(new T.Mesh(new T.BoxGeometry(0.02, 0.015, arm * 2), dark));
      m.rotation.y = a; g.add(m);
    }
    // Motors + propeller discs; the front two in the accent color
    const disc = new T.MeshBasicMaterial({ color: color("--text-dim"), transparent: true, opacity: 0.15, side: T.DoubleSide, depthWrite: false });
    const rotors = [];
    for (const [sx, sz] of [[1, -1], [-1, -1], [1, 1], [-1, 1]]) {
      const front = sz < 0;
      const p = new T.Vector3(sx * arm / Math.SQRT2, 0.02, sz * arm / Math.SQRT2);
      const motor = addEdges(new T.Mesh(new T.CylinderGeometry(0.018, 0.018, 0.03, 16), front ? acc : body));
      motor.position.copy(p); g.add(motor);
      const ring = new T.Mesh(new T.TorusGeometry(0.11, 0.004, 6, 40), front ? acc : body);
      ring.rotation.x = Math.PI / 2; ring.position.set(p.x, 0.045, p.z); g.add(ring);
      const d = new T.Mesh(new T.CircleGeometry(0.11, 40), disc);
      d.rotation.x = -Math.PI / 2; d.position.set(p.x, 0.044, p.z); g.add(d);
      rotors.push(d);
    }
    // Direction arrow (nose)
    const cone = new T.Mesh(new T.ConeGeometry(0.025, 0.07, 12), acc);
    cone.rotation.x = -Math.PI / 2; cone.position.set(0, 0.04, -0.11); g.add(cone);
    // Landing gear
    for (const sx of [-1, 1]) {
      const leg = new T.Mesh(new T.BoxGeometry(0.01, 0.06, 0.16), dark);
      leg.position.set(sx * 0.06, -0.045, 0); g.add(leg);
    }
    g.scale.setScalar(MODEL_SCALE);
    g.userData = { rotors, accMat: acc, discMat: disc };
    return g;
  }

  // --- View cube --------------------------------------------------------
  function faceTexture(label, hover) {
    const c = document.createElement("canvas");
    c.width = c.height = 128;
    const g = c.getContext("2d");
    // A face under the pointer is selectable: the accent.
    g.fillStyle = css(hover ? "--accent" : "--bg-2");
    g.fillRect(0, 0, 128, 128);
    g.strokeStyle = css("--line"); g.lineWidth = 4; g.strokeRect(2, 2, 124, 124);
    g.fillStyle = css(hover ? "--on-accent" : "--text");
    g.font = "600 30px Segoe UI, sans-serif";
    g.textAlign = "center"; g.textBaseline = "middle";
    g.fillText(label, 64, 66);
    return new T.CanvasTexture(c);
  }

  // `ui`: { arrow, scale, overlays } - the off-screen arrow, the grid size
  // label, and a selector for the fixed boxes drawn over the view (the
  // primary flight data, compass, traffic list, view cube, control bar...):
  // a scene label whose box on screen falls under one of them is hidden,
  // so it is never shown half covered.
  function create(canvas, cubeCanvas, ui) {
    const renderer = new T.WebGLRenderer({ canvas, antialias: true, alpha: true });
    renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, 2));
    const scene = new T.Scene();
    const camera = new T.PerspectiveCamera(45, 1, 0.05, 30000);

    scene.add(new T.HemisphereLight(0xdfe6f0, 0x2a2b30, 0.9));
    const sun = new T.DirectionalLight(0xffffff, 1.1);
    sun.position.set(6, 12, 4); scene.add(sun);

    // Ground: fine grid + a stronger line every 5 m
    const gridGroup = new T.Group();
    let fine = null, major = null; // rebuilt when the theme changes
    function buildGrid() {
      gridGroup.clear();
      fine = new T.GridHelper(60, 60, color("--grid-fine"), color("--grid-fine"));
      major = new T.GridHelper(60, 12, color("--grid-major"), color("--grid-major"));
      major.position.y = 0.002;
      gridGroup.add(fine, major);
    }
    buildGrid();
    scene.add(gridGroup);

    // World axes (at the origin, the home point): N = north (-Z), E = east (+X), U = up
    const axes = new T.Group();
    // Neutral lines: the letters, not colours, say which axis is which
    // (red and green mean warning and normal in this UI).
    const axisMat = new T.LineBasicMaterial({ color: color("--text-dim"), depthTest: false });
    for (const to of [new T.Vector3(0, 0, -3), new T.Vector3(3, 0, 0), new T.Vector3(0, 3, 0)]) {
      axes.add(new T.Line(new T.BufferGeometry().setFromPoints([new T.Vector3(), to]), axisMat));
    }
    const lk = textSprite("N", "--text", 0.6); lk.position.set(0, 0, -3.4);
    const ld = textSprite("E", "--text", 0.6); ld.position.set(3.4, 0, 0);
    const ly = textSprite("U", "--text", 0.6); ly.position.set(0, 3.4, 0);
    axes.add(lk, ld, ly);
    axes.renderOrder = 2;
    scene.add(axes);

    // Home point ring
    // Home: a square outline, as on the map (waypoints are not square).
    const neutralMat = new T.MeshBasicMaterial({ color: color("--text"), side: T.DoubleSide });
    const home = new T.Mesh(new T.RingGeometry(0.5, 0.6, 4, 1, Math.PI / 4), neutralMat);
    home.rotation.x = -Math.PI / 2; home.position.y = 0.004; scene.add(home);
    const hLabel = textSprite("H", "--text", 0.5); hLabel.position.set(0.8, 0.05, 0.8); scene.add(hLabel);

    // Range rings around home, labelled on the north side.
    const rings = new T.Group();
    const ringMat = new T.LineBasicMaterial({ color: color("--grid-major"), transparent: true, opacity: 0.9 });
    for (const r of [10, 25, 50, 100, 250, 500, 1000]) {
      const pts = [];
      for (let i = 0; i < 128; i++) {
        const a = (i / 128) * 2 * Math.PI;
        pts.push(new T.Vector3(r * Math.sin(a), 0.006, -r * Math.cos(a)));
      }
      rings.add(new T.LineLoop(new T.BufferGeometry().setFromPoints(pts),
        ringMat));
      const l = textSprite(r + " m", "--text-dim", Math.max(0.5, r * 0.05));
      l.position.set(0, Math.max(0.3, r * 0.02), -r);
      rings.add(l);
    }
    scene.add(rings);

    // Mission plan: the route at its heights, a marker and number per item.
    const missionGroup = new T.Group();
    let missionPts = [];
    scene.add(missionGroup);

    // The vehicle's front in the ownship colour; the trail in the track grey.
    const quad = buildQuad(color("--own"));
    scene.add(quad);

    // Trail
    const trailPos = new Float32Array(TRAIL_MAX * 3);
    const trailGeo = new T.BufferGeometry();
    trailGeo.setAttribute("position", new T.BufferAttribute(trailPos, 3));
    trailGeo.setDrawRange(0, 0);
    const trailMat = new T.LineBasicMaterial({ color: color("--track"), transparent: true, opacity: 0.9 });
    const trail = new T.Line(trailGeo, trailMat);
    trail.frustumCulled = false;
    scene.add(trail);
    let trailN = 0;

    // Height line + ground projection
    const dropGeo = new T.BufferGeometry().setFromPoints([new T.Vector3(), new T.Vector3()]);
    const drop = new T.Line(dropGeo, new T.LineDashedMaterial({ color: color("--text-dim"), dashSize: 0.15, gapSize: 0.1 }));
    drop.frustumCulled = false;
    scene.add(drop);
    const shadow = new T.Mesh(new T.RingGeometry(0.25, 0.32, 32), new T.MeshBasicMaterial({ color: color("--text-dim"), side: T.DoubleSide, transparent: true, opacity: 0.6 }));
    shadow.rotation.x = -Math.PI / 2; scene.add(shadow);

    // --- orbit control ---
    const orbit = { target: new T.Vector3(0, 2, 0), theta: Math.PI * 0.25, phi: Math.PI * 0.36, radius: 14 };
    let anim = null;
    function applyCamera() {
      const sp = Math.sin(orbit.phi);
      camera.position.set(
        orbit.target.x + orbit.radius * sp * Math.sin(orbit.theta),
        orbit.target.y + orbit.radius * Math.cos(orbit.phi),
        orbit.target.z + orbit.radius * sp * Math.cos(orbit.theta));
      camera.lookAt(orbit.target);
    }
    function animateTo(theta, phi, radius, target) {
      // turn the shortest way
      let d = theta - orbit.theta;
      while (d > Math.PI) d -= 2 * Math.PI;
      while (d < -Math.PI) d += 2 * Math.PI;
      anim = { t: 0, from: { ...orbit, target: orbit.target.clone() },
        to: { theta: orbit.theta + d, phi, radius: radius || orbit.radius, target: target ? target.clone() : orbit.target.clone() } };
    }

    let cam = "free";
    let lastYaw = 0;
    let gridCell = 0;
    const shortest = (d) => { while (d > Math.PI) d -= 2 * Math.PI; while (d < -Math.PI) d += 2 * Math.PI; return d; };
    const leaveChase = () => {
      if (cam !== "chase") return;
      cam = "free";
      api.onCameraChange && api.onCameraChange(cam);
    };
    let drag = null;
    canvas.addEventListener("contextmenu", (e) => e.preventDefault());
    canvas.addEventListener("pointerdown", (e) => {
      canvas.setPointerCapture(e.pointerId);
      const pan = e.button === 1 || e.button === 2 || e.shiftKey || cam === "top";
      drag = { x: e.clientX, y: e.clientY, pan };
      canvas.classList.add("dragging");
      anim = null;
    });
    canvas.addEventListener("pointermove", (e) => {
      if (!drag) return;
      const dx = e.clientX - drag.x, dy = e.clientY - drag.y;
      drag.x = e.clientX; drag.y = e.clientY;
      if (drag.pan) {
        const s = orbit.radius * 0.0018;
        const right = new T.Vector3().setFromMatrixColumn(camera.matrix, 0);
        const up = new T.Vector3().setFromMatrixColumn(camera.matrix, 1);
        orbit.target.addScaledVector(right, -dx * s).addScaledVector(up, dy * s);
        leaveChase();
        api.follow = false;
        api.onFollowChange && api.onFollowChange(false);
      } else {
        leaveChase();
        orbit.theta -= dx * 0.008;
        orbit.phi = Math.min(Math.PI - 0.01, Math.max(0.01, orbit.phi - dy * 0.008));
      }
    });
    const end = () => { drag = null; canvas.classList.remove("dragging"); };
    canvas.addEventListener("pointerup", end);
    canvas.addEventListener("pointercancel", end);
    canvas.addEventListener("wheel", (e) => {
      e.preventDefault();
      orbit.radius = Math.min(RADIUS_MAX, Math.max(1.5, orbit.radius * Math.exp(e.deltaY * 0.001)));
    }, { passive: false });
    canvas.addEventListener("dblclick", () => {
      api.follow = true;
      api.onFollowChange && api.onFollowChange(true);
    });

    // --- view cube ---
    const cubeRenderer = new T.WebGLRenderer({ canvas: cubeCanvas, antialias: true, alpha: true });
    cubeRenderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, 2));
    cubeRenderer.setSize(120, 120, false);
    const cubeScene = new T.Scene();
    const cubeCam = new T.PerspectiveCamera(30, 1, 0.1, 50);
    // BoxGeometry face order: +X, -X, +Y, -Y, +Z, -Z.
    // World: +X east = RIGHT, +Y = TOP, -Z north = FRONT (with the nose pointing north you see the front)
    const faces = [
      { label: "RIGHT", theta: Math.PI / 2, phi: Math.PI / 2 },
      { label: "LEFT", theta: -Math.PI / 2, phi: Math.PI / 2 },
      { label: "TOP", theta: 0, phi: 0.0001 },
      { label: "BOTTOM", theta: 0, phi: Math.PI - 0.0001 },
      { label: "BACK", theta: 0, phi: Math.PI / 2 },
      { label: "FRONT", theta: Math.PI, phi: Math.PI / 2 },
    ];
    const faceMats = faces.map((f) => new T.MeshBasicMaterial({ map: faceTexture(f.label, false) }));
    const cube = new T.Mesh(new T.BoxGeometry(1.6, 1.6, 1.6), faceMats);
    const cubeLineMat = new T.LineBasicMaterial({ color: color("--text-dim") });
    cube.add(new T.LineSegments(new T.EdgesGeometry(cube.geometry), cubeLineMat));
    cubeScene.add(cube);
    // compass ring under the cube
    const compass = new T.Mesh(new T.RingGeometry(1.25, 1.4, 48), new T.MeshBasicMaterial({ color: color("--text-dim"), side: T.DoubleSide }));
    compass.rotation.x = -Math.PI / 2; compass.position.y = -0.85; cubeScene.add(compass);
    const nLbl = textSprite("N", "--text", 0.5); nLbl.position.set(0, -0.85, -1.6); cubeScene.add(nLbl);

    const ray = new T.Raycaster();
    let hoverFace = -1;
    function pickFace(e) {
      const r = cubeCanvas.getBoundingClientRect();
      const p = new T.Vector2(((e.clientX - r.left) / r.width) * 2 - 1, -((e.clientY - r.top) / r.height) * 2 + 1);
      ray.setFromCamera(p, cubeCam);
      const hit = ray.intersectObject(cube, false)[0];
      return hit ? hit.face.materialIndex : -1;
    }
    function setHover(i) {
      if (i === hoverFace) return;
      if (hoverFace >= 0) { faceMats[hoverFace].map.dispose(); faceMats[hoverFace].map = faceTexture(faces[hoverFace].label, false); }
      if (i >= 0) { faceMats[i].map.dispose(); faceMats[i].map = faceTexture(faces[i].label, true); }
      hoverFace = i;
    }
    cubeCanvas.addEventListener("pointermove", (e) => setHover(pickFace(e)));
    cubeCanvas.addEventListener("pointerleave", () => setHover(-1));
    cubeCanvas.addEventListener("click", (e) => {
      const i = pickFace(e);
      if (i >= 0) animateTo(faces[i].theta, faces[i].phi);
    });

    function resize() {
      const w = canvas.clientWidth, h = canvas.clientHeight;
      if (!w || !h) return;
      renderer.setSize(w, h, false);
      camera.aspect = w / h;
      camera.updateProjectionMatrix();
    }
    new ResizeObserver(resize).observe(canvas);
    resize();

    let lastPos = null;
    let spin = 0;
    const api = {
      follow: true,
      onFollowChange: null,
      onCameraChange: null,
      camera() { return cam; },
      setCamera(m) {
        cam = m;
        if (m === "chase") {
          api.follow = true;
          animateTo(-lastYaw, CHASE_PHI, Math.min(orbit.radius, 25), lastPos || orbit.target);
        } else if (m === "top") {
          api.follow = true;
          animateTo(0, 0.0001, Math.max(orbit.radius, 20), lastPos || orbit.target);
        }
        api.onFollowChange && api.onFollowChange(api.follow);
        api.onCameraChange && api.onCameraChange(cam);
      },
      // points: [{ n, e, alt }] in the local frame (home at the origin).
      setMission(points) {
        missionPts = points;
        missionGroup.clear();
        if (!points || points.length === 0) return;
        const at = points.map((p) => new T.Vector3(p.e, p.alt, -p.n));
        missionGroup.add(new T.Line(new T.BufferGeometry().setFromPoints(at),
          new T.LineBasicMaterial({ color: color("--route") })));
        at.forEach((p, i) => {
          const m = new T.Mesh(new T.OctahedronGeometry(0.35), new T.MeshBasicMaterial({ color: color("--text") }));
          m.position.copy(p);
          const l = textSprite(String(i + 1), "--text", 0.7);
          l.position.set(p.x, p.y + 0.9, p.z);
          const stem = new T.Line(new T.BufferGeometry().setFromPoints([p, new T.Vector3(p.x, 0, p.z)]),
            new T.LineBasicMaterial({ color: color("--route"), transparent: true, opacity: 0.45 }));
          missionGroup.add(m, l, stem);
        });
      },
      zoom(f) { orbit.radius = Math.min(RADIUS_MAX, Math.max(1.5, orbit.radius * f)); },
      home() { animateTo(Math.PI * 0.25, Math.PI * 0.36, 14, lastPos || new T.Vector3(0, 2, 0)); },
      fit() {
        // sphere enclosing the trail and the vehicle
        const box = new T.Box3().setFromObject(quad);
        if (trailN > 1) { trailGeo.computeBoundingBox(); box.union(trailGeo.boundingBox); }
        box.expandByPoint(new T.Vector3(0, 0, 0));
        const c = box.getCenter(new T.Vector3());
        const r = Math.max(3, box.getSize(new T.Vector3()).length() * 0.5);
        animateTo(orbit.theta, orbit.phi, r / Math.sin(camera.fov * Math.PI / 360) * 1.1, c);
      },
      // The theme changed (js/theme.js): every colour taken from style.css again.
      setTheme() {
        buildGrid();
        axisMat.color.copy(color("--text-dim"));
        neutralMat.color.copy(color("--text"));
        ringMat.color.copy(color("--grid-major"));
        quad.userData.accMat.color.copy(color("--own"));
        quad.userData.discMat.color.copy(color("--text-dim"));
        trailMat.color.copy(color("--track"));
        drop.material.color.copy(color("--text-dim"));
        shadow.material.color.copy(color("--text-dim"));
        cubeLineMat.color.copy(color("--text-dim"));
        compass.material.color.copy(color("--text-dim"));
        faceMats.forEach((m, i) => { m.map.dispose(); m.map = faceTexture(faces[i].label, i === hoverFace); });
        for (const root of [scene, cubeScene]) root.traverse((o) => { if (o.userData && o.userData.repaint) o.userData.repaint(); });
        this.setMission(missionPts);
      },
      setAccent(hex) {
        const c = new T.Color(hex);
        quad.userData.accMat.color.copy(c);
        trailMat.color.copy(c);
      },
      show(opts) {
        gridGroup.visible = opts.grid; trail.visible = opts.trail;
        rings.visible = opts.rings; missionGroup.visible = opts.mission;
        if (ui && ui.scale) ui.scale.hidden = !opts.grid;
        drop.visible = opts.dropline; shadow.visible = opts.dropline;
      },
      clearTrail() { trailN = 0; trailGeo.setDrawRange(0, 0); },
      // Applies the frame to the scene. With live=false the trail is not extended (browsing the past).
      update(f, live) {
        const p = nedToThree(f.pos_ned_m);
        lastYaw = f.yaw_rad;
        quad.position.copy(p);
        quad.position.y += 0.06 * MODEL_SCALE;
        // three Euler 'YXZ' = yaw, pitch, roll (see the mapping at the top of the file)
        quad.rotation.set(f.pitch_rad, -f.yaw_rad, -f.roll_rad, "YXZ");
        spin += f.armed ? 0.6 : 0;
        for (const d of quad.userData.rotors) d.material.opacity = f.armed ? 0.16 + 0.04 * Math.sin(spin) : 0.06;
        // height line
        const a = dropGeo.attributes.position;
        a.setXYZ(0, p.x, p.y, p.z); a.setXYZ(1, p.x, 0, p.z); a.needsUpdate = true;
        drop.computeLineDistances();
        shadow.position.set(p.x, 0.003, p.z);
        if (live && f.armed) {
          if (!lastPos || lastPos.distanceToSquared(p) > 0.0004) {
            if (trailN >= TRAIL_MAX) { trailPos.copyWithin(0, 3); trailN--; }
            trailPos[trailN * 3] = p.x; trailPos[trailN * 3 + 1] = p.y; trailPos[trailN * 3 + 2] = p.z;
            trailN++;
            trailGeo.setDrawRange(0, trailN);
            trailGeo.attributes.position.needsUpdate = true;
          }
        }
        lastPos = p;
      },
    };

    // Scene labels under a fixed overlay are hidden (see `ui.overlays`).
    const labelPos = new T.Vector3();
    function hideCoveredLabels() {
      if (!ui || !ui.overlays) return;
      const c = canvas.getBoundingClientRect();
      if (!c.width || !c.height) return;
      const boxes = [];
      for (const el of document.querySelectorAll(ui.overlays)) {
        const r = el.getBoundingClientRect();
        if (r.width > 0 && r.height > 0) boxes.push(r);
      }
      const k = c.height / (2 * Math.tan(camera.fov * Math.PI / 360));
      scene.traverse((o) => {
        if (!o.userData || !o.userData.label) return;
        o.getWorldPosition(labelPos);
        const d = camera.position.distanceTo(labelPos);
        const q = labelPos.project(camera);
        if (q.z > 1 || !boxes.length) { o.visible = true; return; }
        const px = k / Math.max(d, 1e-3) / 2; // half a world unit, in pixels
        const hw = o.scale.x * px, hh = o.scale.y * px;
        const x = c.left + (q.x + 1) / 2 * c.width, y = c.top + (1 - q.y) / 2 * c.height;
        o.visible = !boxes.some((r) => x + hw > r.left && x - hw < r.right && y + hh > r.top && y - hh < r.bottom);
      });
    }

    function frame() {
      if (anim) {
        anim.t = Math.min(1, anim.t + 0.06);
        const k = 1 - Math.pow(1 - anim.t, 3);
        orbit.theta = anim.from.theta + (anim.to.theta - anim.from.theta) * k;
        orbit.phi = anim.from.phi + (anim.to.phi - anim.from.phi) * k;
        orbit.radius = anim.from.radius + (anim.to.radius - anim.from.radius) * k;
        orbit.target.lerpVectors(anim.from.target, anim.to.target, k);
        if (anim.t >= 1) anim = null;
      } else if (api.follow && lastPos) {
        orbit.target.lerp(new T.Vector3(lastPos.x, Math.max(lastPos.y, 1), lastPos.z), 0.08);
        if (cam === "chase") orbit.theta += shortest(-lastYaw - orbit.theta) * 0.06;
      }
      applyCamera();
      // The grid follows the view; its cell grows with the distance.
      const cell = orbit.radius < 60 ? 1 : orbit.radius < 600 ? 10 : 100;
      if (cell !== gridCell) {
        gridCell = cell;
        gridGroup.scale.set(cell, 1, cell);
        if (ui && ui.scale) ui.scale.textContent = "grid " + cell + " m / " + 5 * cell + " m";
      }
      const snap = 5 * cell;
      gridGroup.position.set(Math.round(orbit.target.x / snap) * snap, 0, Math.round(orbit.target.z / snap) * snap);
      // The model keeps a minimum size on screen.
      quad.scale.setScalar(Math.max(MODEL_SCALE, orbit.radius * 0.28));
      // An arrow at the edge when the vehicle is outside the view.
      if (ui && ui.arrow) {
        let off = false;
        if (lastPos) {
          const q = lastPos.clone().project(camera);
          const behind = q.z > 1;
          if (behind || Math.abs(q.x) > 1 || Math.abs(q.y) > 1) {
            off = true;
            let x = behind ? -q.x : q.x, y = behind ? -q.y : q.y;
            const k = 0.92 / Math.max(Math.abs(x), Math.abs(y), 1e-6);
            x *= k; y *= k;
            ui.arrow.style.left = ((x + 1) / 2 * 100) + "%";
            ui.arrow.style.top = ((1 - y) / 2 * 100) + "%";
            ui.arrow.style.transform = "rotate(" + Math.atan2(-y, x) + "rad)";
          }
        }
        ui.arrow.hidden = !off;
      }
      hideCoveredLabels();
      renderer.render(scene, camera);
      // the cube camera follows the main camera's direction
      const dir = new T.Vector3().subVectors(camera.position, orbit.target).normalize();
      cubeCam.position.copy(dir.multiplyScalar(6));
      cubeCam.up.copy(camera.up);
      cubeCam.lookAt(0, 0, 0);
      cubeRenderer.render(cubeScene, cubeCam);
      requestAnimationFrame(frame);
    }
    requestAnimationFrame(frame);
    return api;
  }

  return { create };
})();

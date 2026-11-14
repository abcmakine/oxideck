// SPDX-License-Identifier: GPL-3.0-or-later
// 3B görünüm: zemin ızgarası, eksen göstergesi, görünüm küpü, X-quad modeli,
// iz ve irtifa çizgisi. three.js (MIT, vendor/three) üzerine kendi yörünge
// kontrolümüz (sol: döndür, sağ/orta: kaydır, tekerlek: yakınlaştır).
//
// Koordinatlar: telemetri NED (kuzey, doğu, aşağı). three.js Y-yukarı:
//   three.x = doğu, three.y = yukarı (-aşağı), three.z = -kuzey.
"use strict";

window.OxiViewport = (function () {
  const T = window.THREE;
  const MODEL_SCALE = 4; // 450 mm'lik çerçeve 5 m'de görünür olsun diye görsel büyütme
  const TRAIL_MAX = 4000;

  const nedToThree = (n) => new T.Vector3(n[1], -n[2], -n[0]);

  function css(name) {
    return getComputedStyle(document.documentElement).getPropertyValue(name).trim();
  }

  function textSprite(text, color, size) {
    const c = document.createElement("canvas");
    c.width = c.height = 64;
    const g = c.getContext("2d");
    g.fillStyle = color;
    g.font = "600 40px Segoe UI, sans-serif";
    g.textAlign = "center"; g.textBaseline = "middle";
    g.fillText(text, 32, 34);
    const tex = new T.CanvasTexture(c);
    const s = new T.Sprite(new T.SpriteMaterial({ map: tex, depthTest: false, transparent: true }));
    s.scale.set(size, size, 1);
    return s;
  }

  // --- X-quad modeli -------------------------------------------------------
  function buildQuad(accent) {
    const g = new T.Group();
    const body = new T.MeshStandardMaterial({ color: 0x9aa0a8, metalness: 0.2, roughness: 0.6 });
    const dark = new T.MeshStandardMaterial({ color: 0x3a3d42, metalness: 0.1, roughness: 0.8 });
    const acc = new T.MeshStandardMaterial({ color: accent, metalness: 0.1, roughness: 0.5 });
    const edge = new T.LineBasicMaterial({ color: 0x15161a });
    const addEdges = (mesh) => {
      const e = new T.LineSegments(new T.EdgesGeometry(mesh.geometry, 30), edge);
      mesh.add(e);
      return mesh;
    };
    const arm = 0.225; // merkezden motora (m)
    // Gövde plakaları
    g.add(addEdges(new T.Mesh(new T.BoxGeometry(0.14, 0.035, 0.18), body)));
    const top = addEdges(new T.Mesh(new T.BoxGeometry(0.1, 0.03, 0.12), dark));
    top.position.y = 0.032; g.add(top);
    // Kollar (X): gövde ileri yönü three -Z
    for (const a of [Math.PI / 4, -Math.PI / 4]) {
      const m = addEdges(new T.Mesh(new T.BoxGeometry(0.02, 0.015, arm * 2), dark));
      m.rotation.y = a; g.add(m);
    }
    // Motorlar + pervane diskleri; ön ikisi vurgu renginde
    const disc = new T.MeshBasicMaterial({ color: 0xffffff, transparent: true, opacity: 0.08, side: T.DoubleSide, depthWrite: false });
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
    // Yön oku (burun)
    const cone = new T.Mesh(new T.ConeGeometry(0.025, 0.07, 12), acc);
    cone.rotation.x = -Math.PI / 2; cone.position.set(0, 0.04, -0.11); g.add(cone);
    // İniş takımı
    for (const sx of [-1, 1]) {
      const leg = new T.Mesh(new T.BoxGeometry(0.01, 0.06, 0.16), dark);
      leg.position.set(sx * 0.06, -0.045, 0); g.add(leg);
    }
    g.scale.setScalar(MODEL_SCALE);
    g.userData = { rotors, accMat: acc };
    return g;
  }

  // --- Görünüm küpü --------------------------------------------------------
  function faceTexture(label, hover) {
    const c = document.createElement("canvas");
    c.width = c.height = 128;
    const g = c.getContext("2d");
    g.fillStyle = hover ? "#4a4d54" : "#c9ccd1";
    g.fillRect(0, 0, 128, 128);
    g.strokeStyle = "#6c7078"; g.lineWidth = 4; g.strokeRect(2, 2, 124, 124);
    g.fillStyle = hover ? "#ffffff" : "#2b2d31";
    g.font = "600 30px Segoe UI, sans-serif";
    g.textAlign = "center"; g.textBaseline = "middle";
    g.fillText(label, 64, 66);
    return new T.CanvasTexture(c);
  }

  function create(canvas, cubeCanvas) {
    const renderer = new T.WebGLRenderer({ canvas, antialias: true, alpha: true });
    renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, 2));
    const scene = new T.Scene();
    const camera = new T.PerspectiveCamera(45, 1, 0.05, 2000);

    scene.add(new T.HemisphereLight(0xdfe6f0, 0x2a2b30, 0.9));
    const sun = new T.DirectionalLight(0xffffff, 1.1);
    sun.position.set(6, 12, 4); scene.add(sun);

    // Zemin: ince ızgara + her 5 m'de belirgin çizgi
    const gridGroup = new T.Group();
    const fine = new T.GridHelper(60, 60, 0x2f3238, 0x2f3238);
    const major = new T.GridHelper(60, 12, 0x464a52, 0x464a52);
    major.position.y = 0.002;
    gridGroup.add(fine, major);
    scene.add(gridGroup);

    // Dünya eksenleri (orijinde, ev noktası): K = kuzey (-Z), D = doğu (+X), Y = yukarı
    const axes = new T.Group();
    const axisLine = (to, color) => {
      const geo = new T.BufferGeometry().setFromPoints([new T.Vector3(), to]);
      return new T.Line(geo, new T.LineBasicMaterial({ color, depthTest: false }));
    };
    axes.add(axisLine(new T.Vector3(0, 0, -3), 0xd05050));
    axes.add(axisLine(new T.Vector3(3, 0, 0), 0x50b050));
    axes.add(axisLine(new T.Vector3(0, 3, 0), 0x5090e0));
    const lk = textSprite("N", "#e07070", 0.6); lk.position.set(0, 0, -3.4);
    const ld = textSprite("E", "#70c070", 0.6); ld.position.set(3.4, 0, 0);
    const ly = textSprite("U", "#70a0f0", 0.6); ly.position.set(0, 3.4, 0);
    axes.add(lk, ld, ly);
    axes.renderOrder = 2;
    scene.add(axes);

    // Ev noktası halkası
    const home = new T.Mesh(new T.RingGeometry(0.5, 0.56, 48), new T.MeshBasicMaterial({ color: 0x8d9199, side: T.DoubleSide }));
    home.rotation.x = -Math.PI / 2; home.position.y = 0.004; scene.add(home);
    const hLabel = textSprite("H", "#8d9199", 0.5); hLabel.position.set(0.8, 0.05, 0.8); scene.add(hLabel);

    const accent = new T.Color(css("--accent") || "#f08a24");
    const quad = buildQuad(accent);
    scene.add(quad);

    // İz
    const trailPos = new Float32Array(TRAIL_MAX * 3);
    const trailGeo = new T.BufferGeometry();
    trailGeo.setAttribute("position", new T.BufferAttribute(trailPos, 3));
    trailGeo.setDrawRange(0, 0);
    const trailMat = new T.LineBasicMaterial({ color: accent, transparent: true, opacity: 0.85 });
    const trail = new T.Line(trailGeo, trailMat);
    trail.frustumCulled = false;
    scene.add(trail);
    let trailN = 0;

    // İrtifa çizgisi + zemin izdüşümü
    const dropGeo = new T.BufferGeometry().setFromPoints([new T.Vector3(), new T.Vector3()]);
    const drop = new T.Line(dropGeo, new T.LineDashedMaterial({ color: 0x8d9199, dashSize: 0.15, gapSize: 0.1 }));
    drop.frustumCulled = false;
    scene.add(drop);
    const shadow = new T.Mesh(new T.RingGeometry(0.25, 0.32, 32), new T.MeshBasicMaterial({ color: 0x8d9199, side: T.DoubleSide, transparent: true, opacity: 0.6 }));
    shadow.rotation.x = -Math.PI / 2; scene.add(shadow);

    // --- yörünge kontrolü ---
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
      // en kısa yönden dön
      let d = theta - orbit.theta;
      while (d > Math.PI) d -= 2 * Math.PI;
      while (d < -Math.PI) d += 2 * Math.PI;
      anim = { t: 0, from: { ...orbit, target: orbit.target.clone() },
        to: { theta: orbit.theta + d, phi, radius: radius || orbit.radius, target: target ? target.clone() : orbit.target.clone() } };
    }

    let navMode = "orbit";
    let drag = null;
    canvas.addEventListener("contextmenu", (e) => e.preventDefault());
    canvas.addEventListener("pointerdown", (e) => {
      canvas.setPointerCapture(e.pointerId);
      const pan = e.button === 1 || e.button === 2 || (e.button === 0 && (navMode === "pan" || e.shiftKey));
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
        api.follow = false;
        api.onFollowChange && api.onFollowChange(false);
      } else {
        orbit.theta -= dx * 0.008;
        orbit.phi = Math.min(Math.PI - 0.01, Math.max(0.01, orbit.phi - dy * 0.008));
      }
    });
    const end = () => { drag = null; canvas.classList.remove("dragging"); };
    canvas.addEventListener("pointerup", end);
    canvas.addEventListener("pointercancel", end);
    canvas.addEventListener("wheel", (e) => {
      e.preventDefault();
      orbit.radius = Math.min(300, Math.max(1.5, orbit.radius * Math.exp(e.deltaY * 0.001)));
    }, { passive: false });

    // --- görünüm küpü ---
    const cubeRenderer = new T.WebGLRenderer({ canvas: cubeCanvas, antialias: true, alpha: true });
    cubeRenderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, 2));
    cubeRenderer.setSize(120, 120, false);
    const cubeScene = new T.Scene();
    const cubeCam = new T.PerspectiveCamera(30, 1, 0.1, 50);
    // BoxGeometry yüz sırası: +X, -X, +Y, -Y, +Z, -Z.
    // Dünya: +X doğu = SAĞ, +Y = ÜST, -Z kuzey = ÖN (araç burnu kuzeye bakarken önü görürsün)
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
    cube.add(new T.LineSegments(new T.EdgesGeometry(cube.geometry), new T.LineBasicMaterial({ color: 0x5a5e66 })));
    cubeScene.add(cube);
    // küpün altında pusula halkası
    const compass = new T.Mesh(new T.RingGeometry(1.25, 1.4, 48), new T.MeshBasicMaterial({ color: 0x5a5e66, side: T.DoubleSide }));
    compass.rotation.x = -Math.PI / 2; compass.position.y = -0.85; cubeScene.add(compass);
    const nLbl = textSprite("N", "#e07070", 0.5); nLbl.position.set(0, -0.85, -1.6); cubeScene.add(nLbl);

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
      setNavMode(m) { navMode = m; },
      zoom(f) { orbit.radius = Math.min(300, Math.max(1.5, orbit.radius * f)); },
      home() { animateTo(Math.PI * 0.25, Math.PI * 0.36, 14, lastPos || new T.Vector3(0, 2, 0)); },
      fit() {
        // izi ve aracı kapsayan küre
        const box = new T.Box3().setFromObject(quad);
        if (trailN > 1) { trailGeo.computeBoundingBox(); box.union(trailGeo.boundingBox); }
        box.expandByPoint(new T.Vector3(0, 0, 0));
        const c = box.getCenter(new T.Vector3());
        const r = Math.max(3, box.getSize(new T.Vector3()).length() * 0.5);
        animateTo(orbit.theta, orbit.phi, r / Math.sin(camera.fov * Math.PI / 360) * 1.1, c);
      },
      setAccent(hex) {
        const c = new T.Color(hex);
        quad.userData.accMat.color.copy(c);
        trailMat.color.copy(c);
      },
      show(opts) {
        gridGroup.visible = opts.grid; trail.visible = opts.trail;
        drop.visible = opts.dropline; shadow.visible = opts.dropline;
      },
      clearTrail() { trailN = 0; trailGeo.setDrawRange(0, 0); },
      // Kareyi sahneye uygular. live=false ise iz büyütülmez (geçmişi gezinme).
      update(f, live) {
        const p = nedToThree(f.pos_ned_m);
        quad.position.copy(p);
        quad.position.y += 0.06 * MODEL_SCALE;
        // three Euler 'YXZ' = sapma, yunuslama, yatış (bkz. dosya başı eşlemesi)
        quad.rotation.set(f.pitch_rad, -f.yaw_rad, -f.roll_rad, "YXZ");
        spin += f.armed ? 0.6 : 0;
        for (const d of quad.userData.rotors) d.material.opacity = f.armed ? 0.16 + 0.04 * Math.sin(spin) : 0.06;
        // irtifa çizgisi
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
      }
      applyCamera();
      renderer.render(scene, camera);
      // küp kamerası ana kameranın yönünü izler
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

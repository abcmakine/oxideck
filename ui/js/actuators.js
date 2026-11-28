// SPDX-License-Identifier: GPL-3.0-or-later
// Actuator metadata (Oxipilot ADR-0048 AO1 and AO7): the vehicle answers
// COMPONENT_METADATA (#397) with the URI and CRC-32 of its general metadata
// file; that file names `actuators.json` by its own CRC-32. The vehicle does
// not serve the files (ADR-0048 section 4): the build writes them beside the
// firmware, and OxiDeck finds them by CRC among the files it was given
// ("Load metadata files"), kept here in localStorage by CRC so one load per
// firmware build is enough. A file whose CRC does not match is never used.
//
// What the SETUP -> Actuators card takes from the file:
//   groups:    the timer groups, each { label, timer, protocol, protocols,
//              bidirectional, channels: [{ label, output, pin, group }] }
//   functions: [[code, label]] the codes OUTn_FUNC may take in this firmware
//   frames:    { FRAME_TYPE value: { label, rotors: [{ motor, forward,
//              right, spin }] } } the frame presets (mixer_v1)
"use strict";

window.OxiActuators = (function () {
  const STORE = "oxideck.metadata.v1";   // { "crc hex": file text }
  const STORE_MAX = 24;                   // files kept (oldest dropped)

  // CRC-32 (IEEE, reflected, as Oxipilot's crates/board image::crc32) of
  // the file's UTF-8 bytes.
  const TABLE = (() => {
    const t = new Uint32Array(256);
    for (let n = 0; n < 256; n++) {
      let c = n;
      for (let k = 0; k < 8; k++) c = c & 1 ? (c >>> 1) ^ 0xedb88320 : c >>> 1;
      t[n] = c >>> 0;
    }
    return t;
  })();
  function crc32(text) {
    const b = new TextEncoder().encode(text);
    let c = 0xffffffff;
    for (let i = 0; i < b.length; i++) c = TABLE[(c ^ b[i]) & 0xff] ^ (c >>> 8);
    return (c ^ 0xffffffff) >>> 0;
  }
  const hex = (n) => (n >>> 0).toString(16).padStart(8, "0");

  function load() {
    try { return JSON.parse(localStorage.getItem(STORE) || "{}") || {}; } catch (e) { return {}; }
  }
  function keep(map) {
    const keys = Object.keys(map);
    while (keys.length > STORE_MAX) delete map[keys.shift()];
    try { localStorage.setItem(STORE, JSON.stringify(map)); return true; } catch (e) { return false; }
  }

  // Adds file texts ([{ name, text }]) to the cache by their CRC.
  // Resolves with [{ name, crc, kind }] (kind "general", "actuators" or the
  // reason the file is not kept).
  function add(files) {
    const map = load();
    const out = [];
    for (const f of files) {
      let v = null;
      try { v = JSON.parse(f.text); } catch (e) { out.push({ name: f.name, crc: crc32(f.text), kind: "not JSON: not kept" }); continue; }
      const kind = v && Array.isArray(v.metadataTypes) ? "general" : v && v.outputs_v1 ? "actuators" : "";
      if (!kind) { out.push({ name: f.name, crc: crc32(f.text), kind: "neither a general nor an actuator metadata file: not kept" }); continue; }
      const crc = crc32(f.text);
      delete map[hex(crc)];
      map[hex(crc)] = f.text;
      out.push({ name: f.name, crc, kind });
    }
    if (!keep(map)) out.forEach((o) => { if (o.kind === "general" || o.kind === "actuators") o.kind += " (browser storage full: kept for this session only)"; });
    return out;
  }
  // Reads <input type=file> files and adds them.
  async function addFileList(list) {
    const files = [];
    for (const f of list) files.push({ name: f.name, text: await f.text() });
    return add(files);
  }

  // The model for the vehicle's COMPONENT_METADATA answer `ref`
  // ({ file_crc, uri }): { model } or { why } (no model).
  function resolve(ref) {
    if (!ref) return { why: "no COMPONENT_METADATA from the vehicle (firmware before ADR-0048 AO1, or not asked yet)" };
    const map = load();
    const gText = map[hex(ref.file_crc)];
    if (gText == null) return { why: "the vehicle's " + (ref.uri || "general file") + " (CRC " + hex(ref.file_crc) + ") is not in OxiDeck: load the metadata files written beside its firmware", missing: true };
    let g;
    try { g = JSON.parse(gText); } catch (e) { return { why: "the stored general file is not JSON" }; }
    const entry = (g.metadataTypes || []).find((t) => t && t.type === 5);
    if (!entry) return { why: "the vehicle's general metadata names no actuator file (type 5)" };
    const aText = map[hex(entry.fileCrc)];
    if (aText == null) return { why: "its " + (entry.uri || "actuators.json") + " (CRC " + hex(entry.fileCrc) + ") is not in OxiDeck: load the metadata files written beside its firmware", missing: true };
    try { return { model: parse(JSON.parse(aText)), crc: entry.fileCrc }; } catch (e) { return { why: "actuators.json: " + e.message }; }
  }

  // Checks the shape and builds the card's model; throws with the reason.
  function parse(v) {
    if (!v || v.version !== 1) throw new Error("version " + (v && v.version) + " is not 1");
    const sub = v.outputs_v1 && v.outputs_v1[0] && v.outputs_v1[0].subgroups;
    if (!Array.isArray(sub) || !sub.length) throw new Error("no output groups");
    const seen = new Set();
    const groups = sub.map((s, i) => {
      const channels = (s.channels || []).map((c) => {
        const output = Number(c.output);
        if (!Number.isInteger(output) || output < 1 || output > 16 || seen.has(output)) throw new Error("group " + (i + 1) + ": bad output " + c.output);
        seen.add(output);
        return { label: String(c.label || ""), output, pin: String(c.pin || ""), group: c.group === "servo" ? "servo" : "motor" };
      });
      const params = (s["per-channel-parameters"] || []).map((p) => String(p.name || ""));
      return {
        label: String(s.label || "Group " + (i + 1)), timer: Number(s.timer) || 0, protocol: String(s.protocol || ""),
        protocols: (s.protocols || []).map(String), bidirectional: !!s.bidirectional, channels,
        hasFunc: params.includes("OUT${i}_FUNC"),
      };
    });
    const functions = Object.entries(v.functions_v1 || {}).map(([k, f]) => [Number(k), String((f && f.label) || k)])
      .filter(([k]) => Number.isInteger(k)).sort((a, b) => a[0] - b[0]);
    if (!functions.length) throw new Error("no functions");
    const frames = {};
    for (const f of (v.mixer_v1 && v.mixer_v1.frames) || []) {
      const rotors = (f.rotors || []).map((r) => ({ motor: Number(r.motor), forward: Number(r.forward), right: Number(r.right), spin: r.spin === "cw" ? "cw" : "ccw" }));
      if (rotors.some((r) => !Number.isFinite(r.forward) || !Number.isFinite(r.right))) throw new Error("frame " + f.label + ": bad rotor");
      frames[Number(f.value)] = { label: String(f.label || f.value), rotors };
    }
    return { board: v.board || {}, groups, functions, frames };
  }

  // Protocol names of the file, shown as the user reads them.
  const PROTO = { dshot600: "DShot600", dshot300: "DShot300", dshot150: "DShot150", oneshot125: "OneShot125", pwm: "PWM", brushed: "Brushed" };
  const protoName = (p) => PROTO[p] || p || "unknown";

  // Developer tools (SETTINGS > DEVELOPER, off by default): where the
  // metadata comes from and loading its files by hand. The user page never
  // shows them; without metadata it quietly uses OxiDeck's own tables.
  const DEV = "oxideck.developer";
  const developer = () => { try { return localStorage.getItem(DEV) === "1"; } catch (e) { return false; } };
  const setDeveloper = (on) => { try { localStorage.setItem(DEV, on ? "1" : "0"); } catch (e) { /* optional */ } };

  // HOOK for MAVLink FTP (not built yet). Today the vehicle only names its
  // files by URI and CRC (ADR-0048 section 4). When the firmware serves
  // them over MAVLink FTP, as PX4 does ("mftp://..." URIs), this fetches
  // the general file named by `ref` ({ file_crc, uri }) and the actuator
  // file it names, and resolves with [{ name, text }] for add(); the
  // caller (vehicle.js pollMeta) then resolves again. It is called once
  // per general-file CRC whose files are not cached. Until then: null.
  async function fetchFromVehicle(ref) {
    void ref;
    return null;
  }

  return { crc32, hex, add, addFileList, resolve, parse, protoName, developer, setDeveloper, fetchFromVehicle };
})();

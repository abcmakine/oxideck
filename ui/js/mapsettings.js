// SPDX-License-Identifier: GPL-3.0-or-later
// SETTINGS -> MAP: the tile cache (size limit, refresh age, network use,
// usage, clear) and the map providers: the bundled ones (what their terms
// allow) and the user's own (URL template, optional key, attribution),
// added and edited here and stored in the user's configuration by the back
// end (map.json), never in the repository. A stored key is never sent back
// to the page: the field stays empty and saying nothing keeps it.
"use strict";

window.OxiMapSettings = (function () {
  const $ = (id) => document.getElementById(id);
  const esc = (t) => String(t).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" }[c]));
  const fmtBytes = (b) => b >= 1e9 ? (b / 1e9).toFixed(2) + " GB" : b >= 1e6 ? (b / 1e6).toFixed(1) + " MB" : Math.round(b / 1e3) + " kB";
  // Encodings a provider may use; the last two make it a terrain (elevation) provider.
  const FORMAT = { png: "png", jpeg: "jpeg", webp: "webp", "terrarium-png": "terrain: Terrarium PNG", "mapbox-rgb-png": "terrain: Terrain-RGB PNG" };
  const RULE = { forbidden: "offline download not allowed", limited: "offline download limited", allowed: "offline download allowed" };

  function create(mapView) {
    const B = window.OxiBridge;
    let settings = null, editing = null;

    async function refresh() {
      const r = await B.mapCall("settings");
      if (r.error) { $("map-cache-use").textContent = r.error; return; }
      settings = r.value;
      $("map-limit").value = settings.cache_limit_mb;
      $("map-limit").min = settings.limit_mb_range[0]; $("map-limit").max = settings.limit_mb_range[1];
      $("map-expiry").value = settings.expiry_days;
      $("map-expiry").min = settings.expiry_days_range[0]; $("map-expiry").max = settings.expiry_days_range[1];
      $("map-network").checked = settings.use_network;
      const s = (await B.mapCall("cache_stats")).value;
      if (s) {
        $("map-cache-use").textContent = s.tiles.toLocaleString() + " tiles, " + fmtBytes(s.bytes) +
          (s.kept_tiles ? " (" + s.kept_tiles.toLocaleString() + " in offline areas)" : "");
        $("map-cache-use").title = "Cache folder: " + settings.cache_dir;
      }
      fillTerrain();
    }

    // SETTINGS -> MAP -> Terrain: the elevation provider heights come from.
    function fillTerrain() {
      const sel = $("map-terrain");
      if (!sel || !settings) return;
      const list = mapView.allProviders().filter((p) => p.kind === "elevation");
      sel.innerHTML = '<option value="off">Off</option>' + list.map((p) => '<option value="' + esc(p.id) + '">' + esc(p.name) + "</option>").join("");
      sel.value = settings.terrain_active || "off";
    }
    async function saveTerrain() {
      const r = await B.mapCall("set_terrain", { provider: $("map-terrain").value, clearance: settings ? settings.clearance_m : 30 });
      if (r.error) alert("Terrain: " + r.error);
      await refresh();
      if (window.OxiTerrainHub) window.OxiTerrainHub.changed();
    }

    async function saveOptions() {
      const r = await B.mapCall("set_options", {
        limit: Number($("map-limit").value), expiry: Number($("map-expiry").value), network: $("map-network").checked,
      });
      if (r.error) alert("Map settings: " + r.error);
      refresh();
    }

    // ---------- providers dialog ----------
    function providerRow(p) {
      const policy = p.user ? "your own provider" : 'terms read ' + esc(p.policy_checked) + ': <span class="mono">' + esc(p.policy_url) + "</span>";
      const kind = p.kind === "elevation" ? ' <span class="chip">terrain, ' + esc(FORMAT[p.format] || p.format) + ", read at zoom " + p.sample_zoom + "</span>" : "";
      return '<div class="mp-row"><div><b>' + esc(p.name) + "</b>" + kind + ' <span class="muted">' + esc(p.coverage) + ", zoom " + p.min_zoom + "-" + p.max_zoom + "</span>" +
        '<div class="muted">' + esc(p.attribution) + "</div>" +
        '<div class="muted">' + RULE[p.offline.mode] + (p.offline.mode === "limited" ? " (" + p.offline.max_tiles + " tiles)" : "") + " · " + policy + "</div></div>" +
        (p.user ? '<div class="mp-act"><button class="btn" data-edit="' + esc(p.id) + '">Edit</button><button class="btn" data-del="' + esc(p.id) + '">Delete</button></div>' : "") +
        "</div>";
    }

    function form(def) {
      const d = def || { id: "", name: "", url: "https://", subdomains: [], min_zoom: 0, max_zoom: 19, tile_size: 256, format: "png", attribution: "", attribution_url: "", offline_allowed: false, has_key: false };
      return '<div class="mp-form">' +
        '<div class="pgroup-head">' + (def ? "EDIT " + esc(d.name) : "ADD A PROVIDER") + "</div>" +
        '<label>Name <input id="mp-name" value="' + esc(d.name) + '"></label>' +
        '<label title="Placeholders: {z} {x} {y} (or {-y}: rows from the south), {s} (one of the subdomains), {key}">URL template <input id="mp-url" class="mono" value="' + esc(d.url) + '" spellcheck="false"></label>' +
        '<label>Subdomains for {s} <input id="mp-subs" value="' + esc((d.subdomains || []).join(",")) + '" placeholder="a,b,c"></label>' +
        '<div class="mp-inline"><label>Zoom <input id="mp-zmin" type="number" min="0" max="24" value="' + d.min_zoom + '"></label>' +
        '<label>to <input id="mp-zmax" type="number" min="0" max="24" value="' + d.max_zoom + '"></label>' +
        '<label>Tile <select id="mp-size"><option value="256"' + (d.tile_size === 256 ? " selected" : "") + '>256 px</option><option value="512"' + (d.tile_size === 512 ? " selected" : "") + ">512 px</option></select></label>" +
        '<label title="A terrain encoding makes it an elevation provider (not drawn; heights read at its deepest zoom)">Format <select id="mp-fmt">' + Object.keys(FORMAT).map((f) => '<option value="' + f + '"' + (d.format === f ? " selected" : "") + ">" + FORMAT[f] + "</option>").join("") + "</select></label></div>" +
        '<label>Attribution (shown on the map) <input id="mp-attr" value="' + esc(d.attribution) + '"></label>' +
        '<label>Attribution link <input id="mp-attrurl" value="' + esc(d.attribution_url) + '" placeholder="https://..."></label>' +
        '<label title="Stored in your configuration on this computer, never shown again">Key for {key} <input id="mp-key" type="password" autocomplete="off" placeholder="' + (d.has_key ? "stored: leave empty to keep" : "only if the URL has {key}") + '"></label>' +
        (d.has_key ? '<label class="mp-check"><input type="checkbox" id="mp-key-clear"> Remove the stored key</label>' : "") +
        '<label class="mp-check"><input type="checkbox" id="mp-offline"' + (d.offline_allowed ? " checked" : "") + "> This provider's terms allow downloading areas for offline use</label>" +
        '<div class="mp-err" id="mp-err"></div>' +
        '<div class="mp-act"><button class="btn primary" id="mp-save">Save</button>' + (def ? '<button class="btn" id="mp-new">New instead</button>' : "") + "</div></div>";
    }

    function slug(name) {
      const s = name.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "").slice(0, 40);
      return "user-" + (s || "provider");
    }

    async function renderDialog() {
      await mapView.loadProviders();
      const providers = mapView.allProviders();
      await refresh();
      const user = settings ? settings.user_providers : [];
      const def = editing ? user.find((u) => u.id === editing) : null;
      $("mp-body").innerHTML =
        '<div class="pgroup-head">PROVIDERS</div>' + providers.map(providerRow).join("") +
        '<div class="pnote">Only open sources are bundled; commercial providers and API keys are yours to add. ' +
        "Respect each provider's terms: the attribution stays on the map, and offline download is only offered where the terms allow it.</div>" +
        form(def);
      $("mp-body").querySelectorAll("[data-edit]").forEach((b) => b.addEventListener("click", () => { editing = b.dataset.edit; renderDialog(); }));
      $("mp-body").querySelectorAll("[data-del]").forEach((b) => b.addEventListener("click", async () => {
        if (!confirm("Delete the provider " + b.dataset.del + "? Its cached tiles go with the next cache clean-up.")) return;
        const r = await B.mapCall("delete_provider", { id: b.dataset.del });
        if (r.error) alert(r.error);
        if (editing === b.dataset.del) editing = null;
        renderDialog();
      }));
      if ($("mp-new")) $("mp-new").addEventListener("click", () => { editing = null; renderDialog(); });
      $("mp-save").addEventListener("click", async () => {
        const name = $("mp-name").value.trim();
        const key = $("mp-key").value;
        const clear = $("mp-key-clear") && $("mp-key-clear").checked;
        const provider = {
          id: def ? def.id : slug(name),
          name,
          url: $("mp-url").value.trim(),
          subdomains: $("mp-subs").value.split(",").map((s) => s.trim()).filter(Boolean),
          min_zoom: Number($("mp-zmin").value), max_zoom: Number($("mp-zmax").value),
          tile_size: Number($("mp-size").value), format: $("mp-fmt").value,
          attribution: $("mp-attr").value.trim(), attribution_url: $("mp-attrurl").value.trim(),
          // null keeps a stored key; "" removes it.
          key: clear ? "" : key ? key : null,
          offline_allowed: $("mp-offline").checked,
        };
        if (!def && user.some((u) => u.id === provider.id)) { $("mp-err").textContent = "A provider with this name exists; edit it or choose another name."; return; }
        const r = await B.mapCall("save_provider", { provider });
        if (r.error) { $("mp-err").textContent = r.error; return; }
        editing = null;
        renderDialog();
      });
    }

    function openDialog() { $("map-dlg").hidden = false; editing = null; renderDialog(); }
    $("map-provs").addEventListener("click", openDialog);
    $("mp-close").addEventListener("click", () => { $("map-dlg").hidden = true; });
    $("map-dlg").addEventListener("click", (e) => { if (e.target === $("map-dlg")) $("map-dlg").hidden = true; });
    window.addEventListener("keydown", (e) => { if (e.key === "Escape") $("map-dlg").hidden = true; });
    for (const id of ["map-limit", "map-expiry", "map-network"]) $(id).addEventListener("change", saveOptions);
    $("map-terrain").addEventListener("change", saveTerrain);
    $("map-clear").addEventListener("click", async () => {
      if (!confirm("Delete the cached map tiles? Tiles in saved offline areas are kept.")) return;
      await B.mapCall("cache_clear", { all: false });
      refresh();
    });

    return { refresh };
  }

  return { create };
})();

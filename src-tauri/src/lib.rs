// SPDX-License-Identifier: GPL-3.0-or-later
//! Oxipilot ground control station (GCS): the Tauri v2 back end.
//!
//! Modules:
//! - [`telemetry`]: source-independent types (frame, events, commands,
//!   command answers) and the `TelemetrySource` contract,
//! - [`mavlink_link`]: the MAVLink 2 source over UDP, a serial / USB port
//!   or a Bluetooth LE link framed by a device profile,
//! - [`ble_profile`]: the Bluetooth LE device profiles as data
//!   (`ble-profiles/*.toml`: UUIDs, sizes, framing, timing),
//!   [`crtp_tunnel`]: the `crtp` framing, MAVLink in CRTP over a carrier, [`ble_link`]: the Bluetooth LE carrier (`btleplug`),
//! - [`hub`]: the active source and the event backlog,
//! - [`board_align`]: the board's mounting in the vehicle (`BRD_*`), its
//!   matrix and the two-pose solve; [`align_session`]: the two-pose tool
//!   step by step, fed by the hub,
//! - [`recorder`]: the GCS log (`.tlog`) of every connection,
//! - [`traffic`]: air traffic the vehicle forwards (`ADSB_VEHICLE`): the
//!   table, ageing, distances and alert levels,
//! - [`preflight`]: the pre-flight checklist built from what the vehicle
//!   reports,
//! - [`vehicle_logs`]: listing and downloading the vehicle's flight logs
//!   (MAVLink LOG_* protocol),
//! - [`osd`]: the vehicle's analog OSD settings (MAVLink component 157):
//!   packing, footprints, the layout the Video / OSD page draws,
//! - [`oxl`]: reader for Oxipilot's `.oxl` flight log (schema checked, written
//!   from the documented format, no link to Oxipilot code),
//!   [`log_view`]: the log viewer's model (series, events, mode spans,
//!   windows reduced to the chart width, the cursor read-out),
//! - [`mcp`]: the read-only AI interface (MCP over HTTP on localhost),
//! - [`webview_dir`]: picks a writable WebView2 data folder,
//! - the map: [`tile_math`] (Web Mercator tiles), [`map_provider`] (tile
//!   providers as data, `map-providers/*.toml`, and the user's own),
//!   [`tile_cache`] (tiles on disk), [`tile_download`] (offline-area
//!   planner and download), [`map_service`] (fetching over HTTPS, the
//!   `tile:` protocol the map view loads tiles from, settings);
//!   [`terrain`] (elevation tiles decoded, ground heights, the mission
//!   profile and the vehicle's height above ground) and
//!   [`terrain_service`] (the same from the chosen elevation provider
//!   through the tile cache).
//!
//! The front end gets a `telemetry` event at ~30 Hz, `gcs-events` when there
//! are new log lines, `status-text` with every STATUSTEXT in order and
//! `command-result` when the vehicle answers (or does not answer) a command,
//! and `traffic` (a [`traffic::TrafficSnapshot`]) every [`TRAFFIC_EVERY`]
//! ticks while there is air traffic, once more when the last one has gone.
//! Commands that send a `COMMAND_LONG` return a ticket that the matching
//! `command-result` carries.
//!
//! License: GPL-3.0-or-later + commercial (README "License"). It does not
//! depend on the core crates (core-*, oxi-log...) for now: the contract is
//! MAVLink 2 and, for flight logs, the `.oxl` file format.

pub mod align_session;
pub mod ble_link;
pub mod ble_profile;
pub mod board_align;
pub mod crtp_tunnel;
pub mod dfu;
pub mod dfu_usb;
pub mod flash;
pub mod flown_path;
pub mod fwimage;
pub mod hub;
pub mod identity;
pub mod log_view;
pub mod map_provider;
pub mod map_service;
pub mod mavlink_link;
pub mod mcp;
pub mod osd;
pub mod oxl;
pub mod port_opener;
pub mod preflight;
pub mod recorder;
pub mod telemetry;
pub mod terrain;
pub mod terrain_service;
pub mod tile_cache;
pub mod tile_download;
pub mod tile_math;
pub mod traffic;
pub mod vehicle_logs;
pub mod webview_dir;

use hub::{Hub, SourceKind};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tauri::{Emitter, Manager};
use telemetry::{Command, Event, FlightMode, LinkState};

/// Telemetry send period (~30 Hz).
pub const TICK: Duration = Duration::from_micros(33_333);
/// The `traffic` event goes out every this many ticks (2 Hz: reports
/// arrive at up to 5 Hz, a map label needs no more).
pub const TRAFFIC_EVERY: u32 = 15;
/// A wait for the hub lock, or a hold of it, this long is logged as an
/// event with the caller's source line (see [`HubGuard`]).
const SLOW_LOCK: Duration = Duration::from_millis(100);

/// Shared state managed by Tauri.
///
/// The hub lock is held by every telemetry tick, every UI command and every
/// MCP request, so nothing that can block (opening, closing or writing a
/// port) is done under it.
#[derive(Clone, Default)]
pub struct AppState {
    hub: Arc<Mutex<Hub>>,
    /// Numbers source switches: the open runs outside every lock, so when
    /// two overlap only the newest is installed. No switch waits for
    /// another.
    switches: Arc<std::sync::atomic::AtomicU64>,
}

/// The hub, locked; logs a slow wait or a slow hold with the line that
/// took it, so a block can be found on the bench.
pub struct HubGuard<'a> {
    hub: MutexGuard<'a, Hub>,
    at: &'static std::panic::Location<'static>,
    since: Instant,
}

impl std::ops::Deref for HubGuard<'_> {
    type Target = Hub;
    fn deref(&self) -> &Hub {
        &self.hub
    }
}

impl std::ops::DerefMut for HubGuard<'_> {
    fn deref_mut(&mut self) -> &mut Hub {
        &mut self.hub
    }
}

impl Drop for HubGuard<'_> {
    fn drop(&mut self) {
        let held = self.since.elapsed();
        if held >= SLOW_LOCK {
            let text = format!(
                "slow: hub lock held {} ms by {}:{}",
                held.as_millis(),
                self.at.file(),
                self.at.line()
            );
            eprintln!("{text}");
            self.hub.note(telemetry::EventKind::Link, text);
        }
    }
}

impl AppState {
    #[track_caller]
    fn hub(&self) -> HubGuard<'_> {
        let at = std::panic::Location::caller();
        let asked = Instant::now();
        // Poisoned lock: the data is for display only, carry on.
        let mut hub = self.hub.lock().unwrap_or_else(|e| e.into_inner());
        let since = Instant::now();
        let waited = since.duration_since(asked);
        if waited >= SLOW_LOCK {
            let text = format!(
                "slow: {}:{} waited {} ms for the hub lock",
                at.file(),
                at.line(),
                waited.as_millis()
            );
            eprintln!("{text}");
            hub.note(telemetry::EventKind::Link, text);
        }
        HubGuard { hub, at, since }
    }

    /// Logs `text` as a GCS event (and on stderr).
    fn note_slow(&self, text: String) {
        eprintln!("{text}");
        self.hub().note(telemetry::EventKind::Link, text);
    }

    /// Switches the source: opens the new one without any lock (the
    /// telemetry, the UI and MCP go on meanwhile), then installs it unless
    /// a newer switch started meanwhile. If the open fails, the old source
    /// stays. The old source is dropped after the hub lock is released.
    fn select(&self, kind: SourceKind, addr: Option<&str>) -> Result<(), String> {
        use std::sync::atomic::Ordering;
        let mine = self.switches.fetch_add(1, Ordering::SeqCst) + 1;
        let new = Hub::open_source(kind, addr)?;
        let old = {
            let mut hub = self.hub();
            if self.switches.load(Ordering::SeqCst) != mine {
                None
            } else {
                Some(hub.install(kind, addr, new))
            }
        };
        match old {
            Some(old) => {
                drop(old);
                Ok(())
            }
            None => Err("a newer source was chosen while this one was opening".into()),
        }
    }
}

/// The flight log open in the LOG tab (one at a time), apart from the hub:
/// reading a log never touches the vehicle link.
#[derive(Clone, Default)]
pub struct LogViewer(Arc<Mutex<Option<Arc<log_view::FlightLog>>>>);

impl LogViewer {
    fn get(&self) -> Option<Arc<log_view::FlightLog>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
    fn set(&self, log: Option<log_view::FlightLog>) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = log.map(Arc::new);
    }
}

/// The largest file the viewer reads (a 16 MB log flash is the board's
/// largest; SITL logs of long runs are bigger).
pub const MAX_LOG_BYTES: u64 = 512 * 1024 * 1024;

/// Reads and decodes a flight log file.
///
/// # Errors
/// The file cannot be read, is too large, or is not a log the reader may
/// read (no header, unknown schema).
pub fn read_flight_log(path: &std::path::Path) -> Result<log_view::FlightLog, String> {
    let name = path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    );
    let size = std::fs::metadata(path)
        .map_err(|e| format!("{name}: {e}"))?
        .len();
    if size > MAX_LOG_BYTES {
        return Err(format!(
            "{name}: {} MB is over the viewer's limit of {} MB",
            size >> 20,
            MAX_LOG_BYTES >> 20
        ));
    }
    let bytes = std::fs::read(path).map_err(|e| format!("{name}: {e}"))?;
    log_view::FlightLog::from_bytes(&name, &bytes).map_err(|e| format!("{name}: {e}"))
}

/// Decodes `path` off the UI thread and makes it the open log.
async fn open_log_path(
    viewer: &LogViewer,
    path: std::path::PathBuf,
) -> Result<log_view::Summary, String> {
    let log = tauri::async_runtime::spawn_blocking(move || read_flight_log(&path))
        .await
        .map_err(|e| format!("reading the log: {e}"))??;
    let summary = log.summary().clone();
    viewer.set(Some(log));
    Ok(summary)
}

/// LOG tab, Open: a native "Open" dialog for an `.oxl` file, then decodes
/// it. `Ok(None)`: the user closed the dialog (the open log stays).
#[tauri::command]
async fn flight_log_open(
    window: tauri::WebviewWindow,
    viewer: tauri::State<'_, LogViewer>,
) -> Result<Option<log_view::Summary>, String> {
    let Some(path) = choose_log_to_open(&window) else {
        return Ok(None);
    };
    open_log_path(&viewer, path).await.map(Some)
}

/// Opens the log the VEHICLE Logs section saved last (the path comes from
/// the back end, never from the page).
#[tauri::command]
async fn flight_log_open_downloaded(
    state: tauri::State<'_, AppState>,
    viewer: tauri::State<'_, LogViewer>,
) -> Result<log_view::Summary, String> {
    let path = state
        .hub()
        .log_status()
        .and_then(|s| s.path)
        .ok_or("no log saved in this connection")?;
    open_log_path(&viewer, path.into()).await
}

/// The open log's summary (`null`: none open).
#[tauri::command]
fn flight_log_summary(viewer: tauri::State<'_, LogViewer>) -> Option<log_view::Summary> {
    viewer.get().map(|l| l.summary().clone())
}

/// Series `ids` between `t0` and `t1` (s since the log's start), reduced to
/// `buckets` columns (min and max per column).
#[tauri::command]
async fn flight_log_window(
    viewer: tauri::State<'_, LogViewer>,
    ids: Vec<String>,
    t0: f64,
    t1: f64,
    buckets: usize,
) -> Result<Vec<log_view::WindowSeries>, String> {
    let log = viewer.get().ok_or("no log open")?;
    if !(t0.is_finite() && t1.is_finite()) {
        return Err("window times must be numbers".into());
    }
    Ok(log.window(&ids, t0, t1, buckets))
}

/// The values of `ids` at `t` (s), with the mode and arm state.
#[tauri::command]
async fn flight_log_at(
    viewer: tauri::State<'_, LogViewer>,
    ids: Vec<String>,
    t: f64,
) -> Result<log_view::Cursor, String> {
    let log = viewer.get().ok_or("no log open")?;
    Ok(log.at(&ids, t))
}

/// Closes the open log.
#[tauri::command]
fn flight_log_close(viewer: tauri::State<'_, LogViewer>) {
    viewer.set(None);
}

#[tauri::command(async)]
fn arm(state: tauri::State<'_, AppState>) -> Result<Option<u32>, String> {
    state.hub().command_tracked(Command::Arm)
}

#[tauri::command(async)]
fn disarm(state: tauri::State<'_, AppState>) -> Result<Option<u32>, String> {
    state.hub().command_tracked(Command::Disarm)
}

/// Emergency stop: disarms even in the air (the UI asks first).
#[tauri::command(async)]
fn force_disarm(state: tauri::State<'_, AppState>) -> Result<Option<u32>, String> {
    state.hub().command_tracked(Command::ForceDisarm)
}

#[tauri::command(async)]
fn set_mode(state: tauri::State<'_, AppState>, mode: String) -> Result<Option<u32>, String> {
    let m = FlightMode::parse(&mode).ok_or_else(|| format!("unknown mode: {mode}"))?;
    state.hub().command_tracked(Command::SetMode(m))
}

#[tauri::command]
async fn select_source(
    state: tauri::State<'_, AppState>,
    kind: String,
    addr: Option<String>,
) -> Result<(), String> {
    let k = SourceKind::parse(&kind).ok_or_else(|| format!("unknown source: {kind}"))?;
    // The open blocks (seconds on a Bluetooth serial port): on a blocking
    // thread, not an async worker.
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        state.select(k, addr.as_deref()).inspect_err(|e| {
            state
                .hub()
                .note_rejected(format!("Could not switch source: {e}"));
        })
    })
    .await
    .map_err(|e| format!("switching source: {e}"))?
}

/// The link in use (kind and target), however it was opened: by hand or by
/// `OXIDECK_SOURCE`. The connection bar shows it.
#[tauri::command(async)]
fn link_info(state: tauri::State<'_, AppState>) -> hub::LinkChoice {
    state.hub().link_choice()
}

/// Restart into OxiBoot and stay on USB DFU (firmware update).
#[tauri::command(async)]
fn reboot_oxiboot(state: tauri::State<'_, AppState>) -> Result<Option<u32>, String> {
    state.hub().command_tracked(Command::RebootToOxiBoot)
}

// ---------- SETUP → Firmware update (OxiBoot DFU) ----------

/// The chosen image: its path and bytes.
type LoadedImage = Option<(String, Vec<u8>)>;

/// The image chosen on the Firmware page and the running flash.
#[derive(Clone, Default)]
pub struct FirmwareState {
    loaded: Arc<Mutex<LoadedImage>>,
    session: Arc<flash::Session>,
}

/// What the page shows after a file was chosen.
#[derive(serde::Serialize)]
struct FirmwareFile {
    path: String,
    image: Option<fwimage::FwImage>,
    error: String,
}

/// The vehicle as the flash sees it (from the hub, without holding it).
struct HubVehicle(Arc<Mutex<Hub>>);

impl flash::Vehicle for HubVehicle {
    fn linked(&self) -> bool {
        let f = self
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .last_frame();
        f.source != "none" && f.link == LinkState::Connected
    }
    fn armed(&self) -> bool {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .last_frame()
            .armed
    }
    fn reboot_to_oxiboot(&mut self) -> Result<(), String> {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .command_tracked(Command::RebootToOxiBoot)
            .map(|_| ())
    }
}

/// The USB DFU backend (`nusb`).
fn dfu_backend() -> Option<Box<dyn flash::DfuUsb>> {
    Some(Box::new(dfu_usb::NusbDfu::default()))
}

/// Opens an image file (the native dialog on Windows; elsewhere the path
/// the page sends) and reads it.
#[tauri::command(async)]
fn firmware_open(
    window: tauri::WebviewWindow,
    fw: tauri::State<'_, FirmwareState>,
    path: Option<String>,
) -> Option<FirmwareFile> {
    let path = match path {
        Some(p) if !p.is_empty() => std::path::PathBuf::from(p),
        _ => choose_firmware(&window)?,
    };
    let shown = path.display().to_string();
    match std::fs::read(&path) {
        Err(e) => Some(FirmwareFile {
            path: shown,
            image: None,
            error: format!("could not read the file: {e}"),
        }),
        Ok(bytes) => match fwimage::parse(&bytes) {
            Err(e) => Some(FirmwareFile {
                path: shown,
                image: None,
                error: e.to_string(),
            }),
            Ok(img) => {
                *fw.loaded.lock().unwrap_or_else(|e| e.into_inner()) = Some((shown.clone(), bytes));
                Some(FirmwareFile {
                    path: shown,
                    image: Some(img),
                    error: String::new(),
                })
            }
        },
    }
}

#[cfg(windows)]
fn choose_firmware(window: &tauri::WebviewWindow) -> Option<std::path::PathBuf> {
    rfd::FileDialog::new()
        .set_title("Choose the firmware image")
        .add_filter("Oxipilot firmware image", &["img"])
        .add_filter("All files", &["*"])
        .set_parent(window)
        .pick_file()
}

#[cfg(not(windows))]
fn choose_firmware(_window: &tauri::WebviewWindow) -> Option<std::path::PathBuf> {
    None
}

/// Starts the flash of the chosen image (see `flash.rs`).
#[tauri::command(async)]
fn firmware_flash(
    state: tauri::State<'_, AppState>,
    fw: tauri::State<'_, FirmwareState>,
) -> Result<(), String> {
    let Some((_, bytes)) = fw.loaded.lock().unwrap_or_else(|e| e.into_inner()).clone() else {
        return Err("choose an image first".into());
    };
    let Some(usb) = dfu_backend() else {
        return Err(
            "not sent: this OxiDeck build has no USB DFU support yet; nothing was restarted".into(),
        );
    };
    fw.session.start(
        bytes,
        usb,
        Box::new(HubVehicle(Arc::clone(&state.hub))),
        std::thread::sleep,
    )
}

/// Every USB device as `nusb` lists it, and for each `1209:0001` whether it
/// is OxiBoot (the Firmware page's "Show USB devices", for the bench).
#[tauri::command(async)]
fn firmware_usb_list() -> Vec<String> {
    dfu_usb::report()
}

/// The running (or last) flash.
#[tauri::command]
fn firmware_status(fw: tauri::State<'_, FirmwareState>) -> flash::Status {
    fw.session.status()
}

/// Asks the running flash to stop at its next step.
#[tauri::command]
fn firmware_cancel(fw: tauri::State<'_, FirmwareState>) {
    fw.session.cancel();
}

/// Restart into the chip's ROM loader (OxiBoot's install and recovery;
/// the UI asks first).
#[tauri::command(async)]
fn reboot_rom_loader(state: tauri::State<'_, AppState>) -> Result<Option<u32>, String> {
    state.hub().command_tracked(Command::RebootToRomLoader)
}

/// Plain restart (`PREFLIGHT_REBOOT_SHUTDOWN` param1 1): what is read at
/// boot (the board mounting) takes effect.
#[tauri::command(async)]
fn reboot(state: tauri::State<'_, AppState>) -> Result<Option<u32>, String> {
    state.hub().command_tracked(Command::Reboot)
}

/// Checks the four board mounting values typed by hand (range, whole
/// `BRD_ROT`); the page writes them only when this passes.
#[tauri::command]
fn board_mounting_check(
    rot: f64,
    roll: f64,
    pitch: f64,
    yaw: f64,
) -> Result<board_align::BoardMounting, String> {
    board_align::BoardMounting::checked(rot, roll, pitch, yaw)
}

/// Board alignment, pose 1 (the vehicle standing level).
#[tauri::command(async)]
fn align_start(state: tauri::State<'_, AppState>) -> Result<(), String> {
    state.hub().align_start()
}

/// Board alignment, pose 2 (nose raised and held).
#[tauri::command(async)]
fn align_pose2(state: tauri::State<'_, AppState>) -> Result<(), String> {
    state.hub().align_pose2()
}

/// Board alignment from pose 1 alone (roll and pitch).
#[tauri::command(async)]
fn align_level_only(state: tauri::State<'_, AppState>) -> Result<(), String> {
    state.hub().align_level_only()
}

#[tauri::command(async)]
fn align_cancel(state: tauri::State<'_, AppState>) {
    state.hub().align_cancel();
}

/// Board alignment state (polled by the page while it is open).
#[tauri::command(async)]
fn align_status(state: tauri::State<'_, AppState>) -> align_session::AlignStatus {
    state.hub().align_status()
}

/// The serial ports present. Run off the UI thread: listing them can be
/// slow on Windows (Bluetooth serial ports).
#[tauri::command(async)]
fn serial_ports(state: tauri::State<'_, AppState>) -> Vec<String> {
    let t = Instant::now();
    let ports = mavlink_link::serial_ports();
    if t.elapsed() >= SLOW_LOCK {
        state.note_slow(format!(
            "slow: listing serial ports took {} ms",
            t.elapsed().as_millis()
        ));
    }
    ports
}

/// Devices advertising nearby that match a profile (listens about 2.5 s). Runs off the UI
/// thread; nothing is connected.
#[tauri::command]
async fn ble_scan() -> Result<Vec<ble_link::BleDevice>, String> {
    tauri::async_runtime::spawn_blocking(ble_link::scan)
        .await
        .map_err(|e| format!("Bluetooth scan: {e}"))?
}

/// Take off: one `NAV_TAKEOFF` to `height_m` (the page sends the
/// vehicle's `TKO_ALT_MAX`); the vehicle must be armed and on the ground.
#[tauri::command(async)]
fn takeoff(state: tauri::State<'_, AppState>, height_m: f32) -> Result<Option<u32>, String> {
    state.hub().command_tracked(Command::Takeoff { height_m })
}

/// Land where it is: one `NAV_LAND`.
#[tauri::command(async)]
fn land(state: tauri::State<'_, AppState>) -> Result<Option<u32>, String> {
    state.hub().command_tracked(Command::Land)
}

/// Stop motors: forced disarm repeated until disarmed (no confirmation).
#[tauri::command(async)]
fn stop_motors(state: tauri::State<'_, AppState>) -> Result<(), String> {
    state.hub().stop_motors()
}

/// What the fly view shows besides the frame: link quality, take-off
/// height, Stop motors (`None` without a MAVLink source).
#[tauri::command(async)]
fn fly_status(state: tauri::State<'_, AppState>) -> Option<telemetry::FlyStatus> {
    state.hub().fly_status()
}

/// Air traffic alert thresholds now.
#[tauri::command(async)]
fn traffic_settings(state: tauri::State<'_, AppState>) -> traffic::AlertSettings {
    state.hub().traffic_settings()
}

/// Sets the air traffic alert thresholds (SETTINGS -> TRAFFIC).
#[tauri::command(async)]
fn traffic_set_settings(
    state: tauri::State<'_, AppState>,
    settings: traffic::AlertSettings,
) -> Result<(), String> {
    state.hub().set_traffic_settings(settings)
}

// ---------- map (tiles, cache, offline areas) ----------

/// An area and zoom range of one provider, as the map page sends it.
#[derive(serde::Deserialize)]
struct MapArea {
    provider: String,
    south: f64,
    west: f64,
    north: f64,
    east: f64,
    min_zoom: u8,
    max_zoom: u8,
    /// Also download the terrain of the area from this elevation provider.
    #[serde(default)]
    terrain: Option<String>,
}

impl MapArea {
    fn bbox(&self) -> tile_math::Bbox {
        tile_math::Bbox {
            south: self.south,
            west: self.west,
            north: self.north,
            east: self.east,
        }
    }
}

#[tauri::command]
fn map_providers(map: tauri::State<'_, map_service::MapService>) -> Vec<map_provider::Provider> {
    map.providers()
}

#[tauri::command]
fn map_settings(map: tauri::State<'_, map_service::MapService>) -> map_service::SettingsView {
    map.settings()
}

#[tauri::command]
fn map_set_options(
    map: tauri::State<'_, map_service::MapService>,
    limit: u32,
    expiry: u32,
    network: bool,
) -> Result<(), String> {
    map.set_options(limit, expiry, network)
}

#[tauri::command]
fn map_save_provider(
    map: tauri::State<'_, map_service::MapService>,
    provider: map_provider::UserProvider,
) -> Result<(), String> {
    map.save_user_provider(provider)
}

#[tauri::command]
fn map_delete_provider(
    map: tauri::State<'_, map_service::MapService>,
    id: String,
) -> Result<(), String> {
    map.delete_user_provider(&id)
}

#[tauri::command]
fn map_cache_stats(map: tauri::State<'_, map_service::MapService>) -> tile_cache::CacheStats {
    map.cache_stats()
}

#[tauri::command]
fn map_cache_clear(map: tauri::State<'_, map_service::MapService>, all: bool) -> usize {
    map.clear_cache(all)
}

#[tauri::command]
fn map_offline_plan(
    map: tauri::State<'_, map_service::MapService>,
    area: MapArea,
) -> Result<tile_download::Plan, String> {
    map.plan(&area.provider, area.bbox(), area.min_zoom, area.max_zoom)
}

#[tauri::command]
fn map_offline_start(
    map: tauri::State<'_, map_service::MapService>,
    area: MapArea,
) -> Result<tile_download::Plan, String> {
    map.start_download_with(
        &area.provider,
        area.bbox(),
        area.min_zoom,
        area.max_zoom,
        area.terrain.as_deref(),
    )
    .map(|(p, _)| p)
}

/// What downloading the terrain of the area would do (the elevation
/// provider `area.terrain`, at its sample zoom).
#[tauri::command]
fn map_offline_plan_terrain(
    map: tauri::State<'_, map_service::MapService>,
    area: MapArea,
) -> Result<tile_download::Plan, String> {
    let t = area.terrain.as_deref().ok_or("no elevation provider")?;
    map.plan_terrain(t, area.bbox())
}

#[tauri::command]
fn map_offline_status(map: tauri::State<'_, map_service::MapService>) -> tile_download::JobStatus {
    map.download_status()
}

#[tauri::command]
fn map_offline_cancel(map: tauri::State<'_, map_service::MapService>) {
    map.cancel_download();
}

#[tauri::command]
fn map_offline_areas(
    map: tauri::State<'_, map_service::MapService>,
) -> Vec<tile_cache::OfflineArea> {
    map.areas()
}

#[tauri::command]
fn map_offline_delete(
    map: tauri::State<'_, map_service::MapService>,
    id: u64,
) -> Result<(), String> {
    map.delete_area(id)
}

// ---------- terrain elevation (terrain.rs, terrain_service.rs) ----------
// Off the UI thread: a tile may have to be fetched first.

/// Chooses the elevation provider (`""`: the first, `off`: none) and the
/// mission clearance.
#[tauri::command]
fn map_set_terrain(
    map: tauri::State<'_, map_service::MapService>,
    provider: String,
    clearance: f32,
) -> Result<(), String> {
    map.set_terrain(&provider, clearance)
}

/// Ground heights at points (the cursor).
#[tauri::command]
async fn map_terrain_ground(
    terrain: tauri::State<'_, terrain_service::TerrainService>,
    points: Vec<terrain_service::LatLon>,
) -> Result<terrain_service::GroundAnswer, String> {
    let t = terrain.inner().clone();
    tauri::async_runtime::spawn_blocking(move || t.ground(&points))
        .await
        .map_err(|e| format!("terrain: {e}"))
}

/// The vehicle's height above ground.
#[tauri::command]
async fn map_terrain_vehicle(
    terrain: tauri::State<'_, terrain_service::TerrainService>,
    vehicle: terrain::VehicleInput,
) -> Result<terrain_service::AglAnswer, String> {
    let t = terrain.inner().clone();
    tauri::async_runtime::spawn_blocking(move || t.vehicle(vehicle))
        .await
        .map_err(|e| format!("terrain: {e}"))
}

/// The ground along the mission route from home.
#[tauri::command]
async fn map_terrain_profile(
    terrain: tauri::State<'_, terrain_service::TerrainService>,
    home: terrain::Home,
    route: Vec<terrain::PlanPoint>,
    model: Option<flown_path::FlightModel>,
) -> Result<terrain_service::ProfileAnswer, String> {
    let t = terrain.inner().clone();
    let model = model.unwrap_or_default();
    tauri::async_runtime::spawn_blocking(move || t.profile(home, &route, None, model))
        .await
        .map_err(|e| format!("terrain: {e}"))
}

/// Opens a provider's attribution link in the system browser (the map
/// view must not navigate away). Only the link of a known provider, and
/// only http(s).
#[tauri::command]
fn map_open_attribution(
    map: tauri::State<'_, map_service::MapService>,
    id: String,
) -> Result<(), String> {
    let url = map
        .providers()
        .into_iter()
        .find(|p| p.id == id)
        .map(|p| p.attribution_url)
        .ok_or("unknown provider")?;
    let safe = (url.starts_with("https://") || url.starts_with("http://"))
        && !url.chars().any(|c| c.is_whitespace() || c == '"');
    if !safe {
        return Err("the provider has no web link".into());
    }
    #[cfg(windows)]
    let opener = "explorer";
    #[cfg(target_os = "macos")]
    let opener = "open";
    #[cfg(not(any(windows, target_os = "macos")))]
    let opener = "xdg-open";
    std::process::Command::new(opener)
        .arg(&url)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("could not open the browser: {e}"))
}

/// Worker threads that answer the map view's tile requests (cache reads
/// and, per provider within its connection limit, network fetches).
const TILE_WORKERS: usize = 6;

type TileJob = Box<dyn FnOnce() + Send>;

/// Starts the tile workers; the returned sender takes their jobs.
fn tile_workers() -> std::sync::mpsc::Sender<TileJob> {
    let (tx, rx) = std::sync::mpsc::channel::<TileJob>();
    let rx = Arc::new(Mutex::new(rx));
    for i in 0..TILE_WORKERS {
        let rx = Arc::clone(&rx);
        let _ = std::thread::Builder::new()
            .name(format!("map-tiles-{i}"))
            .spawn(move || {
                loop {
                    let job = rx.lock().unwrap_or_else(|e| e.into_inner()).recv();
                    match job {
                        Ok(f) => f(),
                        Err(_) => return,
                    }
                }
            });
    }
    tx
}

/// The `tile:` protocol answer for a request path.
fn tile_response(app: &tauri::AppHandle, path: &str) -> tauri::http::Response<Vec<u8>> {
    let served = app
        .try_state::<map_service::MapService>()
        .map(|m| m.serve(path));
    let b = tauri::http::Response::builder();
    match served {
        Some(s) => b
            .status(s.status)
            .header("Content-Type", s.mime)
            .header(
                "X-Tile-Origin",
                match s.origin {
                    Some(map_service::Origin::Cache) => "cache",
                    Some(map_service::Origin::Stale) => "stale",
                    Some(map_service::Origin::Network) => "network",
                    None => "none",
                },
            )
            .body(s.body),
        None => b.status(503).body(Vec::new()),
    }
    .unwrap_or_else(|_| tauri::http::Response::new(Vec::new()))
}

#[tauri::command(async)]
fn save_params(state: tauri::State<'_, AppState>) -> Result<Option<u32>, String> {
    state.hub().command_tracked(Command::SaveParams)
}

#[tauri::command(async)]
fn calibrate_gyro(state: tauri::State<'_, AppState>) -> Result<Option<u32>, String> {
    state.hub().command_tracked(Command::CalibrateGyro)
}

#[tauri::command(async)]
fn calibrate_accel(state: tauri::State<'_, AppState>) -> Result<Option<u32>, String> {
    state.hub().command_tracked(Command::CalibrateAccel)
}

#[tauri::command(async)]
fn motor_test(
    state: tauri::State<'_, AppState>,
    output: u8,
    percent: f32,
    timeout_s: f32,
) -> Result<Option<u32>, String> {
    if !(percent.is_finite() && (0.0..=100.0).contains(&percent)) {
        return Err("motor test: throttle must be 0..100 %".into());
    }
    if !(1..=16).contains(&output) {
        return Err("motor test: output must be 1..16".into());
    }
    state.hub().command_tracked(Command::MotorTest {
        output,
        percent,
        timeout_s: timeout_s.clamp(0.1, 3.0),
    })
}

#[tauri::command(async)]
fn request_params(state: tauri::State<'_, AppState>) -> Result<(), String> {
    state.hub().command(Command::RequestParams)
}

#[tauri::command(async)]
fn set_param(state: tauri::State<'_, AppState>, name: String, value: f32) -> Result<(), String> {
    if !value.is_finite() {
        return Err(format!("{name}: value must be a number"));
    }
    state.hub().command(Command::SetParam { name, value })
}

#[tauri::command(async)]
fn params(state: tauri::State<'_, AppState>) -> Vec<telemetry::ParamEntry> {
    state.hub().params()
}

/// The OSD settings (component 157), decoded for the Video / OSD page.
#[tauri::command(async)]
fn osd_layout(state: tauri::State<'_, AppState>) -> osd::Layout {
    state.hub().osd_layout()
}

/// Which board the vehicle is and what it runs (`AUTOPILOT_VERSION` and
/// its version line; null: a source without a vehicle).
#[tauri::command(async)]
fn board_identity(state: tauri::State<'_, AppState>) -> Option<identity::BoardIdentity> {
    state.hub().board_identity()
}

/// The vehicle's last `COMPONENT_METADATA` (null: none yet).
#[tauri::command(async)]
fn component_metadata(state: tauri::State<'_, AppState>) -> Option<telemetry::MetadataRef> {
    state.hub().component_metadata()
}

/// Asks the vehicle for its `COMPONENT_METADATA`; resolves with the
/// command's ticket (the vehicle ACKs `MAV_CMD_REQUEST_MESSAGE`).
#[tauri::command(async)]
fn request_component_metadata(state: tauri::State<'_, AppState>) -> Result<Option<u32>, String> {
    state
        .hub()
        .command_tracked(Command::RequestComponentMetadata)
}

/// Asks component 157 for its list (again).
#[tauri::command(async)]
fn osd_request(state: tauri::State<'_, AppState>) -> Result<(), String> {
    state
        .hub()
        .command(Command::RequestComponentParams(osd::COMPONENT))
}

/// Moves (and shows or hides) one OSD element: clamped onto the screen,
/// packed and written at once. Returns the value sent.
#[tauri::command(async)]
fn osd_place(
    state: tauri::State<'_, AppState>,
    name: String,
    col: i32,
    row: i32,
    shown: bool,
) -> Result<f32, String> {
    state.hub().osd_place(&name, col, row, shown)
}

/// Writes one OSD setting as is (video standard, font).
#[tauri::command(async)]
fn osd_set(state: tauri::State<'_, AppState>, name: String, value: f32) -> Result<(), String> {
    state.hub().command(Command::SetComponentParam {
        component: osd::COMPONENT,
        name,
        value,
    })
}

#[tauri::command(async)]
fn event_backlog(state: tauri::State<'_, AppState>) -> Vec<Event> {
    state.hub().backlog()
}

/// The pre-flight checklist now (polled by the VEHICLE Summary card).
#[tauri::command(async)]
fn preflight(state: tauri::State<'_, AppState>) -> preflight::Checklist {
    state.hub().preflight()
}

/// Lists the logs on the vehicle; the answer comes through `log_status`.
#[tauri::command(async)]
fn log_list(state: tauri::State<'_, AppState>) -> Result<(), String> {
    state.hub().log_command(vehicle_logs::LogCommand::List)
}

/// Asks where to save log `id` (a native "Save as" dialog, `.oxl`), then
/// downloads it there. `Ok(false)`: the user closed the dialog.
#[tauri::command]
async fn log_download(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, AppState>,
    id: u16,
    size: u32,
    time_utc: u32,
) -> Result<bool, String> {
    let Some(path) = choose_log_file(&window, id) else {
        return Ok(false);
    };
    let entry = vehicle_logs::LogEntry { id, size, time_utc };
    state
        .hub()
        .log_command(vehicle_logs::LogCommand::Download { entry, path })?;
    Ok(true)
}

/// Stops a log list or download (the vehicle's session is ended).
#[tauri::command(async)]
fn log_cancel(state: tauri::State<'_, AppState>) -> Result<(), String> {
    state.hub().log_command(vehicle_logs::LogCommand::Cancel)
}

/// The vehicle log client's state (`null` without a MAVLink source).
#[tauri::command(async)]
fn log_status(state: tauri::State<'_, AppState>) -> Option<vehicle_logs::LogStatus> {
    state.hub().log_status()
}

/// Shows the last saved vehicle log in the file manager. Only that file:
/// the path comes from the back end, never from the page.
#[tauri::command(async)]
fn log_reveal(state: tauri::State<'_, AppState>) -> Result<(), String> {
    let path = state
        .hub()
        .log_status()
        .and_then(|s| s.path)
        .ok_or("no log saved in this connection")?;
    reveal(std::path::Path::new(&path))
}

/// The file name offered for log `id`.
pub fn default_log_name(id: u16) -> String {
    format!("oxipilot-log-{id}.oxl")
}

/// `path` with the `.oxl` extension (added when the user typed none or
/// another one).
pub fn with_oxl(path: std::path::PathBuf) -> std::path::PathBuf {
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("oxl"))
    {
        path
    } else {
        let mut s = path.into_os_string();
        s.push(".oxl");
        s.into()
    }
}

#[cfg(windows)]
fn choose_log_file(window: &tauri::WebviewWindow, id: u16) -> Option<std::path::PathBuf> {
    let start = dirs_documents().join("OxiDeck").join("vehicle-logs");
    let _ = std::fs::create_dir_all(&start);
    rfd::FileDialog::new()
        .set_title("Save the vehicle log")
        .set_directory(&start)
        .set_file_name(default_log_name(id))
        .add_filter("Oxipilot log", &["oxl"])
        .set_parent(window)
        .save_file()
        .map(with_oxl)
}

/// Without a native dialog backend: the documents folder, fixed name.
#[cfg(not(windows))]
fn choose_log_file(_window: &tauri::WebviewWindow, id: u16) -> Option<std::path::PathBuf> {
    let dir = dirs_documents().join("OxiDeck").join("vehicle-logs");
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir.join(default_log_name(id)))
}

/// The "Open" dialog of the LOG tab, starting in the folder vehicle logs
/// are saved to.
#[cfg(windows)]
fn choose_log_to_open(window: &tauri::WebviewWindow) -> Option<std::path::PathBuf> {
    let start = dirs_documents().join("OxiDeck").join("vehicle-logs");
    let mut d = rfd::FileDialog::new()
        .set_title("Open a flight log")
        .add_filter("Oxipilot log", &["oxl"])
        .add_filter("All files", &["*"])
        .set_parent(window);
    if start.is_dir() {
        d = d.set_directory(&start);
    }
    d.pick_file()
}

/// Without a native dialog backend there is nothing to pick from; the
/// start-up variable `OXIDECK_OPEN_LOG` still opens a log.
#[cfg(not(windows))]
fn choose_log_to_open(_window: &tauri::WebviewWindow) -> Option<std::path::PathBuf> {
    None
}

/// The user's documents folder (where the GCS log goes too).
fn dirs_documents() -> std::path::PathBuf {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map_or_else(
            || std::path::PathBuf::from("."),
            |h| std::path::PathBuf::from(h).join("Documents"),
        )
}

#[cfg(windows)]
fn reveal(path: &std::path::Path) -> Result<(), String> {
    // Explorer selects the file in its folder.
    std::process::Command::new("explorer")
        .arg(format!("/select,{}", path.display()))
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("could not open Explorer: {e}"))
}

#[cfg(target_os = "macos")]
fn reveal(path: &std::path::Path) -> Result<(), String> {
    std::process::Command::new("open")
        .arg("-R")
        .arg(path)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("could not open Finder: {e}"))
}

#[cfg(not(any(windows, target_os = "macos")))]
fn reveal(path: &std::path::Path) -> Result<(), String> {
    let dir = path.parent().ok_or("the file has no folder")?;
    std::process::Command::new("xdg-open")
        .arg(dir)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("could not open the folder: {e}"))
}

/// Thread that advances the source at a fixed rate and emits events to the front end.
fn spawn_pump(app: tauri::AppHandle, state: AppState) {
    std::thread::Builder::new()
        .name("telemetri".into())
        .spawn(move || {
            let mut last = Instant::now();
            let mut next = last + TICK;
            let mut ticks: u32 = 0;
            let mut had_traffic = false;
            loop {
                let now = Instant::now();
                let dt = now.duration_since(last).as_secs_f32();
                last = now;
                let (frame, events, status, results) = {
                    let mut hub = state.hub();
                    let (f, e) = hub.tick(dt);
                    (f, e, hub.drain_status(), hub.drain_results())
                };
                if app.emit("telemetry", frame).is_err() {
                    break; // the app is closing
                }
                if !events.is_empty() {
                    let _ = app.emit("gcs-events", events);
                }
                if !status.is_empty() {
                    let _ = app.emit("status-text", status);
                }
                if !results.is_empty() {
                    let _ = app.emit("command-result", results);
                }
                ticks = ticks.wrapping_add(1);
                if ticks.is_multiple_of(TRAFFIC_EVERY) {
                    let snap = state.hub().traffic();
                    let any = snap.as_ref().is_some_and(|s| !s.entries.is_empty());
                    if any || had_traffic {
                        let _ = app.emit("traffic", snap);
                    }
                    had_traffic = any;
                }
                let now = Instant::now();
                if next > now {
                    std::thread::sleep(next - now);
                }
                next += TICK;
                if next < Instant::now() {
                    next = Instant::now() + TICK; // if we fell behind, do not try to catch up
                }
            }
        })
        .expect("could not start the telemetry thread");
}

impl mcp::Context for AppState {
    fn slow(&self, text: String) {
        self.note_slow(text);
    }

    fn status(&self) -> serde_json::Value {
        serde_json::to_value(self.hub().last_frame()).unwrap_or_default()
    }

    fn events(&self, n: usize) -> serde_json::Value {
        let b = self.hub().backlog();
        let start = b.len().saturating_sub(n);
        serde_json::to_value(&b[start..]).unwrap_or_default()
    }

    fn params(&self) -> serde_json::Value {
        serde_json::to_value(self.hub().params()).unwrap_or_default()
    }

    fn component_params(&self, component: u8) -> serde_json::Value {
        let hub = self.hub();
        if component == osd::COMPONENT {
            serde_json::to_value(hub.osd_layout()).unwrap_or_default()
        } else {
            serde_json::to_value(hub.component_params(component)).unwrap_or_default()
        }
    }

    fn preflight(&self) -> serde_json::Value {
        serde_json::to_value(self.hub().preflight()).unwrap_or_default()
    }

    fn flight(&self) -> serde_json::Value {
        serde_json::to_value(self.hub().fly_status()).unwrap_or_default()
    }

    fn logs(&self) -> serde_json::Value {
        let dir = recorder::log_dir();
        serde_json::json!({"directory": dir.display().to_string(), "logs": recorder::list_logs(&dir)})
    }

    fn log_summary(&self, name: &str) -> Result<serde_json::Value, String> {
        // A bare file name only: no path components.
        if name.contains(['/', '\\']) || name.contains("..") || !name.ends_with(".tlog") {
            return Err(format!("`{name}` is not a log name from list_logs"));
        }
        let counts =
            recorder::summarize(&recorder::log_dir().join(name)).map_err(|e| e.to_string())?;
        Ok(serde_json::json!({"log": name, "messages": counts}))
    }

    fn commands_enabled(&self) -> bool {
        std::env::var("OXIDECK_MCP_COMMANDS").is_ok_and(|v| v == "1")
    }

    fn command(&self, args: &serde_json::Value) -> Result<serde_json::Value, String> {
        let text = |k: &str| args.get(k).and_then(serde_json::Value::as_str);
        let name = text("command").ok_or("missing argument `command`")?;
        let component = match args.get("component") {
            None => None,
            Some(c) => Some(
                c.as_u64()
                    .and_then(|c| u8::try_from(c).ok())
                    .filter(|&c| c > 0)
                    .ok_or("`component` must be 1..255")?,
            ),
        };
        let number = |k: &str| {
            #[allow(
                clippy::cast_possible_truncation,
                reason = "MAVLink parameters are f32"
            )]
            args.get(k)
                .and_then(serde_json::Value::as_f64)
                .map(|v| v as f32)
        };
        if name == "stop_motors" {
            let mut hub = self.hub();
            hub.note(telemetry::EventKind::Link, format!("AI (MCP): {name}"));
            hub.stop_motors().inspect_err(|e| {
                hub.note_rejected(format!("AI (MCP) {name} refused: {e}"));
            })?;
            return Ok(serde_json::json!({
                "sent": name,
                "note": "follow it with get_flight_status; the vehicle's answers appear in get_events"
            }));
        }
        let cmd = match name {
            "takeoff" => Command::Takeoff {
                height_m: number("height_m")
                    .or_else(|| self.hub().fly_status().and_then(|s| s.tko_alt_max_m))
                    .ok_or("takeoff needs `height_m` until the vehicle's TKO_ALT_MAX is read")?,
            },
            "land" => Command::Land,
            "arm" => Command::Arm,
            "disarm" => Command::Disarm,
            "force_disarm" => Command::ForceDisarm,
            "save_params" => Command::SaveParams,
            "request_params" => {
                component.map_or(Command::RequestParams, Command::RequestComponentParams)
            }
            "set_param" if component.is_some() => {
                let comp = component.unwrap_or(osd::COMPONENT);
                Command::SetComponentParam {
                    component: comp,
                    name: text("name").ok_or("set_param needs `name`")?.to_string(),
                    value: mcp_component_value(args, comp)?,
                }
            }
            "calibrate_gyro" => Command::CalibrateGyro,
            "calibrate_accel" => Command::CalibrateAccel,
            "set_mode" => {
                let m = text("mode").ok_or("set_mode needs `mode`")?;
                Command::SetMode(FlightMode::parse(m).ok_or_else(|| format!("unknown mode: {m}"))?)
            }
            "set_param" => {
                let value = args
                    .get("value")
                    .and_then(serde_json::Value::as_f64)
                    .ok_or("set_param needs a numeric `value`")?;
                #[allow(
                    clippy::cast_possible_truncation,
                    reason = "MAVLink parameters are f32"
                )]
                Command::SetParam {
                    name: text("name").ok_or("set_param needs `name`")?.to_string(),
                    value: value as f32,
                }
            }
            other => return Err(format!("unknown command `{other}`")),
        };
        let mut hub = self.hub();
        hub.note(telemetry::EventKind::Link, format!("AI (MCP): {name}"));
        let ticket = hub.command_tracked(cmd).inspect_err(|e| {
            hub.note_rejected(format!("AI (MCP) {name} not sent: {e}"));
        })?;
        Ok(serde_json::json!({
            "sent": name,
            "ticket": ticket,
            "note": "the vehicle's answer appears in get_events"
        }))
    }
}

/// The value of an MCP `set_param` on another component: `value`, or for
/// the OSD `column`, `row` and `shown` (default true) packed. Not clamped:
/// a bench test may want to see the vehicle refuse a value.
///
/// # Errors
/// No usable value.
pub fn mcp_component_value(args: &serde_json::Value, component: u8) -> Result<f32, String> {
    #[allow(
        clippy::cast_possible_truncation,
        reason = "MAVLink parameters are f32"
    )]
    let value = args
        .get("value")
        .and_then(serde_json::Value::as_f64)
        .map(|v| v as f32);
    if let Some(v) = value {
        return Ok(v);
    }
    let cell = |k: &str| {
        args.get(k)
            .and_then(serde_json::Value::as_u64)
            .and_then(|v| u8::try_from(v).ok())
    };
    match (component, cell("column"), cell("row")) {
        (osd::COMPONENT, Some(col), Some(row)) => {
            let shown = args
                .get("shown")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(true);
            let v = osd::pack(osd::Position { shown, col, row })
                .ok_or("column must be 0..29 and row 0..15")?;
            #[allow(clippy::cast_precision_loss, reason = "0..=1535 is exact")]
            Ok(v as f32)
        }
        (osd::COMPONENT, ..) => {
            Err("set_param on component 157 needs `value`, or `column` and `row`".into())
        }
        _ => Err("set_param needs a numeric `value`".into()),
    }
}

/// Builds the main window (config has `create: false`) with a WebView2
/// data folder that is known to be writable; tries the next candidate when
/// one fails, and reports every attempt instead of panicking blindly.
fn open_main_window(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let cfg = app
        .config()
        .app
        .windows
        .iter()
        .find(|w| w.label == "main")
        .cloned()
        .ok_or("no 'main' window in tauri.conf.json")?;
    let mut attempts = Vec::new();
    for dir in webview_dir::candidates(app.path().app_local_data_dir().ok()) {
        if let Err(e) = webview_dir::writable(&dir) {
            attempts.push(e);
            continue;
        }
        match tauri::WebviewWindowBuilder::from_config(app.handle(), &cfg)
            .and_then(|b| b.data_directory(dir.clone()).build())
        {
            Ok(_) => {
                eprintln!("OxiDeck: WebView2 data folder {}", dir.display());
                return Ok(());
            }
            Err(e) => attempts.push(format!("webview in {}: {e}", dir.display())),
        }
    }
    let msg = format!(
        "OxiDeck could not open its window:\n  {}",
        attempts.join("\n  ")
    );
    eprintln!("{msg}");
    Err(msg.into())
}

/// Starts the application.
pub fn run() {
    let state = AppState::default();
    let viewer = LogViewer::default();
    let tiles = tile_workers();
    tauri::Builder::default()
        .manage(state.clone())
        .manage(FirmwareState::default())
        .manage(viewer.clone())
        // Map tiles: the map view loads `tile://localhost/<provider>/<z>/<x>/<y>`
        // (`http://tile.localhost/...` on Windows); the back end answers
        // from its cache or fetches (map_service.rs).
        .register_asynchronous_uri_scheme_protocol("tile", move |ctx, request, responder| {
            let app = ctx.app_handle().clone();
            let path = request.uri().path().to_string();
            let job: TileJob = Box::new(move || responder.respond(tile_response(&app, &path)));
            if let Err(e) = tiles.send(job) {
                // Workers gone: answer on this thread.
                (e.0)();
            }
        })
        .setup(move |app| {
            spawn_pump(app.handle().clone(), state.clone());
            // Map: tile cache in the local data folder, settings (and the
            // user's providers) in the configuration folder.
            let cache_dir = app
                .path()
                .app_local_data_dir()
                .map(|d| d.join("map-cache"))
                .unwrap_or_else(|_| std::env::temp_dir().join("oxideck-map-cache"));
            let config = app
                .path()
                .app_config_dir()
                .map(|d| d.join("map.json"))
                .unwrap_or_else(|_| cache_dir.join("map.json"));
            match map_service::MapService::open(&cache_dir, &config) {
                Ok(m) => {
                    app.manage(terrain_service::TerrainService::new(m.clone()));
                    app.manage(m);
                }
                Err(e) => {
                    state.hub().note_rejected(format!("Map not available: {e}"));
                }
            }
            // AI interface (read-only MCP) on localhost.
            let port = std::env::var("OXIDECK_MCP_PORT")
                .ok()
                .and_then(|p| p.parse().ok())
                .unwrap_or(mcp::DEFAULT_PORT);
            let ctx: Arc<dyn mcp::Context> = Arc::new(state.clone());
            let note = match mcp::spawn(ctx, port) {
                Ok(p) => (
                    telemetry::EventKind::Link,
                    format!(
                        "AI interface (MCP, {}): http://127.0.0.1:{p}/mcp",
                        if mcp::Context::commands_enabled(&state) {
                            "BENCH COMMANDS ENABLED"
                        } else {
                            "read-only"
                        }
                    ),
                ),
                Err(e) => (
                    telemetry::EventKind::Rejected,
                    format!("AI interface not started (port {port}): {e}"),
                ),
            };
            state.hub().note(note.0, note.1);
            // A source chosen at start-up, for unattended runs (a bench
            // script, an AI assistant reading through the MCP interface):
            // `OXIDECK_SOURCE=<kind>[:<address>]`, e.g. `serial:COM7`
            // or `mavlink:0.0.0.0:14550`. The operator can still switch
            // in the UI. Opened on its own thread: an open can block for
            // seconds, and `setup` runs before the window shows.
            if let Ok(spec) = std::env::var("OXIDECK_SOURCE") {
                let state = state.clone();
                std::thread::spawn(move || {
                    let (kind, addr) = match spec.split_once(':') {
                        Some((k, a)) => (k, Some(a)),
                        None => (spec.as_str(), None),
                    };
                    let result = SourceKind::parse(kind)
                        .ok_or_else(|| format!("unknown source: {kind}"))
                        .and_then(|k| state.select(k, addr));
                    if let Err(e) = result {
                        state.hub().note_rejected(format!("OXIDECK_SOURCE: {e}"));
                    }
                });
            }
            // A flight log opened at start-up in the LOG tab (previews,
            // screenshots, a script): `OXIDECK_OPEN_LOG=<path to .oxl>`.
            if let Some(path) = std::env::var_os("OXIDECK_OPEN_LOG") {
                let (viewer, state) = (viewer.clone(), state.clone());
                std::thread::spawn(move || {
                    let path = std::path::PathBuf::from(path);
                    match read_flight_log(&path) {
                        Ok(log) => {
                            state.hub().note(
                                telemetry::EventKind::Link,
                                format!("Log viewer: opened {}", path.display()),
                            );
                            viewer.set(Some(log));
                        }
                        Err(e) => {
                            state.hub().note_rejected(format!("OXIDECK_OPEN_LOG: {e}"));
                        }
                    }
                });
            }
            open_main_window(app)?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            arm,
            disarm,
            force_disarm,
            set_mode,
            select_source,
            link_info,
            serial_ports,
            reboot_oxiboot,
            firmware_open,
            firmware_flash,
            firmware_status,
            firmware_usb_list,
            firmware_cancel,
            reboot_rom_loader,
            reboot,
            board_mounting_check,
            align_start,
            align_pose2,
            align_level_only,
            align_cancel,
            align_status,
            request_params,
            save_params,
            calibrate_gyro,
            calibrate_accel,
            motor_test,
            component_metadata,
            board_identity,
            request_component_metadata,
            set_param,
            params,
            osd_layout,
            osd_request,
            osd_place,
            osd_set,
            event_backlog,
            preflight,
            log_list,
            log_download,
            log_cancel,
            log_status,
            log_reveal,
            flight_log_open,
            flight_log_open_downloaded,
            flight_log_summary,
            flight_log_window,
            flight_log_at,
            flight_log_close,
            ble_scan,
            takeoff,
            land,
            stop_motors,
            fly_status,
            traffic_settings,
            traffic_set_settings,
            map_providers,
            map_settings,
            map_set_options,
            map_save_provider,
            map_delete_provider,
            map_cache_stats,
            map_cache_clear,
            map_offline_plan,
            map_offline_start,
            map_offline_status,
            map_offline_cancel,
            map_offline_areas,
            map_offline_delete,
            map_offline_plan_terrain,
            map_set_terrain,
            map_terrain_ground,
            map_terrain_vehicle,
            map_terrain_profile,
            map_open_attribution
        ])
        .run(tauri::generate_context!())
        .expect("could not start the Tauri application");
}

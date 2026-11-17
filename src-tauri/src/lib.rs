// SPDX-License-Identifier: GPL-3.0-or-later
//! Oxipilot ground control station (GCS): the Tauri v2 back end.
//!
//! Modules:
//! - [`telemetry`]: source-independent types (frame, events, commands,
//!   command answers) and the `TelemetrySource` contract,
//! - [`mavlink_link`]: the MAVLink 2 source over UDP or a serial / USB port,
//! - [`hub`]: the active source and the event backlog,
//! - [`recorder`]: the GCS log (`.tlog`) of every connection,
//! - [`mcp`]: the read-only AI interface (MCP over HTTP on localhost),
//! - [`webview_dir`]: picks a writable WebView2 data folder.
//!
//! The front end gets a `telemetry` event at ~30 Hz, `gcs-events` when there
//! are new log lines, `status-text` with every STATUSTEXT in order and
//! `command-result` when the vehicle answers (or does not answer) a command.
//! Commands that send a `COMMAND_LONG` return a ticket that the matching
//! `command-result` carries.
//!
//! License: GPL-3.0-or-later + commercial (README "License"). It does not
//! depend on the core crates (core-*, oxi-log...) for now: the contract is MAVLink 2.

pub mod hub;
pub mod mavlink_link;
pub mod mcp;
pub mod recorder;
pub mod telemetry;
pub mod webview_dir;

use hub::{Hub, SourceKind};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tauri::{Emitter, Manager};
use telemetry::{Command, Event, FlightMode};

/// Telemetry send period (~30 Hz).
pub const TICK: Duration = Duration::from_micros(33_333);

/// Shared state managed by Tauri.
#[derive(Clone, Default)]
pub struct AppState(Arc<Mutex<Hub>>);

impl AppState {
    fn hub(&self) -> MutexGuard<'_, Hub> {
        // Poisoned lock: the data is for display only, carry on.
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[tauri::command]
fn arm(state: tauri::State<'_, AppState>) -> Result<Option<u32>, String> {
    state.hub().command_tracked(Command::Arm)
}

#[tauri::command]
fn disarm(state: tauri::State<'_, AppState>) -> Result<Option<u32>, String> {
    state.hub().command_tracked(Command::Disarm)
}

/// Emergency stop: disarms even in the air (the UI asks first).
#[tauri::command]
fn force_disarm(state: tauri::State<'_, AppState>) -> Result<Option<u32>, String> {
    state.hub().command_tracked(Command::ForceDisarm)
}

#[tauri::command]
fn set_mode(state: tauri::State<'_, AppState>, mode: String) -> Result<Option<u32>, String> {
    let m = FlightMode::parse(&mode).ok_or_else(|| format!("unknown mode: {mode}"))?;
    state.hub().command_tracked(Command::SetMode(m))
}

#[tauri::command]
fn select_source(
    state: tauri::State<'_, AppState>,
    kind: String,
    addr: Option<String>,
) -> Result<(), String> {
    let k = SourceKind::parse(&kind).ok_or_else(|| format!("unknown source: {kind}"))?;
    let mut hub = state.hub();
    hub.select(k, addr.as_deref()).inspect_err(|e| {
        hub.note_rejected(format!("Could not switch source: {e}"));
    })
}

#[tauri::command]
fn reboot_bootloader(state: tauri::State<'_, AppState>) -> Result<Option<u32>, String> {
    state.hub().command_tracked(Command::RebootToBootloader)
}

#[tauri::command]
fn serial_ports() -> Vec<String> {
    mavlink_link::serial_ports()
}

#[tauri::command]
fn save_params(state: tauri::State<'_, AppState>) -> Result<Option<u32>, String> {
    state.hub().command_tracked(Command::SaveParams)
}

#[tauri::command]
fn calibrate_gyro(state: tauri::State<'_, AppState>) -> Result<Option<u32>, String> {
    state.hub().command_tracked(Command::CalibrateGyro)
}

#[tauri::command]
fn calibrate_accel(state: tauri::State<'_, AppState>) -> Result<Option<u32>, String> {
    state.hub().command_tracked(Command::CalibrateAccel)
}

#[tauri::command]
fn motor_test(
    state: tauri::State<'_, AppState>,
    output: u8,
    percent: f32,
    timeout_s: f32,
) -> Result<Option<u32>, String> {
    if !(percent.is_finite() && (0.0..=100.0).contains(&percent)) {
        return Err("motor test: throttle must be 0..100 %".into());
    }
    state.hub().command_tracked(Command::MotorTest {
        output,
        percent,
        timeout_s: timeout_s.clamp(0.1, 3.0),
    })
}

#[tauri::command]
fn request_params(state: tauri::State<'_, AppState>) -> Result<(), String> {
    state.hub().command(Command::RequestParams)
}

#[tauri::command]
fn set_param(state: tauri::State<'_, AppState>, name: String, value: f32) -> Result<(), String> {
    if !value.is_finite() {
        return Err(format!("{name}: value must be a number"));
    }
    state.hub().command(Command::SetParam { name, value })
}

#[tauri::command]
fn params(state: tauri::State<'_, AppState>) -> Vec<telemetry::ParamEntry> {
    state.hub().params()
}

#[tauri::command]
fn event_backlog(state: tauri::State<'_, AppState>) -> Vec<Event> {
    state.hub().backlog()
}

/// Thread that advances the source at a fixed rate and emits events to the front end.
fn spawn_pump(app: tauri::AppHandle, state: AppState) {
    std::thread::Builder::new()
        .name("telemetri".into())
        .spawn(move || {
            let mut last = Instant::now();
            let mut next = last + TICK;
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
        let cmd = match name {
            "arm" => Command::Arm,
            "disarm" => Command::Disarm,
            "force_disarm" => Command::ForceDisarm,
            "save_params" => Command::SaveParams,
            "request_params" => Command::RequestParams,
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
    tauri::Builder::default()
        .manage(state.clone())
        .setup(move |app| {
            spawn_pump(app.handle().clone(), state.clone());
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
            // in the UI.
            if let Ok(spec) = std::env::var("OXIDECK_SOURCE") {
                let (kind, addr) = match spec.split_once(':') {
                    Some((k, a)) => (k, Some(a)),
                    None => (spec.as_str(), None),
                };
                let mut hub = state.hub();
                let result = SourceKind::parse(kind)
                    .ok_or_else(|| format!("unknown source: {kind}"))
                    .and_then(|k| hub.select(k, addr));
                if let Err(e) = result {
                    hub.note_rejected(format!("OXIDECK_SOURCE: {e}"));
                }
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
            serial_ports,
            reboot_bootloader,
            request_params,
            save_params,
            calibrate_gyro,
            calibrate_accel,
            motor_test,
            set_param,
            params,
            event_backlog
        ])
        .run(tauri::generate_context!())
        .expect("could not start the Tauri application");
}

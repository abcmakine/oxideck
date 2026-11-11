// SPDX-License-Identifier: Apache-2.0
//! Oxipilot yer kontrol istasyonu (GCS) prototipi — Tauri v2 arka ucu.
//!
//! Modüller:
//! - [`telemetry`]: kaynaktan bağımsız tipler ve `TelemetrySource` sözleşmesi,
//! - [`demo`]: yerleşik demo üreticisi (kalkış → 5 m tutma → iniş),
//! - [`mavlink_link`]: MAVLink 2 / UDP kaynağı (hazırlık katmanı),
//! - [`hub`]: etkin kaynak + olay geçmişi.
//!
//! Ön yüze ~30 Hz `telemetry` olayı ve gerektikçe `gcs-events` olayı
//! gönderilir; komutlar `arm`, `disarm`, `set_mode`, `select_source`,
//! `event_backlog`'dur.
//!
//! Lisans: Apache-2.0. GPL çekirdek crate'lerine (core-*, oxi-log...)
//! bilinçli olarak bağımlı değildir.

pub mod demo;
pub mod hub;
pub mod mavlink_link;
pub mod telemetry;

use hub::{Hub, SourceKind};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tauri::{Emitter, Manager};
use telemetry::{Command, Event, FlightMode};

/// Telemetri gönderim periyodu (~30 Hz).
pub const TICK: Duration = Duration::from_micros(33_333);

/// Tauri'nin yönettiği paylaşılan durum.
#[derive(Clone, Default)]
pub struct AppState(Arc<Mutex<Hub>>);

impl AppState {
    fn hub(&self) -> MutexGuard<'_, Hub> {
        // Zehirlenmiş kilit: veri yalnızca gösterim içindir, devam et.
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[tauri::command]
fn arm(state: tauri::State<'_, AppState>) -> Result<(), String> {
    state.hub().command(Command::Arm)
}

#[tauri::command]
fn disarm(state: tauri::State<'_, AppState>) -> Result<(), String> {
    state.hub().command(Command::Disarm)
}

#[tauri::command]
fn set_mode(state: tauri::State<'_, AppState>, mode: String) -> Result<(), String> {
    let m = FlightMode::parse(&mode).ok_or_else(|| format!("Bilinmeyen mod: {mode}"))?;
    state.hub().command(Command::SetMode(m))
}

#[tauri::command]
fn select_source(
    state: tauri::State<'_, AppState>,
    kind: String,
    addr: Option<String>,
) -> Result<(), String> {
    let k = SourceKind::parse(&kind).ok_or_else(|| format!("Bilinmeyen kaynak: {kind}"))?;
    let mut hub = state.hub();
    hub.select(k, addr.as_deref()).inspect_err(|e| {
        hub.note_rejected(format!("Kaynak değiştirilemedi: {e}"));
    })
}

#[tauri::command]
fn reboot_bootloader(state: tauri::State<'_, AppState>) -> Result<(), String> {
    state.hub().command(Command::RebootToBootloader)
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

/// Kaynağı sabit hızda ilerletip ön yüze olay yayan iş parçacığı.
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
                let (frame, events) = state.hub().tick(dt);
                if app.emit("telemetry", frame).is_err() {
                    break; // uygulama kapanıyor
                }
                if !events.is_empty() {
                    let _ = app.emit("gcs-events", events);
                }
                let now = Instant::now();
                if next > now {
                    std::thread::sleep(next - now);
                }
                next += TICK;
                if next < Instant::now() {
                    next = Instant::now() + TICK; // geride kaldıysak yakalamaya çalışma
                }
            }
        })
        .expect("telemetri iş parçacığı başlatılamadı");
}

/// Uygulamayı başlatır.
pub fn run() {
    let state = AppState::default();
    tauri::Builder::default()
        .manage(state.clone())
        .setup(move |app| {
            spawn_pump(app.handle().clone(), state.clone());
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.set_title("OxiDeck (prototip)");
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            arm,
            disarm,
            set_mode,
            select_source,
            reboot_bootloader,
            request_params,
            set_param,
            params,
            event_backlog
        ])
        .run(tauri::generate_context!())
        .expect("Tauri uygulaması başlatılamadı");
}

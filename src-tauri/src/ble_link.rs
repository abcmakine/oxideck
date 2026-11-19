// SPDX-License-Identifier: GPL-3.0-or-later
//! The Bluetooth LE carrier of a profile's link, on `btleplug`
//! (MIT / Apache-2.0 / BSD-3-Clause; WinRT on Windows).
//!
//! It only moves BLE values: writes to the up characteristic, notifications from
//! the down characteristic (UUIDs in the [`crate::ble_profile`] profile). The tunnel, the fragmentation
//! and the poll pacing are above it ([`crate::crtp_tunnel::CarrierLink`]),
//! the same code the tests drive with a fake carrier.
//!
//! A thread with its own small tokio runtime holds the connection. While
//! connected it writes what the link queued and forwards every
//! notification; when the connection drops, or nothing comes down for
//! the profile's `reconnect_silence_us`, it disconnects and tries again
//! every the profile's `reconnect_period_us`. Writes queued while not
//! connected are dropped, never sent later. Dropping the carrier stops the
//! thread (the connection is closed).
//!
//! **Not tried with a real device or adapter.** It builds and is
//! reviewed against the `btleplug` API only; the plan's Stage 1 desk
//! checks come first.

use crate::ble_profile::{self, BleProfile};
use crate::crtp_tunnel::GattCarrier;
use btleplug::api::{
    Central, CharPropFlags, Characteristic, Manager as _, Peripheral as _, ScanFilter, WriteType,
};
use btleplug::platform::{Adapter, Manager, Peripheral};
use futures_util::{FutureExt, StreamExt};
use serde::Serialize;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};
use uuid::Uuid;

/// How long a scan listens for advertisements.
pub const SCAN_TIME: Duration = Duration::from_millis(2500);
/// How long a connection attempt looks for the chosen device.
pub const FIND_TIMEOUT: Duration = Duration::from_secs(6);
/// The carrier thread's loop period.
const LOOP_PERIOD: Duration = Duration::from_millis(2);
/// How often the thread asks the stack whether the connection is still up.
const CONNECTED_CHECK: Duration = Duration::from_millis(500);

/// A device found by [`scan`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BleDevice {
    /// The platform's id of the device (the BLE address on Windows).
    pub id: String,
    /// Advertised name (empty when none).
    pub name: String,
    /// Signal strength, dBm, if the stack reported it.
    pub rssi: Option<i16>,
    /// Display name of the profile the device matched.
    pub profile: String,
    /// What to hand back to connect: profile id and device id
    /// ([`ble_profile::choice`]).
    pub choice: String,
}

fn uuid(v: u128) -> Uuid {
    Uuid::from_u128(v)
}

fn runtime() -> Result<tokio::runtime::Runtime, String> {
    tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .map_err(|e| format!("Bluetooth runtime: {e}"))
}

async fn adapter() -> Result<Adapter, String> {
    let m = Manager::new()
        .await
        .map_err(|e| format!("Bluetooth not available: {e}"))?;
    m.adapters()
        .await
        .map_err(|e| format!("Bluetooth adapters: {e}"))?
        .into_iter()
        .next()
        .ok_or_else(|| "no Bluetooth adapter found".to_string())
}

/// The peripherals the adapter has seen that match one of `profiles`, each
/// with its profile.
async fn known_devices<'a>(
    a: &Adapter,
    profiles: &'a [BleProfile],
) -> Vec<(Peripheral, BleDevice, &'a BleProfile)> {
    let mut out = Vec::new();
    for p in a.peripherals().await.unwrap_or_default() {
        let props = p.properties().await.ok().flatten().unwrap_or_default();
        let name = props.local_name.or(props.advertisement_name);
        let services: Vec<u128> = props.services.iter().map(Uuid::as_u128).collect();
        if let Some(profile) = ble_profile::match_device(profiles, name.as_deref(), &services) {
            let id = p.id().to_string();
            out.push((
                p.clone(),
                BleDevice {
                    choice: ble_profile::choice(&profile.id, &id),
                    profile: profile.display_name.clone(),
                    id,
                    name: name.unwrap_or_default(),
                    rssi: props.rssi,
                },
                profile,
            ));
        }
    }
    out
}

/// Listens for [`SCAN_TIME`] and lists the devices seen that match a profile (blocking;
/// call it off the UI thread).
///
/// # Errors
/// No Bluetooth adapter, or the scan could not start.
pub fn scan() -> Result<Vec<BleDevice>, String> {
    runtime()?.block_on(async {
        let a = adapter().await?;
        a.start_scan(ScanFilter::default())
            .await
            .map_err(|e| format!("Bluetooth scan: {e}"))?;
        tokio::time::sleep(SCAN_TIME).await;
        let list = known_devices(&a, ble_profile::bundled()).await;
        let _ = a.stop_scan().await;
        Ok(list.into_iter().map(|(_, d, _)| d).collect())
    })
}

/// What the carrier thread hands to the link.
enum Down {
    Value(Vec<u8>),
    Note(String),
}

/// The Bluetooth carrier: a [`GattCarrier`] over a background thread.
pub struct BleCarrier {
    up: tokio::sync::mpsc::UnboundedSender<Vec<u8>>,
    down: mpsc::Receiver<Down>,
    connected: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    /// Values handed to the thread and not written yet.
    pending: Arc<AtomicUsize>,
    values: Vec<Vec<u8>>,
    notes: Vec<String>,
}

impl BleCarrier {
    /// Starts the thread that connects to device `id` (from [`scan`]) with
    /// the profile it matched and keeps the connection.
    ///
    /// # Errors
    /// The thread could not start.
    pub fn start(profile: &BleProfile, id: &str) -> Result<Self, String> {
        let (up_tx, up_rx) = tokio::sync::mpsc::unbounded_channel();
        let (down_tx, down_rx) = mpsc::channel();
        let connected = Arc::new(AtomicBool::new(false));
        let stop = Arc::new(AtomicBool::new(false));
        let pending = Arc::new(AtomicUsize::new(0));
        let (c, s, id) = (connected.clone(), stop.clone(), id.to_string());
        let pend = pending.clone();
        let profile = profile.clone();
        std::thread::Builder::new()
            .name("ble".into())
            .spawn(move || match runtime() {
                Ok(rt) => rt.block_on(run(profile, id, up_rx, down_tx, c, s, pend)),
                Err(e) => {
                    let _ = down_tx.send(Down::Note(e));
                }
            })
            .map_err(|e| format!("could not start the Bluetooth thread: {e}"))?;
        Ok(Self {
            up: up_tx,
            down: down_rx,
            connected,
            stop,
            pending,
            values: Vec::new(),
            notes: Vec::new(),
        })
    }

    fn drain(&mut self) {
        while let Ok(d) = self.down.try_recv() {
            match d {
                Down::Value(v) => self.values.push(v),
                Down::Note(n) => self.notes.push(n),
            }
        }
    }
}

impl Drop for BleCarrier {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl GattCarrier for BleCarrier {
    fn write(&mut self, value: &[u8]) -> Result<(), String> {
        if !self.connected() {
            return Err("Bluetooth not connected".into());
        }
        self.up
            .send(value.to_vec())
            .map_err(|_| "Bluetooth thread stopped".to_string())?;
        let _ = self.pending.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    fn backlog(&self) -> usize {
        self.pending.load(Ordering::Relaxed)
    }

    fn notifications(&mut self) -> Vec<Vec<u8>> {
        self.drain();
        core::mem::take(&mut self.values)
    }

    fn connected(&self) -> bool {
        self.connected.load(Ordering::Relaxed)
    }

    fn take_notes(&mut self) -> Vec<String> {
        self.drain();
        core::mem::take(&mut self.notes)
    }
}

/// A connected device: the peripheral, its up and down characteristics and
/// its name.
struct Open {
    p: Peripheral,
    up: Characteristic,
    down: Characteristic,
    name: String,
}

async fn open(a: &Adapter, profile: &BleProfile, id: &str) -> Result<Open, String> {
    a.start_scan(ScanFilter::default())
        .await
        .map_err(|e| format!("Bluetooth scan: {e}"))?;
    let t0 = Instant::now();
    let found = loop {
        let seen = known_devices(a, core::slice::from_ref(profile)).await;
        if let Some((p, d, _)) = seen.into_iter().find(|(_, d, _)| d.id == id) {
            break Some((p, d));
        }
        if t0.elapsed() > FIND_TIMEOUT {
            break None;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    let _ = a.stop_scan().await;
    let (p, dev) = found.ok_or_else(|| {
        format!(
            "{} {id} not found: powered off, out of range, or its Bluetooth is disabled (power-cycle it)",
            profile.display_name
        )
    })?;
    p.connect()
        .await
        .map_err(|e| format!("Bluetooth connect to {id}: {e}"))?;
    p.discover_services()
        .await
        .map_err(|e| format!("Bluetooth services of {id}: {e}"))?;
    let chars = p.characteristics();
    let find = |u: u128| chars.iter().find(|c| c.uuid == uuid(u)).cloned();
    let (Some(up), Some(down)) = (find(profile.up_uuid), find(profile.down_uuid)) else {
        let _ = p.disconnect().await;
        return Err(format!(
            "{id} has no up/down characteristics of the {} profile (not that device, or other UUIDs)",
            profile.display_name
        ));
    };
    p.subscribe(&down)
        .await
        .map_err(|e| format!("Bluetooth notifications of {id}: {e}"))?;
    let name = if dev.name.is_empty() {
        id.to_string()
    } else {
        dev.name
    };
    Ok(Open { p, up, down, name })
}

/// One connection: forwards values both ways until it ends; returns why.
async fn session(
    profile: &BleProfile,
    o: &Open,
    up_rx: &mut tokio::sync::mpsc::UnboundedReceiver<Vec<u8>>,
    down_tx: &mpsc::Sender<Down>,
    pending: &AtomicUsize,
    stop: &AtomicBool,
) -> String {
    let mut stream = match o.p.notifications().await {
        Ok(s) => s,
        Err(e) => return format!("Bluetooth notifications: {e}"),
    };
    let acknowledged =
        profile.acknowledged_writes && o.up.properties.contains(CharPropFlags::WRITE);
    let write = if !acknowledged
        && o.up
            .properties
            .contains(CharPropFlags::WRITE_WITHOUT_RESPONSE)
    {
        WriteType::WithoutResponse
    } else {
        WriteType::WithResponse
    };
    let silence = Duration::from_micros(profile.timing.reconnect_silence_us);
    let mut last_rx = Instant::now();
    let mut checked = Instant::now();
    loop {
        if stop.load(Ordering::Relaxed) {
            return "Bluetooth link closed".into();
        }
        loop {
            match stream.next().now_or_never() {
                Some(Some(n)) => {
                    if n.uuid == o.down.uuid {
                        last_rx = Instant::now();
                        if down_tx.send(Down::Value(n.value)).is_err() {
                            return "Bluetooth link closed".into();
                        }
                    }
                }
                Some(None) => return "Bluetooth notifications ended: connection lost".into(),
                None => break,
            }
        }
        loop {
            match up_rx.try_recv() {
                Ok(v) => {
                    let r = o.p.write(&o.up, &v, write).await;
                    let _ = pending.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                        Some(n.saturating_sub(1))
                    });
                    if let Err(e) = r {
                        return format!("Bluetooth write failed: {e}");
                    }
                }
                Err(tokio::sync::mpsc::error::TryRecvError::Empty) => break,
                Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => {
                    return "Bluetooth link closed".into();
                }
            }
        }
        if last_rx.elapsed() > silence {
            return format!(
                "no data from the vehicle for {} ms: reconnecting",
                profile.timing.reconnect_silence_us / 1000
            );
        }
        if checked.elapsed() > CONNECTED_CHECK {
            checked = Instant::now();
            if !o.p.is_connected().await.unwrap_or(false) {
                return "Bluetooth connection lost".into();
            }
        }
        tokio::time::sleep(LOOP_PERIOD).await;
    }
}

/// The carrier thread: connect, forward, reconnect, until stopped.
async fn run(
    profile: BleProfile,
    id: String,
    mut up_rx: tokio::sync::mpsc::UnboundedReceiver<Vec<u8>>,
    down_tx: mpsc::Sender<Down>,
    connected: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    pending: Arc<AtomicUsize>,
) {
    let note = |t: String| down_tx.send(Down::Note(t)).is_ok();
    let a = match adapter().await {
        Ok(a) => a,
        Err(e) => {
            note(e);
            return;
        }
    };
    let mut last_note = String::new();
    while !stop.load(Ordering::Relaxed) {
        match open(&a, &profile, &id).await {
            Ok(o) => {
                connected.store(true, Ordering::Relaxed);
                note(format!("Bluetooth connected: {}", o.name));
                let why = session(&profile, &o, &mut up_rx, &down_tx, &pending, &stop).await;
                connected.store(false, Ordering::Relaxed);
                let _ = o.p.disconnect().await;
                last_note.clear();
                if !note(why) {
                    return;
                }
            }
            // Repeated failures are logged once, not every attempt.
            Err(e) if e != last_note => {
                last_note.clone_from(&e);
                if !note(e) {
                    return;
                }
            }
            Err(_) => {}
        }
        // Writes queued for the lost connection are never sent later.
        while up_rx.try_recv().is_ok() {}
        pending.store(0, Ordering::Relaxed);
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_micros(profile.timing.reconnect_period_us) {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}

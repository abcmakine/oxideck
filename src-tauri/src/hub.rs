// SPDX-License-Identifier: GPL-3.0-or-later
//! Kaynak yöneticisi: etkin telemetri kaynağını tutar, kaynak değiştirir,
//! olay geçmişini saklar. Tauri'den bağımsızdır (birim testi için).

use crate::mavlink_link::{DEFAULT_LISTEN, MavlinkUdpSource};
use crate::telemetry::{
    Command, CommandResult, Event, EventKind, LinkState, TelemetryFrame, TelemetrySource,
};

/// Saklanan en fazla olay (ön yüz yeniden yüklenince geri verilir).
pub const BACKLOG_MAX: usize = 500;

/// Seçilebilir kaynak türü.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceKind {
    /// MAVLink 2 / UDP dinleyici.
    MavlinkUdp,
    /// MAVLink 2 over a serial / USB COM port.
    MavlinkSerial,
    /// No source: the link is closed (the port or socket is released).
    Idle,
}

impl SourceKind {
    /// Ön yüzün gönderdiği addan tür.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "mavlink" => Some(SourceKind::MavlinkUdp),
            "serial" => Some(SourceKind::MavlinkSerial),
            "none" => Some(SourceKind::Idle),
            _ => None,
        }
    }
}

/// No source chosen yet: no data, every command refused. The app starts
/// here and waits for the operator to connect (no simulated vehicle).
struct IdleSource;

impl TelemetrySource for IdleSource {
    fn step(&mut self, _dt_s: f32) -> TelemetryFrame {
        let mut f = TelemetryFrame::grounded("none");
        f.link = LinkState::Disconnected;
        f
    }

    fn drain_events(&mut self) -> Vec<Event> {
        Vec::new()
    }

    fn command(&mut self, _cmd: Command) -> Result<(), String> {
        Err("not connected: choose a MAVLink source and press Connect".into())
    }
}

/// Etkin kaynak + olay geçmişi.
pub struct Hub {
    source: Box<dyn TelemetrySource>,
    backlog: Vec<Event>,
    last: TelemetryFrame,
}

impl Default for Hub {
    fn default() -> Self {
        Self::new()
    }
}

impl Hub {
    /// Starts without a source (waiting for a connection).
    pub fn new() -> Self {
        Self {
            source: Box::new(IdleSource),
            backlog: Vec::new(),
            last: TelemetryFrame::grounded("none"),
        }
    }

    fn remember(&mut self, events: &[Event]) {
        self.backlog.extend_from_slice(events);
        if self.backlog.len() > BACKLOG_MAX {
            let extra = self.backlog.len() - BACKLOG_MAX;
            self.backlog.drain(..extra);
        }
    }

    /// Kaynağı ilerletir; kare ve yeni olaylar döner.
    pub fn tick(&mut self, dt_s: f32) -> (TelemetryFrame, Vec<Event>) {
        let frame = self.source.step(dt_s);
        self.last = frame;
        let events = self.source.drain_events();
        self.remember(&events);
        (frame, events)
    }

    /// Komutu etkin kaynağa iletir.
    pub fn command(&mut self, cmd: Command) -> Result<(), String> {
        self.source.command(cmd)
    }

    /// Sends a command and returns its ticket when the vehicle is expected
    /// to answer it; the answer comes later from [`drain_results`](Self::drain_results).
    pub fn command_tracked(&mut self, cmd: Command) -> Result<Option<u32>, String> {
        self.source.command(cmd)?;
        Ok(self.source.take_ticket())
    }

    /// Answers to ticketed commands since the last call.
    pub fn drain_results(&mut self) -> Vec<CommandResult> {
        self.source.drain_results()
    }

    /// Parameters reported by the vehicle.
    pub fn params(&self) -> Vec<crate::telemetry::ParamEntry> {
        self.source.params()
    }

    /// Kaynağı değiştirir. Başarısız olursa eski kaynak kalır.
    pub fn select(&mut self, kind: SourceKind, addr: Option<&str>) -> Result<(), String> {
        let new: Box<dyn TelemetrySource> = match kind {
            SourceKind::Idle => Box::new(IdleSource),
            SourceKind::MavlinkUdp => {
                let addr = addr.filter(|a| !a.is_empty()).unwrap_or(DEFAULT_LISTEN);
                Box::new(
                    MavlinkUdpSource::bind(addr).map_err(|e| format!("{addr} dinlenemedi: {e}"))?,
                )
            }
            SourceKind::MavlinkSerial => {
                let port = addr
                    .filter(|a| !a.is_empty())
                    .ok_or("serial port name needed (e.g. COM6)")?;
                Box::new(
                    crate::mavlink_link::MavlinkSource::open_serial(port)
                        .map_err(|e| format!("{port}: {e}"))?,
                )
            }
        };
        self.source = new;
        Ok(())
    }

    /// Olay geçmişinin kopyası.
    pub fn backlog(&self) -> Vec<Event> {
        self.backlog.clone()
    }

    /// Hata olayını geçmişe yazar (ön yüze de bir sonraki tikte gider).
    /// Latest frame (AI interface).
    pub fn last_frame(&self) -> TelemetryFrame {
        self.last
    }

    /// Records a GCS-side event (shown in the log, kept in the backlog).
    pub fn note(&mut self, kind: EventKind, text: String) -> Event {
        let e = Event {
            time_us: 0,
            kind,
            text,
        };
        self.remember(core::slice::from_ref(&e));
        e
    }

    pub fn note_rejected(&mut self, text: String) -> Event {
        let e = Event {
            time_us: 0,
            kind: EventKind::Rejected,
            text,
        };
        self.remember(core::slice::from_ref(&e));
        e
    }
}

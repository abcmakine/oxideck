// SPDX-License-Identifier: GPL-3.0-or-later
//! Source manager: holds the active telemetry source, switches sources and
//! keeps the event backlog. Independent of Tauri (for unit tests).

use crate::mavlink_link::{DEFAULT_LISTEN, MavlinkUdpSource};
use crate::telemetry::{
    Command, CommandResult, Event, EventKind, LinkState, TelemetryFrame, TelemetrySource,
};

/// Most events kept (handed back when the front end reloads).
pub const BACKLOG_MAX: usize = 500;

/// Selectable source kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceKind {
    /// MAVLink 2 / UDP listener.
    MavlinkUdp,
    /// MAVLink 2 over a serial / USB COM port.
    MavlinkSerial,
    /// No source: the link is closed (the port or socket is released).
    Idle,
}

impl SourceKind {
    /// Kind from the name the front end sends.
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

/// Active source + event backlog.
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

    /// Advances the source; returns the frame and new events.
    pub fn tick(&mut self, dt_s: f32) -> (TelemetryFrame, Vec<Event>) {
        let frame = self.source.step(dt_s);
        self.last = frame;
        let events = self.source.drain_events();
        self.remember(&events);
        (frame, events)
    }

    /// Passes the command to the active source.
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

    /// Switches the source. If it fails, the old source stays.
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

    /// Copy of the event backlog.
    pub fn backlog(&self) -> Vec<Event> {
        self.backlog.clone()
    }

    /// Writes an error event to the backlog (it reaches the front end on the next tick).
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

// SPDX-License-Identifier: GPL-3.0-or-later
//! Source manager: holds the active telemetry source, switches sources and
//! keeps the event backlog. Independent of Tauri (for unit tests).

use crate::mavlink_link::{DEFAULT_LISTEN, MavlinkUdpSource};
use crate::telemetry::{
    Command, CommandResult, Event, EventKind, LinkState, StatusText, TelemetryFrame,
    TelemetrySource,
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
    /// MAVLink 2 over Bluetooth LE, framed by a device profile
    /// (`ble-profiles/`); the address is the scan's `choice` (profile id and
    /// device id).
    MavlinkBle,
    /// No source: the link is closed (the port or socket is released).
    Idle,
}

impl SourceKind {
    /// The name the front end uses for this kind (the inverse of `parse`).
    pub fn name(self) -> &'static str {
        match self {
            SourceKind::MavlinkUdp => "mavlink",
            SourceKind::MavlinkSerial => "serial",
            SourceKind::MavlinkBle => "ble",
            SourceKind::Idle => "none",
        }
    }

    /// Kind from the name the front end sends.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "mavlink" => Some(SourceKind::MavlinkUdp),
            "serial" => Some(SourceKind::MavlinkSerial),
            "ble" => Some(SourceKind::MavlinkBle),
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
    /// GCS-side events ([`note`](Hub::note)) not handed out by `tick` yet.
    notes: Vec<Event>,
    last: TelemetryFrame,
    /// The link in use: kind and target as `select` got them. The one place
    /// both a connection made by hand and one made at start-up
    /// (`OXIDECK_SOURCE`) pass through, so the connection bar can show either.
    link: LinkChoice,
    /// The two-pose board alignment, fed every tick.
    align: crate::align_session::AlignSession,
    /// Air traffic alert thresholds (kept across sources).
    traffic_settings: crate::traffic::AlertSettings,
    /// Each aircraft's level at the last [`traffic`](Hub::traffic) call.
    traffic_alerts: crate::traffic::AlertMemory,
}

/// Which link the hub opened (see [`Hub::link_choice`]).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct LinkChoice {
    /// `"none"`, `"mavlink"`, `"serial"` or `"ble"` (what `select` is given).
    pub kind: &'static str,
    /// Port name, listen address or Bluetooth choice; empty for none.
    pub target: String,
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
            notes: Vec::new(),
            last: TelemetryFrame::grounded("none"),
            link: LinkChoice {
                kind: "none",
                target: String::new(),
            },
            align: crate::align_session::AlignSession::new(),
            traffic_settings: crate::traffic::AlertSettings::default(),
            traffic_alerts: crate::traffic::AlertMemory::default(),
        }
    }

    /// The link in use: kind and target (`"none"` while closed).
    pub fn link_choice(&self) -> LinkChoice {
        self.link.clone()
    }

    fn remember(&mut self, events: &[Event]) {
        self.backlog.extend_from_slice(events);
        if self.backlog.len() > BACKLOG_MAX {
            let extra = self.backlog.len() - BACKLOG_MAX;
            self.backlog.drain(..extra);
        }
    }

    /// Advances the source; returns the frame and new events: the GCS-side
    /// notes since the last tick (also written to the source's log), then
    /// the source's own.
    pub fn tick(&mut self, dt_s: f32) -> (TelemetryFrame, Vec<Event>) {
        let frame = self.source.step(dt_s);
        self.last = frame;
        self.align.feed(&frame);
        let mut events = core::mem::take(&mut self.notes);
        self.source.record_events(&events);
        let own = self.source.drain_events();
        self.remember(&own);
        events.extend(own);
        (frame, events)
    }

    /// Every STATUSTEXT since the last call, oldest first.
    pub fn drain_status(&mut self) -> Vec<StatusText> {
        self.source.drain_status()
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

    /// The autopilot's parameters as reported by the vehicle.
    pub fn params(&self) -> Vec<crate::telemetry::ParamEntry> {
        self.source.params()
    }

    /// The parameters of another component of the vehicle (`None` without
    /// a MAVLink source).
    pub fn component_params(&self, component: u8) -> Option<crate::telemetry::ComponentParams> {
        self.source.component_params(component)
    }

    /// Which board the vehicle is and what it runs.
    pub fn board_identity(&self) -> Option<crate::identity::BoardIdentity> {
        self.source.board_identity()
    }

    /// The vehicle's last `COMPONENT_METADATA` (general file URI and CRC).
    pub fn component_metadata(&self) -> Option<crate::telemetry::MetadataRef> {
        self.source.component_metadata()
    }

    /// The vehicle's OSD settings (component 157), decoded.
    pub fn osd_layout(&self) -> crate::osd::Layout {
        crate::osd::layout(self.component_params(crate::osd::COMPONENT).as_ref())
    }

    /// Moves or shows/hides OSD element `name` (clamped onto the screen)
    /// and sends it to the vehicle; returns the value sent.
    ///
    /// # Errors
    /// The settings are not read yet, `name` is no element, or the source
    /// refused to send.
    pub fn osd_place(
        &mut self,
        name: &str,
        col: i32,
        row: i32,
        shown: bool,
    ) -> Result<f32, String> {
        let value = crate::osd::place(&self.osd_layout(), name, col, row, shown)?;
        self.command(Command::SetComponentParam {
            component: crate::osd::COMPONENT,
            name: name.to_string(),
            value,
        })?;
        Ok(value)
    }

    /// The pre-flight checklist of the active source.
    pub fn preflight(&self) -> crate::preflight::Checklist {
        self.source.preflight()
    }

    /// Lists, downloads or cancels the vehicle's flight logs.
    ///
    /// # Errors
    /// See [`TelemetrySource::log_command`].
    pub fn log_command(&mut self, cmd: crate::vehicle_logs::LogCommand) -> Result<(), String> {
        self.source.log_command(cmd)
    }

    /// The vehicle log client's state (`None` without a MAVLink source).
    pub fn log_status(&self) -> Option<crate::vehicle_logs::LogStatus> {
        self.source.log_status()
    }

    /// Switches the source. If it fails, the old source stays.
    ///
    /// The open blocks (a serial port can take seconds): with the hub
    /// behind a lock, call [`open_source`](Hub::open_source) without the
    /// lock and [`install`](Hub::install) with it, as the app does.
    pub fn select(&mut self, kind: SourceKind, addr: Option<&str>) -> Result<(), String> {
        let new = Self::open_source(kind, addr)?;
        drop(self.install(kind, addr, new));
        Ok(())
    }

    /// Opens a source of `kind` on `addr` (port, socket or Bluetooth link),
    /// without touching any hub: this is the part of
    /// [`select`](Hub::select) that may block.
    ///
    /// # Errors
    /// The address is missing or not understood, or the open failed.
    pub fn open_source(
        kind: SourceKind,
        addr: Option<&str>,
    ) -> Result<Box<dyn TelemetrySource>, String> {
        Ok(match kind {
            SourceKind::Idle => Box::new(IdleSource),
            SourceKind::MavlinkUdp => {
                let addr = addr.filter(|a| !a.is_empty()).unwrap_or(DEFAULT_LISTEN);
                Box::new(
                    MavlinkUdpSource::bind(addr)
                        .map_err(|e| format!("cannot listen on {addr}: {e}"))?,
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
            SourceKind::MavlinkBle => {
                let choice = addr
                    .filter(|a| !a.is_empty())
                    .ok_or("Bluetooth device needed: scan and pick a device")?;
                let (profile, id) = crate::ble_profile::split_choice(choice)
                    .ok_or("Bluetooth device not understood: scan again and pick a device")?;
                let profile = crate::ble_profile::find(profile)
                    .ok_or_else(|| format!("unknown Bluetooth profile {profile}"))?;
                Box::new(crate::mavlink_link::MavlinkSource::open_ble(profile, id)?)
            }
        })
    }

    /// Makes `new` (opened by [`open_source`](Hub::open_source) for `kind`
    /// and `addr`) the active source and returns the old one. Dropping it
    /// closes its port, socket or Bluetooth connection: do that after the
    /// hub lock is released.
    #[must_use = "the old source closes when dropped; drop it outside the hub lock"]
    pub fn install(
        &mut self,
        kind: SourceKind,
        addr: Option<&str>,
        new: Box<dyn TelemetrySource>,
    ) -> Box<dyn TelemetrySource> {
        let old = core::mem::replace(&mut self.source, new);
        self.align.cancel();
        self.traffic_alerts = crate::traffic::AlertMemory::default();
        self.link = LinkChoice {
            kind: kind.name(),
            target: match kind {
                SourceKind::Idle => String::new(),
                SourceKind::MavlinkUdp => addr
                    .filter(|a| !a.is_empty())
                    .unwrap_or(DEFAULT_LISTEN)
                    .to_string(),
                _ => addr.unwrap_or_default().to_string(),
            },
        };
        old
    }

    /// The board mounting in use, from the vehicle's `BRD_*` (`None` while
    /// one has not arrived).
    pub fn board_mounting(&self) -> Option<crate::board_align::BoardMounting> {
        let params = self.source.params();
        crate::board_align::BoardMounting::from_params(|name| {
            params.iter().find(|p| p.name == name).map(|p| p.value)
        })
    }

    /// Board alignment: starts pose 1 (the vehicle standing level).
    ///
    /// # Errors
    /// Why it cannot start ("Disarm first", ...).
    pub fn align_start(&mut self) -> Result<(), String> {
        let old = self.board_mounting();
        self.align.start(&self.last, old)
    }

    /// Board alignment: measures pose 2 (nose raised).
    ///
    /// # Errors
    /// Pose 1 is not measured, or a precondition fails.
    pub fn align_pose2(&mut self) -> Result<(), String> {
        self.align.pose2(&self.last)
    }

    /// Board alignment: solves from pose 1 alone (roll and pitch).
    ///
    /// # Errors
    /// Pose 1 is not measured.
    pub fn align_level_only(&mut self) -> Result<(), String> {
        self.align.level_only()
    }

    /// Board alignment: stops it.
    pub fn align_cancel(&mut self) {
        self.align.cancel();
    }

    /// Board alignment: where it is.
    pub fn align_status(&self) -> crate::align_session::AlignStatus {
        self.align.status()
    }

    /// Stop motors (see [`TelemetrySource::stop_motors`]).
    ///
    /// # Errors
    /// Why the first forced disarm was not sent.
    pub fn stop_motors(&mut self) -> Result<(), String> {
        self.source.stop_motors()
    }

    /// What the fly view shows besides the frame (`None` without a
    /// MAVLink source).
    pub fn fly_status(&self) -> Option<crate::telemetry::FlyStatus> {
        self.source.fly_status()
    }

    /// Air traffic now (`None`: the source carries none). An aircraft whose
    /// alert level rose since the last call is logged as a
    /// [`EventKind::Traffic`] note (handed out by the next tick).
    pub fn traffic(&mut self) -> Option<crate::traffic::TrafficSnapshot> {
        let snap = self.source.traffic(&self.traffic_settings)?;
        for text in self.traffic_alerts.rises(&snap) {
            self.note(EventKind::Traffic, text);
        }
        Some(snap)
    }

    /// The air traffic alert thresholds.
    pub fn traffic_settings(&self) -> crate::traffic::AlertSettings {
        self.traffic_settings
    }

    /// Sets the air traffic alert thresholds.
    ///
    /// # Errors
    /// A value is out of range (the old settings stay).
    pub fn set_traffic_settings(&mut self, s: crate::traffic::AlertSettings) -> Result<(), String> {
        s.validate()?;
        self.traffic_settings = s;
        Ok(())
    }

    /// Copy of the event backlog.
    pub fn backlog(&self) -> Vec<Event> {
        self.backlog.clone()
    }

    /// Latest frame (AI interface).
    pub fn last_frame(&self) -> TelemetryFrame {
        self.last
    }

    /// Records a GCS-side event: kept in the backlog at once, handed out by
    /// the next [`tick`](Self::tick) (so the UI gets it live) and written to
    /// the source's `.events.txt` then.
    pub fn note(&mut self, kind: EventKind, text: String) -> Event {
        let e = Event {
            time_us: self.last.time_us,
            kind,
            text,
        };
        self.remember(core::slice::from_ref(&e));
        self.notes.push(e.clone());
        if self.notes.len() > BACKLOG_MAX {
            self.notes.remove(0);
        }
        e
    }

    /// Writes an error event, like [`note`](Self::note).
    pub fn note_rejected(&mut self, text: String) -> Event {
        self.note(EventKind::Rejected, text)
    }
}

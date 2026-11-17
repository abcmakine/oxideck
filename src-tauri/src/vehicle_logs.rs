// SPDX-License-Identifier: GPL-3.0-or-later
//! Flight logs on the vehicle: listing and downloading them with the
//! standard MAVLink log protocol (`LOG_REQUEST_LIST` 117 / `LOG_ENTRY` 118,
//! `LOG_REQUEST_DATA` 119 / `LOG_DATA` 120, `LOG_REQUEST_END` 122), as
//! Oxipilot firmware serves it (book page "Input-complete log", section
//! "Download over MAVLink"):
//!
//! - one log per boot, ids `0..num_logs` oldest first, the last one is the
//!   running boot; no logs is one `LOG_ENTRY` with `num_logs` 0;
//! - only while disarmed: an armed vehicle answers a list request with the
//!   WARNING STATUSTEXT `log download: not while armed`, ignores data
//!   requests, and arming ends a session;
//! - a session starts with the first list or data request; until
//!   `LOG_REQUEST_END` ids and sizes stay fixed and the vehicle logs
//!   nothing (the current flight is frozen), so every operation here ends
//!   with `LOG_REQUEST_END`;
//! - `LOG_DATA` carries 90-byte pieces; a new data request replaces the one
//!   being sent.
//!
//! The download follows the Oxipilot reference client `tools/logget`
//! (Apache-2.0): ask for the whole log, keep every chunk by its offset, ask
//! again for each run of chunks that did not arrive, give up after
//! [`LogSettings::retries`] requests in a row without progress. A download
//! first lists again, in the same session, so it uses the size the vehicle
//! has now (the running boot's log grows until the session freezes it) and
//! notices when the list changed since the user chose a log.
//!
//! This is a state machine with time as an argument and no I/O: the MAVLink
//! source feeds it the vehicle's messages and sends what [`LogClient::poll`]
//! returns; the finished bytes are written to the chosen file by the source.
//! The `.oxl` content is not decoded here (the decoder, `logdec`, lives in
//! the Oxipilot repository).

use mavlink::dialects::common::{
    LOG_DATA_DATA, LOG_ENTRY_DATA, LOG_REQUEST_DATA_DATA, LOG_REQUEST_END_DATA,
    LOG_REQUEST_LIST_DATA, MavMessage,
};
use serde::Serialize;
use std::path::PathBuf;

/// Bytes in one `LOG_DATA`.
pub const LOG_DATA_LEN: usize = 90;

/// The STATUSTEXT an armed Oxipilot vehicle answers a list request with.
pub const ARMED_REFUSAL: &str = "log download: not while armed";

/// Shown when a log operation is asked for, or interrupted, while armed.
pub const ARMED_MESSAGE: &str = "The vehicle is armed: logs can be listed and downloaded only while it is disarmed. Disarm, then try again.";

/// Retry settings (the `logget` defaults).
#[derive(Debug, Clone, Copy)]
pub struct LogSettings {
    /// Wait for the next message of a reply before asking again, us.
    pub timeout_us: u64,
    /// Requests in a row without progress before giving up.
    pub retries: u32,
}

impl Default for LogSettings {
    fn default() -> Self {
        Self {
            timeout_us: 500_000,
            retries: 20,
        }
    }
}

/// One log on the vehicle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct LogEntry {
    /// Log id (`0..count`; Oxipilot: oldest flight first, the last one is
    /// the running boot).
    pub id: u16,
    /// Size, bytes.
    pub size: u32,
    /// UTC time, s (0: not known; Oxipilot sends 0).
    pub time_utc: u32,
}

/// What the user asked for (through the source, which knows the target
/// and the armed state).
#[derive(Debug, Clone, PartialEq)]
pub enum LogCommand {
    /// List the logs on the vehicle.
    List,
    /// Download one log of the last list into a file.
    Download {
        /// The log, as the last list showed it.
        entry: LogEntry,
        /// The file to write (the user chose it; `.oxl`).
        path: PathBuf,
    },
    /// Stop what is running.
    Cancel,
}

/// What the client is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum LogPhase {
    /// Nothing running (a list may be shown).
    Idle,
    /// Asking for the list.
    Listing,
    /// Fetching a log's bytes.
    Downloading,
    /// All bytes are here; the file is being written.
    Saving,
    /// The last download was saved.
    Done,
    /// The last operation failed (`message` says why).
    Failed,
    /// The user cancelled the last operation.
    Cancelled,
}

/// The client's state for the UI (polled).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LogStatus {
    /// Phase.
    pub phase: LogPhase,
    /// The last complete list (`None`: never listed in this connection).
    pub entries: Option<Vec<LogEntry>>,
    /// Log being (or last) downloaded.
    pub id: Option<u16>,
    /// Its size, bytes.
    pub size: u32,
    /// Bytes received so far.
    pub received: u64,
    /// Average speed since the data phase started, bytes/s.
    pub bytes_per_s: f32,
    /// Seconds since the data phase started.
    pub elapsed_s: f32,
    /// `LOG_REQUEST_DATA` sent.
    pub requests: u32,
    /// Requests that asked again for chunks that went missing.
    pub re_requests: u32,
    /// `LOG_DATA` ignored (repeats, wrong log, wrong offset).
    pub ignored: u32,
    /// The vehicle refused because it is armed (show [`ARMED_MESSAGE`]).
    pub armed_refusal: bool,
    /// What happened last, for the user.
    pub message: String,
    /// The file the last download was saved to.
    pub path: Option<String>,
}

#[derive(Debug, Clone)]
enum Op {
    None,
    List {
        found: Vec<Option<LogEntry>>,
        count: Option<u16>,
        deadline_us: u64,
        stalls: u32,
        progress: bool,
        /// Download to start once the list is complete.
        then: Option<(LogEntry, PathBuf)>,
    },
    Data {
        entry: LogEntry,
        path: PathBuf,
        buf: Vec<u8>,
        have: Vec<bool>,
        /// End (exclusive chunk index) of the run last asked for.
        run_end: usize,
        deadline_us: u64,
        stalls: u32,
        progressed: bool,
        started_us: u64,
    },
}

/// The ground side of the log protocol.
#[derive(Debug, Clone)]
pub struct LogClient {
    set: LogSettings,
    op: Op,
    outbox: Vec<MavMessage>,
    target: (u8, u8),
    status: LogStatus,
    /// A finished download waiting to be written.
    finished: Option<(PathBuf, Vec<u8>)>,
    now_us: u64,
}

impl Default for LogClient {
    fn default() -> Self {
        Self::new(LogSettings::default())
    }
}

impl LogClient {
    /// An idle client.
    pub fn new(set: LogSettings) -> Self {
        Self {
            set,
            op: Op::None,
            outbox: Vec::new(),
            target: (1, 1),
            status: LogStatus {
                phase: LogPhase::Idle,
                entries: None,
                id: None,
                size: 0,
                received: 0,
                bytes_per_s: 0.0,
                elapsed_s: 0.0,
                requests: 0,
                re_requests: 0,
                ignored: 0,
                armed_refusal: false,
                message: String::new(),
                path: None,
            },
            finished: None,
            now_us: 0,
        }
    }

    /// The state for the UI.
    pub fn status(&self) -> LogStatus {
        self.status.clone()
    }

    /// An operation is running.
    pub fn busy(&self) -> bool {
        !matches!(self.op, Op::None) || self.finished.is_some()
    }

    fn check_start(&self, armed: bool) -> Result<(), String> {
        if armed {
            return Err(ARMED_MESSAGE.into());
        }
        if self.busy() {
            return Err("a log list or download is already running; cancel it first".into());
        }
        Ok(())
    }

    fn list_request(&mut self, start: u16, end: u16) {
        self.outbox
            .push(MavMessage::LOG_REQUEST_LIST(LOG_REQUEST_LIST_DATA {
                start,
                end,
                target_system: self.target.0,
                target_component: self.target.1,
            }));
    }

    fn end_session(&mut self) {
        self.outbox
            .push(MavMessage::LOG_REQUEST_END(LOG_REQUEST_END_DATA {
                target_system: self.target.0,
                target_component: self.target.1,
            }));
    }

    fn begin_list(&mut self, now_us: u64, then: Option<(LogEntry, PathBuf)>) {
        self.status.armed_refusal = false;
        self.status.phase = LogPhase::Listing;
        self.status.message = "asking the vehicle for its logs".into();
        self.list_request(0, 0xFFFF);
        self.op = Op::List {
            found: Vec::new(),
            count: None,
            deadline_us: now_us + self.set.timeout_us,
            stalls: 0,
            progress: false,
            then,
        };
    }

    /// Lists the logs on the vehicle (`target` = its system, component).
    ///
    /// # Errors
    /// The vehicle is armed, or an operation is running.
    pub fn start_list(&mut self, now_us: u64, target: (u8, u8), armed: bool) -> Result<(), String> {
        self.check_start(armed)?;
        self.target = target;
        self.now_us = now_us;
        self.begin_list(now_us, None);
        Ok(())
    }

    /// Downloads `entry` (from the last list) into `path`: lists again in
    /// the same session, checks the log is still the one chosen, then
    /// fetches it.
    ///
    /// # Errors
    /// The vehicle is armed, or an operation is running.
    pub fn start_download(
        &mut self,
        now_us: u64,
        target: (u8, u8),
        armed: bool,
        entry: LogEntry,
        path: PathBuf,
    ) -> Result<(), String> {
        self.check_start(armed)?;
        self.target = target;
        self.now_us = now_us;
        self.status.id = Some(entry.id);
        self.status.size = entry.size;
        self.status.received = 0;
        self.status.bytes_per_s = 0.0;
        self.status.elapsed_s = 0.0;
        self.status.requests = 0;
        self.status.re_requests = 0;
        self.status.ignored = 0;
        self.status.path = None;
        self.begin_list(now_us, Some((entry, path)));
        Ok(())
    }

    /// Stops what is running and ends the vehicle's session.
    pub fn cancel(&mut self) {
        if matches!(self.op, Op::None) {
            return;
        }
        self.op = Op::None;
        self.end_session();
        self.status.phase = LogPhase::Cancelled;
        self.status.message = "cancelled; nothing was saved".into();
    }

    fn fail(&mut self, msg: impl Into<String>, end: bool) {
        self.op = Op::None;
        if end {
            self.end_session();
        }
        self.status.phase = LogPhase::Failed;
        self.status.message = msg.into();
    }

    /// The vehicle armed (its HEARTBEAT): it ends a session by itself.
    pub fn on_armed(&mut self) {
        if !matches!(self.op, Op::None) {
            self.status.armed_refusal = true;
            self.fail(
                "The vehicle armed: the log transfer stopped (the vehicle ends it when it arms). Disarm, then start again.",
                true,
            );
        }
    }

    /// The link dropped: nothing more will arrive.
    pub fn on_link_lost(&mut self) {
        if !matches!(self.op, Op::None) {
            self.fail("the link to the vehicle was lost; nothing was saved", false);
        }
        // A list from before the silence may be stale (a restart adds a log).
        self.status.entries = None;
    }

    /// A STATUSTEXT from the vehicle.
    pub fn on_status_text(&mut self, text: &str) {
        if text.starts_with(ARMED_REFUSAL) && !matches!(self.op, Op::None) {
            self.status.armed_refusal = true;
            self.fail(ARMED_MESSAGE, true);
        }
    }

    /// A `LOG_ENTRY` from the vehicle.
    pub fn on_entry(&mut self, now_us: u64, e: &LOG_ENTRY_DATA) {
        let timeout = self.set.timeout_us;
        let Op::List {
            found,
            count,
            deadline_us,
            progress,
            ..
        } = &mut self.op
        else {
            return;
        };
        if e.num_logs == 0 {
            found.clear();
            *count = Some(0);
        } else {
            let n = *count.get_or_insert(e.num_logs);
            found.resize(usize::from(n), None);
            if let Some(slot) = found.get_mut(usize::from(e.id))
                && slot.is_none()
            {
                *slot = Some(LogEntry {
                    id: e.id,
                    size: e.size,
                    time_utc: e.time_utc,
                });
                *progress = true;
                *deadline_us = now_us + timeout;
            }
        }
        let complete =
            *count == Some(0) || (!found.is_empty() && found.iter().all(Option::is_some));
        if complete {
            self.list_done(now_us);
        }
    }

    fn list_done(&mut self, now_us: u64) {
        let Op::List { found, then, .. } = core::mem::replace(&mut self.op, Op::None) else {
            return;
        };
        let list: Vec<LogEntry> = found.into_iter().flatten().collect();
        self.status.entries = Some(list.clone());
        let Some((chosen, path)) = then else {
            self.end_session();
            self.status.phase = LogPhase::Idle;
            self.status.message = match list.len() {
                0 => "the vehicle has no logs".into(),
                1 => "1 log on the vehicle".into(),
                n => format!("{n} logs on the vehicle"),
            };
            return;
        };
        // The log must still be the one chosen: a restart adds a log and
        // the ring erases the oldest, which renumbers them. Only the
        // running boot's log (the last) may have grown.
        let last = list.last().map(|e| e.id);
        let now = list.iter().find(|e| e.id == chosen.id).copied();
        let same = now.is_some_and(|e| {
            e.time_utc == chosen.time_utc
                && (e.size == chosen.size || (Some(e.id) == last && e.size >= chosen.size))
        });
        let Some(entry) = now.filter(|_| same) else {
            self.fail(
                "the vehicle's log list changed since it was read (a restart, or an old flight erased); list the logs again",
                true,
            );
            return;
        };
        self.begin_data(now_us, entry, path);
    }

    fn begin_data(&mut self, now_us: u64, entry: LogEntry, path: PathBuf) {
        let size = entry.size as usize;
        let chunks = size.div_ceil(LOG_DATA_LEN);
        self.status.phase = LogPhase::Downloading;
        self.status.id = Some(entry.id);
        self.status.size = entry.size;
        self.status.message = format!("downloading log {}", entry.id);
        self.op = Op::Data {
            entry,
            path,
            buf: vec![0; size],
            have: vec![false; chunks],
            run_end: 0,
            deadline_us: now_us,
            stalls: 0,
            progressed: true,
            started_us: now_us,
        };
        if chunks == 0 {
            self.data_done();
        } else {
            self.request_missing(now_us, false);
        }
    }

    /// Asks for the first run of chunks not received; `again` counts it as
    /// a re-request.
    fn request_missing(&mut self, now_us: u64, again: bool) {
        let timeout = self.set.timeout_us;
        let target = self.target;
        let Op::Data {
            entry,
            have,
            run_end,
            deadline_us,
            progressed,
            ..
        } = &mut self.op
        else {
            return;
        };
        let Some(first) = have.iter().position(|h| !h) else {
            return;
        };
        let chunks = have.len();
        let end = have[first..]
            .iter()
            .position(|h| *h)
            .map_or(chunks, |k| first + k);
        let size = entry.size as usize;
        let ofs = first * LOG_DATA_LEN;
        let count = (end * LOG_DATA_LEN).min(size) - ofs;
        *run_end = end;
        *deadline_us = now_us + timeout;
        *progressed = false;
        let id = entry.id;
        self.outbox
            .push(MavMessage::LOG_REQUEST_DATA(LOG_REQUEST_DATA_DATA {
                ofs: u32::try_from(ofs).unwrap_or(u32::MAX),
                count: u32::try_from(count).unwrap_or(u32::MAX),
                id,
                target_system: target.0,
                target_component: target.1,
            }));
        self.status.requests += 1;
        if again || self.status.requests > 1 {
            self.status.re_requests += 1;
        }
    }

    /// A `LOG_DATA` from the vehicle.
    pub fn on_data(&mut self, now_us: u64, d: &LOG_DATA_DATA) {
        let timeout = self.set.timeout_us;
        let Op::Data {
            entry,
            buf,
            have,
            run_end,
            deadline_us,
            progressed,
            started_us,
            ..
        } = &mut self.op
        else {
            return;
        };
        let size = entry.size as usize;
        let o = d.ofs as usize;
        let k = o / LOG_DATA_LEN;
        let want = (size - o.min(size)).min(LOG_DATA_LEN);
        if d.id != entry.id
            || !o.is_multiple_of(LOG_DATA_LEN)
            || k >= have.len()
            || usize::from(d.count) != want
            || have[k]
        {
            self.status.ignored += 1;
            return;
        }
        buf[o..o + want].copy_from_slice(&d.data[..want]);
        have[k] = true;
        *progressed = true;
        *deadline_us = now_us + timeout;
        self.status.received += want as u64;
        #[allow(clippy::cast_precision_loss, reason = "display only")]
        {
            let dt = now_us.saturating_sub(*started_us) as f32 * 1e-6;
            self.status.elapsed_s = dt;
            if dt > 0.0 {
                self.status.bytes_per_s = self.status.received as f32 / dt;
            }
        }
        let complete = have.iter().all(|h| *h);
        // The run's last chunk: the vehicle is done with this request; ask
        // for what it missed at once.
        let run_over = k + 1 == *run_end;
        if complete {
            self.data_done();
        } else if run_over {
            self.request_missing(now_us, true);
        }
    }

    fn data_done(&mut self) {
        let Op::Data { path, buf, .. } = core::mem::replace(&mut self.op, Op::None) else {
            return;
        };
        self.end_session();
        self.status.phase = LogPhase::Saving;
        self.status.message = "all bytes received; saving".into();
        self.finished = Some((path, buf));
    }

    /// A finished download to write (path, bytes); report the outcome with
    /// [`saved`](Self::saved).
    pub fn take_finished(&mut self) -> Option<(PathBuf, Vec<u8>)> {
        self.finished.take()
    }

    /// The file write's outcome.
    pub fn saved(&mut self, path: &std::path::Path, result: Result<(), String>) {
        match result {
            Ok(()) => {
                self.status.phase = LogPhase::Done;
                self.status.message =
                    format!("saved {} bytes to {}", self.status.received, path.display());
                self.status.path = Some(path.display().to_string());
            }
            Err(e) => {
                self.status.phase = LogPhase::Failed;
                self.status.message = format!("could not write {}: {e}", path.display());
            }
        }
    }

    /// Advances time: asks again when a reply stalled, gives up after the
    /// retries. Returns the messages to send to the vehicle, in order.
    pub fn poll(&mut self, now_us: u64) -> Vec<MavMessage> {
        self.now_us = now_us;
        let retries = self.set.retries;
        let timeout = self.set.timeout_us;
        match &mut self.op {
            Op::None => {}
            Op::List {
                found,
                count,
                deadline_us,
                stalls,
                progress,
                ..
            } if now_us >= *deadline_us => {
                *stalls = if *progress { 0 } else { *stalls + 1 };
                *progress = false;
                if *stalls > retries {
                    self.fail("no complete log list from the vehicle (no answer)", true);
                } else {
                    *deadline_us = now_us + timeout;
                    let ask = match (count, found.iter().position(Option::is_none)) {
                        (Some(_), Some(first)) => {
                            let last = found[first..]
                                .iter()
                                .position(Option::is_some)
                                .map_or(found.len(), |k| first + k);
                            (
                                u16::try_from(first).unwrap_or(u16::MAX),
                                u16::try_from(last - 1).unwrap_or(u16::MAX),
                            )
                        }
                        _ => (0, 0xFFFF),
                    };
                    self.list_request(ask.0, ask.1);
                }
            }
            Op::List { .. } => {}
            Op::Data {
                deadline_us,
                stalls,
                progressed,
                ..
            } if now_us >= *deadline_us => {
                *stalls = if *progressed { 0 } else { *stalls + 1 };
                if *stalls > retries {
                    let n = *stalls;
                    self.fail(
                        format!("log chunks stay missing after {n} requests without progress; nothing was saved"),
                        true,
                    );
                } else {
                    self.request_missing(now_us, true);
                }
            }
            Op::Data { .. } => {}
        }
        core::mem::take(&mut self.outbox)
    }
}

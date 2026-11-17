// SPDX-License-Identifier: GPL-3.0-or-later
//! Ground-station log: every MAVLink message received or sent, plus the
//! GCS event log, written while a MAVLink source is open.
//!
//! When a vehicle is lost its own log may be lost with it; this log keeps
//! what the ground saw and commanded up to the last moment.
//!
//! - `<time>.tlog`: the common telemetry-log layout (QGroundControl,
//!   Mission Planner, pymavlink/MAVExplorer read it): for each message an
//!   8-byte big-endian timestamp (microseconds since the Unix epoch) and the
//!   MAVLink 2 packet.
//! - `<time>.events.txt`: one line per GCS event (connection, commands,
//!   refusals, vehicle messages).
//!
//! Files go to `Documents/OxiDeck/logs`, or to `logs` next to the executable
//! when that folder refuses writes (override: `OXIDECK_LOG_DIR`). Data
//! is flushed at least once a second, so a crash loses at most that.

use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use mavlink::MavHeader;
use mavlink::dialects::common::MavMessage;

use crate::telemetry::Event;

const FLUSH_EVERY: Duration = Duration::from_secs(1);

/// Candidate log folders, most preferred first: the override
/// (`OXIDECK_LOG_DIR`, then nothing else), `Documents/OxiDeck/logs`, and
/// `logs` next to the executable.
///
/// The last one exists because some Windows setups refuse an unsigned
/// program any write under the user's Documents, AppData and Temp folders
/// ("access denied", e.g. controlled folder access). Without a log the
/// arming interlock blocks Arm, so the log must land somewhere.
#[must_use]
pub fn log_dir_candidates() -> Vec<PathBuf> {
    if let Some(d) = std::env::var_os("OXIDECK_LOG_DIR") {
        return vec![PathBuf::from(d)];
    }
    let mut out = Vec::new();
    if let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) {
        out.push(
            PathBuf::from(home)
                .join("Documents")
                .join("OxiDeck")
                .join("logs"),
        );
    }
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(Path::to_path_buf))
    {
        out.push(dir.join("logs"));
    }
    if out.is_empty() {
        out.push(PathBuf::from("logs"));
    }
    out
}

/// Where logs are written: the first candidate a file can be created in
/// (probed once per run), or the first candidate when none works, so the
/// error names the preferred folder.
#[must_use]
pub fn log_dir() -> PathBuf {
    static CHOSEN: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    // The override is read every time: tests change it within one process.
    if std::env::var_os("OXIDECK_LOG_DIR").is_some() {
        return log_dir_candidates().remove(0);
    }
    CHOSEN
        .get_or_init(|| {
            let all = log_dir_candidates();
            all.iter()
                .find(|d| crate::webview_dir::writable(d).is_ok())
                .or(all.first())
                .cloned()
                .unwrap_or_else(|| PathBuf::from("logs"))
        })
        .clone()
}

/// Wall-clock microseconds since the Unix epoch (the GCS is not the core:
/// it may read the clock).
#[must_use]
pub fn wall_us() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_micros()).unwrap_or(u64::MAX))
}

/// `YYYY-MM-DD_HH-MM-SS` (UTC) for file names, from Unix seconds.
#[must_use]
pub fn stamp(unix_s: u64) -> String {
    let days = i64::try_from(unix_s / 86_400).unwrap_or(0);
    let rem = unix_s % 86_400;
    // Civil date from days since 1970-01-01.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}_{:02}-{:02}-{:02}",
        rem / 3600,
        rem / 60 % 60,
        rem % 60
    )
}

/// Open log files of one session.
pub struct Recorder {
    tlog: BufWriter<File>,
    events: BufWriter<File>,
    path: PathBuf,
    last_flush: Instant,
}

impl Recorder {
    /// Starts a session in `dir` (created if missing).
    ///
    /// # Errors
    /// The directory or files cannot be created.
    pub fn start(dir: &Path) -> std::io::Result<Self> {
        // Each failure names the step and the path: "access denied" alone
        // does not say whether the folder or a file was refused.
        let at = |what: &str, p: &Path, e: std::io::Error| {
            std::io::Error::new(e.kind(), format!("{what} {}: {e}", p.display()))
        };
        fs::create_dir_all(dir).map_err(|e| at("create folder", dir, e))?;
        let base = stamp(wall_us() / 1_000_000);
        let path = dir.join(format!("{base}.tlog"));
        let tlog = BufWriter::new(File::create(&path).map_err(|e| at("create", &path, e))?);
        let events_path = dir.join(format!("{base}.events.txt"));
        let events =
            BufWriter::new(File::create(&events_path).map_err(|e| at("create", &events_path, e))?);
        Ok(Self {
            tlog,
            events,
            path,
            last_flush: Instant::now(),
        })
    }

    /// The `.tlog` file of this session.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Appends one message (received or sent).
    pub fn message(&mut self, header: MavHeader, msg: &MavMessage) {
        let mut packet = Vec::with_capacity(64);
        if mavlink::write_v2_msg(&mut packet, header, msg).is_ok() {
            let _ = self.tlog.write_all(&wall_us().to_be_bytes());
            let _ = self.tlog.write_all(&packet);
        }
        self.maybe_flush();
    }

    /// Appends GCS events.
    pub fn events(&mut self, list: &[Event]) {
        for e in list {
            let _ = writeln!(
                self.events,
                "{} {:?} {}",
                stamp(wall_us() / 1_000_000),
                e.kind,
                e.text
            );
        }
        if !list.is_empty() {
            self.maybe_flush();
        }
    }

    /// Flushes if a second has passed (called from the source's step too).
    pub fn maybe_flush(&mut self) {
        if self.last_flush.elapsed() >= FLUSH_EVERY {
            self.flush();
        }
    }

    /// Writes buffered data to disk.
    pub fn flush(&mut self) {
        let _ = self.tlog.flush();
        let _ = self.events.flush();
        self.last_flush = Instant::now();
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.flush();
    }
}

/// One stored session.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct LogFile {
    /// File name.
    pub name: String,
    /// Size in bytes.
    pub bytes: u64,
}

/// `.tlog` files in `dir`, newest name first.
#[must_use]
pub fn list_logs(dir: &Path) -> Vec<LogFile> {
    let mut v: Vec<LogFile> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "tlog"))
        .map(|e| LogFile {
            name: e.file_name().to_string_lossy().into_owned(),
            bytes: e.metadata().map_or(0, |m| m.len()),
        })
        .collect();
    v.sort_by(|a, b| b.name.cmp(&a.name));
    v
}

/// Message counts of a `.tlog` by message name (for summaries).
///
/// # Errors
/// The file cannot be read.
pub fn summarize(path: &Path) -> std::io::Result<Vec<(String, usize)>> {
    let data = fs::read(path)?;
    let mut counts: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    let mut i = 0;
    while i + 8 < data.len() {
        let mut r = mavlink::MavlinkReader::new(&data[i + 8..]);
        match r.read_any_message::<MavMessage>() {
            Ok((_, m)) => {
                let name = format!("{m:?}");
                let key = name
                    .split(['(', ' ', '{'])
                    .next()
                    .unwrap_or("?")
                    .to_string();
                *counts.entry(key).or_default() += 1;
                // Packet length: header 10 + payload + crc 2.
                let len = usize::from(data[i + 9]) + 12;
                i += 8 + len;
            }
            Err(_) => break,
        }
    }
    Ok(counts.into_iter().collect())
}

// SPDX-License-Identifier: GPL-3.0-or-later
//! The SETUP Firmware page's "Flash": from a connected, disarmed board to
//! the new firmware running and the link back, in one press.
//!
//! 1. **Restart into OxiBoot** (`PREFLIGHT_REBOOT_SHUTDOWN` param1 3; the
//!    vehicle refuses it while armed, and so does this module first). A
//!    board already waiting in OxiBoot skips this step.
//! 2. **Find OxiBoot on USB**: the project's test pair `1209:0001` with a
//!    DFU interface, for up to [`FIND_S`].
//! 3. **Check the identity**: OxiBoot's product string against the image
//!    ([`crate::fwimage::check`]); every row must fit, or nothing is sent.
//! 4. **Write** the image to the `firmware` alternate setting
//!    ([`crate::dfu::download`]), with progress and the time left.
//! 5. **Restart and reconnect**: OxiBoot resets after the download and
//!    starts the new firmware; the page waits up to [`RECONNECT_S`] for the
//!    link to come back (OxiDeck's own source reconnects by itself).
//!
//! The USB side is behind [`DfuUsb`] and the vehicle behind [`Vehicle`],
//! so the sequence is tested without a board. The session runs on its own
//! thread; the page polls [`Session::status`].

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::dfu::{self, DfuIo};
use crate::fwimage::{self, Check};

/// OxiBoot's USB ids today (Oxipilot DL105, DL131: the project's test
/// pair until its own is assigned).
pub const OXIBOOT_VID: u16 = 0x1209;
/// See [`OXIBOOT_VID`].
pub const OXIBOOT_PID: u16 = 0x0001;
/// How long to wait for OxiBoot to appear after the restart, s.
pub const FIND_S: u64 = 20;
/// How long to wait for the vehicle's link after the download, s.
pub const RECONNECT_S: u64 = 40;

/// OxiBoot as found on USB.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// The product string (OxiBoot's identity).
    pub product: String,
    /// The alternate settings' names by index (`firmware`, `board`, `oxiboot`).
    pub alts: Vec<(u8, String)>,
    /// `wTransferSize` from the DFU functional descriptor (1024 if absent).
    pub transfer: usize,
}

/// The USB side.
pub trait DfuUsb: Send {
    /// OxiBoot on the bus, if it is there.
    ///
    /// # Errors
    /// USB could not be listed.
    fn find(&mut self) -> Result<Option<Found>, String>;
    /// Opens its DFU interface on alternate setting `alt`.
    ///
    /// # Errors
    /// The device could not be opened or claimed.
    fn open(&mut self, alt: u8) -> Result<Box<dyn DfuIo + Send>, String>;
    /// The candidates the last [`DfuUsb::find`] saw, one line each, with why
    /// each was or was not taken (shown when OxiBoot is not found).
    fn report(&mut self) -> Vec<String> {
        Vec::new()
    }
}

/// The vehicle side, from the hub.
pub trait Vehicle: Send {
    /// A source is open and data flows.
    fn linked(&self) -> bool;
    /// The vehicle is (or was last seen) armed.
    fn armed(&self) -> bool;
    /// Sends the restart into OxiBoot.
    ///
    /// # Errors
    /// Refused or not sent.
    fn reboot_to_oxiboot(&mut self) -> Result<(), String>;
}

/// The steps the page lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Phase {
    /// Nothing running.
    Idle,
    /// Step 1.
    Restarting,
    /// Step 2.
    Finding,
    /// Step 3.
    Checking,
    /// Step 4.
    Writing,
    /// Step 5.
    Reconnecting,
    /// Finished: the new firmware runs and the link is back.
    Done,
    /// Stopped with an error (`error` says why and what to do).
    Failed,
    /// Stopped by the user.
    Cancelled,
}

/// What the page shows.
#[derive(Debug, Clone, Serialize)]
pub struct Status {
    /// Where it is.
    pub phase: Phase,
    /// Bytes written.
    pub sent: usize,
    /// Bytes to write.
    pub total: usize,
    /// Seconds left of the current wait or write, when known.
    pub seconds_left: Option<u64>,
    /// The step's sentence.
    pub message: String,
    /// Why it stopped, and what to do.
    pub error: String,
    /// The identity rows, once OxiBoot was read.
    pub checks: Vec<Check>,
    /// OxiBoot's board name, once read.
    pub board: String,
    /// The step a failed or cancelled flash stopped in (`Idle` otherwise).
    pub stopped_in: Phase,
    /// Whether a cancel can still be honoured without leaving the board
    /// without a firmware (before writing, or writing: OxiBoot then stays
    /// on USB for a new download).
    pub can_cancel: bool,
}

impl Default for Status {
    fn default() -> Self {
        Self {
            phase: Phase::Idle,
            sent: 0,
            total: 0,
            seconds_left: None,
            message: String::new(),
            error: String::new(),
            checks: Vec::new(),
            board: String::new(),
            stopped_in: Phase::Idle,
            can_cancel: false,
        }
    }
}

/// One flash, shared between its thread and the page.
#[derive(Default)]
pub struct Session {
    status: Arc<Mutex<Status>>,
    cancel: Arc<AtomicBool>,
}

impl Session {
    /// A copy of the status.
    #[must_use]
    pub fn status(&self) -> Status {
        self.status.lock().map(|s| s.clone()).unwrap_or_default()
    }
    /// Asks the running flash to stop at its next step.
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }
    /// A flash is running.
    #[must_use]
    pub fn running(&self) -> bool {
        matches!(
            self.status().phase,
            Phase::Restarting
                | Phase::Finding
                | Phase::Checking
                | Phase::Writing
                | Phase::Reconnecting
        )
    }

    /// Starts a flash of `image` on its own thread.
    ///
    /// # Errors
    /// Refused before anything is sent: one running already, the file is not
    /// an image, the vehicle is armed.
    pub fn start(
        &self,
        image: Vec<u8>,
        usb: Box<dyn DfuUsb>,
        vehicle: Box<dyn Vehicle>,
        sleep: fn(Duration),
    ) -> Result<(), String> {
        if self.running() {
            return Err("a flash is running already".into());
        }
        let parsed = fwimage::parse(&image).map_err(|e| e.to_string())?;
        if parsed.kind != "image" {
            return Err("this file is a bare firmware: OxiBoot takes a packed image (.img, made with fwstamp pack)".into());
        }
        if vehicle.armed() {
            return Err("not sent: the vehicle is armed. Land and disarm first".into());
        }
        self.cancel.store(false, Ordering::SeqCst);
        *self.status.lock().map_err(|_| "status lock")? = Status {
            phase: Phase::Restarting,
            total: image.len(),
            can_cancel: true,
            ..Status::default()
        };
        let status = Arc::clone(&self.status);
        let cancel = Arc::clone(&self.cancel);
        std::thread::Builder::new()
            .name("firmware-flash".into())
            .spawn(move || run(&image, &parsed, usb, vehicle, &status, &cancel, sleep))
            .map_err(|e| format!("could not start: {e}"))?;
        Ok(())
    }
}

fn set(status: &Mutex<Status>, f: impl FnOnce(&mut Status)) {
    if let Ok(mut s) = status.lock() {
        f(&mut s);
    }
}

fn fail(status: &Mutex<Status>, error: impl Into<String>) {
    let e = error.into();
    set(status, |s| {
        s.stopped_in = s.phase;
        s.phase = Phase::Failed;
        s.error = e;
        s.can_cancel = false;
        s.seconds_left = None;
    });
}

/// The sequence (public for the tests, which run it on their own thread).
pub fn run(
    image: &[u8],
    parsed: &fwimage::FwImage,
    mut usb: Box<dyn DfuUsb>,
    mut vehicle: Box<dyn Vehicle>,
    status: &Mutex<Status>,
    cancel: &AtomicBool,
    sleep: fn(Duration),
) {
    let stopped = |status: &Mutex<Status>| {
        set(status, |s| {
            s.stopped_in = s.phase;
            s.phase = Phase::Cancelled;
            s.can_cancel = false;
            s.seconds_left = None;
            s.message = "Cancelled before anything was written; the board keeps its firmware (restart it, or press Flash again).".into();
        });
    };
    // 1. Restart into OxiBoot, unless it is waiting already.
    let already = matches!(usb.find(), Ok(Some(_)));
    if already {
        set(status, |s| {
            s.message = "OxiBoot is already on USB: no restart needed.".into()
        });
    } else {
        if !vehicle.linked() {
            return fail(
                status,
                "No link to the vehicle and no OxiBoot on USB. Connect the board (or start it in OxiBoot), then press Flash again.",
            );
        }
        if vehicle.armed() {
            return fail(
                status,
                "Not sent: the vehicle is armed. Land and disarm first.",
            );
        }
        set(status, |s| {
            s.message = "Asking the vehicle to restart into OxiBoot...".into()
        });
        if let Err(e) = vehicle.reboot_to_oxiboot() {
            return fail(
                status,
                format!(
                    "The vehicle did not take the restart into OxiBoot: {e}. Nothing was written."
                ),
            );
        }
    }
    // 2. Find OxiBoot.
    set(status, |s| {
        s.phase = Phase::Finding;
        s.message = "Waiting for OxiBoot on USB (1209:0001)...".into();
    });
    let t0 = Instant::now();
    let found = loop {
        if cancel.load(Ordering::SeqCst) {
            return stopped(status);
        }
        match usb.find() {
            Ok(Some(f)) => break f,
            Ok(None) => {}
            Err(e) => return fail(status, format!("USB could not be listed: {e}")),
        }
        let el = t0.elapsed().as_secs();
        if el >= FIND_S {
            let seen = usb.report();
            let seen = if seen.is_empty() {
                "no 1209:0001 device was listed".to_string()
            } else {
                format!("1209:0001 devices seen: {}", seen.join("; "))
            };
            return fail(
                status,
                format!(
                    "OxiBoot did not appear on USB within {FIND_S} s ({seen}). Check the USB cable (data, not charge-only); on Windows, OxiBoot needs no driver. The board may be in OxiBoot already: unplug and plug it in, then press Flash again."
                ),
            );
        }
        set(status, |s| s.seconds_left = Some(FIND_S - el));
        sleep(Duration::from_millis(250));
    };
    // 3. Identity.
    set(status, |s| {
        s.phase = Phase::Checking;
        s.seconds_left = None;
        s.message = format!("Found: {}", found.product);
    });
    let Some(boot) = fwimage::boot_identity(&found.product) else {
        return fail(
            status,
            format!(
                "The USB device 1209:0001 is not OxiBoot (it says \"{}\"). Nothing was written.",
                found.product
            ),
        );
    };
    let checks = fwimage::check(parsed, &boot);
    let bad: Vec<&str> = checks.iter().filter(|c| !c.ok).map(|c| c.item).collect();
    set(status, |s| {
        s.checks = checks.clone();
        s.board = boot.board.clone();
    });
    if !bad.is_empty() {
        return fail(
            status,
            format!(
                "This image does not fit the board ({}). Nothing was written; OxiBoot stays on USB. Choose the image built for {}.",
                bad.join(", "),
                if boot.board.is_empty() {
                    "this board"
                } else {
                    &boot.board
                }
            ),
        );
    }
    if cancel.load(Ordering::SeqCst) {
        return stopped(status);
    }
    // 4. Write.
    let alt = found
        .alts
        .iter()
        .find(|(_, n)| n == "firmware")
        .map_or(0, |(a, _)| *a);
    let mut io = match usb.open(alt) {
        Ok(io) => io,
        Err(e) => {
            return fail(
                status,
                format!(
                    "OxiBoot's DFU interface could not be opened: {e}. Close any other program using it (dfu-util), then press Flash again."
                ),
            );
        }
    };
    set(status, |s| {
        s.phase = Phase::Writing;
        s.message = format!("Writing {} bytes to the firmware slot...", image.len());
    });
    let w0 = Instant::now();
    let r = dfu::download(io.as_mut(), image, found.transfer, |sent, total| {
        let el = w0.elapsed().as_secs_f64();
        let left = if sent > 0 && el >= 2.0 {
            Some(((total - sent) as f64 * el / sent as f64).round() as u64)
        } else {
            None
        };
        set(status, |s| {
            s.sent = sent;
            s.total = total;
            s.seconds_left = left;
        });
        !cancel.load(Ordering::SeqCst)
    });
    drop(io);
    match r {
        Ok(_) => {}
        Err(dfu::DfuError::Cancelled) => {
            set(status, |s| {
                s.stopped_in = s.phase;
                s.phase = Phase::Cancelled;
                s.can_cancel = false;
                s.seconds_left = None;
                s.message = "Cancelled during the write: the firmware slot has no valid image now, so OxiBoot stays on USB. Press Flash again to write an image.".into();
            });
            return;
        }
        Err(e) => {
            return fail(
                status,
                format!(
                    "The write failed: {e}. OxiBoot stays on USB; press Flash again (with the right image)."
                ),
            );
        }
    }
    // 5. The board restarts into the new firmware; wait for the link.
    set(status, |s| {
        s.phase = Phase::Reconnecting;
        s.can_cancel = false;
        s.message = "Written and checked by OxiBoot. The board restarts into the new firmware; waiting for the link...".into();
    });
    let r0 = Instant::now();
    // The old link drops first; give it a moment before reading "linked".
    sleep(Duration::from_millis(1500));
    loop {
        if vehicle.linked() {
            set(status, |s| {
                s.phase = Phase::Done;
                s.seconds_left = None;
                s.message = "Done: the new firmware runs and the link is back. Check SETUP → Overview (firmware stamp) and the parameters.".into();
            });
            return;
        }
        let el = r0.elapsed().as_secs();
        if el >= RECONNECT_S {
            return fail(
                status,
                format!(
                    "Written, but the vehicle's link did not come back within {RECONNECT_S} s. Check the connection (Connect in the title bar), or unplug and plug in the board."
                ),
            );
        }
        set(status, |s| s.seconds_left = Some(RECONNECT_S - el));
        sleep(Duration::from_millis(500));
    }
}

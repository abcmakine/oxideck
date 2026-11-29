// SPDX-License-Identifier: GPL-3.0-or-later
//! USB DFU 1.1 download (the USB-IF "Device Firmware Upgrade" class
//! specification, version 1.1): what OxiBoot speaks on its DFU interface
//! (Oxipilot book, `oxiboot.md`). Written from the specification, not from
//! another program.
//!
//! The protocol runs over a [`DfuIo`]: class requests on the DFU interface
//! (`bmRequestType` 0x21 out, 0xA1 in, `wIndex` the interface). The USB
//! side (finding the device, claiming the interface, choosing the
//! alternate setting) is the caller's; tests drive a fake device.
//!
//! Download: each block goes out with `DFU_DNLOAD` (`wValue` the block
//! number), then `DFU_GETSTATUS` is asked, waiting `bwPollTimeout` each
//! time, until the device is back in `dfuDNLOAD-IDLE`. A zero-length
//! `DFU_DNLOAD` ends it; the device manifests, and OxiBoot (with
//! `bitWillDetach`) resets on its own, so a status request that fails
//! after the last block is the expected end, not an error (dfu-util says
//! "Download done" and exits 74 there).

/// `DFU_DETACH`.
pub const DETACH: u8 = 0;
/// `DFU_DNLOAD`.
pub const DNLOAD: u8 = 1;
/// `DFU_GETSTATUS`.
pub const GETSTATUS: u8 = 3;
/// `DFU_CLRSTATUS`.
pub const CLRSTATUS: u8 = 4;
/// `DFU_ABORT`.
pub const ABORT: u8 = 6;

/// `bState` values.
pub mod state {
    /// `appIDLE`.
    pub const APP_IDLE: u8 = 0;
    /// `dfuIDLE`.
    pub const IDLE: u8 = 2;
    /// `dfuDNLOAD-SYNC`.
    pub const DNLOAD_SYNC: u8 = 3;
    /// `dfuDNBUSY`.
    pub const DNBUSY: u8 = 4;
    /// `dfuDNLOAD-IDLE`.
    pub const DNLOAD_IDLE: u8 = 5;
    /// `dfuMANIFEST-SYNC`.
    pub const MANIFEST_SYNC: u8 = 6;
    /// `dfuMANIFEST`.
    pub const MANIFEST: u8 = 7;
    /// `dfuMANIFEST-WAIT-RESET`.
    pub const MANIFEST_WAIT_RESET: u8 = 8;
    /// `dfuERROR`.
    pub const ERROR: u8 = 10;
}

/// A `DFU_GETSTATUS` answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Status {
    /// `bStatus` (0 `OK`, else an error code).
    pub status: u8,
    /// `bwPollTimeout`, ms.
    pub poll_ms: u32,
    /// `bState`.
    pub state: u8,
}

impl Status {
    /// From the six bytes of the answer.
    #[must_use]
    pub fn from_bytes(b: &[u8]) -> Option<Self> {
        if b.len() < 6 {
            return None;
        }
        Some(Self {
            status: b[0],
            poll_ms: u32::from_le_bytes([b[1], b[2], b[3], 0]),
            state: b[4],
        })
    }
}

/// `bStatus` in words, with what OxiBoot means by it where that is known
/// (its write path: `errTARGET` for a foreign image, `errVERIFY` for a
/// failed check after writing).
#[must_use]
pub fn status_text(code: u8) -> &'static str {
    match code {
        0 => "OK",
        1 => {
            "The board refused the file: it is not for this board (another chip or flash layout, or too large); nothing was changed [errTARGET]"
        }
        2 => "The board found the file damaged [errFILE]",
        3 => "The board could not write its flash [errWRITE]",
        4 => "The board could not erase its flash [errERASE]",
        5 => "The flash did not read back erased [errCHECK_ERASED]",
        6 => "Programming the flash failed [errPROG]",
        7 => {
            "The written firmware did not check out; the board has no firmware now and its bootloader keeps waiting for a new write [errVERIFY]"
        }
        8 => "The image is not for this address [errADDRESS]",
        9 => "The download ended early [errNOTDONE]",
        10 => "The board's firmware is not valid [errFIRMWARE]",
        11 => "A board-specific error [errVENDOR]",
        12 => "An unexpected USB reset [errUSBR]",
        13 => "An unexpected power-on reset [errPOR]",
        14 => "An unknown error [errUNKNOWN]",
        15 => "The board stalled an unexpected request [errSTALLEDPKT]",
        _ => "an error code outside DFU 1.1",
    }
}

/// The class requests on the DFU interface.
pub trait DfuIo {
    /// A class request out (`bmRequestType` 0x21) with its data.
    ///
    /// # Errors
    /// A USB error, in words.
    fn control_out(&mut self, request: u8, value: u16, data: &[u8]) -> Result<(), String>;
    /// A class request in (`bmRequestType` 0xA1), `len` bytes asked.
    ///
    /// # Errors
    /// A USB error, in words.
    fn control_in(&mut self, request: u8, value: u16, len: u16) -> Result<Vec<u8>, String>;
    /// Waits `ms` (the device's `bwPollTimeout`); tests do not sleep.
    fn wait(&mut self, ms: u32);
}

/// Why a download stopped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DfuError {
    /// USB failed (before the end).
    Usb(String),
    /// The device answered with an error status.
    Device {
        /// `bStatus`.
        status: u8,
        /// The block it refused (0-based), if during the download.
        block: Option<u16>,
    },
    /// The device was in a state the download cannot start or go on from.
    State(u8),
    /// The caller asked to stop (the device was told `DFU_ABORT`).
    Cancelled,
}

impl std::fmt::Display for DfuError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Usb(e) => write!(f, "USB: {e}"),
            Self::Device { status, block } => match block {
                Some(b) => write!(f, "{} (at block {b})", status_text(*status)),
                None => write!(f, "{}", status_text(*status)),
            },
            Self::State(s) => write!(f, "the board is in DFU state {s}, not ready for a download"),
            Self::Cancelled => write!(f, "cancelled"),
        }
    }
}

fn get_status(io: &mut (impl DfuIo + ?Sized)) -> Result<Status, String> {
    let b = io.control_in(GETSTATUS, 0, 6)?;
    Status::from_bytes(&b).ok_or_else(|| format!("status answer of {} bytes", b.len()))
}

/// Brings the device to `dfuIDLE`: clears an error, aborts a half-done
/// transfer.
///
/// # Errors
/// USB failed, or the device did not reach `dfuIDLE`.
pub fn to_idle(io: &mut (impl DfuIo + ?Sized)) -> Result<(), DfuError> {
    let mut s = get_status(io).map_err(DfuError::Usb)?;
    if s.state == state::ERROR {
        io.control_out(CLRSTATUS, 0, &[]).map_err(DfuError::Usb)?;
        s = get_status(io).map_err(DfuError::Usb)?;
    }
    if s.state != state::IDLE {
        io.control_out(ABORT, 0, &[]).map_err(DfuError::Usb)?;
        s = get_status(io).map_err(DfuError::Usb)?;
    }
    if s.state == state::IDLE {
        Ok(())
    } else {
        Err(DfuError::State(s.state))
    }
}

/// How the download ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    /// The device answered the end and reported manifestation (or idle).
    Manifested,
    /// The device left the bus after the last block: it reset itself, as
    /// OxiBoot does (`bitWillDetach`).
    Detached,
}

/// Downloads `data` in blocks of `transfer` bytes. `progress(sent, total)`
/// runs after each accepted block; returning `false` stops (the device is
/// told `DFU_ABORT`).
///
/// # Errors
/// See [`DfuError`].
pub fn download(
    io: &mut (impl DfuIo + ?Sized),
    data: &[u8],
    transfer: usize,
    mut progress: impl FnMut(usize, usize) -> bool,
) -> Result<End, DfuError> {
    let transfer = transfer.max(1);
    to_idle(io)?;
    let mut block: u16 = 0;
    let mut sent = 0;
    for chunk in data.chunks(transfer) {
        io.control_out(DNLOAD, block, chunk)
            .map_err(DfuError::Usb)?;
        loop {
            let s = get_status(io).map_err(DfuError::Usb)?;
            if s.status != 0 || s.state == state::ERROR {
                return Err(DfuError::Device {
                    status: s.status,
                    block: Some(block),
                });
            }
            match s.state {
                state::DNLOAD_IDLE => break,
                state::DNBUSY | state::DNLOAD_SYNC => io.wait(s.poll_ms.max(1)),
                other => return Err(DfuError::State(other)),
            }
        }
        sent += chunk.len();
        block = block.wrapping_add(1);
        if !progress(sent, data.len()) {
            let _ = io.control_out(ABORT, 0, &[]);
            return Err(DfuError::Cancelled);
        }
    }
    // The end: a zero-length download, then manifestation.
    io.control_out(DNLOAD, block, &[]).map_err(DfuError::Usb)?;
    for _ in 0..50 {
        let s = match get_status(io) {
            Ok(s) => s,
            // Gone after the last block: OxiBoot reset itself.
            Err(_) => return Ok(End::Detached),
        };
        if s.status != 0 || s.state == state::ERROR {
            return Err(DfuError::Device {
                status: s.status,
                block: None,
            });
        }
        match s.state {
            state::MANIFEST_SYNC | state::MANIFEST => io.wait(s.poll_ms.max(1)),
            state::MANIFEST_WAIT_RESET | state::IDLE | state::APP_IDLE => {
                return Ok(End::Manifested);
            }
            other => return Err(DfuError::State(other)),
        }
    }
    Ok(End::Manifested)
}

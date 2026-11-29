// SPDX-License-Identifier: GPL-3.0-or-later
//! The USB side of the firmware update ([`crate::flash::DfuUsb`]) through
//! `nusb` (pure Rust; WinUSB on Windows, which OxiBoot binds by itself
//! through its MS OS 2.0 descriptors, usbfs on Linux, IOKit on macOS).
//!
//! It finds OxiBoot by its USB ids (`1209:0001`) and its DFU interface
//! (class 0xFE, subclass 0x01; see [`dfu_interface`] for how a device
//! bound straight to WinUSB is recognised), reads the product string (OxiBoot's
//! identity), the alternate settings' names (`firmware`, `board`,
//! `oxiboot`) and `wTransferSize` from the DFU functional descriptor, and
//! hands [`crate::dfu`] the interface's class requests.

use std::time::Duration;

use nusb::transfer::{Control, ControlType, Recipient};

use crate::dfu::DfuIo;
use crate::flash::{DfuUsb, Found, OXIBOOT_PID, OXIBOOT_VID};

const TIMEOUT: Duration = Duration::from_secs(5);
/// DFU interface class and subclass (DFU 1.1, 4.2.1).
const CLASS_APP_SPECIFIC: u8 = 0xFE;
const SUBCLASS_DFU: u8 = 0x01;
/// The DFU functional descriptor (DFU 1.1, 4.2.4).
const DESC_DFU_FUNCTIONAL: u8 = 0x21;
const DESC_DEVICE: u8 = 0x01;

/// OxiBoot through `nusb`.
#[derive(Default)]
pub struct NusbDfu {
    /// The DFU interface number found last.
    iface: u8,
    /// The `1209:0001` devices seen by the last search, and why each was or
    /// was not taken.
    seen: Vec<String>,
}

/// Which interface of a `1209:0001` device is a DFU interface, if any.
///
/// `listed` is what the platform's enumeration reports as `(number, class,
/// subclass)`. On Windows `nusb` 0.1 lists interfaces only for a composite
/// device (driver `usbccgp`); a single-interface device bound straight to
/// WinUSB, as OxiBoot is, comes with an empty list (seen on the GEPRC bench,
/// 2026-11-29). Then the device's configuration descriptor decides:
/// `from_config` opens it and returns its interfaces. A composite device
/// (the firmware's CDC, the Cube's composite) is decided from its list and
/// never opened.
///
/// # Errors
/// `from_config` failed (the device could not be opened or read).
pub fn dfu_interface(
    listed: &[(u8, u8, u8)],
    from_config: impl FnOnce() -> Result<Vec<(u8, u8, u8)>, String>,
) -> Result<Option<u8>, String> {
    let pick = |l: &[(u8, u8, u8)]| {
        l.iter()
            .find(|(_, c, s)| *c == CLASS_APP_SPECIFIC && *s == SUBCLASS_DFU)
            .map(|(n, _, _)| *n)
    };
    if listed.is_empty() {
        from_config().map(|l| pick(&l))
    } else {
        Ok(pick(listed))
    }
}

/// Why a candidate was or was not taken.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// OxiBoot: its DFU interface number.
    Dfu(u8),
    /// No DFU interface: the firmware's own USB, another board.
    NotDfu,
    /// It could not be read (`from_config` failed).
    Unreadable(String),
}

/// The first of `candidates` (all `1209:0001`) with a DFU interface, and a
/// verdict for each one looked at, in order. `listed` and `config` are as
/// for [`dfu_interface`].
pub fn choose<T>(
    candidates: impl IntoIterator<Item = T>,
    listed: impl Fn(&T) -> Vec<(u8, u8, u8)>,
    config: impl Fn(&T) -> Result<Vec<(u8, u8, u8)>, String>,
) -> (Option<(T, u8)>, Vec<Verdict>) {
    let mut verdicts = Vec::new();
    for c in candidates {
        match dfu_interface(&listed(&c), || config(&c)) {
            Ok(Some(n)) => {
                verdicts.push(Verdict::Dfu(n));
                return (Some((c, n)), verdicts);
            }
            Ok(None) => verdicts.push(Verdict::NotDfu),
            Err(e) => verdicts.push(Verdict::Unreadable(e)),
        }
    }
    (None, verdicts)
}

/// The interfaces of a device's active configuration, `(number, class, subclass)`.
fn config_interfaces(info: &nusb::DeviceInfo) -> Result<Vec<(u8, u8, u8)>, String> {
    let dev = info.open().map_err(|e| format!("could not open it: {e}"))?;
    let cfg = dev
        .active_configuration()
        .map_err(|e| format!("no configuration: {e}"))?;
    Ok(cfg
        .interface_alt_settings()
        .map(|a| (a.interface_number(), a.class(), a.subclass()))
        .collect())
}

fn listed_interfaces(d: &nusb::DeviceInfo) -> Vec<(u8, u8, u8)> {
    d.interfaces()
        .map(|i| (i.interface_number(), i.class(), i.subclass()))
        .collect()
}

fn describe(d: &nusb::DeviceInfo) -> String {
    let listed: Vec<String> = listed_interfaces(d)
        .iter()
        .map(|(n, c, s)| format!("#{n} {c:02x}/{s:02x}"))
        .collect();
    format!(
        "{:04x}:{:04x} \"{}\" driver {} interfaces listed: {}",
        d.vendor_id(),
        d.product_id(),
        d.product_string().unwrap_or("-"),
        d.driver().unwrap_or("-"),
        if listed.is_empty() {
            "none".to_string()
        } else {
            listed.join(", ")
        }
    )
}

/// OxiBoot's device and DFU interface, and one line per `1209:0001` device
/// seen with why it was or was not taken (for the error and the page's USB
/// list).
type Search = (Option<(nusb::DeviceInfo, u8)>, Vec<String>);

fn device() -> Result<Search, String> {
    let list = nusb::list_devices().map_err(|e| format!("listing USB devices: {e}"))?;
    // The firmware's own USB (CDC) and the Cube's composite use the same
    // test pair: only a DFU interface tells OxiBoot apart (Oxipilot DL131).
    let cands: Vec<nusb::DeviceInfo> = list
        .filter(|d| d.vendor_id() == OXIBOOT_VID && d.product_id() == OXIBOOT_PID)
        .collect();
    let lines: Vec<String> = cands.iter().map(describe).collect();
    let (found, verdicts) = choose(cands, listed_interfaces, config_interfaces);
    let seen = verdicts
        .iter()
        .zip(lines)
        .map(|(v, l)| match v {
            Verdict::Dfu(n) => format!("{l}: OxiBoot, DFU interface #{n}"),
            Verdict::NotDfu => format!("{l}: no DFU interface (not OxiBoot)"),
            Verdict::Unreadable(e) => format!("{l}: {e}"),
        })
        .collect();
    Ok((found, seen))
}

/// Every USB device `nusb` lists, one line each (the Firmware page's
/// "USB devices" list, for the bench).
#[must_use]
pub fn report() -> Vec<String> {
    match nusb::list_devices() {
        Err(e) => vec![format!("listing USB devices failed: {e}")],
        Ok(list) => {
            let mut out: Vec<String> = list
                .map(|d| {
                    let mut line = describe(&d);
                    if d.vendor_id() == OXIBOOT_VID && d.product_id() == OXIBOOT_PID {
                        line.push_str(&match dfu_interface(&listed_interfaces(&d), || {
                            config_interfaces(&d)
                        }) {
                            Ok(Some(n)) => format!(" -> OxiBoot (DFU interface #{n})"),
                            Ok(None) => " -> no DFU interface".to_string(),
                            Err(e) => format!(" -> {e}"),
                        });
                    }
                    line
                })
                .collect();
            if out.is_empty() {
                out.push("no USB devices listed".into());
            }
            out
        }
    }
}

fn lang(dev: &nusb::Device) -> u16 {
    dev.get_string_descriptor_supported_languages(TIMEOUT)
        .ok()
        .and_then(|mut l| l.next())
        .unwrap_or(0x0409)
}

/// The product string, from the enumeration or, when the platform did not
/// read it, from the device descriptor's `iProduct`.
fn product(info: &nusb::DeviceInfo, dev: Option<&nusb::Device>) -> String {
    if let Some(p) = info.product_string() {
        return p.to_string();
    }
    let Some(dev) = dev else { return String::new() };
    let idx = dev
        .get_descriptor(DESC_DEVICE, 0, 0, TIMEOUT)
        .ok()
        .and_then(|d| d.get(15).copied())
        .unwrap_or(0);
    if idx == 0 {
        return String::new();
    }
    dev.get_string_descriptor(idx, lang(dev), TIMEOUT)
        .unwrap_or_default()
}

impl DfuUsb for NusbDfu {
    fn find(&mut self) -> Result<Option<Found>, String> {
        let (found, seen) = device()?;
        self.seen = seen;
        let Some((info, iface)) = found else {
            return Ok(None);
        };
        self.iface = iface;
        let dev = info.open().ok();
        let product = product(&info, dev.as_ref());
        let mut alts = Vec::new();
        let mut transfer = 1024;
        if let Some(dev) = dev.as_ref()
            && let Ok(cfg) = dev.active_configuration()
        {
            let lang = lang(dev);
            for a in cfg
                .interface_alt_settings()
                .filter(|a| a.interface_number() == iface)
            {
                let name = a
                    .string_index()
                    .and_then(|i| dev.get_string_descriptor(i, lang, TIMEOUT).ok())
                    .unwrap_or_default();
                alts.push((a.alternate_setting(), name));
                for d in a.descriptors() {
                    if d.descriptor_type() == DESC_DFU_FUNCTIONAL && d.len() >= 7 {
                        transfer = usize::from(u16::from_le_bytes([d[5], d[6]])).max(1);
                    }
                }
            }
        }
        Ok(Some(Found {
            product,
            alts,
            transfer,
        }))
    }

    fn report(&mut self) -> Vec<String> {
        self.seen.clone()
    }

    fn open(&mut self, alt: u8) -> Result<Box<dyn DfuIo + Send>, String> {
        let (info, iface) = device()?.0.ok_or("OxiBoot is no longer on USB")?;
        let dev = info.open().map_err(|e| format!("opening OxiBoot: {e}"))?;
        let interface = dev
            .claim_interface(iface)
            .map_err(|e| format!("claiming its DFU interface: {e}"))?;
        interface
            .set_alt_setting(alt)
            .map_err(|e| format!("choosing alternate setting {alt}: {e}"))?;
        Ok(Box::new(NusbIo { interface, iface }))
    }
}

/// The claimed DFU interface.
struct NusbIo {
    interface: nusb::Interface,
    iface: u8,
}

impl NusbIo {
    fn control(&self, request: u8, value: u16) -> Control {
        Control {
            control_type: ControlType::Class,
            recipient: Recipient::Interface,
            request,
            value,
            index: u16::from(self.iface),
        }
    }
}

impl DfuIo for NusbIo {
    fn control_out(&mut self, request: u8, value: u16, data: &[u8]) -> Result<(), String> {
        self.interface
            .control_out_blocking(self.control(request, value), data, TIMEOUT)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
    fn control_in(&mut self, request: u8, value: u16, len: u16) -> Result<Vec<u8>, String> {
        let mut buf = vec![0u8; usize::from(len)];
        let n = self
            .interface
            .control_in_blocking(self.control(request, value), &mut buf, TIMEOUT)
            .map_err(|e| e.to_string())?;
        buf.truncate(n);
        Ok(buf)
    }
    fn wait(&mut self, ms: u32) {
        std::thread::sleep(Duration::from_millis(u64::from(ms)));
    }
}

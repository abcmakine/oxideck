// SPDX-License-Identifier: GPL-3.0-or-later
//! The USB side of the firmware update ([`crate::flash::DfuUsb`]) through
//! `nusb` (pure Rust; WinUSB on Windows, which OxiBoot binds by itself
//! through its MS OS 2.0 descriptors, usbfs on Linux, IOKit on macOS).
//!
//! It finds OxiBoot by its USB ids (`1209:0001`) and its DFU interface
//! (class 0xFE, subclass 0x01), reads the product string (OxiBoot's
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
}

fn device() -> Result<Option<(nusb::DeviceInfo, u8)>, String> {
    let list = nusb::list_devices().map_err(|e| format!("listing USB devices: {e}"))?;
    for d in list {
        if d.vendor_id() != OXIBOOT_VID || d.product_id() != OXIBOOT_PID {
            continue;
        }
        // The firmware's own USB (CDC) uses the same test pair: only the DFU
        // interface tells OxiBoot apart (Oxipilot DL131).
        let n = d
            .interfaces()
            .find(|i| i.class() == CLASS_APP_SPECIFIC && i.subclass() == SUBCLASS_DFU)
            .map(nusb::InterfaceInfo::interface_number);
        if let Some(n) = n {
            return Ok(Some((d, n)));
        }
    }
    Ok(None)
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
        let Some((info, iface)) = device()? else {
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

    fn open(&mut self, alt: u8) -> Result<Box<dyn DfuIo + Send>, String> {
        let (info, iface) = device()?.ok_or("OxiBoot is no longer on USB")?;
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

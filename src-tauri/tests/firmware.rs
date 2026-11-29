// SPDX-License-Identifier: GPL-3.0-or-later
//! The Firmware page's pieces that touch no board: the image reader
//! (`fwimage`) on synthetic images, and the DFU 1.1 download (`dfu`)
//! against a fake device.

use oxideck::dfu::{self, DfuError, DfuIo, End};
use oxideck::fwimage::{self, IMAGE_MAGIC, ImageError, STAMP_MAGIC, crc32_with_hole};

/// A stamped firmware of `n` bytes (stamp at offset 16).
fn firmware(n: usize) -> Vec<u8> {
    let mut fw: Vec<u8> = (0..n).map(|i| (i * 7 % 251) as u8).collect();
    fw[16..24].copy_from_slice(&STAMP_MAGIC);
    fw[24..28].copy_from_slice(&(n as u32).to_le_bytes());
    let crc = crc32_with_hole(&fw, 28);
    fw[28..32].copy_from_slice(&crc.to_le_bytes());
    fw
}

fn tlv(t: u16, v: &[u8]) -> Vec<u8> {
    let mut o = t.to_le_bytes().to_vec();
    o.extend((v.len() as u16).to_le_bytes());
    o.extend(v);
    o
}

/// A packed image as `fwstamp pack` lays it out, with its real SHA-256.
fn image(fw: &[u8], dev: u32, layout: u32, min_ob: u32) -> Vec<u8> {
    let hdr = 512u16;
    let mut prot_tlvs = tlv(0x00A0, &dev.to_le_bytes());
    prot_tlvs.extend(tlv(0x00A1, &layout.to_le_bytes()));
    prot_tlvs.extend(tlv(0x00A2, &0u32.to_le_bytes()));
    prot_tlvs.extend(tlv(0x00A3, &1u32.to_le_bytes()));
    prot_tlvs.extend(tlv(0x00A4, &min_ob.to_le_bytes()));
    let prot_len = (prot_tlvs.len() + 4) as u16;
    let mut b = IMAGE_MAGIC.to_le_bytes().to_vec();
    b.extend(0x0800_8000u32.to_le_bytes());
    b.extend(hdr.to_le_bytes());
    b.extend(prot_len.to_le_bytes());
    b.extend((fw.len() as u32).to_le_bytes());
    b.extend(0u32.to_le_bytes());
    b.extend([0u8, 9]); // version 0.9
    b.extend(2u16.to_le_bytes());
    b.extend(7u32.to_le_bytes());
    b.extend(0u32.to_le_bytes());
    b.resize(usize::from(hdr), 0);
    b.extend(fw);
    b.extend(0x6908u16.to_le_bytes());
    b.extend(prot_len.to_le_bytes());
    b.extend(prot_tlvs);
    // The SHA-256 over everything so far (header, padding, firmware,
    // protected TLVs), as `fwstamp pack` writes it.
    let digest = {
        use sha2::Digest;
        sha2::Sha256::digest(&b)
    };
    let sha = tlv(0x0010, digest.as_slice());
    b.extend(0x6907u16.to_le_bytes());
    b.extend(((sha.len() + 4) as u16).to_le_bytes());
    b.extend(sha);
    b
}

#[test]
fn a_packed_image_shows_chip_layout_version_and_a_good_stamp() {
    let img = image(&firmware(4096), 0x413, 0x570b_8902, 1 << 16);
    let i = fwimage::parse(&img).unwrap();
    assert_eq!(i.kind, "image");
    assert_eq!(i.version, "0.9.2+7");
    assert_eq!(
        (i.dev_id, i.layout_id, i.board_class),
        (Some(0x413), Some(0x570b_8902), Some(0))
    );
    assert_eq!(i.mcu, "STM32F405/407");
    assert_eq!(i.vehicles, vec!["copter"]);
    assert_eq!(i.min_oxiboot.as_deref(), Some("0.1.0"));
    assert_eq!((i.firmware_len, i.stamp_len), (4096, Some(4096)));
    assert!(i.stamp_ok);
    assert_eq!(i.sha256.as_ref().map(String::len), Some(64));
    assert!(i.sha_ok, "the recomputed hash matches the TLV");
}

#[test]
fn a_damaged_firmware_byte_fails_the_stamp_and_a_cut_file_is_refused() {
    let mut img = image(&firmware(4096), 0x413, 1, 0);
    img[512 + 2000] ^= 0xff;
    let i = fwimage::parse(&img).unwrap();
    assert!(
        !i.stamp_ok && !i.sha_ok,
        "a flipped byte fails both the stamp and the hash"
    );
    let cut = &img[..1000];
    assert_eq!(fwimage::parse(cut), Err(ImageError::Truncated));
    assert_eq!(
        fwimage::parse(b"hello, not firmware"),
        Err(ImageError::NotFirmware)
    );
}

#[test]
fn a_bare_stamped_firmware_is_shown_as_stamped_and_fails_the_kind_check() {
    let fw = firmware(1024);
    let i = fwimage::parse(&fw).unwrap();
    assert_eq!((i.kind, i.stamp_ok), ("stamped", true));
    let boot =
        fwimage::boot_identity("OxiBoot 0.1.0 dev=413 layout=L1-570b8902 board=geprc-f405-hd")
            .unwrap();
    let rows = fwimage::check(&i, &boot);
    assert!(!rows.iter().find(|r| r.item == "File type").unwrap().ok);
}

#[test]
fn oxiboots_product_string_is_read_and_checked_against_the_image() {
    let boot =
        fwimage::boot_identity("OxiBoot 0.1.0 dev=413 layout=L1-570b8902 board=geprc-f405-hd")
            .unwrap();
    assert_eq!(
        (boot.dev_id, boot.layout_id),
        (Some(0x413), Some(0x570b_8902))
    );
    assert_eq!(
        (boot.version.as_str(), boot.board.as_str()),
        ("0.1.0", "geprc-f405-hd")
    );
    assert!(fwimage::boot_identity("STM32 BOOTLOADER").is_none());

    let good = fwimage::parse(&image(&firmware(512), 0x413, 0x570b_8902, 1 << 16)).unwrap();
    assert!(fwimage::check(&good, &boot).iter().all(|r| r.ok));
    // Another chip (the Cube's H743), another layout, a newer OxiBoot needed.
    let h7 = fwimage::parse(&image(&firmware(512), 0x450, 0x570b_8902, 0)).unwrap();
    assert!(
        !fwimage::check(&h7, &boot)
            .iter()
            .find(|r| r.item == "Chip")
            .unwrap()
            .ok
    );
    let lay = fwimage::parse(&image(&firmware(512), 0x413, 0x1234, 0)).unwrap();
    assert!(
        !fwimage::check(&lay, &boot)
            .iter()
            .find(|r| r.item == "Flash layout")
            .unwrap()
            .ok
    );
    let new = fwimage::parse(&image(&firmware(512), 0x413, 0x570b_8902, 2 << 24)).unwrap();
    assert!(
        !fwimage::check(&new, &boot)
            .iter()
            .find(|r| r.item == "Bootloader version")
            .unwrap()
            .ok
    );
}

/// A DFU device as the specification describes it, with OxiBoot's habits:
/// busy once after each block, reset after the last one.
struct Fake {
    state: u8,
    got: Vec<u8>,
    blocks: Vec<u16>,
    refuse_block: Option<(u16, u8)>,
    gone: bool,
    busy_once: bool,
    detach_at_end: bool,
    waits: u32,
}

impl Fake {
    fn new() -> Self {
        Self {
            state: dfu::state::IDLE,
            got: Vec::new(),
            blocks: Vec::new(),
            refuse_block: None,
            gone: false,
            busy_once: false,
            detach_at_end: true,
            waits: 0,
        }
    }
}

impl DfuIo for Fake {
    fn control_out(&mut self, request: u8, value: u16, data: &[u8]) -> Result<(), String> {
        if self.gone {
            return Err("device gone".into());
        }
        match request {
            dfu::DNLOAD if data.is_empty() => self.state = dfu::state::MANIFEST_SYNC,
            dfu::DNLOAD => {
                if let Some((b, code)) = self.refuse_block
                    && b == value
                {
                    self.state = dfu::state::ERROR;
                    self.got.push(code); // remembered as the status below
                    return Ok(());
                }
                self.blocks.push(value);
                self.got.extend(data);
                self.state = dfu::state::DNBUSY;
                self.busy_once = true;
            }
            dfu::CLRSTATUS | dfu::ABORT => self.state = dfu::state::IDLE,
            _ => {}
        }
        Ok(())
    }
    fn control_in(&mut self, request: u8, _value: u16, _len: u16) -> Result<Vec<u8>, String> {
        if self.gone || request != dfu::GETSTATUS {
            return Err("device gone".into());
        }
        let status = if self.state == dfu::state::ERROR {
            *self.got.last().unwrap()
        } else {
            0
        };
        let st = self.state;
        match st {
            dfu::state::DNBUSY if self.busy_once => self.busy_once = false,
            dfu::state::DNBUSY => self.state = dfu::state::DNLOAD_IDLE,
            dfu::state::MANIFEST_SYNC if self.detach_at_end => {
                self.gone = true;
                return Err("device gone".into());
            }
            dfu::state::MANIFEST_SYNC => self.state = dfu::state::MANIFEST_WAIT_RESET,
            _ => {}
        }
        let st = if st == dfu::state::DNBUSY && self.state == dfu::state::DNLOAD_IDLE {
            dfu::state::DNLOAD_IDLE
        } else {
            st
        };
        Ok(vec![status, 5, 0, 0, st, 0])
    }
    fn wait(&mut self, _ms: u32) {
        self.waits += 1;
    }
}

#[test]
fn a_download_sends_every_block_in_order_and_ends_when_oxiboot_resets() {
    let data: Vec<u8> = (0..2500u32).map(|i| i as u8).collect();
    let mut dev = Fake::new();
    let mut seen = Vec::new();
    let end = dfu::download(&mut dev, &data, 1024, |s, t| {
        seen.push((s, t));
        true
    })
    .unwrap();
    assert_eq!(end, End::Detached);
    assert_eq!(dev.got, data);
    assert_eq!(dev.blocks, vec![0, 1, 2]);
    assert_eq!(seen, vec![(1024, 2500), (2048, 2500), (2500, 2500)]);
    assert!(dev.waits >= 3, "the poll timeout is honoured while busy");
}

#[test]
fn a_device_that_stays_on_the_bus_ends_as_manifested() {
    let mut dev = Fake::new();
    dev.detach_at_end = false;
    assert_eq!(
        dfu::download(&mut dev, &[1, 2, 3], 1024, |_, _| true),
        Ok(End::Manifested)
    );
}

#[test]
fn a_refused_first_block_reports_errtarget_and_nothing_more_is_sent() {
    let mut dev = Fake::new();
    dev.refuse_block = Some((0, 1));
    let e = dfu::download(&mut dev, &[0u8; 3000], 1024, |_, _| true).unwrap_err();
    assert_eq!(
        e,
        DfuError::Device {
            status: 1,
            block: Some(0)
        }
    );
    assert!(e.to_string().contains("errTARGET"));
    assert!(dev.blocks.is_empty());
}

#[test]
fn a_device_left_in_error_is_cleared_first_and_cancel_aborts() {
    let mut dev = Fake::new();
    dev.state = dfu::state::ERROR;
    dev.got.push(9);
    let mut n = 0;
    let e = dfu::download(&mut dev, &[0u8; 3000], 1024, |_, _| {
        n += 1;
        n < 2
    })
    .unwrap_err();
    assert_eq!(e, DfuError::Cancelled);
    assert_eq!(dev.state, dfu::state::IDLE, "ABORT sent");
    assert_eq!(dev.blocks, vec![0, 1]);
}

mod flash_sequence {
    use super::{Fake, firmware, image};
    use oxideck::dfu::DfuIo;
    use oxideck::flash::{self, DfuUsb, Found, Phase, Status, Vehicle};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    const PRODUCT: &str = "OxiBoot 0.1.0 dev=413 layout=L1-570b8902 board=geprc-f405-hd";

    struct Usb {
        appear_after: usize,
        calls: Arc<AtomicUsize>,
        product: &'static str,
        refuse: Option<(u16, u8)>,
        got: Arc<Mutex<Vec<u8>>>,
    }
    impl DfuUsb for Usb {
        fn find(&mut self) -> Result<Option<Found>, String> {
            let n = self.calls.fetch_add(1, Ordering::SeqCst);
            Ok((n >= self.appear_after).then(|| Found {
                product: self.product.into(),
                alts: vec![(0, "firmware".into()), (1, "board".into())],
                transfer: 1024,
            }))
        }
        fn open(&mut self, alt: u8) -> Result<Box<dyn DfuIo + Send>, String> {
            assert_eq!(alt, 0, "the firmware alt");
            let mut f = Fake::new();
            f.refuse_block = self.refuse;
            Ok(Box::new(Rec {
                f,
                got: Arc::clone(&self.got),
            }))
        }
    }
    /// The fake device, keeping what it received where the test can see it.
    struct Rec {
        f: Fake,
        got: Arc<Mutex<Vec<u8>>>,
    }
    impl DfuIo for Rec {
        fn control_out(&mut self, r: u8, v: u16, d: &[u8]) -> Result<(), String> {
            let before = self.f.blocks.len();
            let res = self.f.control_out(r, v, d);
            if self.f.blocks.len() > before {
                self.got.lock().unwrap().extend(d);
            }
            res
        }
        fn control_in(&mut self, r: u8, v: u16, l: u16) -> Result<Vec<u8>, String> {
            self.f.control_in(r, v, l)
        }
        fn wait(&mut self, _ms: u32) {}
    }
    struct Veh {
        armed: bool,
        linked: Arc<AtomicBool>,
        reboots: Arc<AtomicUsize>,
    }
    impl Vehicle for Veh {
        fn linked(&self) -> bool {
            self.linked.load(Ordering::SeqCst)
        }
        fn armed(&self) -> bool {
            self.armed
        }
        fn reboot_to_oxiboot(&mut self) -> Result<(), String> {
            self.reboots.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }
    fn no_sleep(_: Duration) {}

    fn go(usb: Usb, veh: Veh, img: &[u8]) -> Status {
        let parsed = oxideck::fwimage::parse(img).unwrap();
        let st = Mutex::new(Status::default());
        flash::run(
            img,
            &parsed,
            Box::new(usb),
            Box::new(veh),
            &st,
            &AtomicBool::new(false),
            no_sleep,
        );
        st.into_inner().unwrap()
    }
    fn usb(appear_after: usize, product: &'static str) -> (Usb, Arc<Mutex<Vec<u8>>>) {
        let got = Arc::new(Mutex::new(Vec::new()));
        (
            Usb {
                appear_after,
                calls: Arc::new(AtomicUsize::new(0)),
                product,
                refuse: None,
                got: Arc::clone(&got),
            },
            got,
        )
    }
    fn veh(armed: bool) -> (Veh, Arc<AtomicUsize>) {
        let reboots = Arc::new(AtomicUsize::new(0));
        (
            Veh {
                armed,
                linked: Arc::new(AtomicBool::new(true)),
                reboots: Arc::clone(&reboots),
            },
            reboots,
        )
    }

    #[test]
    fn a_connected_board_is_restarted_found_checked_written_and_reconnected() {
        let img = image(&firmware(3000), 0x413, 0x570b_8902, 1 << 16);
        let (u, got) = usb(3, PRODUCT);
        let (v, reboots) = veh(false);
        let s = go(u, v, &img);
        assert_eq!(s.phase, Phase::Done, "{}", s.error);
        assert_eq!(reboots.load(Ordering::SeqCst), 1);
        assert_eq!(*got.lock().unwrap(), img, "the whole file, in order");
        assert_eq!((s.sent, s.total), (img.len(), img.len()));
        assert_eq!(s.board, "geprc-f405-hd");
        assert!(s.checks.iter().all(|c| c.ok));
    }

    #[test]
    fn a_board_already_in_oxiboot_is_not_restarted() {
        let img = image(&firmware(600), 0x413, 0x570b_8902, 0);
        let (u, _) = usb(0, PRODUCT);
        let (v, reboots) = veh(false);
        assert_eq!(go(u, v, &img).phase, Phase::Done);
        assert_eq!(reboots.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn an_image_for_another_chip_is_refused_before_anything_is_written() {
        let img = image(&firmware(600), 0x450, 0x570b_8902, 0);
        let (u, got) = usb(0, PRODUCT);
        let (v, _) = veh(false);
        let s = go(u, v, &img);
        assert_eq!(s.phase, Phase::Failed);
        assert!(
            s.error.contains("Chip") && s.error.contains("Nothing was changed"),
            "{}",
            s.error
        );
        assert!(got.lock().unwrap().is_empty());
    }

    #[test]
    fn an_armed_vehicle_is_not_restarted_and_a_device_that_is_not_oxiboot_is_refused() {
        let img = image(&firmware(600), 0x413, 0x570b_8902, 0);
        let (u, _) = usb(5, PRODUCT);
        let (v, reboots) = veh(true);
        let s = go(u, v, &img);
        assert_eq!(s.phase, Phase::Failed);
        assert!(s.error.contains("armed"));
        assert_eq!(reboots.load(Ordering::SeqCst), 0);

        let (u, got) = usb(0, "STM32 BOOTLOADER");
        let (v, _) = veh(false);
        let s = go(u, v, &img);
        assert_eq!(s.phase, Phase::Failed);
        assert!(s.error.contains("not the bootloader"));
        assert!(got.lock().unwrap().is_empty());
    }

    #[test]
    fn oxiboots_refusal_is_reported_in_words() {
        let img = image(&firmware(600), 0x413, 0x570b_8902, 0);
        let (mut u, _) = usb(0, PRODUCT);
        u.refuse = Some((0, 1));
        let (v, _) = veh(false);
        let s = go(u, v, &img);
        assert_eq!(s.phase, Phase::Failed);
        assert!(s.error.contains("errTARGET"), "{}", s.error);
    }

    #[test]
    fn the_session_refuses_a_bare_firmware_and_an_armed_vehicle_up_front() {
        let sess = flash::Session::default();
        let (u, _) = usb(0, PRODUCT);
        let (v, _) = veh(false);
        assert!(
            sess.start(firmware(600), Box::new(u), Box::new(v), no_sleep)
                .unwrap_err()
                .contains("bare firmware")
        );
        let (u, _) = usb(0, PRODUCT);
        let (v, _) = veh(true);
        let img = image(&firmware(600), 0x413, 0x570b_8902, 0);
        assert!(
            sess.start(img, Box::new(u), Box::new(v), no_sleep)
                .unwrap_err()
                .contains("armed")
        );
        assert_eq!(sess.status().phase, Phase::Idle);
    }
}

mod usb_matching {
    use oxideck::dfu_usb::{Verdict, choose, dfu_interface};

    const CDC: [(u8, u8, u8); 2] = [(0, 0x02, 0x02), (1, 0x0A, 0x00)];

    #[test]
    fn a_device_bound_straight_to_winusb_is_recognised_from_its_configuration() {
        // nusb 0.1 on Windows lists no interfaces for a non-composite device:
        // the configuration descriptor decides (GEPRC bench, 2026-11-29).
        assert_eq!(
            dfu_interface(&[], || Ok(vec![(0, 0xFE, 0x01)])),
            Ok(Some(0))
        );
        // Linux and macOS list it: decided without opening.
        assert_eq!(
            dfu_interface(&[(0, 0xFE, 0x01)], || panic!("must not open")),
            Ok(Some(0))
        );
    }

    #[test]
    fn a_composite_cdc_device_is_never_opened_and_is_not_oxiboot() {
        assert_eq!(
            dfu_interface(&CDC, || panic!("must not open a composite device")),
            Ok(None)
        );
    }

    #[test]
    fn of_two_1209_0001_devices_the_one_with_a_dfu_interface_is_taken() {
        // The Cube's composite (CDC on COM12) listed first, OxiBoot (WinUSB,
        // nothing listed) second: the bench's situation.
        struct Dev {
            name: &'static str,
            listed: Vec<(u8, u8, u8)>,
            config: Vec<(u8, u8, u8)>,
        }
        let devs = vec![
            Dev {
                name: "cube",
                listed: CDC.to_vec(),
                config: CDC.to_vec(),
            },
            Dev {
                name: "oxiboot",
                listed: vec![],
                config: vec![(0, 0xFE, 0x01)],
            },
        ];
        let (found, verdicts) = choose(devs, |d| d.listed.clone(), |d| Ok(d.config.clone()));
        let (dev, n) = found.expect("OxiBoot found");
        assert_eq!((dev.name, n), ("oxiboot", 0));
        assert_eq!(verdicts, vec![Verdict::NotDfu, Verdict::Dfu(0)]);

        // Reversed order: still OxiBoot, and the Cube is not looked at.
        let devs = vec![
            Dev {
                name: "oxiboot",
                listed: vec![],
                config: vec![(0, 0xFE, 0x01)],
            },
            Dev {
                name: "cube",
                listed: CDC.to_vec(),
                config: CDC.to_vec(),
            },
        ];
        let (found, verdicts) = choose(devs, |d| d.listed.clone(), |d| Ok(d.config.clone()));
        assert_eq!(found.map(|(d, _)| d.name), Some("oxiboot"));
        assert_eq!(verdicts.len(), 1);
    }

    #[test]
    fn an_unreadable_device_is_reported_and_the_search_goes_on() {
        let devs = vec![
            (vec![], Err("busy".to_string())),
            (vec![], Ok(vec![(0u8, 0xFEu8, 0x01u8)])),
        ];
        let (found, verdicts) = choose(devs, |d| d.0.clone(), |d| d.1.clone());
        assert!(found.is_some());
        assert_eq!(
            verdicts,
            vec![Verdict::Unreadable("busy".into()), Verdict::Dfu(0)]
        );
    }
}

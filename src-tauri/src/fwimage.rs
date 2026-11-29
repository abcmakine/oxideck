// SPDX-License-Identifier: GPL-3.0-or-later
//! Reads an Oxipilot firmware image (`.img`) for the SETUP Firmware page:
//! what it is, which chip and layout it was built for, its size and CRC,
//! and whether it fits the board OxiBoot reports.
//!
//! The format is Oxipilot's (ADR-0042 part 6, its book's `oxiboot.md` and
//! `tools/fwstamp`), MCUboot's published header and TLV layout:
//!
//! ```text
//! 0          header, 32 bytes (little endian):
//!            magic 0x96f3b83d, load address, header size (u16),
//!            protected TLV size (u16), firmware size, flags,
//!            version (major u8, minor u8, revision u16, build u32), pad
//! hdr_size   the firmware (its own 16-byte "OXFWSTMP" stamp inside:
//!            magic, length, CRC-32 of the firmware with the CRC read as 0)
//! +img_size  protected TLV area: info 0x6908 + total size, then TLVs
//!            (type u16, length u16, value): 0x00A0 device id, 0x00A1
//!            layout id, 0x00A2 board class, 0x00A3 vehicles, 0x00A4
//!            minimum OxiBoot (major << 24 | minor << 16 | revision)
//! +protect   TLV area: info 0x6907 + total size, SHA-256 (0x0010) ...
//! ```
//!
//! This module only reads; nothing here writes to a board. OxiBoot checks
//! the image again (identity before it erases, the hash after the
//! download), so this is the ground station's early answer, not the
//! guard.

use serde::Serialize;

/// MCUboot's `ih_magic`.
pub const IMAGE_MAGIC: u32 = 0x96f3_b83d;
const HEADER_LEN: usize = 32;
const TLV_PROT_INFO: u16 = 0x6908;
const TLV_INFO: u16 = 0x6907;
const TLV_SHA256: u16 = 0x0010;
const TLV_DEV_ID: u16 = 0x00A0;
const TLV_LAYOUT_ID: u16 = 0x00A1;
const TLV_BOARD_CLASS: u16 = 0x00A2;
const TLV_VEHICLES: u16 = 0x00A3;
const TLV_MIN_OXIBOOT: u16 = 0x00A4;
/// The firmware's own stamp.
pub const STAMP_MAGIC: [u8; 8] = *b"OXFWSTMP";
const VEHICLES: [&str; 5] = ["copter", "plane", "vtol", "rover", "boat"];

/// What the page shows about a file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FwImage {
    /// File size, bytes.
    pub file_len: usize,
    /// `"image"` (a packed `.img` OxiBoot takes) or `"stamped"` (a bare
    /// stamped firmware, which OxiBoot refuses: it needs `fwstamp pack`).
    pub kind: &'static str,
    /// Version `major.minor.revision+build`.
    pub version: String,
    /// Where slot A starts (the image's load address).
    pub load_addr: u32,
    /// The firmware inside, bytes.
    pub firmware_len: u32,
    /// The chip's device id, if the image names it.
    pub dev_id: Option<u32>,
    /// The chip by name, from the device id ("STM32F405/407").
    pub mcu: String,
    /// The flash layout id.
    pub layout_id: Option<u32>,
    /// The board class (0: any board with this chip).
    pub board_class: Option<u32>,
    /// The vehicle classes it supports, by name.
    pub vehicles: Vec<&'static str>,
    /// The oldest OxiBoot that may start it, `major.minor.revision`.
    pub min_oxiboot: Option<String>,
    /// The inner stamp: firmware length and CRC-32, and whether the CRC
    /// matches the bytes.
    pub stamp_len: Option<u32>,
    /// CRC-32 the stamp holds.
    pub stamp_crc: Option<u32>,
    /// `true` when the stamp's length and CRC match the firmware.
    pub stamp_ok: bool,
    /// The SHA-256 TLV, hex.
    pub sha256: Option<String>,
    /// The SHA-256 recomputed over the header, its padding, the firmware
    /// and the protected TLVs matches the TLV (OxiBoot checks it again
    /// after writing).
    pub sha_ok: bool,
}

/// Why a file is not an image this page can write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageError {
    /// Shorter than its header says.
    Truncated,
    /// Neither an MCUboot image nor a stamped firmware.
    NotFirmware,
    /// A TLV area that does not add up.
    BadTlvArea,
    /// One of our TLVs with the wrong size, or twice.
    BadTlv(u16),
}

impl std::fmt::Display for ImageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Truncated => write!(f, "the file is shorter than its header says (cut off?)"),
            Self::NotFirmware => write!(
                f,
                "not an Oxipilot firmware image (no image header and no firmware stamp)"
            ),
            Self::BadTlvArea => write!(f, "the image's TLV area is damaged"),
            Self::BadTlv(t) => write!(f, "the image's TLV {t:#06x} is damaged"),
        }
    }
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes([*b.get(at)?, *b.get(at + 1)?]))
}
fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes([
        *b.get(at)?,
        *b.get(at + 1)?,
        *b.get(at + 2)?,
        *b.get(at + 3)?,
    ]))
}

/// CRC-32 (IEEE, reflected 0xEDB88320, as the firmware's stamp uses) of
/// `data` with the four bytes at `zero_at` read as zero.
#[must_use]
pub fn crc32_with_hole(data: &[u8], zero_at: usize) -> u32 {
    let mut c = 0xFFFF_FFFFu32;
    for (i, &b) in data.iter().enumerate() {
        let b = if i >= zero_at && i < zero_at + 4 {
            0
        } else {
            b
        };
        c ^= u32::from(b);
        for _ in 0..8 {
            c = if c & 1 != 0 {
                (c >> 1) ^ 0xEDB8_8320
            } else {
                c >> 1
            };
        }
    }
    !c
}

/// The firmware's stamp: the 4-aligned `OXFWSTMP` whose length field is
/// the firmware's length. `(offset, length, crc)`.
#[must_use]
pub fn find_stamp(fw: &[u8]) -> Option<(usize, u32, u32)> {
    let len = u32::try_from(fw.len()).ok()?;
    let mut found = None;
    let mut i = 0;
    while i + 16 <= fw.len() {
        if fw[i..i + 8] == STAMP_MAGIC && u32_at(fw, i + 8) == Some(len) {
            if found.is_some() {
                return None;
            }
            found = Some((i, len, u32_at(fw, i + 12)?));
        }
        i += 4;
    }
    found
}

/// The chip's name by its `DEV_ID` (the Oxipilot MCU tables).
#[must_use]
pub fn mcu_name(dev_id: Option<u32>) -> String {
    match dev_id {
        Some(0x413) => "STM32F405/407".into(),
        Some(0x419) => "STM32F42x/43x".into(),
        Some(0x421) => "STM32F446".into(),
        Some(0x431) => "STM32F411".into(),
        Some(0x450) => "STM32H743/753".into(),
        Some(0x483) => "STM32H72x/73x".into(),
        Some(v) => format!("device id {v:#x}"),
        None => "not named in the file".into(),
    }
}

fn tlvs(
    b: &[u8],
    mut at: usize,
    end: usize,
    mut f: impl FnMut(u16, &[u8]) -> Result<(), ImageError>,
) -> Result<(), ImageError> {
    while at < end {
        let (Some(t), Some(l)) = (u16_at(b, at), u16_at(b, at + 2)) else {
            return Err(ImageError::BadTlvArea);
        };
        let data_end = at + 4 + usize::from(l);
        if data_end > end {
            return Err(ImageError::BadTlvArea);
        }
        f(t, &b[at + 4..data_end])?;
        at = data_end;
    }
    Ok(())
}

fn word(t: u16, d: &[u8], slot: &mut Option<u32>) -> Result<(), ImageError> {
    if d.len() != 4 || slot.is_some() {
        return Err(ImageError::BadTlv(t));
    }
    *slot = Some(u32::from_le_bytes([d[0], d[1], d[2], d[3]]));
    Ok(())
}

fn version_text(w: u32) -> String {
    format!("{}.{}.{}", w >> 24, (w >> 16) & 0xff, w & 0xffff)
}

/// Reads a file's bytes.
///
/// # Errors
/// See [`ImageError`].
pub fn parse(b: &[u8]) -> Result<FwImage, ImageError> {
    if u32_at(b, 0) != Some(IMAGE_MAGIC) {
        // A bare stamped firmware: shown, but OxiBoot takes only images.
        let (at, len, crc) = find_stamp(b).ok_or(ImageError::NotFirmware)?;
        return Ok(FwImage {
            file_len: b.len(),
            kind: "stamped",
            version: "-".into(),
            load_addr: 0,
            firmware_len: len,
            dev_id: None,
            mcu: mcu_name(None),
            layout_id: None,
            board_class: None,
            vehicles: Vec::new(),
            min_oxiboot: None,
            stamp_len: Some(len),
            stamp_crc: Some(crc),
            stamp_ok: crc32_with_hole(b, at + 12) == crc,
            sha256: None,
            sha_ok: false,
        });
    }
    if b.len() < HEADER_LEN {
        return Err(ImageError::Truncated);
    }
    let w = |at| u32_at(b, at).unwrap_or(0);
    let h = |at| u16_at(b, at).unwrap_or(0);
    let (load_addr, hdr_size, prot, img_size) = (w(4), usize::from(h(8)), h(10), w(12));
    let version = format!("{}.{}.{}+{}", b[20], b[21], h(22), w(24));
    let fw_end = hdr_size
        .checked_add(img_size as usize)
        .ok_or(ImageError::Truncated)?;
    if hdr_size < HEADER_LEN || fw_end > b.len() {
        return Err(ImageError::Truncated);
    }
    let (mut dev_id, mut layout_id, mut board_class, mut veh, mut min_ob) =
        (None, None, None, None, None);
    let mut at = fw_end;
    if prot != 0 {
        let end = at + usize::from(prot);
        if end > b.len() {
            return Err(ImageError::Truncated);
        }
        if u16_at(b, at) != Some(TLV_PROT_INFO) || u16_at(b, at + 2) != Some(prot) {
            return Err(ImageError::BadTlvArea);
        }
        tlvs(b, at + 4, end, |t, d| match t {
            TLV_DEV_ID => word(t, d, &mut dev_id),
            TLV_LAYOUT_ID => word(t, d, &mut layout_id),
            TLV_BOARD_CLASS => word(t, d, &mut board_class),
            TLV_VEHICLES => word(t, d, &mut veh),
            TLV_MIN_OXIBOOT => word(t, d, &mut min_ob),
            _ => Ok(()),
        })?;
        at = end;
    }
    if u16_at(b, at) != Some(TLV_INFO) {
        return Err(ImageError::BadTlvArea);
    }
    let tot = usize::from(u16_at(b, at + 2).ok_or(ImageError::Truncated)?);
    if tot < 4 || at + tot > b.len() {
        return Err(ImageError::Truncated);
    }
    let hashed = at;
    let mut sha: Option<[u8; 32]> = None;
    tlvs(b, at + 4, at + tot, |t, d| {
        if t == TLV_SHA256 {
            sha = Some(<[u8; 32]>::try_from(d).map_err(|_| ImageError::BadTlv(t))?);
        }
        Ok(())
    })?;
    // The hash covers everything before the TLV area, the magic included.
    let sha_ok = sha.is_some_and(|want| {
        use sha2::Digest;
        let got = sha2::Sha256::new().chain_update(&b[..hashed]).finalize();
        got.as_slice() == want
    });
    let fw = &b[hdr_size..fw_end];
    let stamp = find_stamp(fw);
    Ok(FwImage {
        file_len: b.len(),
        kind: "image",
        version,
        load_addr,
        firmware_len: img_size,
        dev_id,
        mcu: mcu_name(dev_id),
        layout_id,
        board_class,
        vehicles: veh.map_or_else(Vec::new, |v| {
            VEHICLES
                .iter()
                .enumerate()
                .filter(|(i, _)| v & (1 << i) != 0)
                .map(|(_, n)| *n)
                .collect()
        }),
        min_oxiboot: min_ob.map(version_text),
        stamp_len: stamp.map(|s| s.1),
        stamp_crc: stamp.map(|s| s.2),
        stamp_ok: stamp.is_some_and(|(at, _, crc)| crc32_with_hole(fw, at + 12) == crc),
        sha256: sha.map(|h| h.iter().map(|x| format!("{x:02x}")).collect()),
        sha_ok,
    })
}

/// OxiBoot's identity, from its USB product string
/// (`OxiBoot 0.1.0 dev=413 layout=L1-570b8902 board=geprc-f405-hd`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BootIdentity {
    /// OxiBoot's version.
    pub version: String,
    /// The chip's device id.
    pub dev_id: Option<u32>,
    /// The layout id (the hex after `L1-`).
    pub layout_id: Option<u32>,
    /// The layout as written (`L1-570b8902`).
    pub layout: String,
    /// The board image's name.
    pub board: String,
}

/// Reads OxiBoot's product string; `None` when it is not OxiBoot's.
#[must_use]
pub fn boot_identity(product: &str) -> Option<BootIdentity> {
    let mut it = product.split_whitespace();
    if it.next()? != "OxiBoot" {
        return None;
    }
    let version = it.next().unwrap_or("").to_string();
    let mut id = BootIdentity {
        version,
        dev_id: None,
        layout_id: None,
        layout: String::new(),
        board: String::new(),
    };
    for kv in it {
        let Some((k, v)) = kv.split_once('=') else {
            continue;
        };
        match k {
            "dev" => id.dev_id = u32::from_str_radix(v, 16).ok(),
            "layout" => {
                id.layout = v.to_string();
                id.layout_id = v
                    .rsplit_once('-')
                    .and_then(|(_, h)| u32::from_str_radix(h, 16).ok());
            }
            "board" => id.board = v.to_string(),
            _ => {}
        }
    }
    Some(id)
}

/// One row of the identity check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Check {
    /// What is compared.
    pub item: &'static str,
    /// The image's value.
    pub image: String,
    /// The board's value.
    pub board: String,
    /// They fit.
    pub ok: bool,
}

fn parse_ver(s: &str) -> Option<(u32, u32, u32)> {
    let mut it = s.split(['.', '+']);
    Some((
        it.next()?.parse().ok()?,
        it.next().unwrap_or("0").parse().ok()?,
        it.next().unwrap_or("0").parse().ok()?,
    ))
}

/// Compares an image with the board OxiBoot reports: the chip, the layout
/// and the minimum OxiBoot. Every row must be `ok` before anything is
/// written (OxiBoot refuses a foreign image too, before erasing).
#[must_use]
pub fn check(img: &FwImage, boot: &BootIdentity) -> Vec<Check> {
    let hex = |v: Option<u32>| v.map_or("-".to_string(), |v| format!("{v:#x}"));
    let mut rows = vec![
        Check {
            item: "File type",
            image: img.kind.into(),
            board: "a packed image".into(),
            ok: img.kind == "image",
        },
        Check {
            item: "Chip",
            image: format!("{} ({})", img.mcu, hex(img.dev_id)),
            board: format!("{} ({})", mcu_name(boot.dev_id), hex(boot.dev_id)),
            ok: img.dev_id.is_some() && img.dev_id == boot.dev_id,
        },
        Check {
            item: "Flash layout",
            image: hex(img.layout_id),
            board: if boot.layout.is_empty() {
                hex(boot.layout_id)
            } else {
                boot.layout.clone()
            },
            ok: img.layout_id.is_some() && img.layout_id == boot.layout_id,
        },
    ];
    let need = img.min_oxiboot.clone().unwrap_or_else(|| "any".into());
    let fits = match (
        img.min_oxiboot.as_deref().and_then(parse_ver),
        parse_ver(&boot.version),
    ) {
        (None, _) => true,
        (Some(n), Some(have)) => have >= n,
        (Some(_), None) => false,
    };
    rows.push(Check {
        item: "Bootloader version",
        image: format!("at least {need}"),
        board: boot.version.clone(),
        ok: fits,
    });
    rows.push(Check {
        item: "Image hash (SHA-256)",
        image: match (&img.sha256, img.sha_ok) {
            (None, _) => "none".into(),
            (Some(_), true) => "matches".into(),
            (Some(_), false) => "does not match".into(),
        },
        board: "-".into(),
        ok: img.sha_ok,
    });
    rows.push(Check {
        item: "Firmware stamp",
        image: img
            .stamp_crc
            .map_or("no stamp".into(), |c| format!("CRC {c:08x}")),
        board: "-".into(),
        ok: img.stamp_ok,
    });
    rows
}

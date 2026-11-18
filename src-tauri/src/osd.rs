// SPDX-License-Identifier: GPL-3.0-or-later
//! The vehicle's analog OSD settings (Oxipilot ADR-0027) as the VEHICLE >
//! Video / OSD page and the MCP interface see them.
//!
//! The vehicle serves them as a MAVLink component of their own,
//! [`COMPONENT`] (157, `MAV_COMP_ID_OSD`), with the plain parameter
//! protocol; [`crate::mavlink_link`] keeps that component's parameters in a
//! table apart from the autopilot's. Every value is `INT32`, the integer
//! C-cast into `param_value` (so 1066 travels as `1066.0`).
//!
//! An element (`OSD_*_POS`) is packed as `shown * 1024 + row * 32 +
//! column`: column 0..29, row 0..15 on PAL's 16 rows; on NTSC (13 rows) a
//! row past 12 is drawn on row 12. The vehicle refuses anything else and
//! answers every `PARAM_SET` with the value in effect.
//!
//! Nothing here hard-codes the element list: elements are the `OSD_*_POS`
//! names the vehicle reports. [`info`] knows the label, sample text and
//! footprint of the names of ADR-0027; a name it does not know gets a
//! generic one-line footprint, so a later firmware with a new element still
//! shows it and lets it be moved.

use crate::telemetry::{ComponentParams, ComponentState, ParamEntry};
use serde::Serialize;

/// MAVLink component of the OSD settings (`MAV_COMP_ID_OSD`).
pub const COMPONENT: u8 = 157;
/// Character columns (PAL and NTSC).
pub const COLUMNS: u8 = 30;
/// Character rows on PAL.
pub const PAL_ROWS: u8 = 16;
/// Character rows on NTSC.
pub const NTSC_ROWS: u8 = 13;
/// The shown bit of a packed position.
pub const SHOWN: i32 = 1 << 10;
/// Largest packed value with every field at its maximum bit width.
const PACKED_MAX: i32 = SHOWN | 0x3FF;

/// Video standard setting.
pub const VIDEO: &str = "OSD_VIDEO";
/// Glyph set setting.
pub const FONT: &str = "OSD_FONT";
/// What the OSD does now (read-only).
pub const STATUS: &str = "OSD_STATUS";

/// One element's place on the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Position {
    /// Drawn at all.
    pub shown: bool,
    /// Column 0..29.
    pub col: u8,
    /// Row 0..15 (PAL rows; see [`drawn_row`] for NTSC).
    pub row: u8,
}

/// The packed value of `p`; `None` when the column or row is out of the
/// contract's range.
#[must_use]
pub fn pack(p: Position) -> Option<i32> {
    (p.col < COLUMNS && p.row < PAL_ROWS)
        .then(|| (if p.shown { SHOWN } else { 0 }) | (i32::from(p.row) << 5) | i32::from(p.col))
}

/// The position in a reported value; `None` when it is not a whole number
/// or not a valid packed position (the vehicle never reports one, but a
/// later firmware or another component might).
#[must_use]
pub fn unpack(value: f32) -> Option<Position> {
    if !value.is_finite() || value.fract() != 0.0 || !(0.0..=PACKED_MAX as f32).contains(&value) {
        return None;
    }
    #[allow(clippy::cast_possible_truncation, reason = "checked: 0..=2047")]
    let v = value as i32;
    let (col, row) = (v & 0x1F, (v >> 5) & 0x1F);
    #[allow(
        clippy::cast_sign_loss,
        clippy::cast_possible_truncation,
        reason = "masked"
    )]
    let p = Position {
        shown: v & SHOWN != 0,
        col: col as u8,
        row: row as u8,
    };
    pack(p).map(|_| p)
}

/// The row an element at `row` is drawn on with `rows` rows: on NTSC a row
/// past 12 is drawn on row 12.
#[must_use]
pub fn drawn_row(row: u8, rows: u8) -> u8 {
    row.min(rows.saturating_sub(1))
}

/// Rows on the screen for this video setting and status: NTSC when NTSC is
/// chosen, or when the setting follows the camera and the vehicle reports
/// an NTSC camera; otherwise PAL (also the vehicle's choice without a
/// camera).
#[must_use]
pub fn rows_for(video: Option<i32>, status: Option<i32>) -> u8 {
    match (video, status) {
        (Some(2), _) | (Some(0), Some(4)) => NTSC_ROWS,
        _ => PAL_ROWS,
    }
}

/// `OSD_STATUS` in words.
#[must_use]
pub fn status_text(code: i32) -> &'static str {
    match code {
        0 => "no OSD on this board",
        1 => "starting, or the OSD chip does not answer",
        2 => "drawing without a camera",
        3 => "drawing over a PAL camera",
        4 => "drawing over an NTSC camera",
        _ => "unknown status",
    }
}

/// How an element's position relates to what it draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Anchor {
    /// Text starting at the position and running right.
    Left,
    /// Drawn around the position (horizon, crosshair).
    Centre,
}

/// The cells an element can cover around its position.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Footprint {
    /// See [`Anchor`].
    pub anchor: Anchor,
    /// Columns (odd for [`Anchor::Centre`]).
    pub width: u8,
    /// Rows above the position.
    pub above: u8,
    /// Rows below the position.
    pub below: u8,
}

impl Footprint {
    const fn text(width: u8) -> Self {
        Self {
            anchor: Anchor::Left,
            width,
            above: 0,
            below: 0,
        }
    }

    /// Columns left of the position the element covers.
    #[must_use]
    pub fn left(&self) -> u8 {
        match self.anchor {
            Anchor::Left => 0,
            Anchor::Centre => self.width / 2,
        }
    }

    /// Columns right of the position the element covers.
    #[must_use]
    pub fn right(&self) -> u8 {
        self.width.saturating_sub(1).saturating_sub(self.left())
    }
}

/// What the page shows for one element name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Info {
    /// Name for people.
    pub label: String,
    /// Representative text, drawn at the footprint.
    pub sample: String,
    /// Cells covered.
    pub footprint: Footprint,
    /// The name is one of ADR-0027's (else the generic fallback).
    pub known: bool,
}

/// Known elements: name, label, sample text, footprint. Widths are the
/// widest text the vehicle draws for the element (Oxipilot `oxi-osd`
/// renderer), so a clamped element never runs off the screen.
const KNOWN: [(&str, &str, &str, Footprint); 15] = [
    ("OSD_NAME_POS", "Craft name", "OXIPILOT", Footprint::text(8)),
    ("OSD_BATV_POS", "Pack voltage", "16.4V", Footprint::text(5)),
    ("OSD_CELLV_POS", "Cell voltage", "4.10V", Footprint::text(5)),
    (
        "OSD_MODE_POS",
        "Flight mode (armed)",
        "ALTHLD",
        Footprint::text(6),
    ),
    ("OSD_ARM_POS", "Armed state", "DISARMED", Footprint::text(8)),
    (
        "OSD_WARN_POS",
        "Warning line",
        "THROTTLE NOT LOW",
        Footprint::text(28),
    ),
    ("OSD_TIME_POS", "Flight time", "00:00", Footprint::text(5)),
    ("OSD_ALT_POS", "Height", "A 12.3M", Footprint::text(8)),
    ("OSD_VSPD_POS", "Climb rate", "VS 1.2", Footprint::text(8)),
    ("OSD_THR_POS", "Throttle", "THR  45", Footprint::text(7)),
    ("OSD_LINK_POS", "RC link", "RC 100", Footprint::text(7)),
    ("OSD_GPS_POS", "Satellites", "SAT 12 3D", Footprint::text(9)),
    ("OSD_HDG_POS", "Heading", "HDG 123", Footprint::text(7)),
    (
        "OSD_AHI_POS",
        "Horizon (centre)",
        "---------",
        Footprint {
            anchor: Anchor::Centre,
            width: 9,
            above: 4,
            below: 4,
        },
    ),
    (
        "OSD_CROSS_POS",
        "Crosshair (centre)",
        "-+-",
        Footprint {
            anchor: Anchor::Centre,
            width: 3,
            above: 0,
            below: 0,
        },
    ),
];

/// Longest sample text of an element this page does not know.
const GENERIC_MAX: usize = 10;

/// Whether `name` is an element (`OSD_*_POS`).
#[must_use]
pub fn is_element(name: &str) -> bool {
    name.len() > "OSD__POS".len() && name.starts_with("OSD_") && name.ends_with("_POS")
}

/// Label, sample text and footprint of element `name`. An unknown element
/// is shown as its middle word (`OSD_RSSI_POS`: `RSSI`), one row as wide as
/// that word.
#[must_use]
pub fn info(name: &str) -> Info {
    if let Some((_, label, sample, footprint)) = KNOWN.iter().find(|k| k.0 == name) {
        return Info {
            label: (*label).to_string(),
            sample: (*sample).to_string(),
            footprint: *footprint,
            known: true,
        };
    }
    let word = name
        .strip_prefix("OSD_")
        .and_then(|n| n.strip_suffix("_POS"))
        .unwrap_or(name);
    let sample: String = word
        .chars()
        .filter(char::is_ascii_graphic)
        .take(GENERIC_MAX)
        .collect();
    let sample = if sample.is_empty() {
        "?".to_string()
    } else {
        sample
    };
    #[allow(clippy::cast_possible_truncation, reason = "at most GENERIC_MAX")]
    let width = sample.len() as u8;
    Info {
        label: format!("{word} (not known to this OxiDeck)"),
        sample,
        footprint: Footprint::text(width),
        known: false,
    }
}

/// `(col, row)` moved the least so that the whole footprint is on a screen
/// of [`COLUMNS`] by `rows`.
#[must_use]
pub fn clamp(fp: &Footprint, col: i32, row: i32, rows: u8) -> (u8, u8) {
    let rows = i32::from(rows.clamp(1, PAL_ROWS));
    let (left, right) = (i32::from(fp.left()), i32::from(fp.right()));
    let col_max = (i32::from(COLUMNS) - 1 - right).max(left);
    let row_max = (rows - 1 - i32::from(fp.below)).max(i32::from(fp.above));
    let c = col.clamp(left, col_max).clamp(0, i32::from(COLUMNS) - 1);
    let r = row
        .clamp(i32::from(fp.above), row_max)
        .clamp(0, i32::from(PAL_ROWS) - 1);
    #[allow(
        clippy::cast_sign_loss,
        clippy::cast_possible_truncation,
        reason = "clamped"
    )]
    (c as u8, r as u8)
}

/// One element as the page draws it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Element {
    /// Parameter name (`OSD_*_POS`).
    pub name: String,
    /// Index on the component.
    pub index: u16,
    /// The value reported.
    pub value: f32,
    /// How many times the vehicle reported it (see [`ParamEntry::updates`]).
    pub updates: u32,
    /// Decoded; `None` when the value is not a valid packed position.
    pub position: Option<Position>,
    /// The row it is drawn on with the current number of rows.
    pub drawn_row: Option<u8>,
    /// Label, sample, footprint.
    pub info: Info,
    /// Differs from what the vehicle has stored.
    pub unsaved: bool,
}

/// The OSD settings as the page and the MCP interface show them.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Layout {
    /// The component this was read from ([`COMPONENT`]).
    pub component: u8,
    /// Download state of the component's list.
    pub state: ComponentState,
    /// Parameters received.
    pub received: u16,
    /// Parameters the component has (0 until one arrived).
    pub total: u16,
    /// `OSD_STATUS` (`None` until reported).
    pub status: Option<i32>,
    /// `OSD_STATUS` in words.
    pub status_text: Option<String>,
    /// `OSD_VIDEO`.
    pub video: Option<i32>,
    /// `OSD_FONT`.
    pub font: Option<i32>,
    /// Rows on the screen now ([`rows_for`]).
    pub rows: u8,
    /// A forced standard that differs from the camera's, in words.
    pub mismatch: Option<String>,
    /// The elements, in index order.
    pub elements: Vec<Element>,
    /// Names that differ from what the vehicle has stored.
    pub unsaved: Vec<String>,
    /// Every parameter of the component, as reported.
    pub params: Vec<ParamEntry>,
}

#[allow(clippy::cast_possible_truncation, reason = "whole numbers")]
fn int(params: &[ParamEntry], name: &str) -> Option<i32> {
    params
        .iter()
        .find(|p| p.name == name)
        .map(|p| p.value)
        .filter(|v| v.is_finite() && v.fract() == 0.0 && v.abs() < 1e9)
        .map(|v| v as i32)
}

/// The layout from the component's table (`None`: no MAVLink source).
#[must_use]
pub fn layout(c: Option<&ComponentParams>) -> Layout {
    let empty = Vec::new();
    let params = c.map_or(&empty, |c| &c.params);
    let unsaved = c.map_or_else(Vec::new, |c| c.unsaved.clone());
    let (status, video) = (int(params, STATUS), int(params, VIDEO));
    let rows = rows_for(video, status);
    let elements = params
        .iter()
        .filter(|p| is_element(&p.name))
        .map(|p| {
            let position = unpack(p.value);
            Element {
                name: p.name.clone(),
                index: p.index,
                value: p.value,
                updates: p.updates,
                position,
                drawn_row: position.map(|q| drawn_row(q.row, rows)),
                info: info(&p.name),
                unsaved: unsaved.contains(&p.name),
            }
        })
        .collect();
    let mismatch = match (video, status) {
        (Some(1), Some(4)) => Some("PAL is chosen but the camera is NTSC".to_string()),
        (Some(2), Some(3)) => Some("NTSC is chosen but the camera is PAL".to_string()),
        _ => None,
    };
    Layout {
        component: COMPONENT,
        state: c.map_or(ComponentState::NotRequested, |c| c.state),
        received: c.map_or(0, |c| c.received),
        total: c.map_or(0, |c| c.total),
        status,
        status_text: status.map(|s| status_text(s).to_string()),
        video,
        font: int(params, FONT),
        rows,
        mismatch,
        elements,
        unsaved,
        params: params.clone(),
    }
}

/// The value that puts element `name` at `(col, row)` (moved onto the
/// screen if its footprint would leave it) with `shown`.
///
/// # Errors
/// The list is not complete or `name` is not an element of it.
pub fn place(l: &Layout, name: &str, col: i32, row: i32, shown: bool) -> Result<f32, String> {
    if l.state != ComponentState::Complete {
        return Err(format!(
            "the OSD settings are not read yet ({}/{})",
            l.received, l.total
        ));
    }
    let e = l
        .elements
        .iter()
        .find(|e| e.name == name)
        .ok_or_else(|| format!("{name} is not an OSD element of this vehicle"))?;
    let (col, row) = clamp(&e.info.footprint, col, row, l.rows);
    let v = pack(Position { shown, col, row }).ok_or("position out of range")?;
    #[allow(clippy::cast_precision_loss, reason = "0..=1535 is exact")]
    Ok(v as f32)
}

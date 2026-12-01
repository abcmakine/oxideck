//! Which board the vehicle is and what it runs: `AUTOPILOT_VERSION`
//! (#148) and Oxipilot's version line, a STATUSTEXT sent at boot and on
//! the first ground-station link:
//!
//! ```text
//! Oxipilot 0.1.0 (b844767a) geprc-f405-hd
//! Oxipilot 0.1.0 (b844767a-dirty) no board image
//! ```
//!
//! The board's name is only in the line (it is the board image's uid);
//! the version and commit are in both. Older firmware sends neither: the
//! identity then stays empty and the pages keep their gap note.

use serde::Serialize;

/// What the vehicle said about itself so far.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct BoardIdentity {
    /// The firmware version, "0.1.0" (`None`: not said yet).
    pub version: Option<String>,
    /// Its release kind: "dev", "alpha", "beta", "rc" or "official"
    /// (`None`: no `AUTOPILOT_VERSION` yet).
    pub release: Option<String>,
    /// The git commit the firmware was built from (8 characters).
    pub commit: Option<String>,
    /// The build had local changes ("-dirty" in the line).
    pub dirty: bool,
    /// The board image's uid ("geprc-f405-hd"; `None`: no version line yet).
    pub board: Option<String>,
    /// The version line said the board has no board image.
    pub no_board_image: bool,
    /// The chip's unique id, hex (from `AUTOPILOT_VERSION`).
    pub uid: Option<String>,
    /// `AUTOPILOT_VERSION`'s vendor id, product id and board version.
    pub vendor_id: u16,
    /// Product id.
    pub product_id: u16,
    /// Board version.
    pub board_version: u32,
    /// The version line as it came.
    pub line: Option<String>,
    /// `AUTOPILOT_VERSION` has arrived on this link (asked again after
    /// the link was lost: the board may come back with new firmware).
    pub answered: bool,
}

/// `flight_sw_version` in the standard encoding
/// (major << 24 | minor << 16 | patch << 8 | type) as "0.1.0" and its
/// release kind.
pub fn sw_version(v: u32) -> (String, &'static str) {
    let [major, minor, patch, kind] = v.to_be_bytes();
    let release = match kind {
        0..=63 => "dev",
        64..=127 => "alpha",
        128..=191 => "beta",
        192..=254 => "rc",
        255 => "official",
    };
    (format!("{major}.{minor}.{patch}"), release)
}

/// `flight_custom_version`: Oxipilot puts the commit there as ASCII,
/// zero-padded ("b844767a"). "unknown" (a build without git) and an empty
/// field give `None`; bytes that are not text are shown in hex.
pub fn custom_version(b: [u8; 8]) -> Option<String> {
    let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    let t = &b[..end];
    if t.is_empty() || b.iter().all(|&c| c == 0) {
        return None;
    }
    if t.iter().all(u8::is_ascii_alphanumeric) {
        let s = String::from_utf8_lossy(t).to_ascii_lowercase();
        return (s != "unknown").then_some(s);
    }
    Some(b.iter().map(|c| format!("{c:02x}")).collect())
}

/// The version line's parts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionLine {
    /// "0.1.0".
    pub version: String,
    /// The commit ("b844767a"; `None` for "unknown").
    pub commit: Option<String>,
    /// "-dirty" after the commit.
    pub dirty: bool,
    /// The board image's uid (`None`: "no board image").
    pub board: Option<String>,
}

/// Reads "Oxipilot 0.1.0 (b844767a) geprc-f405-hd"; any other line gives
/// `None` (the boot line "Oxipilot ready, reset: ..." among them).
pub fn version_line(text: &str) -> Option<VersionLine> {
    let rest = text.trim().strip_prefix("Oxipilot ")?;
    let (version, rest) = rest.split_once(' ')?;
    let numbers: Vec<&str> = version.split('.').collect();
    if numbers.len() != 3
        || !numbers
            .iter()
            .all(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()))
    {
        return None;
    }
    let rest = rest.trim_start().strip_prefix('(')?;
    let (build, board) = rest.split_once(')')?;
    let (hash, dirty) = match build.strip_suffix("-dirty") {
        Some(h) => (h, true),
        None => (build, false),
    };
    let commit =
        (!hash.is_empty() && hash != "unknown" && hash.bytes().all(|c| c.is_ascii_alphanumeric()))
            .then(|| hash.to_ascii_lowercase());
    let board = board.trim();
    let board = (!board.is_empty() && board != "no board image").then(|| board.to_string());
    Some(VersionLine {
        version: version.to_string(),
        commit,
        dirty,
        board,
    })
}

impl BoardIdentity {
    /// Takes in an `AUTOPILOT_VERSION`. Returns whether what is shown
    /// changed (the version or the commit).
    pub fn on_autopilot_version(
        &mut self,
        flight_sw_version: u32,
        custom: [u8; 8],
        uid: u64,
        vendor_id: u16,
        product_id: u16,
        board_version: u32,
    ) -> bool {
        let before = (self.version.clone(), self.commit.clone());
        if flight_sw_version != 0 {
            let (v, r) = sw_version(flight_sw_version);
            self.version = Some(v);
            self.release = Some(r.to_string());
        }
        if let Some(c) = custom_version(custom) {
            self.commit = Some(c);
        }
        self.uid = (uid != 0).then(|| format!("{uid:016x}"));
        self.vendor_id = vendor_id;
        self.product_id = product_id;
        self.board_version = board_version;
        self.answered = true;
        before != (self.version.clone(), self.commit.clone())
    }

    /// Takes in a STATUSTEXT; returns whether it was the version line and
    /// it said something new.
    pub fn on_status_text(&mut self, text: &str) -> bool {
        let Some(l) = version_line(text) else {
            return false;
        };
        let new = self.line.as_deref() != Some(text.trim());
        self.line = Some(text.trim().to_string());
        self.version = Some(l.version);
        if l.commit.is_some() {
            self.commit = l.commit;
        }
        self.dirty = l.dirty;
        self.no_board_image = l.board.is_none();
        self.board = l.board;
        new
    }

    /// Nothing said yet.
    pub fn is_empty(&self) -> bool {
        self.version.is_none() && self.board.is_none() && !self.answered
    }
}

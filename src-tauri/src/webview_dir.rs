// SPDX-License-Identifier: GPL-3.0-or-later
//! Picks the WebView2 user-data folder instead of trusting the default.
//!
//! A locked or unwritable default folder (left behind by a crashed run, or
//! created under a different security context) makes WebView2 fail with
//! "access denied" / "resource in use" and Tauri panics before any window
//! appears. Here each candidate is probed for writing first; the window is
//! then built with the first one that works, falling back to the next.

use std::path::{Path, PathBuf};

/// Environment override: use exactly this folder first.
pub const ENV_OVERRIDE: &str = "OXIDECK_WEBVIEW_DIR";

/// Candidate folders, most preferred first.
pub fn candidates(app_local_data: Option<PathBuf>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(p) = std::env::var(ENV_OVERRIDE)
        && !p.is_empty()
    {
        out.push(PathBuf::from(p));
    }
    if let Some(base) = app_local_data {
        out.push(base.join("webview"));
        // Per-process folder: never locked by an earlier, stuck run.
        out.push(base.join(format!("webview-{}", std::process::id())));
    }
    out.push(std::env::temp_dir().join(format!("oxideck-webview-{}", std::process::id())));
    // Last resort: next to the executable (portable / restricted accounts).
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(Path::to_path_buf))
    {
        out.push(dir.join("webview-data"));
    }
    out
}

/// True when the folder exists (or can be created) and a file can be
/// written and removed in it.
pub fn writable(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    let probe = dir.join(".oxideck-probe");
    std::fs::write(&probe, b"ok").map_err(|e| format!("write {}: {e}", probe.display()))?;
    let _ = std::fs::remove_file(&probe);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_per_process_fallback_always_follows_the_shared_folder() {
        let c = candidates(Some(PathBuf::from("base")));
        let shared = c.iter().position(|p| p.ends_with("webview")).unwrap();
        let own = c
            .iter()
            .position(|p| p.ends_with(format!("webview-{}", std::process::id())))
            .unwrap();
        assert!(shared < own);
        assert!(c.last().unwrap().ends_with("webview-data"));
    }

    #[test]
    fn a_writable_folder_passes_the_probe() {
        let exe = std::env::current_exe().unwrap();
        let dir = exe.parent().unwrap().join("webview-probe");
        assert!(writable(&dir).is_ok());
        assert!(!dir.join(".oxideck-probe").exists());
    }
}

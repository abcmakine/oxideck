// SPDX-License-Identifier: GPL-3.0-or-later
//! Tauri build script: generates the configuration, permissions and Windows
//! resources (icon + application manifest) at build time.

fn main() {
    // tauri-build does not watch the icons: without this a new icon.ico
    // never reaches the .exe (the old Windows resource is reused).
    println!("cargo:rerun-if-changed=icons");
    tauri_build::build();

    // Test binaries must also carry the Common-Controls v6 manifest; without
    // it Windows cannot find `TaskDialogIndirect` and the test process dies
    // at startup with STATUS_ENTRYPOINT_NOT_FOUND. tauri-build links the
    // resource only to `bins`; we give the same object to the tests too.
    let target = std::env::var("TARGET").unwrap_or_default();
    if target.ends_with("windows-gnu")
        && let Ok(out) = std::env::var("OUT_DIR")
    {
        let res = std::path::Path::new(&out).join("libresource.a");
        if res.exists() {
            println!("cargo:rustc-link-arg-tests={}", res.display());
        }
    }
}

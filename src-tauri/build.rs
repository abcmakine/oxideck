// SPDX-License-Identifier: GPL-3.0-or-later
//! Tauri derleme betiği: yapılandırmayı, izinleri ve Windows kaynaklarını
//! (simge + uygulama manifesti) derleme anında üretir.

fn main() {
    // tauri-build does not watch the icons: without this a new icon.ico
    // never reaches the .exe (the old Windows resource is reused).
    println!("cargo:rerun-if-changed=icons");
    tauri_build::build();

    // Test ikilileri de Common-Controls v6 manifestini taşımalı; yoksa
    // Windows `TaskDialogIndirect`'i bulamaz ve test süreci açılışta
    // STATUS_ENTRYPOINT_NOT_FOUND ile ölür. tauri-build kaynağı yalnızca
    // `bins`'e bağlar; aynı nesneyi testlere de veriyoruz.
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

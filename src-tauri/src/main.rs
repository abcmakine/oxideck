// SPDX-License-Identifier: Apache-2.0
//! Oxipilot GCS masaüstü uygulamasının giriş noktası.

// Sürüm derlemesinde konsol penceresi açılmasın.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    oxi_gcs::run();
}

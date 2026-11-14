// SPDX-License-Identifier: GPL-3.0-or-later
//! OxiDeck masaüstü uygulamasının giriş noktası.

// Sürüm derlemesinde konsol penceresi açılmasın.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    oxideck::run();
}

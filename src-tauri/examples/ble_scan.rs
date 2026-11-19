// SPDX-License-Identifier: GPL-3.0-or-later
//! Bench helper: one Bluetooth LE scan, the devices that match a bundled
//! profile printed one per line with what to pass as the source
//! (`OXIDECK_SOURCE=ble:<choice>`). Connects to nothing.
//!
//! `bash derle.sh run --release --example ble_scan`

fn main() {
    match oxideck::ble_link::scan() {
        Ok(list) if list.is_empty() => println!("no device found"),
        Ok(list) => {
            for d in list {
                println!(
                    "{} | {} | {} dBm | {} | choice {}",
                    d.name,
                    d.id,
                    d.rssi.map_or_else(|| "?".to_string(), |r| r.to_string()),
                    d.profile,
                    d.choice
                );
            }
        }
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    }
}

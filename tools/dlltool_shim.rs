// SPDX-License-Identifier: GPL-3.0-or-later
//! Small wrapper that stands in for `dlltool` on `x86_64-pc-windows-gnu`.
//!
//! Why it exists: the GNU `dlltool.exe` that comes with the Rust toolchain
//! calls `as` (the GNU assembler) when it produces an import library, and
//! rustup does not ship it. Crates that use `raw-dylib` (windows-link →
//! windows-sys, parking_lot, and therefore Tauri) cannot be built because of
//! that. LLVM's `llvm-dlltool` (a personality of `llvm-ar.exe`, present in the
//! toolchain) does not need `as`, but when several crates produce a library
//! for the same DLL it gives all of them the same
//! `__IMPORT_DESCRIPTOR_<dll>` symbol; GNU `ld` links only one of them, the
//! other crate's imports are left without a descriptor, and the program
//! crashes with `STATUS_ACCESS_VIOLATION` before `main`.
//!
//! Fix: change the letter case of the DLL name deterministically, based on
//! the output path (`kernel32.dll` → `kErNeL32.dll`). The Windows loader
//! matches DLL names case-insensitively, while the symbol names become distinct.
//!
//! Usage: `rustc -O dlltool_shim.rs -o <dir>/oxi-dlltool.exe`; the same
//! directory must contain `llvm-dlltool.exe` (a copy of llvm-ar).

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, exit};

fn fnv1a(s: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// Changes the case of the letters before the extension according to the bits
/// of `seed`. All-lowercase (seed = 0) is not left as is, to lower the chance
/// of clashing with other libraries rustc produces (or mingw's `KERNEL32.dll`).
fn mangle_case(dll: &str, seed: u64) -> String {
    let (stem, ext) = match dll.rfind('.') {
        Some(i) => (&dll[..i], &dll[i..]),
        None => (dll, ""),
    };
    let mut bit = 0u32;
    let mut out = String::with_capacity(dll.len());
    let seed = seed | 1;
    for c in stem.chars() {
        if c.is_ascii_alphabetic() {
            let up = (seed >> (bit % 64)) & 1 == 1;
            bit += 1;
            out.push(if up {
                c.to_ascii_uppercase()
            } else {
                c.to_ascii_lowercase()
            });
        } else {
            out.push(c);
        }
    }
    out.push_str(ext);
    out
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let me = env::current_exe().expect("could not find my own path");
    let real = me.with_file_name("llvm-dlltool.exe");

    let find = |flag: &str| {
        args.iter()
            .position(|a| a == flag)
            .and_then(|i| args.get(i + 1).cloned())
    };
    let out_lib = find("-l").unwrap_or_default();
    let dll = find("-D");
    let def = find("-d");

    let mut new_args = args.clone();
    if let (Some(dll), Some(def)) = (dll, def) {
        let mangled = mangle_case(&dll, fnv1a(&out_lib));
        // Rewrite the LIBRARY line in the .def file with the same name too.
        let text = fs::read_to_string(&def).unwrap_or_default();
        let rewritten: String = text
            .lines()
            .map(|l| {
                if l.trim_start().starts_with("LIBRARY") {
                    format!("LIBRARY {mangled}")
                } else {
                    l.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        let new_def = PathBuf::from(format!("{def}.oxi.def"));
        if fs::write(&new_def, rewritten + "\n").is_err() {
            eprintln!("oxi-dlltool: could not write {}", new_def.display());
            exit(1);
        }
        for i in 0..new_args.len() {
            if new_args[i] == "-D" && i + 1 < new_args.len() {
                new_args[i + 1] = mangled.clone();
            }
            if new_args[i] == "-d" && i + 1 < new_args.len() {
                new_args[i + 1] = new_def.to_string_lossy().into_owned();
            }
        }
    }

    match Command::new(&real).args(&new_args).status() {
        Ok(s) => exit(s.code().unwrap_or(1)),
        Err(e) => {
            eprintln!("oxi-dlltool: could not run {}: {e}", real.display());
            exit(1);
        }
    }
}

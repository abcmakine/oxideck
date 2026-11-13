// SPDX-License-Identifier: GPL-3.0-or-later
//! `x86_64-pc-windows-gnu` için `dlltool` yerine geçen küçük sarmalayıcı.
//!
//! Neden var: Rust araç zincirinin getirdiği GNU `dlltool.exe`, içe aktarma
//! kütüphanesi üretirken `as` (GNU assembler) çağırır; rustup bunu dağıtmaz.
//! `raw-dylib` kullanan crate'ler (windows-link → windows-sys, parking_lot,
//! dolayısıyla Tauri) bu yüzden derlenemez. LLVM'in `llvm-dlltool`'u
//! (`llvm-ar.exe`'nin bir kişiliği, araç zincirinde var) `as` istemez, ancak
//! aynı DLL için birden fazla crate kütüphane ürettiğinde hepsine aynı
//! `__IMPORT_DESCRIPTOR_<dll>` sembolünü verir; GNU `ld` bunlardan yalnızca
//! birini bağlar, diğer crate'in içe aktarmaları tanımlayıcısız kalır ve
//! program `main`'den önce `STATUS_ACCESS_VIOLATION` ile çöker.
//!
//! Çözüm: DLL adının harf büyüklüğünü çıktı yoluna göre deterministik olarak
//! değiştir (`kernel32.dll` → `kErNeL32.dll`). Windows yükleyicisi DLL
//! adlarını büyük/küçük harf duyarsız eşler; sembol adları ise ayrışır.
//!
//! Kullanım: `rustc -O dlltool_shim.rs -o <dizin>/oxi-dlltool.exe`; aynı
//! dizinde `llvm-dlltool.exe` (llvm-ar kopyası) bulunmalıdır.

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

/// Uzantıdan önceki harflerin büyüklüğünü `seed` bitlerine göre değiştirir.
/// Tamamen küçük harf (seed = 0) bırakılmaz ki rustc'nin ürettiği diğer
/// kütüphanelerle (veya mingw'nin `KERNEL32.dll`'iyle) çakışma olasılığı düşsün.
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
    let me = env::current_exe().expect("kendi yolum bulunamadı");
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
        // .def dosyasındaki LIBRARY satırını da aynı adla yeniden yaz.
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
            eprintln!("oxi-dlltool: {} yazılamadı", new_def.display());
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
            eprintln!("oxi-dlltool: {} çalıştırılamadı: {e}", real.display());
            exit(1);
        }
    }
}

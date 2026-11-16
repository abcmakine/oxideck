// SPDX-License-Identifier: GPL-3.0-or-later
//! **Minimal** placeholder that compiles Tauri's resource file (resource.rc)
//! when `windres` is missing. For the GCS build only.
//!
//! Why it exists: on Windows tauri-build always compiles an `.rc` (icon +
//! application manifest + version info); on the `windows-gnu` target that
//! needs `windres` (MinGW binutils), and rustup does not ship it.
//!
//! Supported subset (the form tauri-build produces):
//! - `<id> ICON "path.ico"`  → RT_ICON + RT_GROUP_ICON
//! - `<id> 24 { "..." "..." }` → RT_MANIFEST (strings are concatenated, `""` → `"`)
//! - The `VERSIONINFO` block is **skipped** (the exe's Properties > Details tab stays empty).
//!
//! Output: a COFF object (x86-64) with a single `.rsrc` section, the same kind
//! `windres --output-format=coff` produces; GNU ld links it.
//! If a real `windres` or `llvm-rc` is installed, this wrapper is not needed.

use std::env;
use std::fs;
use std::process::exit;

const RT_ICON: u32 = 3;
const RT_GROUP_ICON: u32 = 14;
const RT_MANIFEST: u32 = 24;
const LANG_EN_US: u32 = 0x0409;

struct Res {
    ty: u32,
    id: u32,
    data: Vec<u8>,
}

fn fail(msg: &str) -> ! {
    eprintln!("oxi-windres: {msg}");
    exit(1);
}

fn le16(v: &mut Vec<u8>, x: u16) {
    v.extend_from_slice(&x.to_le_bytes());
}
fn le32(v: &mut Vec<u8>, x: u32) {
    v.extend_from_slice(&x.to_le_bytes());
}
fn rd16(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}
fn rd32(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

/// Decodes the first quoted string on the line (with rc escapes).
fn quoted(line: &str) -> Option<String> {
    let start = line.find('"')? + 1;
    let s = &line[start..];
    let mut out = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if chars.peek() == Some(&'"') => {
                chars.next();
                out.push('"');
            }
            '"' => return Some(out),
            '\\' => match chars.next() {
                Some('\\') => out.push('\\'),
                Some('n') => out.push('\n'),
                Some('"') => out.push('"'),
                Some(o) => {
                    out.push('\\');
                    out.push(o);
                }
                None => out.push('\\'),
            },
            _ => out.push(c),
        }
    }
    Some(out)
}

fn parse_rc(text: &str, res: &mut Vec<Res>) {
    let lines: Vec<&str> = text.lines().collect();
    let mut i = 0;
    let mut next_icon_id = 1u32;
    while i < lines.len() {
        let l = lines[i].trim();
        let toks: Vec<&str> = l.split_whitespace().collect();
        if toks.len() >= 2 && toks[1] == "VERSIONINFO" {
            // skip the block: curly-brace balance
            let mut depth = 0i32;
            let mut seen = false;
            while i < lines.len() {
                for c in lines[i].chars() {
                    if c == '{' {
                        depth += 1;
                        seen = true;
                    } else if c == '}' {
                        depth -= 1;
                    }
                }
                i += 1;
                if seen && depth == 0 {
                    break;
                }
            }
            continue;
        }
        if toks.len() >= 3 && toks[1] == "ICON" {
            let group_id: u32 = toks[0].parse().unwrap_or_else(|_| fail("ICON id is not a number"));
            let path = quoted(l).unwrap_or_else(|| fail("no ICON path"));
            let ico = fs::read(&path).unwrap_or_else(|e| fail(&format!("{path}: {e}")));
            if ico.len() < 6 || rd16(&ico, 2) != 1 {
                fail("invalid .ico");
            }
            let n = rd16(&ico, 4) as usize;
            let mut group = Vec::new();
            le16(&mut group, 0);
            le16(&mut group, 1);
            le16(&mut group, n as u16);
            for k in 0..n {
                let e = 6 + 16 * k;
                let size = rd32(&ico, e + 8) as usize;
                let off = rd32(&ico, e + 12) as usize;
                if off + size > ico.len() {
                    fail(".ico entry is outside the file");
                }
                let id = next_icon_id;
                next_icon_id += 1;
                res.push(Res {
                    ty: RT_ICON,
                    id,
                    data: ico[off..off + size].to_vec(),
                });
                group.extend_from_slice(&ico[e..e + 12]);
                le16(&mut group, id as u16);
            }
            res.push(Res {
                ty: RT_GROUP_ICON,
                id: group_id,
                data: group,
            });
            i += 1;
            continue;
        }
        if toks.len() == 2 && toks[1] == "24" {
            let id: u32 = toks[0].parse().unwrap_or(1);
            let mut data = String::new();
            i += 1;
            while i < lines.len() && !lines[i].trim().starts_with('{') {
                i += 1;
            }
            i += 1;
            while i < lines.len() && !lines[i].trim().starts_with('}') {
                if let Some(s) = quoted(lines[i]) {
                    data.push_str(&s);
                }
                i += 1;
            }
            res.push(Res {
                ty: RT_MANIFEST,
                id,
                data: data.into_bytes(),
            });
            i += 1;
            continue;
        }
        i += 1;
    }
}

/// Produces the `.rsrc` section and the ADDR32NB relocation positions.
fn build_rsrc(mut res: Vec<Res>) -> (Vec<u8>, Vec<u32>) {
    res.sort_by_key(|r| (r.ty, r.id));
    let mut types: Vec<u32> = res.iter().map(|r| r.ty).collect();
    types.dedup();

    // Layout: root | type directories | name directories (language) | data entries | data
    let dir_size = |n: usize| 16 + 8 * n;
    let root_size = dir_size(types.len());
    let mut type_dir_off = Vec::new();
    let mut off = root_size;
    for t in &types {
        type_dir_off.push(off);
        off += dir_size(res.iter().filter(|r| r.ty == *t).count());
    }
    let mut lang_dir_off = Vec::new();
    for _ in &res {
        lang_dir_off.push(off);
        off += dir_size(1);
    }
    let data_entry_off: Vec<usize> = (0..res.len()).map(|k| off + 16 * k).collect();
    off += 16 * res.len();
    let mut blob_off = Vec::new();
    for r in &res {
        off = (off + 7) & !7;
        blob_off.push(off);
        off += r.data.len();
    }
    let total = (off + 7) & !7;

    let mut s = vec![0u8; total];
    let mut relocs = Vec::new();
    let put_dir = |s: &mut Vec<u8>, at: usize, entries: &[(u32, u32)]| {
        let mut v = Vec::new();
        le32(&mut v, 0);
        le32(&mut v, 0);
        le16(&mut v, 4);
        le16(&mut v, 0);
        le16(&mut v, 0);
        le16(&mut v, entries.len() as u16);
        for (id, o) in entries {
            le32(&mut v, *id);
            le32(&mut v, *o);
        }
        s[at..at + v.len()].copy_from_slice(&v);
    };
    const SUBDIR: u32 = 0x8000_0000;
    let root: Vec<(u32, u32)> = types
        .iter()
        .zip(&type_dir_off)
        .map(|(t, o)| (*t, SUBDIR | *o as u32))
        .collect();
    put_dir(&mut s, 0, &root);
    for (ti, t) in types.iter().enumerate() {
        let ents: Vec<(u32, u32)> = res
            .iter()
            .enumerate()
            .filter(|(_, r)| r.ty == *t)
            .map(|(k, r)| (r.id, SUBDIR | lang_dir_off[k] as u32))
            .collect();
        put_dir(&mut s, type_dir_off[ti], &ents);
    }
    for (k, r) in res.iter().enumerate() {
        put_dir(&mut s, lang_dir_off[k], &[(LANG_EN_US, data_entry_off[k] as u32)]);
        let mut e = Vec::new();
        le32(&mut e, blob_off[k] as u32); // ADDR32NB: relative to the section start; the linker converts it to an RVA
        le32(&mut e, r.data.len() as u32);
        le32(&mut e, 0);
        le32(&mut e, 0);
        s[data_entry_off[k]..data_entry_off[k] + 16].copy_from_slice(&e);
        relocs.push(data_entry_off[k] as u32);
        s[blob_off[k]..blob_off[k] + r.data.len()].copy_from_slice(&r.data);
    }
    (s, relocs)
}

fn coff_object(rsrc: &[u8], relocs: &[u32]) -> Vec<u8> {
    const IMAGE_FILE_MACHINE_AMD64: u16 = 0x8664;
    const IMAGE_REL_AMD64_ADDR32NB: u16 = 0x0003;
    let hdr = 20;
    let sec_hdr = 40;
    let raw_off = hdr + sec_hdr;
    let reloc_off = raw_off + rsrc.len();
    let sym_off = reloc_off + 10 * relocs.len();

    let mut o = Vec::new();
    le16(&mut o, IMAGE_FILE_MACHINE_AMD64);
    le16(&mut o, 1); // section count
    le32(&mut o, 0); // timestamp (deterministic)
    le32(&mut o, sym_off as u32);
    le32(&mut o, 1); // symbol count
    le16(&mut o, 0);
    le16(&mut o, 0);
    // section header
    o.extend_from_slice(b".rsrc\0\0\0");
    le32(&mut o, 0);
    le32(&mut o, 0);
    le32(&mut o, rsrc.len() as u32);
    le32(&mut o, raw_off as u32);
    le32(&mut o, reloc_off as u32);
    le32(&mut o, 0);
    le16(&mut o, relocs.len() as u16);
    le16(&mut o, 0);
    le32(&mut o, 0x4030_0040); // INITIALIZED_DATA | ALIGN_4BYTES | MEM_READ
    o.extend_from_slice(rsrc);
    for r in relocs {
        le32(&mut o, *r);
        le32(&mut o, 0); // symbol 0: the .rsrc section symbol
        le16(&mut o, IMAGE_REL_AMD64_ADDR32NB);
    }
    // symbol table: .rsrc, STATIC
    o.extend_from_slice(b".rsrc\0\0\0");
    le32(&mut o, 0);
    le16(&mut o, 1);
    le16(&mut o, 0);
    o.push(3);
    o.push(0);
    le32(&mut o, 4); // empty string table
    o
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() || args.iter().any(|a| a == "-V" || a == "--version") {
        println!("oxi-windres (minimal placeholder; not GNU windres)");
        return;
    }
    let get = |flag: &str| {
        args.iter()
            .position(|a| a == flag)
            .and_then(|i| args.get(i + 1).cloned())
    };
    let input = get("--input").or_else(|| get("-i")).unwrap_or_else(|| fail("no --input"));
    let output = get("--output").or_else(|| get("-o")).unwrap_or_else(|| fail("no --output"));
    let text = fs::read_to_string(&input).unwrap_or_else(|e| fail(&format!("{input}: {e}")));
    let mut res = Vec::new();
    parse_rc(&text, &mut res);
    let (rsrc, relocs) = build_rsrc(res);
    fs::write(&output, coff_object(&rsrc, &relocs)).unwrap_or_else(|e| fail(&format!("{output}: {e}")));
}

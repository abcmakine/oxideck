#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Wrapper that builds the GCS on x86_64-pc-windows-gnu (without MSVC).
#
#   bash derle.sh build            # debug build
#   bash derle.sh build --release --features custom-protocol
#   bash derle.sh test
#   bash derle.sh clippy --all-targets -- -D warnings
#   bash derle.sh run
#
# What it does: for crates that use raw-dylib (Tauri's dependencies), the
# `as` that GNU dlltool needs is not in the toolchain. Instead, llvm-ar's
# dlltool personality plus a small wrapper that avoids DLL name clashes
# (tools/dlltool_shim.rs) is set up under target/ and given to rustc with
# -Cdlltool. Nothing is changed on the system. Details: README.md "Building and running".
set -euo pipefail

export PATH="$HOME/.cargo/bin:$PATH"
GCS_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
TAURI_DIR="$GCS_DIR/src-tauri"
TOOLS_DIR="$TAURI_DIR/target/llvm-tools"

host="$(rustc -vV | sed -n 's/^host: //p')"
if [[ "$host" == *-windows-gnu ]]; then
    sysroot="$(rustc --print sysroot)"
    bin="$sysroot/lib/rustlib/$host/bin"
    mkdir -p "$TOOLS_DIR"
    if [[ ! -f "$TOOLS_DIR/llvm-dlltool.exe" ]]; then
        cp "$bin/llvm-ar.exe" "$TOOLS_DIR/llvm-dlltool.exe"
    fi
    if [[ ! -f "$TOOLS_DIR/oxi-dlltool.exe" || "$GCS_DIR/tools/dlltool_shim.rs" -nt "$TOOLS_DIR/oxi-dlltool.exe" ]]; then
        rustc --edition 2024 -O "$GCS_DIR/tools/dlltool_shim.rs" -o "$TOOLS_DIR/oxi-dlltool.exe"
    fi
    shim="$(cygpath -w "$TOOLS_DIR/oxi-dlltool.exe" 2>/dev/null || echo "$TOOLS_DIR/oxi-dlltool.exe")"
    export RUSTFLAGS="${RUSTFLAGS:-} -Cdlltool=$shim"
    # If windres is missing, put the minimal placeholder (tools/windres_shim.rs) on PATH.
    if ! command -v windres >/dev/null 2>&1 || [[ "$(command -v windres)" == "$TOOLS_DIR/windres.exe" ]]; then
        if [[ ! -f "$TOOLS_DIR/windres.exe" || "$GCS_DIR/tools/windres_shim.rs" -nt "$TOOLS_DIR/windres.exe" ]]; then
            rustc --edition 2024 -O "$GCS_DIR/tools/windres_shim.rs" -o "$TOOLS_DIR/windres.exe"
        fi
        export PATH="$TOOLS_DIR:$PATH"
    fi
fi

cd "$TAURI_DIR"
exec cargo "$@"

#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
#
# GCS'yi x86_64-pc-windows-gnu üzerinde (MSVC olmadan) derleme sarmalayıcısı.
#
#   bash gcs/derle.sh build            # hata ayıklama derlemesi
#   bash gcs/derle.sh build --release --features custom-protocol
#   bash gcs/derle.sh test
#   bash gcs/derle.sh clippy --all-targets -- -D warnings
#   bash gcs/derle.sh run
#
# Ne yapar: raw-dylib kullanan crate'ler (Tauri'nin bağımlılıkları) için
# GNU dlltool'un istediği `as` araç zincirinde yok. Bunun yerine llvm-ar'ın
# dlltool kişiliği + DLL adı çakışmasını önleyen küçük bir sarmalayıcı
# (tools/dlltool_shim.rs) target/ altına kurulur ve rustc'ye -Cdlltool ile
# verilir. Sistemde hiçbir şey değiştirilmez. Ayrıntı: README.md "Derleme".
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
    # windres yoksa asgari yer tutucuyu (tools/windres_shim.rs) PATH'e koy.
    if ! command -v windres >/dev/null 2>&1 || [[ "$(command -v windres)" == "$TOOLS_DIR/windres.exe" ]]; then
        if [[ ! -f "$TOOLS_DIR/windres.exe" || "$GCS_DIR/tools/windres_shim.rs" -nt "$TOOLS_DIR/windres.exe" ]]; then
            rustc --edition 2024 -O "$GCS_DIR/tools/windres_shim.rs" -o "$TOOLS_DIR/windres.exe"
        fi
        export PATH="$TOOLS_DIR:$PATH"
    fi
fi

cd "$TAURI_DIR"
exec cargo "$@"

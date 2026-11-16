#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Third-party license gate (README "License").
#
#   bash tools/lisans-kapisi.sh
#
# OxiDeck is dual-licensed GPL-3.0-or-later + commercial, so every third-party
# dependency must suit both GPL and closed distribution:
#
# 1. Every crate that goes into the shipped binary (normal dependencies,
#    excluding proc-macros and build scripts) may have only a permissive license.
# 2. Crates that run at build time (build-dependencies, proc-macros and
#    their trees) must be permissive too; the only exception is the MPL-2.0
#    crates listed by name below, used unmodified.
# 3. A dependency with no license stated is not accepted.
#
# Local crates (those coming by path: oxideck, patches/*) are our own
# copyright and are not scanned. No network is needed: Cargo.lock and the
# local registry cache are enough, but if the cache is empty cargo downloads.
set -euo pipefail

KOK="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
MANIFEST="$KOK/src-tauri/Cargo.toml"

# Supported desktop targets.
HEDEFLER=(x86_64-pc-windows-msvc x86_64-unknown-linux-gnu aarch64-apple-darwin)

# Licenses that suit both GPL and closed distribution (SPDX).
IZINLI=" MIT MIT-0 Apache-2.0 BSD-2-Clause BSD-3-Clause ISC Zlib Unicode-3.0 \
Unicode-DFS-2016 Unlicense CC0-1.0 0BSD BSL-1.0 LLVM-exception "

# Build time only, unmodified: tauri-build / tauri-codegen /
# tauri-macros -> tauri-utils -> dom_query.
DERLEME_MPL=" selectors cssparser cssparser-macros dtoa-short "

# Is an SPDX expression allowed? Yes if one of the "A OR B" options is fully
# allowed. With parentheses we are cautious: every term must be allowed.
izinli_mi() {
    local ifade="$1" secenek terim tamam
    ifade="${ifade//\// OR }"
    if [[ "$ifade" == *"("* ]]; then
        ifade="${ifade//[()]/}"
        ifade="${ifade// OR / AND }"
    fi
    while read -r secenek; do
        [[ -z "$secenek" ]] && continue
        tamam=1
        for terim in ${secenek// AND / }; do
            [[ "$terim" == WITH ]] && continue
            [[ "$IZINLI" == *" $terim "* ]] || { tamam=0; break; }
        done
        [[ $tamam == 1 ]] && return 0
    done < <(echo "$ifade" | sed 's/ OR /\n/g')
    return 1
}

# "name|license" lines; local path crates excluded.
agac() {
    local kenar="$1" hedef
    for hedef in "${HEDEFLER[@]}"; do
        cargo tree --color never --manifest-path "$MANIFEST" -e "$kenar" --target "$hedef" \
            --prefix none --format '{p}|{l}'
    done | grep -vE '\((/|[A-Za-z]:)' |
        sed -E 's/ \(\*\)$//; s/ \(proc-macro\)//; s/ v[0-9][^|]*\|/|/' | sort -u
}

hata=0
calisma="$(agac normal,no-proc-macro)"
tum="$(agac normal,build)"

while IFS='|' read -r ad lisans; do
    [[ -z "$ad" ]] && continue
    if [[ -z "$lisans" ]]; then
        echo "ERROR: no license stated: $ad"
        hata=1
    elif ! izinli_mi "$lisans"; then
        echo "ERROR: crate in the binary is not permissive: $ad ($lisans)"
        hata=1
    fi
done <<<"$calisma"

while IFS='|' read -r ad lisans; do
    [[ -z "$ad" ]] && continue
    grep -qxF "$ad|$lisans" <<<"$calisma" && continue
    if [[ -z "$lisans" ]]; then
        echo "ERROR: no license stated (build time): $ad"
        hata=1
    elif izinli_mi "$lisans"; then
        :
    elif [[ "$lisans" == MPL-2.0 && "$DERLEME_MPL" == *" $ad "* ]]; then
        echo "note: MPL-2.0 at build time (listed, unmodified): $ad"
    else
        echo "ERROR: build-time crate is not permissive: $ad ($lisans)"
        hata=1
    fi
done <<<"$tum"

echo "$(grep -c . <<<"$calisma") binary, $(grep -c . <<<"$tum") total third-party crates scanned (${HEDEFLER[*]})"
exit $hata

#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Üçüncü taraf lisans kapısı (README "Lisans").
#
#   bash tools/lisans-kapisi.sh
#
# OxiDeck GPL-3.0-or-later + ticari çift lisanslıdır; bu yüzden her üçüncü
# taraf bağımlılık hem GPL hem kapalı dağıtıma uygun olmalıdır:
#
# 1. Sevk edilen ikiliye giren her crate (normal bağımlılıklar, proc-macro
#    ve build betikleri hariç) yalnızca izin verici lisanslı olabilir.
# 2. Derleme anında çalışan crate'ler (build-dependencies, proc-macro'lar ve
#    onların ağaçları) de izin verici olmalıdır; tek istisna aşağıda adıyla
#    listelenen, değiştirilmeden kullanılan MPL-2.0 crate'leridir.
# 3. Lisansı belirtilmemiş bağımlılık kabul edilmez.
#
# Yerel crate'ler (yolla gelenler: oxideck, patches/*) bizim telifimizdir ve
# taranmaz. Ağ gerekmez: Cargo.lock ve yerel kayıt önbelleği yeter, ama
# önbellek boşsa cargo indirir.
set -euo pipefail

KOK="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
MANIFEST="$KOK/src-tauri/Cargo.toml"

# Desteklenen masaüstü hedefleri.
HEDEFLER=(x86_64-pc-windows-msvc x86_64-unknown-linux-gnu aarch64-apple-darwin)

# Hem GPL hem kapalı dağıtıma uygun lisanslar (SPDX).
IZINLI=" MIT MIT-0 Apache-2.0 BSD-2-Clause BSD-3-Clause ISC Zlib Unicode-3.0 \
Unicode-DFS-2016 Unlicense CC0-1.0 0BSD BSL-1.0 LLVM-exception "

# Yalnızca derleme anında, değiştirilmeden: tauri-build / tauri-codegen /
# tauri-macros -> tauri-utils -> dom_query.
DERLEME_MPL=" selectors cssparser cssparser-macros dtoa-short "

# Bir SPDX ifadesi izinli mi? "A OR B" seçeneklerinden biri tamamen izinliyse
# evet. Parantez varsa ihtiyatlı davranılır: her terim izinli olmalıdır.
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

# "ad|lisans" satırları; yolla gelen yerel crate'ler hariç.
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
        echo "HATA: lisansı belirtilmemiş: $ad"
        hata=1
    elif ! izinli_mi "$lisans"; then
        echo "HATA: ikiliye giren crate izin verici değil: $ad ($lisans)"
        hata=1
    fi
done <<<"$calisma"

while IFS='|' read -r ad lisans; do
    [[ -z "$ad" ]] && continue
    grep -qxF "$ad|$lisans" <<<"$calisma" && continue
    if [[ -z "$lisans" ]]; then
        echo "HATA: lisansı belirtilmemiş (derleme anı): $ad"
        hata=1
    elif izinli_mi "$lisans"; then
        :
    elif [[ "$lisans" == MPL-2.0 && "$DERLEME_MPL" == *" $ad "* ]]; then
        echo "not: derleme anında MPL-2.0 (listeli, değiştirilmeden): $ad"
    else
        echo "HATA: derleme anı crate'i izin verici değil: $ad ($lisans)"
        hata=1
    fi
done <<<"$tum"

echo "$(grep -c . <<<"$calisma") ikili, $(grep -c . <<<"$tum") toplam üçüncü taraf crate tarandı (${HEDEFLER[*]})"
exit $hata

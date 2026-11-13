<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
# Katkı rehberi

## Önce: CLA

OxiDeck, Oxipilot çekirdeği gibi **GPL-3.0-or-later + ticari** çift lisansla
dağıtılır. Bu ancak mali hakların tek elde toplanmasıyla mümkündür; bu yüzden
katkı gönderebilmek için Katkıcı Lisans Sözleşmesi (CLA) imzalanması
gereklidir.

**Durum: CLA metni henüz hazır değil; o hazır olana kadar dış katkı kabul
edilmez.** Metin Oxipilot'unkiyle aynı çerçevede (FSEK: mali hakların tek tek
sayılarak yazılı devri ya da geri alınamaz, alt lisans verilebilir, dünya
çapında, süresiz kullanım hakkı + yeniden lisanslama yetkisi) bir fikri
mülkiyet avukatı tarafından yazılacaktır; şablon kopyalanmayacaktır. CLA botu
ilk dış PR'dan itibaren zorunludur.

## Temiz oda

- Başka yer istasyonlarının (QGroundControl, Mission Planner, …) ve
  otopilotların kodu, varlıkları veya arayüz tasarımı kopyalanmaz. MAVLink
  yayımlanmış spesifikasyondan (mavlink.io) uygulanır.
- Yeni üçüncü taraf bağımlılık hem GPL hem kapalı dağıtıma uygun olmalıdır;
  izinli liste ve istisnalar README "Lisans" bölümünde ve
  `tools/lisans-kapisi.sh` içindedir. GPL/LGPL/AGPL bağımlılık ticari
  sürümü imkânsız kılar ve kabul edilmez.
- Vendor edilen dosyalar (`ui/vendor/`) kendi lisans dosyası ve kaynak
  adresiyle gelir.

## Her dosyada SPDX

Her kaynak dosyanın ilk satırı:

```
// SPDX-License-Identifier: GPL-3.0-or-later
```

## PR kapıları

`bash tools/lisans-kapisi.sh`, `cargo fmt --all --check`,
`bash derle.sh clippy --all-targets -- -D warnings`, `bash derle.sh test`.

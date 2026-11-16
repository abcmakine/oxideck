<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
# Contributing

## First: the CLA

OxiDeck, like the Oxipilot core, is distributed under a dual
**GPL-3.0-or-later + commercial** license. That is possible only if the
economic rights are held in one hand, so contributing requires signing a
Contributor License Agreement (CLA).

**Status: the CLA text is not ready yet; until it is, outside contributions
are not accepted.** The text will be written by an intellectual property
lawyer within the same framework as Oxipilot's (FSEK, the Turkish copyright
law: written assignment of the economic rights, listed one by one, or an
irrevocable, sublicensable, worldwide, perpetual right of use plus the
authority to relicense); no template will be copied. The CLA bot is
mandatory from the first outside PR.

## Clean room

- Code, assets or interface design of other ground stations
  (QGroundControl, Mission Planner, ...) and autopilots is not copied.
  MAVLink is implemented from the published specification (mavlink.io).
- A new third-party dependency must suit both GPL and closed distribution;
  the allow list and exceptions are in the README "Licence" section and in
  `tools/lisans-kapisi.sh`. A GPL/LGPL/AGPL dependency makes the commercial
  edition impossible and is not accepted.
- Vendored files (`ui/vendor/`) come with their own license file and source
  address.

## SPDX in every file

The first line of every source file:

```
// SPDX-License-Identifier: GPL-3.0-or-later
```

## PR gates

`bash tools/lisans-kapisi.sh`, `cargo fmt --all --check`,
`bash derle.sh clippy --all-targets -- -D warnings`, `bash derle.sh test`.

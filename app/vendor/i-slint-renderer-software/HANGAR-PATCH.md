# Hangar's patch of i-slint-renderer-software 1.19.1

A verbatim copy of the crate from crates.io (`i-slint-renderer-software-1.19.1`), used through
`[patch.crates-io]` in `app/Cargo.toml`, with one change:

- `text_gamma.rs` (new) and the `TexturePixelFormat::AlphaMap` branch of `draw_texture_line` in
  `draw_functions.rs`: glyph coverage goes through a pre-blend table picked by the text colour's
  luminance before it is blended (Skia's mask gamma, `build_gamma_table` in
  `src/core/SkMaskGamma.cpp`, 8 luminance levels), plus `mod text_gamma;` in `lib.rs`.
  Alpha maps are only used for glyphs, so nothing else changes.

Why: Slint blends glyph coverage linearly, the same for both polarities. Chrome on Windows
(WebView2, Hangar's earlier UI) applies this table, which boosts light text on dark backgrounds
by about 30-45 % of ink. Without it Hangar's dark theme looked a weight lighter than the
React app. Measured with a probe (the same strings in Slint and headless Chrome, ink per row):

| | Slint before, dark / light | after (gamma 2.0, contrast 1.0) |
| --- | --- | --- |
| Segoe UI Variable Text 400 | 0.69 / 0.93 of Chrome | 0.93 / 0.93 |
| 600 | 0.76-0.77 / 0.99 | 0.97 / 0.99 |
| 700 | 0.80 / 0.97 | 0.96 / 0.97 |
| Cascadia Mono 400-700 | 0.77-0.83 / 0.98-1.07 | 0.98-1.05 / 0.98-1.07 |

(Weight 500 stays low in both: Chrome snaps it to the Semibold instance, which `Theme.medium`
already covers.)

Updating Slint: copy the new version of the crate here, re-apply the three edits above
(search for "Hangar patch"), and bump the version in this note. If Slint gains its own text
gamma, drop the patch.

## Licence

This folder is Slint's code and stays under Slint's licence, not Hangar's MIT licence: the
crate's `license` in `Cargo.toml` (`GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR
LicenseRef-Slint-Software-3.0`), texts in `LICENSES/`. The patch above is offered under the same
terms. Hangar uses Slint under the Royalty-free License 2.0, attributed with the #MadeWithSlint
badge in the repository's `README.md`.

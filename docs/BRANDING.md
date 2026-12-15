# Rust in Peace

**Bit-perfect. World imperfect.**

The owner approved this visual identity on December 15, 2026, during Phase 4. Use the name **Rust in Peace** with a lowercase “in” and retain both periods in the tagline.

![Approved About window artwork, README wordmark, icon sizes and palette](../macos/branding/Preview.png)

## The Analogue Within

The name connects the Rust language, the original `dsd-rust` project, Megadeth’s album *Rust in Peace*, and the tranquility of listening to classical music.

Five irregularly spaced breaks in the iron-oxide ring suggest an imperfect world. The rust marks encode a one-bit signal. The silver curve follows the analogue waveform that the pulses represent. A narrow graphite gap keeps the curve distinct where it crosses the marks.

Keep the restrained industrial finish of Japanese high-end audio equipment. Preserve the dark surface, rounded strokes and open space. Keep lettering outside the icon. Avoid musical notes, headphones, ornamental effects, band artwork and the Rust language logo.

| Role | sRGB |
| --- | --- |
| Graphite background | `#17191C` |
| Dark steel surface | `#292C30` |
| Iron-oxide ring | `#AD7250` |
| Muted rust pulses | `#BB825F` |
| Titanium-silver waveform | `#E1E3E5` |

The About panel uses a darker surround (`#101214`) to separate the graphite icon from the window. The name and tagline use the macOS system font. The supporting line reads “Native DSD Player for macOS”.

## Listening window and bundle

Rust in Peace is a minimalist, album-oriented native DSD music player for macOS. The owner chose a cover beside the recording title, artist and album, with metadata below. The playlist stays on the left. The transport summary opens the signal path in the same window. Keep one dark layout at all sizes. `macos/Theme.swift` defines Finish for palette, type, spacing, rules, focus, hover, selection and shared controls. Keep rust accents restrained and titanium text readable.

The approved icon and About design remain unchanged. The local app bundles the upstream MIT license in Contents/Resources, keeps identifier `local.dsd-rust.player` and preserves `DSDPlayer`, `dsd-rust` and the DSD Player support and log folders. See [installation and updating](../README.md#macos-desktop-player).

## Artwork and production files

| File | Purpose |
| --- | --- |
| [SVG master](../macos/branding/The-Analogue-Within.svg) | Self-contained paths on a 1024-unit square with transparent margins |
| [2048 × 2048 PNG](../macos/branding/The-Analogue-Within.png) | High-resolution sRGB artwork |
| [Icon set](../macos/branding/RustInPeace.iconset) and [ICNS](../macos/branding/RustInPeace.icns) | Ten standard and Retina representations at 16, 32, 128, 256 and 512 points |
| [About composition](../macos/branding/About.png) | Reference for the live text and unstyled 1024-pixel artwork in the SwiftUI panel |
| [Horizontal wordmark](../macos/branding/Wordmark.png) | README image at 600 display pixels with the name and tagline in its alternative text |

### Pulse construction

[Preview.swift](../macos/branding/Preview.swift) draws one sine period. For cell `i` of `N`, sample the midpoint `t = (i + 0.5) / N`. Add `(1 + 0.90 × sin(2πt)) / 2` to an accumulator initially at zero. Emit a high bit when the accumulator reaches 0.5 and subtract the emitted bit. Each bit draws one mark above or below the midline. The cumulative difference from the requested density stays within half a bit.

The silver curve uses 32 cubic segments matched to the same sine and its slope. The master has 60 cells. At 256, 128, 64, 32 and 16 pixels the generator recalculates 44, 28, 18, 10 and 6 cells respectively. The smaller drawings widen the strokes and breaks. All of this math runs only in the artwork generator.

### Rebuilding the artwork

The normal app build copies the approved files. To generate a separate proof from the repository root on macOS, run

```sh
swift -module-cache-path target/gui-build/swift-cache macos/branding/Preview.swift
out=target/gui-build/branding-preview
iconutil -c icns -o "$out/RustInPeace.icns" "$out/RustInPeace.iconset"
```

Review the generated files in `target/gui-build/branding-preview` against the approved preview before replacing any source assets. The About window uses the original PNG to keep the fine lines sharp. Finder and the Dock may apply system styling to the packaged icon.

## Upgrade compatibility

The desktop bundle is `Rust in Peace.app`. Keep the bundle identifier `local.dsd-rust.player`, internal executable `DSDPlayer`, helper and CLI name `dsd-rust`, playlist file `~/Library/Application Support/DSD Player/playlists.json` and reports in `~/Library/Logs/DSD Player/`. The previous and current apps share state, so quit one before launching the other. See the [upgrade checks](TESTING.md#branding-and-upgrades).

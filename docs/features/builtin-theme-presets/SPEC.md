# Built-in Developer Theme Presets (4 Presets + Bundled Typography) — Specification

- **Status**: Confirmed
- **Feature slug**: `builtin-theme-presets`
- **Date**: 2026-12-27
- **Repository**: `slate-md` (brownfield extension of `src/theme.rs`, `src/theme_manage.rs`, `src/theme_state.rs`, `src/app/theme_menu.rs`, `src/app/settings_panel.rs`; aligned with [theme-customization/SPEC.md](../theme-customization/SPEC.md))

---

## Problem & Goal

### Problem

`slate-md` currently ships with only a single built-in theme (`Built-in Light` / `Built-in Dark`) and relies on users manually authoring or importing `.slate-theme.toml` files to obtain alternative palettes. Furthermore, `schema = 1` controls colors only and provides no way for themes to pair developer-preferred typefaces (proportional body/heading fonts and coding monospace fonts) with color palettes, leaving rendering dependent on host-OS default fonts that vary across Windows, macOS, and Linux.

### Goal

Ship **four curated, developer-favorite built-in theme presets** (**Nord**, **Catppuccin**, **Gruvbox**, and **Solarized**) alongside the existing `Built-in` theme so users get high-craft, immediately usable reading and coding environments out of the box:

- Complete **Light and Dark** variants across all four surfaces (`preview`, `chrome`, `editor`, `syntax`) with strong semantic code highlighting and **zero WCAG AA contrast warnings**;
- Consistent cross-platform typography powered by **bundled SIL OFL 1.1 developer fonts** (`Inter`, `JetBrains Mono`, `IBM Plex Sans`, `IBM Plex Mono`, `Source Serif 4`, `Fira Code`) while preserving OS fallback for CJK/Korean and emoji;
- Clean `schema = 2` `[typography]` support that stays **100% backward-compatible with `schema = 1`** and aligns with the planned `theme-customization` feature;
- Seamless integration in both the `Themes` picker (grouped `Built-in` / `Presets` / `User Themes` with hover preview, `Duplicate`, and `Export`) and the `⚙ Settings` panel.

---

## Requirements

### REQ-001: Four Built-in Developer Theme Presets

`slate-md` shall ship four read-only built-in theme presets alongside the existing `Built-in` theme (5 built-in choices total):

| Preset ID | Display Name | Light Palette Basis | Dark Palette Basis | Typeface Pairing (Body / Heading / Mono) |
|---|---|---|---|---|
| `preset-nord` | `Nord` | Nord Snow Storm | Nord Polar Night | `Inter` / `Inter` / `JetBrains Mono` |
| `preset-catppuccin` | `Catppuccin` | Catppuccin Latte | Catppuccin Mocha | `Inter` / `Inter` / `JetBrains Mono` |
| `preset-gruvbox` | `Gruvbox` | Gruvbox Light | Gruvbox Dark | `IBM Plex Sans` / `IBM Plex Sans` / `IBM Plex Mono` |
| `preset-solarized` | `Solarized` | Solarized Light | Solarized Dark | `Source Serif 4` / `Inter` / `Fira Code` |

- Each preset is authored as a validated `.slate-theme.toml` (`schema = 2`) asset embedded into the binary via `include_str!`.
- The existing `Built-in` theme (`builtin-light` / `builtin-dark`) remains unchanged.

**Acceptance Criteria**
- [ ] All four preset TOML assets parse and validate via `Theme::from_toml` with zero errors.
- [ ] The built-in preset list exposes the four presets in deterministic order (`Nord`, `Catppuccin`, `Gruvbox`, `Solarized`) with their documented IDs and display names.
- [ ] Existing `builtin_light()` and `builtin_dark()` values and IDs remain unchanged.

### REQ-002: Complete Light & Dark Variants, Semantic Highlighting & Zero WCAG AA Warnings

Every built-in preset shall define **both** `[light]` and `[dark]` variants completely across all four surface blocks (`preview`, `chrome`, `editor`, `syntax`) without relying on built-in fallback values for core colors.

- Every `preview` (12 keys), `chrome` (13 keys), and `editor` (8 keys) field is explicitly populated for both `light` and `dark`.
- Each variant defines a rich semantic `syntax` palette covering core Markdown and programming tokens (`comment`, `keyword`, `string`, `number`, `function`, `type`, `variable`, `constant`, `operator`, `punctuation`, `title`, `link_text`, `link_uri`, `emphasis`, `emphasis.strong`, `text.code.span`, etc.).
- Community standard palette colors are used as the baseline; any pair that falls below WCAG AA normal-text contrast (`4.5:1`) receives minimal luminance adjustment while preserving the original hue/tone.

**Acceptance Criteria**
- [ ] For all 4 presets × 2 variants (8 combinations), every field in `preview`, `chrome`, and `editor` is `Some(...)`.
- [ ] For all 4 presets × 2 variants, `Theme::contrast_warnings` returns an empty list (0 warnings).
- [ ] Switching between Light and Dark mode while any preset is active keeps all four surfaces visually coherent with that preset's palette.

### REQ-003: Bundled Open-Source (SIL OFL 1.1) Developer Fonts & Cross-Platform Registration

`slate-md` shall bundle curated SIL OFL 1.1 developer fonts directly in the binary (`assets/fonts/`) and register them with GPUI's `TextSystem` at startup so preset typography renders consistently across Windows, macOS, and Linux.

- Bundled font families: `Inter`, `JetBrains Mono`, `IBM Plex Sans`, `IBM Plex Mono`, `Source Serif 4`, and `Fira Code` (regular, bold, and italic weights required by Markdown preview and editor).
- CJK (Korean/Japanese/Chinese) and emoji glyphs continue to fall back cleanly to OS system fonts via GPUI's text system fallback chain.
- Full SIL OFL 1.1 copyright and license attributions are added to `THIRD-PARTY-NOTICES.md`.

**Acceptance Criteria**
- [ ] All bundled font files load via `include_bytes!` and register cleanly with `cx.text_system().add_fonts(...)` on app startup (and in headless test setup) without panicking or erroring.
- [ ] Each font family referenced by the 4 presets resolves as installed via `family_is_installed` on Linux, macOS, and Windows without requiring host font installation.
- [ ] Markdown documents containing Korean text and emoji render legible glyphs using OS fallback fonts when any preset is active.
- [ ] `THIRD-PARTY-NOTICES.md` documents the license and copyright for every bundled font family.

### REQ-004: `schema = 2` `[typography]` Support with `schema = 1` Backward Compatibility

`Theme` parsing, validation, resolution, and rendering shall support `schema = 2` with an optional top-level `[typography]` table while preserving 100% backward compatibility with `schema = 1`.

- Supported optional `[typography]` fields:
  - `body_font: Option<String>` — preview body font family name
  - `heading_font: Option<String>` — preview heading font family name
  - `mono_font: Option<String>` — preview inline/fenced code and source editor monospace font family name
  - `body_size_px: Option<f32>` — bounded `11.0..=28.0`
  - `line_height: Option<f32>` — bounded `1.1..=2.2`
- `schema = 1` files continue to parse identically; `[typography]` is permitted only in `schema = 2` (or rejected on `schema = 1` with a clear field-path error). Unknown schema versions (anything other than `1` or `2`) and unknown fields are rejected.
- Resolved typography applies to both the rendered Markdown preview (body, headings, inline code, fenced code blocks) and the source editor (`mono_font`, font size) when a theme is activated or previewed.
- If a user theme specifies a font family not installed and not bundled, resolution gracefully falls back to the built-in default font without crashing.

**Acceptance Criteria**
- [ ] All existing `schema = 1` unit tests and user `.slate-theme.toml` files pass without modification.
- [ ] Valid `schema = 2` themes with or without `[typography]` parse, validate, serialize round-trip, and apply typography to preview and editor surfaces.
- [ ] Out-of-range `body_size_px` or `line_height`, empty font names, or unsupported `schema` versions fail validation with field-path errors (e.g., `typography.body_size_px: ...`).
- [ ] A theme referencing a nonexistent font family degrades cleanly to built-in default typography without panicking.

### REQ-005: Built-in Preset Registry & Reserved ID Namespace

`slate-md` shall provide a pure-logic built-in preset registry in `src/theme.rs` (or a dedicated pure-logic submodule) that cleanly separates built-in presets from user themes.

- Preset IDs use the reserved `preset-` prefix (`preset-nord`, `preset-catppuccin`, `preset-gruvbox`, `preset-solarized`) so they never collide with existing user themes (e.g., `<config>/themes/nord.slate-theme.toml`).
- User theme management (`import`, `duplicate_preset`, `rescan`) handles collisions safely:
  - Importing a user theme whose `id` matches a built-in or preset ID assigns a unique non-colliding suffix (e.g., `preset-nord-2`) or keeps the user copy clearly distinct from the read-only preset.
  - `theme_manage::restore_selected_theme_in` resolves built-in preset IDs from the registry before/independently of user files, so selecting a preset persists and restores reliably even when `<config>/themes/` does not exist.

**Acceptance Criteria**
- [ ] A user file `<config>/themes/nord.slate-theme.toml` with `id = "nord"` coexists cleanly alongside the built-in `preset-nord` without overwriting or shadowing it.
- [ ] `builtin_preset_by_id("preset-nord")` (and the other 3 IDs) returns the corresponding embedded `Theme`; unknown IDs return `None`.
- [ ] `Theme::resolve` and `active_theme` serve the active preset for both Light and Dark variants.

### REQ-006: Persistence, Startup Restore & Upgrade Compatibility

Selecting a built-in preset shall persist via the existing `<config>/theme-state.toml` wire format (`theme_id` + `variant`) and restore cleanly on next launch.

- Fresh installations continue to start on `Built-in` (`builtin-light`, `variant = "light"`).
- Existing users' `theme-state.toml` (whether `builtin-light`, `builtin-dark`, or a custom user theme ID) and `<config>/themes/*.slate-theme.toml` files continue to work unchanged after upgrade.
- If `theme-state.toml` references a built-in preset ID (e.g., `theme_id = "preset-catppuccin"`, `variant = "dark"`), startup restores that preset and variant without needing any file in `<config>/themes/`.

**Acceptance Criteria**
- [ ] Selecting any of the 4 presets writes `{ theme_id = "preset-<name>", variant = "<light|dark>" }` to `theme-state.toml`.
- [ ] Restarting the app restores the persisted preset and variant across chrome, preview, editor, syntax, and typography.
- [ ] Fresh startup with no `theme-state.toml` starts on `Built-in` (`Light`).
- [ ] Existing `theme-state.toml` pointing to a user theme or `builtin-light`/`builtin-dark` restores identically to pre-feature behavior.

### REQ-007: Preset Management Actions (`Duplicate`, `Export`, Delete Protection)

Built-in presets are read-only in code and cannot be deleted, but users can duplicate or export any preset directly from the `Themes` picker.

- **Duplicate**: writes the preset's `.slate-theme.toml` (`schema = 2`) into `<config>/themes/` with a unique editable user ID (e.g., `nord`, or `nord-2` if `nord` already exists — never reusing the reserved `preset-*` ID for the user copy) and refreshes the picker list.
- **Export**: writes the preset's `.slate-theme.toml` directly to a user-chosen destination path without requiring a prior duplicate step.
- **Delete protection**: built-in presets do not expose a Delete action in the UI, and `theme_manage::delete` cannot remove embedded presets.

**Acceptance Criteria**
- [ ] Duplicating `preset-nord` creates `<config>/themes/nord.slate-theme.toml` (or `nord-2.slate-theme.toml` on collision) with matching `id`, valid `schema = 2` TOML, and leaves `preset-nord` intact.
- [ ] Exporting `preset-gruvbox` writes a valid `.slate-theme.toml` file to the target destination path even if `<config>/themes/` is empty.
- [ ] Built-in presets show no Delete button in the `Themes` picker and remain present after any user theme deletion.

### REQ-008: `Themes` Picker & `⚙ Settings` Panel Integration with Hover Preview

Both the `Themes` picker (`src/app/theme_menu.rs`) and the `⚙ Settings` panel (`src/app/settings_panel.rs`) shall display the 4 built-in presets and support live switching.

- **`Themes` picker**:
  - Organizes themes into three clear visual sections: **Built-in** (`Built-in`), **Presets** (`Nord`, `Catppuccin`, `Gruvbox`, `Solarized`), and **User Themes** (scanned from `<config>/themes/`).
  - Supports **hover preview** on all 4 preset rows (live preview of colors + typography without writing `theme-state.toml`; leaving the list or dismissing restores the committed theme).
  - Each preset row provides `Duplicate` and `Export` actions (no `Delete`).
- **`⚙ Settings` panel**:
  - Lists `Built-in`, the 4 presets (`Nord`, `Catppuccin`, `Gruvbox`, `Solarized`), and user themes under the `Theme` section, with the active `✓` indicator and one-click selection.
- Switching between `Built-in`, any preset, and any user theme immediately repaints chrome, preview, editor, syntax, and typography.

**Acceptance Criteria**
- [ ] Opening the `Themes` picker displays `Built-in`, the 4 presets under `Presets`, and user themes under `User Themes`.
- [ ] Hovering a preset row previews its colors and typography immediately without modifying `theme-state.toml`; closing the picker restores the committed theme.
- [ ] Clicking a preset row in either the `Themes` picker or `⚙ Settings` panel commits the preset, updates `✓`, and persists `theme-state.toml`.
- [ ] Preset rows expose `Duplicate` and `Export` actions and omit `Delete`.

### REQ-009: Automated Verification Gates

All preset assets, schema v2 typography logic, font registration, management flows, and UI interactions shall be verified by automated offline tests in `cargo test`.

- **Unit tests**:
  - All 4 preset TOML files parse with zero errors, define `schema = 2`, carry `preset-*` IDs, populate every `preview`/`chrome`/`editor` key for both `light` and `dark`, and produce **0 WCAG AA contrast warnings**.
  - `schema = 1` backward compatibility, `schema = 2` `[typography]` parsing/bounds/round-trip, preset registry lookup, `duplicate_preset`, `export_preset`, and `restore_selected_theme_in` for presets vs user themes.
- **Headless GPUI UI tests** (`src/app/headless_tests.rs`):
  - Bundled fonts register and resolve as installed.
  - Selecting a preset from `Themes` picker and `⚙ Settings` panel updates active theme, typography, and `theme-state.toml`.
  - Hover previewing a preset and dismissing restores the committed theme without writing `theme-state.toml`.
  - Startup restore with a persisted `preset-*` ID restores the preset cleanly.
  - Duplicating and exporting a preset work end-to-end via `SlateApp` handlers.

**Acceptance Criteria**
- [ ] `cargo check && cargo test` passes completely offline with zero warnings/failures.
- [ ] All unit and headless UI test cases listed above are implemented and passing in CI.

---

## Non-Goals

- **In-app visual Theme Customizer UI, hot-reload watcher, and GitHub theme installation**: Covered separately by [docs/features/theme-customization/SPEC.md](../theme-customization/SPEC.md).
- **User-bundled font files inside `.slate-theme.toml` packages**: Only `slate-md` itself bundles the curated SIL OFL 1.1 preset fonts; user `.slate-theme.toml` files remain single-file declarative TOML referencing bundled or OS-installed font families by name.
- **Per-document or per-workspace theme overrides**: Global single active theme scope remains unchanged.
- **Customizing PDF export or Mermaid/PlantUML diagram fonts**: Diagrams and PDF export continue using their existing pipelines and palette derivations.
- **Changing the default theme for fresh installs**: Fresh installs remain on `Built-in` (`Light`).

---

## Constraints & Edge Cases

- **Binary size**: Bundling static TTF/OTF weights for 6 OFL families adds several megabytes to the release binary; only the weights actually used by Markdown preview and editor (Regular, Bold, Italic where needed — no unused variable/display/extra-light/black weights) shall be embedded to keep binary growth disciplined.
- **CJK & Emoji rendering**: Bundled Latin/coding fonts do not cover Korean (Hangul), CJK, or emoji glyphs; GPUI's text system must continue falling back to OS system fonts for missing glyphs.
- **Ligatures / coding fonts**: `JetBrains Mono` and `Fira Code` are developer favorites; rendering must not break monospace column alignment or cursor hit-testing in `gpui-component`'s `InputState` editor.
- **Thread-local active theme slot**: `ACTIVE_USER_THEME` in `src/theme.rs` is thread-local so parallel headless GPUI tests stay isolated; preset selection must keep the same thread-local isolation model.
- **`schema = 2` alignment with `theme-customization`**: Adding `[typography]` in `schema = 2` here must use the exact field names (`body_font`, `heading_font`, `mono_font`, `body_size_px`, `line_height`) and bounds (`11.0..=28.0`, `1.1..=2.2`) so `theme-customization` can later add `[meta]` and `[source]` cleanly without breaking preset files.
- **Duplicate ID normalization**: Duplicating `preset-nord` strips the `preset-` prefix to suggest `nord` (then `nord-2`, `nord-3`, …) so user copies never masquerade as built-in presets.

---

## Decision Log

| Date | Decision | Rationale |
|---|---|---|
| 2026-12-27 | Keep existing `Built-in` and add 4 developer presets (`Nord`, `Catppuccin`, `Gruvbox`, `Solarized`) = 5 total | Preserves familiar default while offering the 4 most widely loved developer Light/Dark themes |
| 2026-12-27 | Full Light + Dark variants across all 4 surfaces (`preview`, `chrome`, `editor`, `syntax`) | Ensures seamless Light/Dark toggling with cohesive editor, syntax, chrome, and preview appearance |
| 2026-12-27 | Community standard palettes with minimal luminance adjustment where needed to achieve 0 WCAG AA contrast warnings | Balances authentic theme aesthetics with strict readability/accessibility |
| 2026-12-27 | Bundle curated SIL OFL 1.1 developer fonts (`Inter`, `JetBrains Mono`, `IBM Plex Sans`, `IBM Plex Mono`, `Source Serif 4`, `Fira Code`) in the binary | Guarantees 100% consistent developer-grade typography across Windows, macOS, and Linux out of the box |
| 2026-12-27 | Introduce `schema = 2` `[typography]` in core with 100% `schema = 1` backward compatibility | Enables declarative preset typography today and aligns directly with `docs/features/theme-customization/SPEC.md` |
| 2026-12-27 | Embed presets read-only via `include_str!` with reserved `preset-*` IDs | Keeps presets upgrade-safe, avoids polluting `<config>/themes/`, and prevents collisions with existing user themes |
| 2026-12-27 | Expose presets in both `Themes` picker (`Built-in` / `Presets` / `User Themes`, hover preview, `Duplicate` + `Export`, no `Delete`) and `⚙ Settings` panel | Provides full discoverability and consistent switching across both theme entry points |
| 2026-12-27 | Keep default startup on `Built-in (Light)` and preserve existing `theme-state.toml` | Zero-surprise upgrade for existing users |
| 2026-12-27 | Structure delivery in 3 milestones (`M1`: Core/Fonts/Registry → `M2`: 4 Presets & Contrast Gate → `M3`: UI Integration & Release) | Clean separation between pure-logic/font foundation, palette craft/verification, and GPUI UI wiring |

---

## Open Questions

None. All product, typography, palette, architecture, and verification decisions are resolved.

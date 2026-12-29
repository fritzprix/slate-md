# Built-in Developer Theme Presets — Milestones

- **Status**: Confirmed
- **Feature slug**: `builtin-theme-presets`
- **Date**: 2026-12-27
- **Spec**: [SPEC.md](SPEC.md) | **Design**: [DESIGN.md](DESIGN.md)

---

## M1: Schema v2 Typography, Bundled OFL Fonts & Preset Registry Core

### Goal
Establish the pure-logic and font-loading foundation: `schema = 2` `[typography]` parsing/validation/resolution (with 100% `schema = 1` backward compatibility), bundled SIL OFL 1.1 developer font assets and startup registration, the built-in preset registry API, and preset-aware persistence/duplicate/export management.

### Scope (`REQ-xxx`)
- `REQ-003` (Bundled OFL font assets, `src/bundled_fonts.rs` loader, startup registration)
- `REQ-004` (`schema = 2` `[typography]` schema, validation, resolution, preview & editor typography wiring, missing-font fallback)
- `REQ-005` (Built-in preset registry interface & reserved `preset-*` namespace)
- `REQ-006` (Preset-aware `restore_selected_theme_in` & startup restore)
- `REQ-007` (`duplicate_preset`, `export_preset`, import collision suffixing, delete protection)

### Depends on
- None (builds directly on the existing `src/theme.rs`, `src/theme_manage.rs`, `src/theme_state.rs`, and `src/markdown_render/` codebase).

### Exit Criteria (DoD)
- [ ] `Theme::from_toml` accepts `schema = 1` (unchanged) and `schema = 2` with optional `[typography]` (`body_font`, `heading_font`, `mono_font`, `body_size_px` in `11.0..=28.0`, `line_height` in `1.1..=2.2`) and rejects invalid schemas, unknown fields, and out-of-range values with field-path errors.
- [ ] All 6 curated SIL OFL 1.1 font families (`Inter`, `JetBrains Mono`, `IBM Plex Sans`, `IBM Plex Mono`, `Source Serif 4`, `Fira Code`) are embedded in `assets/fonts/`, registered at startup, and verified as installed in a headless GPUI test.
- [ ] Preview and editor renderers apply resolved `[typography]` and fall back cleanly when a user theme names an unavailable font.
- [ ] Preset registry (`src/theme_presets.rs`) and `src/theme_manage.rs` support `builtin_preset_by_id`, preset startup restore, `duplicate_preset` (stripping `preset-` prefix + collision suffix), `export_preset`, and `preset-*` import collision protection.
- [ ] `cargo check && cargo test` passes completely offline with all existing `schema = 1` tests green.

### Deferred Decisions / Risks
- **Binary size**: Monitor the exact static font file footprint during M1; keep only the weights actively used by Markdown preview and editor (Regular, Bold, Italic where needed) to avoid unnecessary binary bloat.
- **Editor ligature/caret alignment**: Verify in headless/local smoke test that `JetBrains Mono`, `IBM Plex Mono`, and `Fira Code` preserve exact monospace cursor alignment in `gpui-component`'s editor.

---

## M2: Four Verified Developer Preset Assets & WCAG AA Quality Gate

### Goal
Author and lock in the four embedded `schema = 2` preset `.slate-theme.toml` files (`preset-nord`, `preset-catppuccin`, `preset-gruvbox`, `preset-solarized`) with complete Light & Dark palettes across all four surfaces (`preview`, `chrome`, `editor`, `syntax`), developer-grade semantic highlighting, curated typeface pairings, and automated completeness + zero-warning WCAG AA contrast gates.

### Scope (`REQ-xxx`)
- `REQ-001` (4 embedded `.slate-theme.toml` presets alongside existing `Built-in`)
- `REQ-002` (Complete Light & Dark variants across `preview`, `chrome`, `editor`, `syntax`, semantic highlighting, 0 WCAG AA contrast warnings)
- `REQ-009` (Automated unit verification gates for schema validity, surface completeness, and WCAG AA 0-warning checks)

### Depends on
- `M1`

### Exit Criteria (DoD)
- [ ] All 4 preset files (`assets/themes/preset-{nord,catppuccin,gruvbox,solarized}.slate-theme.toml`) exist, are embedded via `include_str!`, and parse via `Theme::from_toml` with zero errors.
- [ ] Automated unit tests prove that for all 4 presets × 2 variants (8 combinations):
  - every key in `preview` (12), `chrome` (13), and `editor` (8) is explicitly populated (`Some`);
  - semantic `syntax` tokens cover core Markdown and code highlight scopes;
  - `Theme::contrast_warnings` returns **0 warnings**;
  - `[typography]` references only bundled font families and valid `body_size_px` / `line_height`.
- [ ] `cargo test` passes offline with all preset verification gates green.

### Deferred Decisions / Risks
- **Authentic palette fidelity vs WCAG AA**: Some original Solarized Light and Catppuccin Latte muted/accent pairs sit slightly under `4.5:1`. Minimal luminance adjustments must be reviewed visually so each preset remains immediately recognizable while passing the strict 0-warning contrast gate.

---

## M3: Production — UI Integration, Hover Preview, Headless Verification & Release Readiness

### Goal
Expose the 4 built-in presets in both the `Themes` picker and `⚙ Settings` panel with hover preview and management actions, cover every user flow with headless GPUI UI tests, and finalize licensing notices and documentation for release.

### Scope (`REQ-xxx`)
- `REQ-008` (`Themes` picker `Built-in` / `Presets` / `User Themes` sections, hover preview, `Duplicate`/`Export` actions, no `Delete`; `⚙ Settings` panel preset rows)
- `REQ-009` (Full headless GPUI UI test suite covering selection, hover preview, restore, duplicate/export, and bundled font resolution)
- `REQ-003` (`THIRD-PARTY-NOTICES.md` SIL OFL 1.1 attributions)

### Depends on
- `M1`, `M2`

### Exit Criteria (DoD)
- [ ] `Themes` picker renders `Built-in`, `Presets` (`Nord`, `Catppuccin`, `Gruvbox`, `Solarized`), and `User Themes` sections; hovering any preset live-previews colors and typography without writing `theme-state.toml`; dismissing restores the committed theme.
- [ ] Each preset row in `Themes` picker exposes `Duplicate` and `Export` (no `Delete`), wired through `SlateApp` handlers.
- [ ] `⚙ Settings` panel lists `Built-in`, the 4 presets, and user themes with active `✓` indicator and immediate switching.
- [ ] Headless GPUI tests in `src/app/headless_tests.rs` verify: picker selection, settings selection, hover preview & cancel restore, startup restore of `preset-*` IDs, `Duplicate` and `Export` handlers, and fresh-install default (`Built-in Light`).
- [ ] `THIRD-PARTY-NOTICES.md` contains SIL OFL 1.1 notices for all 6 bundled font families, and root `README.md` accurately documents the 4 built-in presets.
- [ ] `cargo check && cargo test` passes cleanly on CI with zero regressions.

### Deferred Decisions / Risks
- **Picker vertical height**: Adding 4 preset rows plus section headers increases `Themes` picker height; ensure the picker scrolls cleanly on smaller window heights without clipping `User Themes` or footer actions.
- **Future `theme-customization` alignment**: Keep `Themes` picker preset rows clean so `theme-customization` can later add `Duplicate & Edit` without refactoring the preset registry.

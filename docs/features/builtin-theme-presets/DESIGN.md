# Built-in Developer Theme Presets — Design

- **Status**: Confirmed
- **Feature slug**: `builtin-theme-presets`
- **Date**: 2026-12-27
- **Spec**: [SPEC.md](SPEC.md)

---

## Architecture & Components

The design preserves `slate-md`'s strict separation between **pure-logic modules** (GPUI-free, fast unit tests) and **GPUI application shell / rendering modules** (verified via headless GPUI tests).

```mermaid
flowchart TD
    Assets["assets/themes/*.slate-theme.toml<br/>(4 embedded schema=2 presets)"] -->|include_str!| Registry["Preset Registry<br/>src/theme_presets.rs"]
    Fonts["assets/fonts/*.ttf / *.otf<br/>(Bundled SIL OFL 1.1 fonts)"] -->|include_bytes!| FontLoader["Bundled Font Loader<br/>src/bundled_fonts.rs"]
    Registry --> ThemeCore["Theme Core & Typography<br/>src/theme.rs"]
    ThemeCore --> Manage["Theme Management<br/>src/theme_manage.rs"]
    ThemeCore --> State["Theme State Persistence<br/>src/theme_state.rs"]
    FontLoader -->|startup add_fonts| AppShell["App Shell & Renderers<br/>main.rs / app / markdown_render / editor_theme"]
    ThemeCore --> AppShell
    Manage --> ThemeMenu["Themes Picker<br/>src/app/theme_menu.rs"]
    ThemeCore --> SettingsPanel["Settings Panel<br/>src/app/settings_panel.rs"]
```

### Component-to-Requirement Mapping

| Component | Location | Responsibilities | Requirements |
|---|---|---|---|
| **Theme Schema v2 & Typography Resolver** | `src/theme.rs` | Accept `schema = 1 \| 2`; add `Typography` & `ResolvedTypography`; validate bounds (`body_size_px`, `line_height`) and non-empty font names; resolve defaults when omitted; maintain thread-local active theme slot (`ACTIVE_THEME`) serving `Built-in`, presets, or user themes. | `REQ-004`, `REQ-005` |
| **Built-in Preset Registry** | `src/theme_presets.rs` (pure logic) | Embed the 4 `.slate-theme.toml` assets via `include_str!`; lazily parse/cache them via `OnceLock`; expose `builtin_presets() -> &'static [Theme]`, `builtin_preset_by_id(id: &str) -> Option<Theme>`, `is_builtin_preset_id(id: &str) -> bool`, and raw TOML lookup for lossless export/duplicate. | `REQ-001`, `REQ-005`, `REQ-007` |
| **Bundled Font Loader** | `src/bundled_fonts.rs` | Embed curated SIL OFL 1.1 font binaries from `assets/fonts/` via `include_bytes!`; register them once at startup via `cx.text_system().add_fonts(...)`; expose font family constants and `register_bundled_fonts(cx)`. | `REQ-003` |
| **4 Embedded Preset Assets** | `assets/themes/preset-{nord,catppuccin,gruvbox,solarized}.slate-theme.toml` | Complete `schema = 2` TOML definitions with `[typography]`, `[light]`, and `[dark]` covering all `preview`, `chrome`, `editor`, and semantic `syntax` keys with 0 WCAG AA contrast warnings. | `REQ-001`, `REQ-002` |
| **Theme Management & Restore** | `src/theme_manage.rs`, `src/theme_state.rs` | Extend `restore_selected_theme_in` to resolve `preset-*` IDs from the registry before scanning `<config>/themes/`; add `duplicate_preset(dir, preset_id)` (stripping `preset-` prefix for user copy IDs) and `export_preset(preset_id, dest)`; protect reserved `preset-*` IDs during `import` collision handling and disallow deleting presets. | `REQ-005`, `REQ-006`, `REQ-007` |
| **Preview & Editor Typography Application** | `src/markdown_render/`, `src/editor_theme.rs` | Resolve active theme's `ResolvedTypography` (checking `family_is_installed` with built-in fallback for missing user fonts); apply `body_font`, `heading_font`, `mono_font`, `body_size_px`, and `line_height` to rendered Markdown blocks/inlines and `mono_font` / size to the GPUI editor theme. | `REQ-003`, `REQ-004` |
| **Themes Picker & Settings Panel UI** | `src/app/theme_menu.rs`, `src/app/settings_panel.rs`, `src/main.rs` | Register bundled fonts at startup; render `Built-in` / `Presets` / `User Themes` sections in `Themes` picker with hover preview + `Duplicate`/`Export` on presets; render `Built-in` + 4 presets + user themes in `⚙ Settings` panel; unify `select_theme` and `preview_theme` to handle `Built-in`, preset IDs, and user theme IDs seamlessly. | `REQ-006`, `REQ-007`, `REQ-008` |
| **Verification Suite** | `src/theme.rs`, `src/theme_presets.rs`, `src/theme_manage.rs`, `src/app/headless_tests.rs` | Automated offline unit tests (schema v1/v2, completeness, 0 WCAG AA warnings, registry, duplicate/export/restore) and headless GPUI UI tests (font registration, picker/settings selection, hover preview, startup restore, duplicate/export). | `REQ-009` |

---

## Data & Interface Contracts

### 1. Theme Manifest `schema = 2` (`[typography]`)

```toml
schema = 2
id = "preset-nord"
name = "Nord"

[typography]
body_font = "Inter"
heading_font = "Inter"
mono_font = "JetBrains Mono"
body_size_px = 15.0
line_height = 1.65

[light.preview]
# all 12 keys populated
...
[light.chrome]
# all 13 keys populated
...
[light.editor]
# all 8 keys populated
...
[light.syntax]
# semantic token map
...

[dark.preview]
...
```

- **Schema version rules**:
  - `schema = 1`: valid when `typography` is `None`. If `[typography]` is present with `schema = 1`, `Theme::validate_errors` returns `typography: requires schema = 2`.
  - `schema = 2`: valid with or without `[typography]`.
  - Any other `schema` value: rejected (`schema: expected 1 or 2, got <n>`).
- **Typography validation rules**:
  - `body_font`, `heading_font`, `mono_font`: when `Some(s)`, `s.trim()` must be non-empty.
  - `body_size_px`: when `Some(v)`, must be finite and within `11.0..=28.0`.
  - `line_height`: when `Some(v)`, must be finite and within `1.1..=2.2`.
- **Resolved typography defaults** (when `[typography]` or individual fields are omitted):
  - `body_font`: `None` (inherits existing preview body default / serif-or-UI fallback)
  - `heading_font`: `None` (inherits existing preview heading default)
  - `mono_font`: `None` (inherits existing monospace default)
  - `body_size_px`: `15.0` (matching current preview baseline)
  - `line_height`: `1.6` (matching current preview baseline)
- **Runtime font fallback**:
  - Before applying a requested font family, check `family_is_installed(cx, family)`. If `false`, fall back to the built-in default font silently (no panic, no blank text).

### 2. Preset Registry Contract (`src/theme_presets.rs`)

```rust
pub const PRESET_NORD_ID: &str = "preset-nord";
pub const PRESET_CATPPUCCIN_ID: &str = "preset-catppuccin";
pub const PRESET_GRUVBOX_ID: &str = "preset-gruvbox";
pub const PRESET_SOLARIZED_ID: &str = "preset-solarized";

pub fn builtin_presets() -> &'static [Theme];
pub fn builtin_preset_by_id(id: &str) -> Option<Theme>;
pub fn builtin_preset_toml(id: &str) -> Option<&'static str>;
pub fn is_builtin_preset_id(id: &str) -> bool;
```

- **Reserved namespace**: `preset-*` IDs are owned by the registry.
- **Duplicate ID mapping**: `duplicate_preset(dir, preset_id)` strips the `preset-` prefix (`preset-nord` → base `nord`), computes `unique_id(dir, base)` (`nord`, `nord-2`, …), updates `theme.id` and `theme.name` (e.g., `"Nord (Copy)"` or keeping `"Nord"` with unique ID — consistent with `duplicate_builtin`), and writes `<dir>/<final_id>.slate-theme.toml` atomically.
- **Import collision protection**: If a user imports a file whose `id` is a built-in preset ID (e.g., `preset-nord`), `import` treats it as already taken and suffixes it (`preset-nord-2`) so user files never collide with built-in presets.

### 3. Startup Restore & Persistence Contract (`theme-state.toml`)

Wire format in `<config>/theme-state.toml` is unchanged:
```toml
theme_id = "preset-nord"
variant = "dark"
```

Resolution order in `restore_selected_theme_in(dir, id)`:
1. If `id == "builtin-light"` or `id == "builtin-dark"` → `None` (use built-in).
2. If `builtin_preset_by_id(id)` returns `Some(preset)` → `Some(preset)`.
3. Otherwise scan `dir` (`rescan(dir)`) and return the first user theme matching `id` (or `None` → fallback to built-in).

### 4. Bundled Font Registration Contract (`src/bundled_fonts.rs`)

- Font assets stored in `assets/fonts/`:
  - `Inter` (Regular, Bold, Italic)
  - `JetBrains Mono` (Regular, Bold, Italic)
  - `IBM Plex Sans` (Regular, Bold, Italic)
  - `IBM Plex Mono` (Regular, Bold, Italic)
  - `Source Serif 4` (Regular, Bold, Italic)
  - `Fira Code` (Regular, Bold)
- `register_bundled_fonts(cx: &App)` converts each static `&'static [u8]` slice into `Cow::Borrowed` and passes the `Vec<Cow<'static, [u8]>>` to `cx.text_system().add_fonts(...)`.
- Called once during app startup in `src/main.rs` (before window creation) and in the headless test bootstrap (`src/app/headless_tests.rs`).
- Failure handling: log a warning if `add_fonts` returns an error; never panic (rendering degrades gracefully to OS fonts).

### 5. UI Selection & Hover Preview Contract

- `select_theme(id: Option<String>, cx)`:
  - `None` → clears active theme slot (reverts to `Built-in`).
  - `Some(id)` where `builtin_preset_by_id(&id)` is `Some(preset)` → sets active theme slot to `Some(preset)`.
  - `Some(id)` otherwise → looks up user theme in `<config>/themes/` as before.
  - Repaints chrome, preview, editor, syntax, and typography, then persists `theme-state.toml` best-effort.
- `preview_theme(id: Option<String>, cx)`:
  - Resolves `None` (Built-in), `preset-*` (from `builtin_preset_by_id`), or user theme (from `menu.themes`), swaps active theme slot, repaints without writing `theme-state.toml`.

---

## Key Trade-offs

### Trade-off 1: Embedded Read-Only Assets (`include_str!`) vs Seeding Files into `<config>/themes/`
- **Chosen**: Embedded read-only `.slate-theme.toml` assets in binary (`include_str!`), with explicit `Duplicate` to create an editable user copy.
- **Rejected**: Seeding files into `<config>/themes/` on first launch.
- **Why**: Seeding makes upgrades brittle (cannot fix contrast/palette bugs without clobbering user edits), complicates restoring deleted presets, and clutters the user's custom theme directory.

### Trade-off 2: Bundling SIL OFL 1.1 Developer Fonts vs System-Only Font Stacks
- **Chosen**: Bundle curated SIL OFL 1.1 weights in `assets/fonts/` and register via `text_system().add_fonts(...)`.
- **Rejected**: System-only font fallback chains.
- **Why**: Most Linux/Windows/macOS machines do not pre-install `Inter`, `JetBrains Mono`, `IBM Plex`, `Source Serif 4`, or `Fira Code`. Bundling guarantees every user experiences the intended developer typography identically across platforms, while still relying on OS fallback for CJK and emoji to avoid massive CJK font binary bloat.

### Trade-off 3: Reserved `preset-*` ID Namespace vs Short IDs (`nord`, `gruvbox`)
- **Chosen**: Reserved `preset-nord`, `preset-catppuccin`, `preset-gruvbox`, `preset-solarized`.
- **Rejected**: Short IDs that either shadow or get shadowed by user files.
- **Why**: Existing users may already have `<config>/themes/nord.slate-theme.toml`. Reserved `preset-*` IDs guarantee zero collisions and make built-in vs user provenance unambiguous in `theme-state.toml` and UI code.

### Trade-off 4: Implementing `schema = 2` `[typography]` Now vs Waiting for Full `theme-customization`
- **Chosen**: Implement `schema = 2` with `[typography]` now (keeping `schema = 1` 100% intact) using the exact field contract from `docs/features/theme-customization/SPEC.md`.
- **Rejected**: Hardcoding preset fonts outside the TOML schema.
- **Why**: Keeps presets 100% declarative TOML (so `Duplicate` and `Export` preserve typography automatically) and lets the future `theme-customization` feature extend `schema = 2` with `[meta]` and `[source]` without any breaking change.

---

## Production Readiness

- **Licensing & Legal**: All 6 bundled font families are licensed under SIL Open Font License 1.1 (permissive for commercial and open-source binary bundling). `THIRD-PARTY-NOTICES.md` must include each font's copyright notice and OFL 1.1 text before release.
- **Security**: Embedded presets and fonts are compiled into the binary; zero network calls are introduced. `duplicate_preset` and `export_preset` reuse `is_safe_id` and atomic file writes (write temp sibling + rename) so partial files are never left on disk.
- **Performance**: Preset TOML parsing runs once lazily via `OnceLock`; bundled fonts register once at startup; switching or hover-previewing presets performs only in-memory clones and a standard GPUI repaint (zero disk I/O during hover preview).
- **Backward Compatibility & Rollback**: `theme-state.toml` format is unchanged. If a user downgrades to an older `slate-md` build while `theme_id = "preset-nord"` is saved, the older build's `restore_selected_theme` returns `None` and falls back cleanly to `Built-in` without crashing.

---

## Verification & Test Strategy

| Requirement | Verification Method | Target Location |
|---|---|---|
| `REQ-001` | Unit test parsing all 4 embedded TOML assets, verifying IDs, names, order, and unchanged `builtin_light`/`builtin_dark`. | `src/theme_presets.rs` |
| `REQ-002` | Unit test asserting every `preview` (12), `chrome` (13), and `editor` (8) field is `Some` for all 4 presets × 2 variants, semantic syntax keys are populated, and `contrast_warnings` is empty (0 warnings). | `src/theme_presets.rs` |
| `REQ-003` | Headless GPUI test verifying `register_bundled_fonts` succeeds and `family_is_installed` returns `true` for all 6 bundled font families; manual/CI check of `THIRD-PARTY-NOTICES.md`. | `src/bundled_fonts.rs`, `src/app/headless_tests.rs` |
| `REQ-004` | Unit tests for `schema = 1` unchanged behavior, `schema = 2` `[typography]` parsing, range validation (`body_size_px`, `line_height`), empty font rejection, round-trip serialization, and missing-font fallback. | `src/theme.rs` |
| `REQ-005` | Unit tests for `builtin_preset_by_id`, coexistence with user `nord.slate-theme.toml`, and `import` collision suffixing on `preset-*` IDs. | `src/theme_presets.rs`, `src/theme_manage.rs` |
| `REQ-006` | Unit + headless tests for persisting `preset-*` to `theme-state.toml`, startup restore of presets vs user themes vs fresh install (`Built-in Light`). | `src/theme_manage.rs`, `src/app/headless_tests.rs` |
| `REQ-007` | Unit + headless tests for `duplicate_preset` (ID prefix stripping + collision suffix), `export_preset` (without prior duplicate), and delete protection. | `src/theme_manage.rs`, `src/app/headless_tests.rs` |
| `REQ-008` | Headless GPUI structural UI tests for `Themes` picker sections (`Built-in` / `Presets` / `User Themes`), hover preview & cancel restore (no `theme-state.toml` write), `⚙ Settings` panel preset rows, and live theme/typography switch. | `src/app/headless_tests.rs` |
| `REQ-009` | Full offline CI run: `cargo check && cargo test` with zero warnings and zero failures. | `.github/workflows/ci.yml` |

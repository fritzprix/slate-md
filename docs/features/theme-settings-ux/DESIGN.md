# Theme & Settings UX Redesign — Design Document

## Architecture & Components

This feature refactors the presentation and state orchestration of `slate-md`'s existing theme and settings UI without changing the underlying theme schema (`src/theme.rs`), storage (`src/theme_manage.rs`, `src/theme_state.rs`), or rendering pipelines.

```mermaid
flowchart LR
    TopBar["Top Mode Bar (chrome.rs)"] -->|Quick Switch| ThemesPop["Themes Popover (theme_menu.rs)"]
    TopBar -->|Light/Dark| Variant["Variant Segment (chrome.rs)"]
    TopBar -->|Open Hub| RightSlot["Right-Side Panel Slot (app.rs)"]
    ThemesPop -->|Manage & Customize...| RightSlot
    RightSlot -->|Settings Mode| Settings["Settings Panel (settings_panel.rs)"]
    RightSlot -->|Customizer Mode| Customizer["Theme Customizer (theme_customizer.rs)"]
    Settings -->|"+ New Theme / Edit / Duplicate & Edit"| Customizer
    Customizer -->|"← Settings / Save / Cancel"| Settings
    Customizer --> Popovers["Guided Pickers (Font / Color / Syntax)"]
```

### Component-to-Requirement Mapping

| Component / Module | Responsibility | Maps to |
|---|---|---|
| `src/app/chrome.rs` | Keeps `[PDF ▾] [Themes ▾] [Light | Dark] [⚙]` in the right slot; routes `⚙` through the unified right-panel state. | `REQ-001`, `REQ-004` |
| `src/app/theme_menu.rs` | Simplifies the `Themes` overlay to read-only theme list (`Built-in` / `Presets` / `User Themes`) with hover preview + single `Manage & Customize Themes…` footer action. | `REQ-001` |
| `src/app/settings_panel.rs` | Hosts structured `Reading`, `Themes` (with `+ New Theme` and per-row actions), and collapsible `Theme Files & Import` (including GitHub install form and status/invalid-file feedback). Removes duplicate `Light / Dark`. | `REQ-002`, `REQ-003`, `REQ-004` |
| `src/app.rs` (`RightPanelState` / `on_cancel_menu`) | Enforces the mutually exclusive right-side slot (`None` / `Settings` / `Customizer`) and layered `Escape` handling. | `REQ-004`, `REQ-006` |
| `src/app/theme_customizer.rs` | Accordion sections (`Typography`, `Preview Colors`, `Chrome Colors`, `Editor Colors`, `Syntax Colors`, `Details`), card/divider framing, descriptions, item counts, per-field `Reset`, and `← Settings` navigation. | `REQ-004`, `REQ-005`, `REQ-006` |
| `src/app/theme_customizer.rs` (or submodule `customizer_pickers.rs`) | Guided input controls: Font Picker (`Default` / `Bundled` / `System` + cache), Numeric Steppers (`body_size_px`, `line_height`), Color Picker Popover (palette + HSL/RGB + `#rrggbb` sync), and `SYNTAX_NAMES` Picker. | `REQ-007`, `REQ-008`, `REQ-009`, `REQ-010` |
| `src/theme.rs` & `src/bundled_fonts.rs` | Exposes `SYNTAX_NAMES`, `BODY_SIZE_PX_RANGE`, `LINE_HEIGHT_RANGE`, `DEFAULT_BODY_SIZE_PX`, `DEFAULT_LINE_HEIGHT`, and `bundled_font_families()` as the single source of truth for picker options and bounds. | `REQ-007`, `REQ-008`, `REQ-010`, `REQ-011` |
| `src/app/headless_tests.rs`, `docs/features/theme-customization/GUIDE.md`, `README.md` | Regression test coverage and user documentation alignment. | `REQ-011` |

---

## Data / Interface Contracts

### 1. Right-Side Panel State Contract

Replace independent `settings_open: bool` + `theme_customizer: Option<CustomizerState>` overlap with a coordinated transition contract:

- **Invariant**: At most one right-side panel renders at any time (`Settings` **or** `Customizer`, never both).
- **Transitions**:
  - `open_settings()` when `Customizer` is closed → opens `Settings` and rescans `themes_dir()`.
  - `open_customizer(...)` → closes `Themes` popover (restoring any hover preview first), closes `Settings` (recording `return_to_settings: bool`), and opens `Customizer`.
  - `Themes` popover → `Manage & Customize Themes…` → `close_theme_menu(cx)` (restores hover preview) → `open_settings(cx)`.
  - `Customizer` → `← Settings` → if clean, closes `Customizer` and opens `Settings`; if dirty, surfaces an inline confirmation or behaves identically to `Cancel` only on explicit user click so unsaved edits are never silently discarded.

### 2. Customizer Section & Popover State Contract

Inside `CustomizerState`:

- `expanded_sections: BTreeSet<CustomizerSection>`
  - Default on open: `{ Typography, Preview }`.
  - Collapsed on open: `Chrome`, `Editor`, `Syntax`, `Details`.
- `active_popover: Option<ActivePicker>`
  - `ActivePicker::Font { field_id: String, query: Entity<InputState> }`
  - `ActivePicker::Color { field_id: String }`
  - `ActivePicker::SyntaxKey { query: Entity<InputState> }`
  - Only one picker popover may be open at a time; opening a new picker closes the previous one.
- **Layered `Escape` (`on_cancel_menu`)**:
  1. If `theme_customizer` has `active_popover.is_some()` → clear `active_popover` and return.
  2. Else if `theme_customizer.is_some()` → **no-op** (do not close customizer on Escape).
  3. Else follow existing menu/settings dismissal order (dropdowns/context menus → `Settings` panel).

### 3. Font Discovery & Caching Contract

- `SlateApp` caches `cached_system_fonts: Option<Vec<String>>` (sorted, deduplicated, excluding the 6 bundled names so they are not duplicated across groups).
- Loaded lazily on first font-picker open via `cx.text_system().all_font_names()`.
- Refreshed when `Rescan` runs in `Settings` (sets `cached_system_fonts = None`).
- **Error / Empty Degradation**: If `all_font_names()` returns empty (e.g., headless test platform or fontconfig issue), the `System` group displays a quiet empty hint while `Default`, `Bundled` (from `bundled_fonts::bundled_font_families()`), and direct typing remain fully functional.

### 4. Numeric Stepper & Validation Contract

| Field | Range | Step | Default | Out-of-Range Behavior |
|---|---|---|---|---|
| `body_size_px` | `11.0..=28.0` (`BODY_SIZE_PX_RANGE`) | `1.0` | `16.0` | Stepper clamps to range; typed invalid/out-of-range value displays inline error immediately, keeps last valid preview, blocks `Save`. |
| `line_height` | `1.1..=2.2` (`LINE_HEIGHT_RANGE`) | `0.05` | `1.85` | Stepper clamps to range (rounded to 2 decimal places); typed invalid/out-of-range value displays inline error immediately, keeps last valid preview, blocks `Save`. |

### 5. Color Picker & Reset Contract

- **Two-way sync**:
  - Picker change (swatch click or HSL/RGB adjustment) → formats `#rrggbb` → updates draft → live-previews → updates field's `InputState`.
  - Text `InputState` change → `normalize_color(raw)` → if valid, updates draft, swatch, picker state, and live preview; if invalid, shows inline error on commit/blur and preserves the last valid preview color.
- **Per-field `Reset`**:
  - Shown when the active draft has an explicit override for that key (`is_field_overridden(draft, edit_variant, field_id)`).
  - Clicking `Reset` sets the override to `None`, resyncs the input to the resolved built-in/default display value, marks `dirty = true`, and live-previews.

### 6. Syntax Key Picker Contract

- Reads `pub(crate) const SYNTAX_NAMES` (promoted from private in `src/theme.rs`).
- Filters by substring match against the user's query; marks keys already present in the current variant so duplicates are obvious.
- Choosing a key populates the syntax-add key field (and focuses/keeps the color input ready).

---

## Key Trade-offs (ADR Summary)

### Trade-off 1: Accordion Sections vs. Top Tabs in Theme Customizer
- **Chosen**: Collapsible accordion sections with `Typography` and `Preview Colors` open by default.
- **Rejected**: Top tabs (`Typography` | `Colors` | `Details`).
- **Rationale**: Users frequently tweak a font and a preview color together; accordion sections keep both visible simultaneously while collapsing the 60+ advanced Chrome/Editor/Syntax keys out of the way.

### Trade-off 2: Keep `Themes` Button in Top Bar (Simplified) vs. Removing It
- **Chosen**: Keep `[Themes ▾]` in the top bar strictly for quick theme selection and hover preview, moving management to `Settings`.
- **Rejected**: Removing `[Themes]` from the top bar and forcing all theme switching through `Settings`.
- **Rationale**: Switching themes while reading/writing is a frequent action that benefits from 1-click access and hover preview without opening a 300px side panel that reflows the document.

### Trade-off 3: Single Right-Side Panel Slot vs. Dual Side-by-Side Panels
- **Chosen**: Mutually exclusive single right-side slot (`Settings` ↔ `Customizer`).
- **Rejected**: Allowing `Settings` (300px) and `Customizer` (360px) to open side by side (660px total).
- **Rationale**: On standard laptop screens, 660px of right-side chrome would crush Split Edit panes and defeat live-preview usability.

### Trade-off 4: OS System Fonts + Guidance vs. In-App Font File Import
- **Chosen**: Discover bundled + OS-installed fonts with inline installation guidance.
- **Rejected**: Managing custom `.ttf`/`.otf` copies inside `slate-md`'s config directory.
- **Rationale**: Keeps the theme schema (`schema = 2`) and cross-platform distribution simple, avoids font licensing/binary-bloat issues in theme sharing, and matches how desktop editors handle custom typefaces.

---

## Production Readiness

- **Security**: No new filesystem or network surfaces. `Install from GitHub…` and `Update` move into `Settings` (`Theme Files & Import`) while preserving the existing explicit-click-only network policy and atomic file write (`theme_manage::write_theme_atomic`).
- **Recovery & Conflict Handling**: External file edits while `Theme Customizer` is open continue to use `ExternalChange` (`Reload from Disk` / `Keep My Edits`) unchanged. Invalid TOML files continue to surface in the `Theme Files & Import` feedback area without crashing or altering the active theme.
- **Observability**: Font enumeration failures degrade silently to `Bundled` + direct entry with a non-blocking status hint; file I/O and validation errors continue to surface via inline messages and toasts.
- **Deployment & Migration**: Zero data migration required. Existing `theme-state.toml`, `ui-state.toml`, and `*.slate-theme.toml` files work as-is.

---

## Verification & Test Strategy

| Requirement | Verification Method |
|---|---|
| `REQ-001` | Headless UI test: `Themes` popover contains theme sections + `Manage & Customize Themes…` and does not render management buttons; clicking footer closes popover (restoring hover preview) and opens `Settings`. |
| `REQ-002` | Headless UI test: `Settings` panel renders `Reading` and `Themes` sections with structural headers and does not render `Light / Dark` rows. |
| `REQ-003` | Headless UI test: `+ New Theme`, `Duplicate & Edit`, `Edit`, `Export…`, `Delete`, `Update`, and `Theme Files & Import` actions (`Import…`, `Install from GitHub…`, `Rescan`, etc.) operate from `Settings`. |
| `REQ-004` | Headless UI test: opening `Customizer` hides `Settings` (mutually exclusive slot); `← Settings` returns cleanly. |
| `REQ-005` | Headless UI test: default expanded state (`Typography`, `Preview Colors`) vs. collapsed (`Chrome`, `Editor`, `Syntax`, `Details`); toggling headers expands/collapses sections while preserving edits. |
| `REQ-006` | Unit + Headless UI test: `Reset` clears individual overrides and restores defaults; `Escape` closes inner picker first, leaves `Customizer` open when no picker is active, and closes `Settings` when `Settings` is open. |
| `REQ-007` | Unit test for font list grouping/dedup/filtering + graceful empty-system-font fallback; Headless UI test for selecting `Bundled` / `Default` and verifying inline OS-install hint. |
| `REQ-008` | Unit test for stepper clamping (`11..=28`, `1.1..=2.2`) and out-of-range error reporting; Headless UI test for stepper buttons and Save blocking on invalid input. |
| `REQ-009` | Unit test for HSL/RGB ↔ `#rrggbb` conversion and invalid hex handling; Headless UI test for swatch click opening picker, updating input + live preview. |
| `REQ-010` | Unit test for `SYNTAX_NAMES` filtering; Headless UI test for picking a syntax key and adding an override. |
| `REQ-011` | Full `cargo test` suite (existing schema v1/v2, persistence, and updated headless tests) + manual Light/Dark and 4-preset visual smoke test. |

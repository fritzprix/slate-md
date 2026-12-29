# Theme & Settings UX Redesign — Specification (SSOT)

## Problem & Goal

### Problem

Three UX issues currently hinder theme selection and customization in `slate-md`:

1. **Ambiguous section hierarchy in Settings and Theme Customizer**: Both `Settings` (`src/app/settings_panel.rs`) and `Theme Customizer` (`src/app/theme_customizer.rs`) present long, flat lists separated only by muted text labels. Users cannot easily tell which structural group a control belongs to or which UI/document surface it affects.
2. **Uncertain, unguided inputs in Theme Customizer**: Typography fields (`body_font`, `heading_font`, `mono_font`, `body_size_px`, `line_height`), color fields (`#rrggbb`), and syntax-key additions are exposed as bare text inputs with no hints, valid-range guidance, available-font discovery, or explanation of how to add custom fonts.
3. **Mixed and duplicated entry points between the top bar and Settings**: The top mode bar (`[PDF ▾] [Themes] [Light | Dark] [⚙]`) duplicates `Themes` and `Light | Dark` inside the `Settings` panel, while the `Themes` popover mixes high-frequency theme switching with low-frequency management actions (`Import…`, `Install from GitHub…`, `Duplicate built-in`, `Open Themes Folder`, `Open in External Editor`, `Rescan`).

### Value & Goal

Establish a clear two-tier information architecture:

- **Main View (Top Bar)**: Fast, low-friction switching for frequent tasks (switching themes with hover preview, toggling Light/Dark).
- **Settings View (`⚙`) & Theme Customizer**: Structured, self-explanatory hub for theme management and visual customization, where every editable field guides the user toward valid values without requiring external documentation (`GUIDE.md`).

---

## Requirements

### REQ-001 — Simplified Top-Bar Themes Popover

The top mode bar retains `[PDF ▾] [Themes ▾] [Light | Dark] [⚙]`, and the `Themes` popover is focused exclusively on quick theme switching.

**Acceptance Criteria:**
- Opening `Themes` shows the three theme sections (`Built-in`, `Presets`, `User Themes`) with one-click selection and live hover preview (preserving existing hover-preview restore semantics).
- Row-level management buttons (`Edit`, `Duplicate`, `Duplicate & Edit`, `Export…`, `Delete`, `Update`) and bottom management rows (`Import…`, `Install from GitHub…`, `Duplicate built-in Light/Dark`, `Open Themes Folder`, `Open in External Editor`, `Rescan`) are removed from the `Themes` popover.
- A single footer entry, `Manage & Customize Themes…`, appears at the bottom of the `Themes` popover; clicking it closes the popover and opens the `Settings` panel.

### REQ-002 — Deduplicated Settings Panel & Clear Section Hierarchy

The right-side `Settings` panel (`⚙`) removes controls duplicated in the top bar and visually separates its remaining sections.

**Acceptance Criteria:**
- The `Light / Dark` section is removed from the `Settings` panel (Light/Dark switching lives in the top bar's `Light | Dark` segment; variant editing stays inside the Theme Customizer).
- The `Settings` panel clearly separates `Reading` (reading-width presets) and `Themes` using visual dividers/card framing, distinct section headers, and brief descriptive captions.
- Active selections (`Reading width` and active `Theme`) remain clearly indicated with the accent marker.

### REQ-003 — Centralized Theme Management & New Theme Flow in Settings

All theme creation, management, and file/import operations live inside the `Settings` panel.

**Acceptance Criteria:**
- The `Themes` section in `Settings` provides a primary `+ New Theme` action that duplicates the active theme (or built-in when no user/preset theme is active) and opens the new copy directly in the `Theme Customizer`.
- Theme rows in `Settings` expose context-appropriate actions: `Duplicate & Edit` for `Built-in` and `Presets`; `Edit`, `Export…`, `Delete` (plus `Update` when GitHub `[source]` is present) for `User Themes`.
- A collapsible `Theme Files & Import` subsection at the bottom of `Settings` hosts `Import…`, `Install from GitHub…` (including its inline install form), `Open Themes Folder`, `Open in External Editor`, and `Rescan`, plus the inline status/invalid-file feedback area.

### REQ-004 — Mutually Exclusive Right-Side Panel Slot

`Settings` and `Theme Customizer` share a single right-side panel slot so the document column is never squeezed by two simultaneous sidebars.

**Acceptance Criteria:**
- Opening `Theme Customizer` from `Settings` (`Customize…`, `+ New Theme`, `Edit`, `Duplicate & Edit`) replaces `Settings` in the right-side slot (panel width ≤ 360px).
- Opening `Settings` while `Theme Customizer` is closed shows `Settings`; toggling `⚙` while `Theme Customizer` is open closes the right-side panel only via explicit customizer exit or switches back cleanly without losing unsaved edits silently.
- `Theme Customizer` provides a `← Settings` header navigation control that returns to `Settings` (prompting/guarding or canceling cleanly when dirty, consistent with `Cancel`).

### REQ-005 — Collapsible, Clearly Separated Customizer Sections

`Theme Customizer` organizes its editable fields into visually distinct, collapsible accordion sections with clear scope explanations.

**Acceptance Criteria:**
- Sections are framed with visible borders/dividers and distinct headers containing: chevron toggle, section title, short description of the affected area (e.g., rendered document vs. app chrome vs. source editor), and item/override count badge.
- On initial open, `Typography` and `Preview Colors` are expanded by default; `Chrome Colors`, `Editor Colors`, `Syntax Colors`, and `Details` are collapsed by default.
- Clicking any section header toggles its expanded/collapsed state without losing field values or dirty state.

### REQ-006 — Per-Field Reset to Default & Layered Escape Behavior

Users can safely revert individual overrides and dismiss overlays predictably without accidentally discarding unsaved theme edits.

**Acceptance Criteria:**
- Every editable typography, color, and syntax field in `Theme Customizer` that has a user override displays a `Reset` action that clears the override back to its resolved default/built-in value and updates the live preview immediately.
- Pressing `Escape` follows strict innermost-first layering:
  1. If a customizer popover (font picker, color picker, or syntax-key picker) is open, `Escape` closes only that popover.
  2. If no inner popover is open and `Settings` is open, `Escape` closes `Settings`.
  3. If `Theme Customizer` is open with no inner popover, `Escape` does **not** close the customizer (preventing accidental loss of edits); users exit explicitly via `Save` or `Cancel`.

### REQ-007 — Guided Font Picker with Discovery & Install Guidance

Typography font fields (`body_font`, `heading_font`, `mono_font`) replace bare text boxes with a searchable font picker and clear guidance on adding fonts.

**Acceptance Criteria:**
- Clicking a font field opens a searchable font picker grouped into:
  - `Default` (clears override to use the built-in/theme fallback),
  - `Bundled` (the 6 embedded SIL OFL families from `src/bundled_fonts.rs`),
  - `System` (OS-installed font families discovered from the text system).
- Users can filter the list by typing and can also enter a custom font family name directly.
- A brief inline hint in the Typography section (or picker footer) explains that system-installed fonts are automatically detected and that installing a font on the OS makes it available here.
- If OS font enumeration fails or returns empty, the picker degrades gracefully to `Default` + `Bundled` + direct text entry without crashing.
- Selecting or typing a font previews live; an uninstalled family triggers only a non-blocking warning (existing contract).

### REQ-008 — Guided Typography Numeric Controls

`body_size_px` and `line_height` provide bounded steppers, visible range/default hints, and immediate inline validation.

**Acceptance Criteria:**
- `body_size_px` displays `-` / `+` stepper buttons (step `1.0 px`, clamped to `11.0..=28.0`) and a visible range/default hint (`11–28 px, default 16`).
- `line_height` displays `-` / `+` stepper buttons (step `0.05`, clamped to `1.1..=2.2`) and a visible range/default hint (`1.1–2.2, default 1.85`).
- Direct numeric typing remains supported; values outside the valid range or non-numeric strings show an immediate inline validation message and block `Save`, while keeping the live preview intact on the last valid value.

### REQ-009 — Interactive Color Picker Popover & Hex Sync

Color fields replace static 12×12 swatches with an interactive color picker popover synchronized with `#rrggbb` input.

**Acceptance Criteria:**
- Clicking a color swatch opens an inline/popover color picker containing curated quick swatches (including current theme/variant palette tones) and color adjustment controls (e.g., HSL/RGB sliders or hue/lightness grid).
- Adjusting the picker updates the `#rrggbb` input and live-previews the theme immediately without writing to disk.
- Typing a valid `#rrggbb` (or 6-digit hex) updates the swatch and picker state; typing an invalid hex retains the last valid preview color and displays an inline validation error.

### REQ-010 — Guided Syntax Key Picker

Adding a syntax highlight color override guides the user through valid schema keys instead of an unvalidated blank text box.

**Acceptance Criteria:**
- The `Syntax Colors` add control offers a filterable picker populated with the valid `SYNTAX_NAMES` defined in `src/theme.rs` (excluding keys already present, or marking existing keys clearly).
- Selecting a key and color adds the override, updates the live preview, and reveals the new row in `Syntax Colors`.
- Custom dotted sub-keys whose prefix is a valid `SYNTAX_NAMES` entry remain supported via typing.

### REQ-011 — Backward Compatibility & Documentation Alignment

All existing theme files, persisted UI states, headless tests, and user-facing documentation remain consistent with the new UX.

**Acceptance Criteria:**
- Existing `schema = 1` and `schema = 2` `.slate-theme.toml` files, `theme-state.toml`, and `ui-state.toml` load and save with zero breaking changes.
- Headless UI tests in `src/app/headless_tests.rs` are updated to cover the relocated management actions, simplified `Themes` popover, deduplicated `Settings` panel, and new `Customizer` controls.
- `docs/features/theme-customization/GUIDE.md` and root `README.md` reflect the updated navigation and controls.

---

## Non-goals

- **No TOML schema changes**: `schema = 1` and `schema = 2` formats in `src/theme.rs` are not altered.
- **No in-app font file import/bundling**: Users do not upload or manage `.ttf`/`.otf` files inside `slate-md`; the app uses the 6 bundled fonts plus OS-installed system fonts, with clear UI guidance.
- **No modal Settings window**: `Settings` and `Theme Customizer` remain in-flow right-side panels so the document remains visible for live preview.
- **No new theme presets or color-engine changes**: The 4 built-in presets and rendering palettes stay as-is.

---

## Constraints & Edge Cases

- **Compatibility**: Must preserve `theme-state.toml`, `ui-state.toml`, and `*.slate-theme.toml` (`schema = 1/2`) read/write behavior, including `schema = 1` → `2` auto-upgrade on v2 edits and external-change conflict handling (`Reload from Disk` / `Keep My Edits`).
- **Performance**: OS system font enumeration must be cached per session (refreshable on `Rescan` or explicit reload) so opening `Theme Customizer` does not stall UI frames.
- **Security**: Network access remains strictly user-initiated (`Install from GitHub…` / `Update` inside `Settings`).
- **Edge cases**:
  - Deleting the currently active user theme from `Settings` falls back to `Built-in` and updates `theme-state.toml`.
  - Clicking `Manage & Customize Themes…` while a hover preview is active in `Themes` restores the committed theme before opening `Settings`.
  - Headless test platform uses a noop text system (`all_font_names()` may be empty); font picker must still render `Default` + `Bundled` 6 families cleanly.
  - Narrow windows: right-side panel stays fixed (`300px` for `Settings`, `360px` for `Customizer`) with vertical scrolling (`overflow_y_scroll`) so all sections remain reachable.

---

## Decision Log

| Date | Decision | Rationale |
|---|---|---|
| 2026-12-27 | Keep `[PDF ▾] [Themes ▾] [Light | Dark] [⚙]` in top bar; make `Themes` popover quick-switch only + `Manage & Customize Themes…` link | Preserves 1-click access to frequent switching while eliminating management clutter from the main view. |
| 2026-12-27 | Remove `Light / Dark` from `Settings`; consolidate theme management and `+ New Theme` into `Settings` | Eliminates duplication with the top bar and gives advanced theme operations one predictable home. |
| 2026-12-27 | Use a single mutually exclusive right-side panel slot (`Settings` ↔ `Customizer`) with `← Settings` navigation | Keeps the document viewport unobstructed while preserving live preview beside the document. |
| 2026-12-27 | Structure `Theme Customizer` with collapsible accordion sections (default open: `Typography`, `Preview Colors`) and per-field `Reset` | Reduces visual overwhelm across 70+ fields while keeping the most common edits immediately accessible. |
| 2026-12-27 | Provide searchable font picker (`Default`/`Bundled`/`System` + OS install hint), bounded numeric steppers (`11–28 px`, `1.1–2.2`), interactive color picker popover, and `SYNTAX_NAMES` picker | Directly resolves user uncertainty about valid values, available fonts, and syntax keys without changing the TOML schema. |
| 2026-12-27 | Layered `Escape` closes inner popovers → `Settings`, never directly closing `Customizer` | Prevents accidental loss of unsaved theme edits while keeping keyboard dismissal intuitive. |

---

## Open Questions

*(None — all product and UX decisions are resolved.)*

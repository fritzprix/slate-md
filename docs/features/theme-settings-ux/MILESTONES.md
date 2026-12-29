# Theme & Settings UX Redesign — Milestones

## M1 — Top Bar & Settings Hierarchy

- **Goal**: Separate quick theme switching from theme management, eliminate `Light / Dark` duplication in `Settings`, establish clear visual section separation in `Settings`, and enforce the mutually exclusive right-side panel slot.
- **Scope**: `REQ-001`, `REQ-002`, `REQ-003`, `REQ-004` (slot exclusivity)
- **Depends on**: None
- **Exit Criteria (DoD)**:
  - `Themes` popover displays only `Built-in` / `Presets` / `User Themes` selection rows (with hover preview) and a single `Manage & Customize Themes…` footer link that closes the popover (restoring any hover preview) and opens `Settings`.
  - `Settings` panel removes `Light / Dark` rows and presents visually separated `Reading`, `Themes` (with `+ New Theme` and per-row `Edit` / `Duplicate & Edit` / `Export…` / `Delete` / `Update`), and collapsible `Theme Files & Import` (`Import…`, `Install from GitHub…`, `Open Themes Folder`, `Open in External Editor`, `Rescan`, feedback/invalid files).
  - Opening `Theme Customizer` replaces `Settings` in the right-side slot (never side by side).
  - `cargo check && cargo test` passes with updated unit and headless UI tests covering `REQ-001`–`REQ-004`.
- **Deferred Decisions / Risks**:
  - Moving `Install from GitHub…` inline form into `Settings` requires verifying scroll behavior inside the 300px panel when multiple discovered themes are listed.

---

## M2 — Customizer Structure, Reset & Safe Navigation

- **Goal**: Replace the flat `Theme Customizer` list with clearly framed collapsible accordion sections, per-field `Reset`, `← Settings` navigation, and layered `Escape` handling.
- **Scope**: `REQ-004` (`← Settings` navigation), `REQ-005`, `REQ-006`
- **Depends on**: `M1`
- **Exit Criteria (DoD)**:
  - `Theme Customizer` renders framed collapsible sections with chevron, title, affected-area description, and item/override count badge.
  - Default open sections on launch are `Typography` and `Preview Colors`; `Chrome Colors`, `Editor Colors`, `Syntax Colors`, and `Details` start collapsed.
  - Overridden typography, color, and syntax fields display a working `Reset` control that clears the override and live-previews immediately.
  - `← Settings` navigates back to `Settings` safely; `Escape` closes inner popovers first, closes `Settings` when open, and never silently discards an open `Customizer`.
  - `cargo check && cargo test` passes with unit and headless UI tests verifying `REQ-005` and `REQ-006`.
- **Deferred Decisions / Risks**:
  - Dirty-state handling on `← Settings` (inline confirmation banner vs. explicit Save/Cancel prompt) should remain lightweight and consistent with the existing conflict banner style.

---

## M3 — Guided Input Controls

- **Goal**: Replace all unguided bare text inputs in `Theme Customizer` with intuitive, self-documenting pickers and bounded controls.
- **Scope**: `REQ-007`, `REQ-008`, `REQ-009`, `REQ-010`
- **Depends on**: `M2`
- **Exit Criteria (DoD)**:
  - Font fields (`body_font`, `heading_font`, `mono_font`) open a searchable picker grouped into `Default`, `Bundled` (6 embedded families), and cached `System` fonts, with direct typing fallback, graceful degradation when system font enumeration is empty, and an inline OS font installation hint.
  - `body_size_px` (`11–28 px`, step `1`, default `16`) and `line_height` (`1.1–2.2`, step `0.05`, default `1.85`) provide `-` / `+` steppers, visible range/default hints, and immediate inline validation on out-of-range typed input (blocking `Save` without breaking live preview).
  - Color swatches open an interactive color picker popover (palette + color adjustments) synchronized two-way with `#rrggbb` input and live preview.
  - `Syntax Colors` add flow provides a filterable picker backed by `SYNTAX_NAMES` (while still accepting valid dotted sub-keys).
  - `cargo check && cargo test` passes with unit and headless UI tests covering `REQ-007`–`REQ-010`.
- **Deferred Decisions / Risks**:
  - Popover positioning inside a vertically scrolled `Theme Customizer` panel in GPUI needs care so pickers are not clipped near the bottom edge (an inline expandable picker panel beneath the row is an acceptable fallback if floating positioning clips).

---

## M4: Production

- **Goal**: Finalize regression coverage, verify performance and visual polish across all built-in themes/presets, and align user documentation.
- **Scope**: `REQ-011` (and end-to-end verification of `REQ-001`–`REQ-010`)
- **Depends on**: `M3`
- **Exit Criteria (DoD)**:
  - Full `cargo check && cargo test` passes with zero warnings/regressions across all unit and headless UI tests.
  - Existing `schema = 1` and `schema = 2` theme files, `theme-state.toml`, and `ui-state.toml` round-trip cleanly with zero breaking changes.
  - Manual visual QA completed in both Light and Dark modes (plus built-in presets): section contrast, divider clarity, font/color/syntax pickers, and narrow-window scrolling verified.
  - `docs/features/theme-customization/GUIDE.md` and root `README.md` updated to accurately describe the new `Themes` popover, `Settings` hub, and guided `Theme Customizer`.
- **Deferred Decisions / Risks**:
  - Platform-specific font family naming differences (Linux fontconfig vs. macOS CoreText vs. Windows DirectWrite) should be smoke-checked on at least one desktop target to ensure system font deduplication works cleanly.

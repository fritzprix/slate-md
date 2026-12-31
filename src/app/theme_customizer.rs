//! Issue #148 (M2, REQ-003/REQ-004/REQ-010; design §2): the right-side
//! live Theme Customizer panel.
//!
//! The panel is a plain in-flow child of the body row (the settings
//! panel's pattern — no backdrop, no click catcher), so the document
//! stays visible and usable beside it while every edit previews live.
//! [`CustomizerState`] follows the design §2 contract: `original` is the
//! snapshot at open / last save (Cancel restores it), `draft` is the
//! live edited copy, and every mutation swaps the theme slot and
//! repaints without touching disk or `theme-state.toml`. Save validates
//! the draft, upgrades `schema = 1` → `2` when v2 fields are present,
//! writes atomically through [`theme_manage::write_theme_atomic`],
//! records the SHA-256 of the written bytes in `last_saved_hash`
//! (the #150 watcher's self-write suppression key), and commits the
//! active theme through the #91 `refresh_theme` contract (repaint +
//! `theme-state.toml`).
//!
//! [`ExternalChange`] is the design §3 conflict signal; the watcher
//! that populates it lands with #150, so the field stays `None` here.
//!
//! Entry points (REQ-004): the Themes picker gains `Edit` on user rows
//! and `Duplicate & Edit` on the built-in row, the Settings panel gains
//! a `Customize…` row, and opening the panel closes the mutually
//! exclusive menus (Themes, File, PDF, context menu).
//!
//! Issue #173 (M2, REQ-004/REQ-005/REQ-006): the panel is framed as
//! collapsible accordion sections, overridden typography/color/syntax
//! fields expose `Reset`, `← Settings` returns to the Settings slot
//! without silently discarding dirty edits, and Escape closes an inner
//! popover first while leaving an open customizer in place.
//!
//! Issue #174 (M3, REQ-007–REQ-010): font fields open a searchable
//! Default / Bundled / System picker, numeric typography fields gain
//! bounded steppers and inline range errors, color swatches open an
//! HSL picker kept in sync with `#rrggbb`, and syntax-key add offers a
//! filterable `SYNTAX_NAMES` list.

// Split into feature submodules (issue #219): move-only extraction — every
// line moved verbatim; the root re-exports the `pub(crate)` API so the
// `crate::app::theme_customizer::*` / `crate::app::*` paths keep working.
//
// `state`        — state types & pure state transitions
// `helpers`      — pure, GPUI-free helpers
// `handlers`     — `impl SlateApp` lifecycle/edit/persistence handlers
// `interaction`  — `impl SlateApp` in-panel interaction handlers
// `render`       — `impl SlateApp` panel & field-row views
// `picker_views` — `impl SlateApp` picker views
// `tests`        — unit tests (moved verbatim)

mod handlers;
mod helpers;
mod interaction;
mod picker_views;
mod render;
mod state;

#[cfg(test)]
mod tests;

pub(crate) use helpers::{open_path_with_default_app, sha256_hex};

#[cfg(test)]
pub(crate) use helpers::{clear_recorded_opens, recorded_opens};

pub(crate) use state::CustomizerState;
#[cfg(test)]
pub(crate) use state::{ActivePicker, ColorBlock, CustomizerSection};

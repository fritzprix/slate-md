//! Minimal serializable theme type: TOML schema, validation, built-ins,
//! resolution, and contrast warnings (issue #79; design doc
//! `designs/theme-plugin/design.md` v0.6, §3 schema, §3.3 resolution,
//! §4.1/§4.2 built-in dark values, decisions #9, #11–#14).
//!
//! Data only: no UI, no application to surfaces (#80/#81), no switcher or
//! persistence (#82), no import/export (#83). A theme is one
//! `<id>.slate-theme.toml` file with optional `[light]` / `[dark]` variant
//! tables; within a variant, all four surface blocks (`preview`, `chrome`,
//! `editor`, `syntax`) are optional, and within a block every key is
//! optional. Colors are `#rrggbb` strings. `schema = 2` (issue #144,
//! REQ-001) adds the optional `[meta]`, `[typography]`, and `[source]`
//! tables — sharing metadata, system-font typography overrides
//! ([`ResolvedTypography`]), and GitHub install provenance — while
//! `schema = 1` stays 100% backward-compatible and rejects them.
//!
//! Resolution (§3.3): for the active variant `v`, an absent `theme.v` uses
//! the built-in [`Theme`] for `v` in full; an absent block uses the
//! built-in block for `v`; an absent key inside a present block uses the
//! built-in value for `v` (decision #12). [`Theme::resolve`] returns the
//! fully populated [`Resolved`] blocks; contrast warnings (decision #9)
//! are computed on the resolved preview and are never errors.
//!
//! The module is intentionally free of gpui dependencies: pure logic over
//! strings and maps, unit-tested below. The only gpui/gpui-component types
//! appear in the `cfg(test)` fidelity guard that pins the built-in editor
//! and syntax values to the component defaults.
//!
//! Data-only API for issue #79: the application wires it up in #80–#82
//! (applying themes to surfaces, switcher and persistence), so most items
//! have no call site in the binary build yet — the unit tests below are
//! the current consumers, following the `view_mode.rs` / `doc.rs` pattern.

#![allow(dead_code)]

mod resolve;
#[cfg(test)]
mod tests;
mod types;
mod validate;

pub use resolve::{
    active_theme, active_theme_id, active_typography, active_user_theme, builtin_for,
    set_active_user_theme,
};
#[cfg(test)]
pub use resolve::{builtin_dark, builtin_light};
pub(crate) use types::SYNTAX_NAMES;
pub use types::{
    BODY_SIZE_PX_RANGE, Chrome, DEFAULT_BODY_SIZE_PX, DEFAULT_LINE_HEIGHT, Editor,
    LINE_HEIGHT_RANGE, Meta, Preview, Resolved, ResolvedTypography, SCHEMA_V2, SCHEMA_VERSION,
    Source, Syntax, Theme, Typography, ValidationWarning, Variant, VariantKind,
};
#[cfg(test)]
pub use validate::{SLATE_VERSION, compatibility_warnings};
pub use validate::{font_warnings, parse_hex_color, validate};

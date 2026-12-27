//! Editor + syntax color application (issue #81, part 2/3 of #68).
//!
//! The source editor (and the inline block editor) reads its colors from
//! the *global* gpui-component theme at paint time:
//! `highlight_theme.style.editor_background`, `editor_active_line` and
//! `editor_gutter_background` (gpui-component `src/input/input.rs:709`,
//! `:721`, `:722`), `Theme.foreground`, `Theme.selection` and `Theme.caret`
//! (`:707`, `:711`, `:712`), and the syntax table through the
//! `HighlightStyleResolver` — the app-side highlighter resolves highlight
//! *names* (`src/editor_highlight.rs`), the colors come from
//! `cx.theme().highlight_theme` (`src/input/input.rs:719`). No parser
//! change is needed. `Theme::change` reloads the mode's registered config
//! and replaces all of those surfaces (gpui-component `src/theme/mod.rs`
//! `edit`, `src/theme/schema.rs`), so the resolved `editor` and `syntax`
//! blocks of the active theme variant are re-applied on top after every
//! switch: [`apply_active_editor_theme`] runs at startup (after the Light
//! pin in `src/main.rs`) and after every later `Theme::change` — #82
//! drives the mode-bar segments through this contract.
//!
//! Line numbers are the one editor color that cannot ride the global
//! theme: their defaults (`Theme.muted_foreground` / `Theme.foreground`,
//! gpui-component `src/input/gutter_style.rs:76-81`) are shared with
//! other components, and issue #81 item 2 forbids repurposing
//! `muted_foreground`. [`gutter_style`] therefore builds the per-editor
//! `Editor::gutter_style` override from the resolved `line_number` /
//! `active_line_number` keys.
//!
//! Separation (design decision #13, §5): the `syntax` block changes the
//! *editor* only. The preview's fenced code keeps the syntect
//! `base16-ocean` pair selected by the variant
//! (`src/markdown_render/code.rs:144-152`) and reads none of the surfaces
//! this module writes.
//!
//! Issue #146: [`apply_active_editor_theme`] also carries the active
//! theme's resolved `[typography]` to the editor — the mono family
//! (probed; a missing one keeps the component default) and the mono
//! size (the explicit `body_size_px`; an omitted one keeps the
//! component default). The preview side reads the same resolution in
//! `crate::markdown_render`; both probe every family before naming it,
//! because gpui panics on a missing family.

use std::sync::Arc;

use gpui::{App, Hsla, px};
use gpui_component::Theme;
use gpui_component::highlighter::SyntaxColors;
use gpui_component::input::GutterStyle;

use crate::theme::{Resolved, VariantKind};

/// The variant the global theme mode selects — the single source the
/// gutter refresh and the apply functions read (the same mode #80/#82
/// read: `Theme::global(cx).mode`).
pub(crate) fn active_variant(cx: &App) -> VariantKind {
    if Theme::global(cx).mode.is_dark() {
        VariantKind::Dark
    } else {
        VariantKind::Light
    }
}

/// Applies the resolved `editor` and `syntax` colors of the active theme
/// variant to the global gpui-component theme. [`Theme::update`] ends with
/// `sync_base` + `refresh_windows` (gpui-component `src/theme/mod.rs`
/// `edit`), so every window repaints — issue #81 item 5's repaint
/// contract, the cached `PreviewView` included, without a separate
/// notify.
///
/// Call this after every [`Theme::change`]: the change reloads the mode's
/// registered config *over* the previous overrides, so the new variant's
/// block must be re-applied in a second `update` — the component's own
/// documented pattern (`Theme::update`: "edit colors in a second `update`
/// after switching mode rather than in the same closure").
///
/// The resolution reads [`crate::theme::active_theme`] — the seam #91
/// fills with the selected user theme (an empty slot serves the
/// built-in), so the editor and syntax colors follow the theme picker
/// without any further change in this module.
///
/// Issue #146: the same call carries the theme's `[typography]` to the
/// editor — the mono family (probed; a missing one keeps the component
/// default) and the mono size (the explicit `body_size_px`; an omitted
/// one keeps the component default). The editor renders both per frame
/// (gpui-component `src/input/editor.rs:168-169`), so the repaint this
/// `update` ends with lands the new typography without a separate
/// notify.
pub(crate) fn apply_active_editor_theme(cx: &mut App) {
    let kind = active_variant(cx);
    let active = crate::theme::active_theme(kind);
    let resolved = active.resolve(kind);
    // Issue #146: the editor's mono family and size follow the theme's
    // resolved `[typography]`. The family is probed before it is named
    // (gpui panics on a missing family); an absent or missing one
    // restores the gpui-component default, which the component then
    // re-resolves to an installed alternative inside the same `edit`
    // (its `resolve_default_mono_font` only ever replaces the platform
    // default), so every path ends on a family the machine has.
    let typo = active.resolve_typography();
    let component_default = gpui_component::Theme::default();
    let mono = if !typo.mono_font.is_empty()
        && crate::markdown_render::family_is_installed(cx, &typo.mono_font)
    {
        typo.mono_font.clone()
    } else {
        component_default.mono_font_family.to_string()
    };
    // The size rides the *explicit* `body_size_px` only: an omitted key
    // keeps the component default (13px), so a theme without
    // `[typography]` renders the editor exactly as before.
    let mono_size = active
        .typography
        .as_ref()
        .and_then(|typography| typography.body_size_px)
        .map(px)
        .unwrap_or(component_default.mono_font_size);
    Theme::update(cx, |theme| {
        apply_to_theme(theme, &resolved);
        theme.mono_font_family = mono.into();
        theme.mono_font_size = mono_size;
    });
}

/// The per-editor gutter override carrying the variant's `line_number` /
/// `active_line_number` colors (issue #81 item 2). A key the theme does
/// not set (or an unparsable one) leaves the component default fallback
/// (`Theme.muted_foreground` / `Theme.foreground`) in place.
pub(crate) fn gutter_style(kind: VariantKind) -> GutterStyle {
    let (line_number, active_line_number) = gutter_colors(kind);
    let mut style = GutterStyle::default();
    if let Some(color) = line_number {
        style = style.with_line_number_color(color);
    }
    if let Some(color) = active_line_number {
        style = style.with_active_line_number_color(color);
    }
    style
}

/// The two resolved gutter colors, split out so the variant contract is
/// unit-testable without building a [`GutterStyle`] (whose fields are
/// private to gpui-component).
fn gutter_colors(kind: VariantKind) -> (Option<Hsla>, Option<Hsla>) {
    // Issue #91: the active theme seam — the selected user theme when
    // the slot is set, the built-in otherwise.
    let editor = crate::theme::active_theme(kind).resolve(kind).editor;
    (
        editor.line_number.as_deref().and_then(color),
        editor.active_line_number.as_deref().and_then(color),
    )
}

/// The pure overlay (unit-testable without an [`App`]): the six global
/// writes of issue #81 item 1 plus the syntax table. Every write skips an
/// unparsable value and keeps the current (component default) color, so a
/// bad entry can never blank a surface or panic the render path.
fn apply_to_theme(theme: &mut Theme, resolved: &Resolved) {
    // 1. The three `highlight_theme.style` colors the editor renderer
    //    reads. `editor_foreground`, `editor_line_number` and
    //    `editor_active_line_number` are read by no renderer (issue #81
    //    Background) and stay untouched; `editor_invisible` is not a
    //    schema key.
    let mut highlight = (*theme.highlight_theme).clone();
    if let Some(value) = resolved.editor.background.as_deref().and_then(color) {
        highlight.style.editor_background = Some(value);
    }
    if let Some(value) = resolved.editor.active_line.as_deref().and_then(color) {
        highlight.style.editor_active_line = Some(value);
    }
    if let Some(value) = resolved.editor.gutter_background.as_deref().and_then(color) {
        highlight.style.editor_gutter_background = Some(value);
    }

    // 2. The syntax table: overlay the resolved colors on the component
    //    default entries *in JSON*, so every default entry keeps its font
    //    style and weight — `default-theme.json` carries `link_uri`
    //    italic and the dark `title` weight 600 next to their colors, and
    //    a color-only rebuild would silently drop them. A name the
    //    defaults do not carry becomes a color-only entry; a name the
    //    theme does not set keeps the component default (issue #81
    //    item 1). Dotted extension names (`keyword.modifier`) have no
    //    `SyntaxColors` field — the registry resolves them through the
    //    prefix fallback (`src/highlighter/registry.rs:300-308`) — so
    //    they cannot carry an independent color and are dropped here.
    if let Ok(mut syntax) = serde_json::to_value(&highlight.style.syntax) {
        for (name, hex) in &resolved.syntax.0 {
            // Validate before writing: one unparsable value must not fail
            // the table's re-parse and drop every other override.
            if color(hex).is_some() {
                syntax[name]["color"] = serde_json::Value::String(hex.clone());
            }
        }
        if let Ok(overlay) = serde_json::from_value::<SyntaxColors>(syntax) {
            highlight.style.syntax = overlay;
        }
    }
    theme.highlight_theme = Arc::new(highlight);

    // 3. The three `Theme` colors the editor reads. `muted_foreground`
    //    stays: other components read it, and the line-number keys travel
    //    per-editor through [`gutter_style`] instead (issue #81 item 2).
    if let Some(value) = resolved.editor.foreground.as_deref().and_then(color) {
        theme.foreground = value;
    }
    if let Some(value) = resolved.editor.selection.as_deref().and_then(color) {
        theme.selection = value;
    }
    if let Some(value) = resolved.editor.caret.as_deref().and_then(color) {
        theme.caret = value;
    }
}

/// `#rrggbb` → [`Hsla`] through gpui's own CSS-color deserializer — the
/// same parser the component default themes use — so an applied value is
/// bit-identical to how the component reads its bundled JSON. Unparsable
/// input yields `None` (the caller keeps the current color).
fn color(value: &str) -> Option<Hsla> {
    serde_json::from_value(serde_json::Value::String(value.to_string())).ok()
}

#[cfg(test)]
mod tests;

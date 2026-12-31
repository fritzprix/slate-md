//! Chrome colors: palette constants, [`ThemeColors`], and the
//! active-variant derivation (issue #80; design doc §3.3, §4.1, §6).
//! Moved verbatim from the `chrome` module root (issue #227, move-only
//! split).

use super::*;
// ----- chrome colors (issue #80; design doc §3.3, §4.1, §6) ----------------
//
// The themed chrome colors are no longer light-only constants: every
// render path reads them from [`ThemeColors`], resolved from the active
// theme variant each frame. `DIRTY_AMBER` and `BACKDROP` stay built-in
// (issue #80: like `BACKDROP`, the amber dot is not one of the 13 themed
// keys); their values live in the design doc §6.
/// Dirty-state amber dot (design doc §6; mockups `.dot`).
pub(crate) const DIRTY_AMBER: u32 = 0xf59e0b;

/// Dialog backdrop: black at 40% (`rgba` takes 0xRRGGBBAA).
pub(crate) const BACKDROP: u32 = 0x00000066;

/// Issue #125: the red danger fill of the folder-delete confirm's
/// `Delete` button (mockup `ctx-delete-option-c.html`
/// `.dialog button.danger`: `#dc2626` fill and border, white text).
/// Like [`DIRTY_AMBER`]/[`BACKDROP`] this stays a literal constant —
/// the danger red is not one of the 13 themed chrome keys (design §6).
pub(crate) const DANGER_RED: u32 = 0xdc2626;

/// The 13 themed chrome colors of the resolved active variant (issue
/// #80) — one field per [`CHROME`](crate::theme::Chrome) key, in the
/// same order. Constructed per render frame from
/// [`crate::theme::active_theme`] + [`crate::theme::Theme::resolve`];
/// the former light-only `chrome.rs` constants are deleted, and the
/// built-in light values they carried are pinned by the `theme.rs`
/// unit tests.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ThemeColors {
    /// Blue accent: active mode fill, links, focus (design doc §6).
    pub accent: u32,
    /// Keycap inside the active mode button (mockup `.seg div.on kbd`).
    pub active_keycap_bg: u32,
    pub active_keycap_fg: u32,
    pub active_keycap_border: u32,
    /// Mode-bar / explorer background (mockups `#fafafa` in light).
    pub panel_bg: u32,
    /// Hairline borders: bars and panes.
    pub hairline: u32,
    /// Mode-button / keycap borders.
    pub control_border: u32,
    /// Surfaces: document pane, buttons, dialog panel.
    pub surface: u32,
    /// Mode-button and bar text.
    pub ink: u32,
    /// Subtle hover wash for buttons and rows.
    pub hover_wash: u32,
    /// Inactive keycap fill (mockup `.seg kbd`); also the zoom viewer's
    /// modal bar, which the mockup gives the same `#f9fafb` (issue
    /// #80: `ZOOM_BAR_BG` is gone — the bar reads `keycap_bg`).
    pub keycap_bg: u32,
    pub keycap_fg: u32,
    /// Muted text: empty states, placeholders, "— no document —".
    pub muted: u32,
}

/// The theme variant the render paths serve (issue #80): one source —
/// the gpui-component theme mode, the same source the explorer open-row
/// tint and the render palette already read (issue #31, design decision
/// #15).
pub(crate) fn active_variant(cx: &App) -> crate::theme::VariantKind {
    if gpui_component::Theme::global(cx).mode.is_dark() {
        crate::theme::VariantKind::Dark
    } else {
        crate::theme::VariantKind::Light
    }
}

impl ThemeColors {
    /// The chrome colors for the currently active variant, resolved from
    /// the theme serving it (issue #80).
    ///
    /// Render paths call this every frame. A variant switch must go
    /// through [`gpui_component::Theme::change`] (or `Theme::update`),
    /// which refreshes every window: gpui then bypasses the cached
    /// `PreviewView` subtree (`window.refreshing`, gpui 0.3.0
    /// `src/view.rs:550`) and re-renders it with the new colors — a
    /// plain `SlateApp` `cx.notify()` does *not* repaint the cached
    /// preview (issue #80; #82 wires the mode-bar segment through this
    /// path).
    pub(crate) fn active(cx: &App) -> Self {
        let kind = active_variant(cx);
        Self::from_resolved(&crate::theme::active_theme(kind).resolve(kind))
    }

    /// Maps a resolved theme's chrome block to `0xRRGGBB` values.
    /// [`Theme::resolve`](crate::theme::Theme::resolve) populates every
    /// key; an entry that still fails to parse — only reachable for a
    /// theme resolved without [`validate`](crate::theme::validate) —
    /// falls back to the built-in value for the variant (the final
    /// `unwrap_or` is unreachable: built-ins are pinned valid by the
    /// `theme.rs` tests), so render paths never see `None` and never
    /// panic.
    pub(crate) fn from_resolved(resolved: &crate::theme::Resolved) -> Self {
        let builtin = crate::theme::builtin_for(resolved.kind).resolve(resolved.kind);
        let (user, base) = (&resolved.chrome, &builtin.chrome);
        let hex = |value: &Option<String>, fallback: &Option<String>| {
            value
                .as_deref()
                .and_then(crate::theme::parse_hex_color)
                .or_else(|| fallback.as_deref().and_then(crate::theme::parse_hex_color))
                .unwrap_or(0)
        };
        Self {
            accent: hex(&user.accent, &base.accent),
            active_keycap_bg: hex(&user.active_keycap_bg, &base.active_keycap_bg),
            active_keycap_fg: hex(&user.active_keycap_fg, &base.active_keycap_fg),
            active_keycap_border: hex(&user.active_keycap_border, &base.active_keycap_border),
            panel_bg: hex(&user.panel_bg, &base.panel_bg),
            hairline: hex(&user.hairline, &base.hairline),
            control_border: hex(&user.control_border, &base.control_border),
            surface: hex(&user.surface, &base.surface),
            ink: hex(&user.ink, &base.ink),
            hover_wash: hex(&user.hover_wash, &base.hover_wash),
            keycap_bg: hex(&user.keycap_bg, &base.keycap_bg),
            keycap_fg: hex(&user.keycap_fg, &base.keycap_fg),
            muted: hex(&user.muted, &base.muted),
        }
    }
}

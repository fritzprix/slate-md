//! Theme construction and resolution: `Theme::from_toml`/`resolve`, the
//! built-in palettes, and the thread-local active-theme state.

use std::cell::RefCell;

use super::types::{
    Chrome, Editor, Preview, Resolved, ResolvedTypography, SCHEMA_VERSION, Syntax, Theme, Variant,
    VariantKind, WCAG_AA_NORMAL_CONTRAST,
};
use super::validate::{parse_hex_color, scan_unknown_keys, validate};

/// Merges one fixed-key block: each user-present key wins, every other key
/// takes the built-in value (built-in blocks are fully populated).
macro_rules! merge_block {
    ($ty:ident, $user:expr, $builtin:expr $(, $field:ident)+ $(,)?) => {
        $ty {
            $(
                $field: $user
                    .and_then(|u| u.$field.clone())
                    .or($builtin.$field.clone()),
            )+
        }
    };
}

impl Theme {
    /// Parses and validates one theme file. Returns every error at once —
    /// unknown keys and semantic violations carry field paths; structural
    /// failures (missing fields, type mismatches, malformed TOML) are
    /// reported with the parser's message.
    pub fn from_toml(input: &str) -> Result<Self, Vec<String>> {
        let value: toml::Value = match toml::from_str(input) {
            Ok(value) => value,
            Err(err) => return Err(vec![format!("invalid TOML: {err}")]),
        };
        let mut errors = scan_unknown_keys(&value);
        let theme: Theme = match toml::from_str(input) {
            Ok(theme) => theme,
            Err(err) => {
                errors.push(err.to_string());
                return Err(errors);
            }
        };
        errors.extend(validate(&theme));
        if errors.is_empty() {
            Ok(theme)
        } else {
            Err(errors)
        }
    }

    /// Resolves the theme's typography against the built-in defaults
    /// (issue #144, REQ-002): an absent `[typography]` table — or an
    /// absent or blank key inside it — keeps the built-in default. The
    /// color resolution of [`Theme::resolve`] is unaffected.
    pub fn resolve_typography(&self) -> ResolvedTypography {
        let mut resolved = ResolvedTypography::default();
        let Some(typography) = &self.typography else {
            return resolved;
        };
        for (slot, requested) in [
            (&mut resolved.body_font, typography.body_font.as_deref()),
            (
                &mut resolved.heading_font,
                typography.heading_font.as_deref(),
            ),
            (&mut resolved.mono_font, typography.mono_font.as_deref()),
        ] {
            if let Some(name) = requested.map(str::trim).filter(|name| !name.is_empty()) {
                *slot = name.to_string();
            }
        }
        if let Some(size) = typography.body_size_px {
            resolved.body_size_px = size;
        }
        if let Some(line_height) = typography.line_height {
            resolved.line_height = line_height;
        }
        resolved
    }

    /// Fills every block and key for variant `v` from the built-in theme
    /// for `v` (§3.3, decision #12): absent variant → built-in in full;
    /// absent block → built-in block; absent key → built-in value. The
    /// result is fully populated (all fields `Some`).
    pub fn resolve(&self, kind: VariantKind) -> Resolved {
        let (builtin_preview, builtin_chrome, builtin_editor, builtin_syntax) = match kind {
            VariantKind::Light => (
                builtin_preview_light(),
                builtin_chrome_light(),
                builtin_editor_light(),
                builtin_syntax_light(),
            ),
            VariantKind::Dark => (
                builtin_preview_dark(),
                builtin_chrome_dark(),
                builtin_editor_dark(),
                builtin_syntax_dark(),
            ),
        };
        let variant = match kind {
            VariantKind::Light => self.light.as_ref(),
            VariantKind::Dark => self.dark.as_ref(),
        };
        Resolved {
            kind,
            preview: merge_block!(
                Preview,
                variant.and_then(|v| v.preview.as_ref()),
                &builtin_preview,
                bg,
                ink,
                ink_dim,
                accent,
                code_bg,
                code_ink,
                pre_bg,
                pre_border,
                quote_bar,
                quote_ink,
                border,
                table_head_bg
            ),
            chrome: merge_block!(
                Chrome,
                variant.and_then(|v| v.chrome.as_ref()),
                &builtin_chrome,
                accent,
                active_keycap_bg,
                active_keycap_fg,
                active_keycap_border,
                panel_bg,
                hairline,
                control_border,
                surface,
                ink,
                hover_wash,
                keycap_bg,
                keycap_fg,
                muted
            ),
            editor: merge_block!(
                Editor,
                variant.and_then(|v| v.editor.as_ref()),
                &builtin_editor,
                background,
                foreground,
                selection,
                caret,
                active_line,
                gutter_background,
                line_number,
                active_line_number
            ),
            syntax: merge_syntax(variant.and_then(|v| v.syntax.as_ref()), &builtin_syntax),
        }
    }
}

/// Overlay semantics for the open-ended syntax map (§3.3 "override
/// key-by-key"): built-in entries, then the user's entries on top.
fn merge_syntax(user: Option<&Syntax>, builtin: &Syntax) -> Syntax {
    let mut merged = builtin.0.clone();
    if let Some(user) = user {
        merged.extend(
            user.0
                .iter()
                .map(|(name, value)| (name.clone(), value.clone())),
        );
    }
    Syntax(merged)
}

// ---------------------------------------------------------------------------
// Built-in themes (design §4: light from the current constants, dark from
// the §4.1/§4.2 value pass). The values below are the single source of
// truth for the built-ins; unit tests pin them byte-for-byte to
// `Palette::light()/dark()`, the `chrome.rs` light constants, the §4.1 dark
// chrome table, and the gpui-component defaults.
// ---------------------------------------------------------------------------

/// The built-in light [`Theme`]: its light variant fully populated, no
/// dark variant (a dark-only consumer resolves built-in dark separately).
pub fn builtin_light() -> Theme {
    Theme {
        schema: SCHEMA_VERSION,
        id: "builtin-light".to_string(),
        name: "Built-in Light".to_string(),
        meta: None,
        typography: None,
        source: None,
        light: Some(Variant {
            preview: Some(builtin_preview_light()),
            chrome: Some(builtin_chrome_light()),
            editor: Some(builtin_editor_light()),
            syntax: Some(builtin_syntax_light()),
        }),
        dark: None,
    }
}

/// The built-in dark [`Theme`] (§4): dark chrome from the §4.1 table,
/// editor and syntax from the gpui-component default dark theme (§4.2).
pub fn builtin_dark() -> Theme {
    Theme {
        schema: SCHEMA_VERSION,
        id: "builtin-dark".to_string(),
        name: "Built-in Dark".to_string(),
        meta: None,
        typography: None,
        source: None,
        light: None,
        dark: Some(Variant {
            preview: Some(builtin_preview_dark()),
            chrome: Some(builtin_chrome_dark()),
            editor: Some(builtin_editor_dark()),
            syntax: Some(builtin_syntax_dark()),
        }),
    }
}

/// The built-in theme serving `kind` — the fallback source for
/// [`Theme::resolve`].
pub fn builtin_for(kind: VariantKind) -> Theme {
    match kind {
        VariantKind::Light => builtin_light(),
        VariantKind::Dark => builtin_dark(),
    }
}

thread_local! {
    /// Issue #91: the selected user theme — `None` = the built-in serves
    /// every variant. A thread-local (not a gpui global) because
    /// `Palette::for_variant` has no `cx` (`src/markdown_render/palette.rs:82`)
    /// and a process-wide slot would be shared by the parallel headless
    /// tests; the thread-local isolates them exactly like the `recent.rs`
    /// config override (`src/recent.rs:99-112`). In production the app
    /// runs on one thread, so the slot is process-global in effect.
    static ACTIVE_USER_THEME: RefCell<Option<Theme>> = const { RefCell::new(None) };
}

/// Issue #91: select (or clear, with `None`) the user theme the render
/// paths serve. Callers pair this with
/// [`crate::editor_theme::apply_active_editor_theme`] and a
/// `Theme::change` repaint so chrome, preview, and editor colors all
/// follow (issue #91 item 6).
pub fn set_active_user_theme(theme: Option<Theme>) {
    ACTIVE_USER_THEME.with(|cell| *cell.borrow_mut() = theme);
}

/// The selected user theme, if any (issue #91); `None` = the built-in.
pub fn active_user_theme() -> Option<Theme> {
    ACTIVE_USER_THEME.with(|cell| cell.borrow().clone())
}

/// The [`Theme`] the render paths serve for variant `kind` (issue #80).
///
/// Issue #91: when the thread-local slot holds a selected user theme
/// ([`set_active_user_theme`]), that theme is served for **both**
/// variants — [`Theme::resolve`] still fills every absent block and key
/// from the built-in of the variant being resolved (§3.3 unchanged), so
/// a light-only user theme renders the built-in dark values in dark
/// mode. With an empty slot the built-in for the variant serves, exactly
/// as before. Consumers ([`ThemeColors`](crate::app::ThemeColors) and
/// the preview [`Palette`](crate::markdown_render::Palette)) resolve
/// this through [`Theme::resolve`].
pub fn active_theme(kind: VariantKind) -> Theme {
    ACTIVE_USER_THEME
        .with(|cell| cell.borrow().clone())
        .unwrap_or_else(|| builtin_for(kind))
}

/// Issue #91: the id of the theme serving `kind` — the selected user
/// theme's id when the slot is set, the built-in's otherwise. This is
/// what `theme-state.toml` persists (issue #82's field, fed by #91).
pub fn active_theme_id(kind: VariantKind) -> String {
    active_theme(kind).id
}

/// Issue #146: the typography the render paths serve for `kind` —
/// [`active_theme`]'s resolved `[typography]` ([`Theme::
/// resolve_typography`]). Typography is variant-independent (design
/// §3.2: one table serves both moods), so `kind` only selects which
/// theme object is served: the built-in (pure defaults) until a user
/// theme is selected, whose own `[typography]` keys then apply.
pub fn active_typography(kind: VariantKind) -> ResolvedTypography {
    active_theme(kind).resolve_typography()
}

/// `Palette::light()` (`src/markdown_render/palette.rs:39-55`), hex form.
pub(super) fn builtin_preview_light() -> Preview {
    Preview {
        bg: Some("#ffffff".into()),
        ink: Some("#1f2937".into()),
        ink_dim: Some("#6b7280".into()),
        accent: Some("#2563eb".into()),
        code_bg: Some("#f3f4f6".into()),
        code_ink: Some("#111827".into()),
        pre_bg: Some("#f8f5f0".into()),
        pre_border: Some("#e7e0d6".into()),
        quote_bar: Some("#d1d5db".into()),
        quote_ink: Some("#4b5563".into()),
        border: Some("#e5e7eb".into()),
        table_head_bg: Some("#f9fafb".into()),
    }
}

/// `Palette::dark()` (`src/markdown_render/palette.rs:59-75`), hex form.
fn builtin_preview_dark() -> Preview {
    Preview {
        bg: Some("#1a1c22".into()),
        ink: Some("#e5e7eb".into()),
        ink_dim: Some("#9ca3af".into()),
        accent: Some("#60a5fa".into()),
        code_bg: Some("#262a33".into()),
        code_ink: Some("#e5e7eb".into()),
        pre_bg: Some("#26221c".into()),
        pre_border: Some("#3a352c".into()),
        quote_bar: Some("#4b5563".into()),
        quote_ink: Some("#9ca3af".into()),
        border: Some("#2e3340".into()),
        table_head_bg: Some("#22262e".into()),
    }
}

/// Light chrome: the `chrome.rs` constants (`src/app/chrome.rs:9-38`).
/// `DIRTY_AMBER` (`#f59e0b`) and `BACKDROP` (`0x00000066`) stay built-in
/// and are not part of the theme schema.
fn builtin_chrome_light() -> Chrome {
    Chrome {
        accent: Some("#2563eb".into()),
        active_keycap_bg: Some("#1d4ed8".into()),
        active_keycap_fg: Some("#dbeafe".into()),
        active_keycap_border: Some("#93c5fd".into()),
        panel_bg: Some("#fafafa".into()),
        hairline: Some("#e5e7eb".into()),
        control_border: Some("#d1d5db".into()),
        surface: Some("#ffffff".into()),
        ink: Some("#374151".into()),
        hover_wash: Some("#f3f4f6".into()),
        keycap_bg: Some("#f9fafb".into()),
        keycap_fg: Some("#6b7280".into()),
        muted: Some("#9ca3af".into()),
    }
}

/// Dark chrome: the design doc §4.1 table. The accent stack stays on the
/// light values (`#2563eb`/`#1d4ed8`/`#dbeafe`) because the chrome accent
/// sits behind white text (§4.1); only its border lightens to `#60a5fa`.
fn builtin_chrome_dark() -> Chrome {
    Chrome {
        accent: Some("#2563eb".into()),
        active_keycap_bg: Some("#1d4ed8".into()),
        active_keycap_fg: Some("#dbeafe".into()),
        active_keycap_border: Some("#60a5fa".into()),
        panel_bg: Some("#1a1c22".into()),
        hairline: Some("#2e3340".into()),
        control_border: Some("#4b5563".into()),
        surface: Some("#22262e".into()),
        ink: Some("#e5e7eb".into()),
        hover_wash: Some("#262a33".into()),
        keycap_bg: Some("#262a33".into()),
        keycap_fg: Some("#9ca3af".into()),
        muted: Some("#9ca3af".into()),
    }
}

/// Light editor, mirroring what the renderer reads from the gpui-component
/// default light theme (issue #79 Background): `background` ←
/// `editor.background` `#ffffff`; `active_line` ←
/// `editor.active_line.background` `#f5f5f5`; `gutter_background` ←
/// `editor.gutter.background`, unset in the default → falls back to
/// `editor.background` `#ffffff`; `foreground`/`active_line_number` ←
/// `Theme.foreground` = neutral-950 `#0a0a0a`; `selection` ←
/// `Theme.selection` = `selection.background` `#55a0fc4d`; `caret` ←
/// `Theme.caret` `#0a0a0a`; `line_number` ← `Theme.muted_foreground` =
/// `muted.foreground` = neutral-500 `#737373`. The component's selection
/// carries 30% alpha, which `#rrggbb` cannot encode — the built-ins keep
/// the opaque RGB.
pub(super) fn builtin_editor_light() -> Editor {
    Editor {
        background: Some("#ffffff".into()),
        foreground: Some("#0a0a0a".into()),
        selection: Some("#55a0fc".into()),
        caret: Some("#0a0a0a".into()),
        active_line: Some("#f5f5f5".into()),
        gutter_background: Some("#ffffff".into()),
        line_number: Some("#737373".into()),
        active_line_number: Some("#0a0a0a".into()),
    }
}

/// Dark editor, same mapping against the default dark theme:
/// `editor.background` `#0a0a0a`; `editor.active_line.background`
/// `#171717`; `Theme.foreground` = neutral-50 `#fafafa`; `Theme.selection`
/// = `#1d4ed84d` (alpha dropped); `Theme.caret` `#fafafa`;
/// `Theme.muted_foreground` = neutral-400 `#a3a3a3`; gutter falls back to
/// `editor.background` `#0a0a0a`.
pub(super) fn builtin_editor_dark() -> Editor {
    Editor {
        background: Some("#0a0a0a".into()),
        foreground: Some("#fafafa".into()),
        selection: Some("#1d4ed8".into()),
        caret: Some("#fafafa".into()),
        active_line: Some("#171717".into()),
        gutter_background: Some("#0a0a0a".into()),
        line_number: Some("#a3a3a3".into()),
        active_line_number: Some("#fafafa".into()),
    }
}

/// Light syntax: the colors the default light `HighlightTheme` defines
/// (gpui-component `src/theme/default-theme.json`, "highlight.syntax").
/// `emphasis` / `emphasis.strong` are font-style entries without colors
/// in the defaults and are deliberately absent — the schema is colors-only.
/// `comment.doc` follows the data even though gpui-component 1.0.0 forgets
/// its serde rename (the field never populates; `style()` falls back to
/// `comment`, the same color in both modes — see the fidelity guard test).
pub(super) fn builtin_syntax_light() -> Syntax {
    syntax_map(&[
        ("attribute", "#957931"),
        ("boolean", "#c5060b"),
        ("comment", "#007fff"),
        ("comment.doc", "#007fff"),
        ("constant", "#c5060b"),
        ("constructor", "#0433ff"),
        ("embedded", "#333333"),
        ("function", "#0000a2"),
        ("keyword", "#0433ff"),
        ("link_text", "#0000a2"),
        ("link_uri", "#6a7293"),
        ("number", "#0433ff"),
        ("property", "#333333"),
        ("string", "#036a07"),
        ("string.escape", "#036a07"),
        ("string.regex", "#036a07"),
        ("string.special", "#d21f07"),
        ("string.special.symbol", "#d21f07"),
        ("tag", "#0433ff"),
        ("text.code.span", "#6f42c1"),
        ("text.literal", "#6f42c1"),
        ("title", "#0433ff"),
        ("type", "#6f42c1"),
        ("variable", "#333333"),
        ("variable.special", "#c5060b"),
    ])
}

/// Dark syntax: the default dark theme's colors. The defaults define no
/// `variable` color in dark mode, so the built-in omits it too — faithful
/// mirroring, not an oversight.
pub(super) fn builtin_syntax_dark() -> Syntax {
    syntax_map(&[
        ("attribute", "#7faef9"),
        ("boolean", "#cc9e00"),
        ("comment", "#9d9d9d"),
        ("comment.doc", "#9d9d9d"),
        ("constant", "#cc9e00"),
        ("constructor", "#cba6f7"),
        ("embedded", "#caccca"),
        ("function", "#b3c5f3"),
        ("keyword", "#87b1f6"),
        ("link_text", "#419cff"),
        ("link_uri", "#7faef9"),
        ("number", "#cc9e00"),
        ("property", "#bcc4e0"),
        ("string", "#a3e09f"),
        ("string.escape", "#68dc7c"),
        ("string.regex", "#68dc7c"),
        ("string.special", "#a3e09f"),
        ("string.special.symbol", "#a3e09f"),
        ("tag", "#419cff"),
        ("text.code.span", "#a3e09f"),
        ("text.literal", "#a3e09f"),
        ("title", "#cc9e00"),
        ("type", "#cba6f7"),
        ("variable.special", "#419cff"),
    ])
}

fn syntax_map(pairs: &[(&str, &str)]) -> Syntax {
    Syntax(
        pairs
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect(),
    )
}

// ---------------------------------------------------------------------------
// Contrast warnings (decision #9: WCAG-style, warnings only)
// ---------------------------------------------------------------------------

impl Resolved {
    /// WCAG-style contrast warnings for the resolved preview: `ink`/`bg`,
    /// `code_ink`/`code_bg`, and `accent`/`bg` below the WCAG AA normal-text
    /// ratio (4.5:1). Warnings only — a theme with poor contrast still
    /// parses and resolves (decision #9 "catch unreadable themes without
    /// rejecting author intent").
    pub fn contrast_warnings(&self) -> Vec<String> {
        let mut warnings = Vec::new();
        let preview = &self.preview;
        for (pair, foreground, background) in [
            ("ink/bg", preview.ink.as_deref(), preview.bg.as_deref()),
            (
                "code_ink/code_bg",
                preview.code_ink.as_deref(),
                preview.code_bg.as_deref(),
            ),
            (
                "accent/bg",
                preview.accent.as_deref(),
                preview.bg.as_deref(),
            ),
        ] {
            if let (Some(foreground), Some(background)) = (foreground, background) {
                if let (Some(fg), Some(bg)) =
                    (parse_hex_color(foreground), parse_hex_color(background))
                {
                    let ratio = contrast_ratio(fg, bg);
                    if ratio < WCAG_AA_NORMAL_CONTRAST {
                        warnings.push(format!(
                            "{} preview: {pair} contrast {ratio:.1}:1 is below the WCAG AA {WCAG_AA_NORMAL_CONTRAST}:1 threshold",
                            self.kind.as_str()
                        ));
                    }
                }
            }
        }
        warnings
    }
}

/// WCAG 2.x relative luminance of an `0xRRGGBB` color.
fn relative_luminance(rgb: u32) -> f64 {
    fn channel(value: u32) -> f64 {
        let c = value as f64 / 255.0;
        if c <= 0.03928 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    }
    0.2126 * channel((rgb >> 16) & 0xff)
        + 0.7152 * channel((rgb >> 8) & 0xff)
        + 0.0722 * channel(rgb & 0xff)
}

/// WCAG contrast ratio between two `0xRRGGBB` colors (1:1 … 21:1).
pub(super) fn contrast_ratio(a: u32, b: u32) -> f64 {
    let (la, lb) = (relative_luminance(a), relative_luminance(b));
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

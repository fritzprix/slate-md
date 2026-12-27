use std::collections::HashMap;
use std::sync::atomic::AtomicUsize;
use std::sync::{Mutex, OnceLock};
use sha2::{Digest, Sha256};
use syntect::easy::HighlightLines;
use syntect::highlighting::{Color, FontStyle, Style, ThemeSet};
use syntect::parsing::SyntaxSet;

use super::*;

/// Per-render sequence for unique code-block scroll container ids.
pub(crate) static CODE_ID_SEQ: AtomicUsize = AtomicUsize::new(0);

/// The serif family to use for body text, resolved once per process:
/// the first installed candidate, or `None` to inherit the UI font.
pub(crate) fn serif_family(cx: &App) -> Option<SharedString> {
    static SERIF: OnceLock<Option<SharedString>> = OnceLock::new();
    SERIF
        .get_or_init(|| {
            SERIF_CANDIDATES
                .iter()
                .copied()
                .find(|candidate| family_is_installed(cx, candidate))
                .map(|candidate| candidate.to_string().into())
        })
        .clone()
}

/// Whether `family` is installed, answered by resolving it — one lookup —
/// and comparing against the resolution of a family nothing installs.
/// (Same technique gpui-component uses for its monospace default.)
pub(crate) fn family_is_installed(cx: &App, family: &str) -> bool {
    let text_system = cx.text_system();
    let installed = text_system.resolve_font(&font(family));
    let missing = text_system.resolve_font(&font(PROBE_MISSING));
    installed.0 != missing.0
}

// ----- issue #146: the theme's `[typography]` family probes -----

/// The body font family for the rendered column — the theme's resolved
/// `body_font` when installed, else the built-in serif probe
/// ([`serif_family`]), else `None` (inherit the app UI font). Never
/// names a missing family: gpui panics when laying out text in one.
pub(crate) fn body_font_family(cx: &App, typo: &ResolvedTypography) -> Option<SharedString> {
    if !typo.body_font.is_empty() && family_is_installed(cx, &typo.body_font) {
        return Some(SharedString::from(typo.body_font.as_str()));
    }
    serif_family(cx)
}

/// The heading font family — the theme's `heading_font`, falling back
/// to its `body_font` (an empty heading font follows the body, per
/// [`ResolvedTypography`]), each only when installed. `None` inherits
/// the column's resolved body font.
pub(crate) fn heading_font_family(cx: &App, typo: &ResolvedTypography) -> Option<SharedString> {
    for name in [&typo.heading_font, &typo.body_font] {
        if !name.is_empty() && family_is_installed(cx, name) {
            return Some(SharedString::from(name.as_str()));
        }
    }
    None
}

/// The mono family for code runs — the theme's resolved `mono_font`
/// when installed, else the gpui-component global default (itself
/// fallback-resolved by `gpui_component::init`, so a missing theme font
/// can never crash text layout).
pub(crate) fn mono_font_family(cx: &App, typo: &ResolvedTypography) -> SharedString {
    if !typo.mono_font.is_empty() && family_is_installed(cx, &typo.mono_font) {
        SharedString::from(typo.mono_font.as_str())
    } else {
        gpui_component::Theme::global(cx).mono_font_family.clone()
    }
}

// ----- fenced-code syntax highlighting (issue #2) -----

/// Bundled Sublime syntax definitions, parsed once per process (the
/// default dump covers the common languages; rebuilding it per frame
/// would be far too slow).
pub(crate) fn syntax_set() -> &'static SyntaxSet {
    static SS: OnceLock<SyntaxSet> = OnceLock::new();
    SS.get_or_init(SyntaxSet::load_defaults_newlines)
}

/// Bundled highlight themes (`ThemeSet::load_defaults`), once per
/// process; the base16-ocean pair matches the light/dark palettes.
pub(crate) fn theme_set() -> &'static ThemeSet {
    static TS: OnceLock<ThemeSet> = OnceLock::new();
    TS.get_or_init(ThemeSet::load_defaults)
}

/// Map one syntect style to a hex color.
///
/// Pieces the theme does not actually style — i.e. exactly the theme's
/// default style — fall back to `plain`, which keeps unstyled text
/// readable on the dark paper background (syntect's default is pure
/// black, invisible on `Palette::dark().pre_bg`). A transparent
/// foreground also falls back, for themes without opaque colors.
pub(crate) fn run_color(style: &Style, plain: u32, default: &Style) -> u32 {
    if style == default || style.foreground.a == 0 {
        return plain;
    }
    let c = style.foreground;
    ((c.r as u32) << 16) | ((c.g as u32) << 8) | c.b as u32
}

/// Issue #58: cache of highlighted runs so an unchanged code block
/// never re-runs syntect across renders. The key carries everything
/// the output depends on: the fence's first token (lowercased — the
/// same normalization `find_syntax_by_token` applies, so `rust`,
/// `Rust`, and `rs extra` share one entry), the plain ink color, the
/// dark flag (theme pair), and a SHA-256 hash of the block text
/// (mirroring `surfaces.rs`'s cache key). Bounded at
/// [`HIGHLIGHT_CACHE_MAX`] entries; overflow clears the map wholesale —
/// cheap, and editor-scale documents never approach the cap in a
/// session. The mutex serializes the (brief) lookup/insert; the
/// highlighting itself runs outside the lock.
type HighlightKey = (Option<String>, u32, bool, [u8; 32]);

const HIGHLIGHT_CACHE_MAX: usize = 256;

static HIGHLIGHT_CACHE: OnceLock<Mutex<HashMap<HighlightKey, Vec<Run>>>> = OnceLock::new();

fn highlight_cache() -> &'static Mutex<HashMap<HighlightKey, Vec<Run>>> {
    HIGHLIGHT_CACHE.get_or_init(Default::default)
}

/// SHA-256 content hash for the cache key (issue #58).
fn content_hash(text: &str) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(text.as_bytes());
    h.finalize().into()
}

/// Highlight a fenced code block into monospace runs, memoized by
/// issue #58's cache (key: fence token, ink color, theme, content
/// hash). `info` is the fence's info string; its first
/// whitespace-separated token selects the syntax via
/// `find_syntax_by_token` (name or file extension, case-insensitive —
/// `rust`, `Rust`, and `rs` all resolve). A missing or unknown language
/// yields a single plain run, so ordinary content is never miscolored.
pub fn highlighted_runs(
    text: &str,
    info: Option<&str>,
    plain: u32,
    dark: bool,
) -> Vec<Run> {
    let token = info
        .and_then(|s| s.split_whitespace().next())
        .map(str::to_lowercase);
    let key = (token, plain, dark, content_hash(text));
    if let Some(runs) = highlight_cache()
        .lock()
        .ok()
        .and_then(|cache| cache.get(&key).cloned())
    {
        return runs;
    }
    let runs = highlighted_runs_uncached(text, info, plain, dark);
    if let Ok(mut cache) = highlight_cache().lock() {
        if cache.len() >= HIGHLIGHT_CACHE_MAX {
            cache.clear();
        }
        cache.insert(key, runs.clone());
    }
    runs
}

/// The uncached highlighter (issue #58 split out of `highlighted_runs`).
fn highlighted_runs_uncached(
    text: &str,
    info: Option<&str>,
    plain: u32,
    dark: bool,
) -> Vec<Run> {
    let ss = syntax_set();
    let syntax = info
        .and_then(|s| s.split_whitespace().next())
        .and_then(|token| ss.find_syntax_by_token(token));
    let theme_name = if dark {
        "base16-ocean.dark"
    } else {
        "base16-ocean.light"
    };
    let themes = theme_set();
    let Some(theme) = themes
        .themes
        .get(theme_name)
        .or_else(|| themes.themes.values().next())
    else {
        return vec![Run {
            color: plain,
            bold: false,
            italic: false,
            text: text.to_string(),
        }];
    };
    let Some(syntax) = syntax else {
        return vec![Run {
            color: plain,
            bold: false,
            italic: false,
            text: text.to_string(),
        }];
    };
    // The theme's own default style marks "not styled by any rule".
    let default = Style {
        foreground: theme
            .settings
            .foreground
            .unwrap_or(Color::BLACK),
        background: theme
            .settings
            .background
            .unwrap_or(Color::WHITE),
        font_style: FontStyle::empty(),
    };
    let mut highlighter = HighlightLines::new(syntax, theme);
    let mut runs: Vec<Run> = Vec::new();
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            runs.push(Run {
                color: plain,
                bold: false,
                italic: false,
                text: "\n".to_string(),
            });
        }
        match highlighter.highlight_line(line, ss) {
            Ok(ranges) => {
                for (style, piece) in ranges {
                    runs.push(Run {
                        color: run_color(&style, plain, &default),
                        bold: style.font_style.bits() & FontStyle::BOLD.bits() != 0,
                        italic: style.font_style.bits() & FontStyle::ITALIC.bits() != 0,
                        text: (*piece).to_string(),
                    });
                }
            }
            // A syntax that fails mid-line degrades to plain text for
            // that line; the block still renders.
            Err(_) => runs.push(Run {
                color: plain,
                bold: false,
                italic: false,
                text: line.to_string(),
            }),
        }
    }
    runs
}

/// The highlighted runs as per-line rows of non-shrinking monospace
/// chips inside the code block's scrollable surface: `flex_shrink_0` +
/// nowrap keeps long lines overflowing to the horizontal scrollbar
/// instead of being squeezed.
pub(crate) fn code_surface(info: Option<&str>, text: &str, ctx: &Ctx) -> AnyElement {
    let runs = highlighted_runs(text, info, ctx.pal.code_ink, ctx.pal.dark);
    let mut surface = div().flex().flex_col();
    let mut row = div().flex().flex_row();
    for run in runs {
        if run.text == "\n" {
            surface = surface.child(row);
            row = div().flex().flex_row();
            continue;
        }
        row = row.child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_color(rgb(run.color))
                .when(run.bold, |d| d.font_weight(FontWeight::BOLD))
                .when(run.italic, |d| d.italic())
                .child(run.text)
                .into_any_element(),
        );
    }
    surface.child(row).into_any_element()
}

// ----- blocks -----

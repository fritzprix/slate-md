//! Renders the parsed document model into gpui elements (issue #2).
//!
//! Design alignment: design doc §5.3 (live rendered preview) and §6
//! (palette); mockup `preview-typography-option-a.html` (serif body
//! 16px/1.85, 68ch measure ≈ 544px, warm paper code blocks). The light
//! palette matches the mockup; the dark palette ships with #2 so the
//! preview follows the app theme.
//!
//! Typography notes:
//! - Body font: a serif family is *probed* (Georgia first, then common
//!   Linux serifs); when none is installed the app's UI font is
//!   inherited. gpui panics when laying out text in a family that does
//!   not exist, so families are checked through
//!   `TextSystem::resolve_font` before use — the same technique
//!   gpui-component applies to its monospace default.
//! - Code font: the theme's resolved `mono_font_family` (guaranteed
//!   installed by `gpui_component::init`).
//! - Inline runs are laid out as flex-wrap "chips" (gpui has no rich
//!   text runs inside a single element); a soft break is a space chip so
//!   paragraphs reflow within the measure (CommonMark), a hard break is
//!   a full-width zero-height spacer that forces the wrap.
//! - Fenced code blocks are syntax-highlighted with `syntect` (issue #2
//!   acceptance: a highlighter crate in `Cargo.toml`): the info
//!   string's first token selects a bundled syntax, colored runs render
//!   as monospace chips, and unknown languages fall back to plain text.
//! - Raw HTML renders as dimmed monospace source text; images render as
//!   a `[image: alt]` chip (no image pipeline is in #2's scope).

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

use gpui::prelude::*;
use gpui::*;
use gpui_component::Theme;
use syntect::easy::HighlightLines;
use syntect::highlighting::{Color, FontStyle, Style, ThemeSet};
use syntect::parsing::SyntaxSet;

use crate::markdown::{Align, Block, Inline, ListItem};
use crate::plantuml::{DiagramView, Diagrams, is_plantuml};
use crate::surfaces::{RenderView, Surfaces, SurfaceKind, is_mermaid};

// ----- palette (design doc §6; mockup option A for light) -----

/// Per-theme colors for the rendered preview. Fields are hex `u32`
/// consumed through [`gpui::rgb`], matching the `app.rs` palette
/// convention.
#[derive(Clone, Copy, Debug)]
pub struct Palette {
    /// `true` when this palette serves a dark theme; selects the
    /// syntax-highlight theme for fenced code blocks.
    pub dark: bool,
    /// Preview pane background.
    pub bg: u32,
    /// Primary body text.
    pub ink: u32,
    /// Muted text: list markers, raw HTML source, image chips.
    pub ink_dim: u32,
    /// Accent: links and task check marks.
    pub accent: u32,
    /// Inline code chip background and foreground.
    pub code_bg: u32,
    pub code_ink: u32,
    /// Fenced code block background and border (warm paper in light).
    pub pre_bg: u32,
    pub pre_border: u32,
    /// Blockquote bar and text.
    pub quote_bar: u32,
    pub quote_ink: u32,
    /// Hairline borders: table grid, rules.
    pub border: u32,
    /// Table header row wash.
    pub table_head_bg: u32,
}

impl Palette {
    /// Light palette: mockup `preview-typography-option-a.html` + §6.
    pub fn light() -> Self {
        Self {
            dark: false,
            bg: 0xffffff,
            ink: 0x1f2937,
            ink_dim: 0x6b7280,
            accent: 0x2563eb,
            code_bg: 0xf3f4f6,
            code_ink: 0x111827,
            pre_bg: 0xf8f5f0,
            pre_border: 0xe7e0d6,
            quote_bar: 0xd1d5db,
            quote_ink: 0x4b5563,
            border: 0xe5e7eb,
            table_head_bg: 0xf9fafb,
        }
    }

    /// Dark palette: §6 dark variants, keeping the warm paper hue for
    /// code blocks.
    pub fn dark() -> Self {
        Self {
            dark: true,
            bg: 0x1a1c22,
            ink: 0xe5e7eb,
            ink_dim: 0x9ca3af,
            accent: 0x60a5fa,
            code_bg: 0x262a33,
            code_ink: 0xe5e7eb,
            pre_bg: 0x26221c,
            pre_border: 0x3a352c,
            quote_bar: 0x4b5563,
            quote_ink: 0x9ca3af,
            border: 0x2e3340,
            table_head_bg: 0x22262e,
        }
    }

    /// Palette for the current theme.
    pub fn for_theme(dark: bool) -> Self {
        if dark {
            Self::dark()
        } else {
            Self::light()
        }
    }
}

// ----- layout constants (mockup option A) -----

/// 68ch measure cap at the 16px base size (mockup content column).
const COL_MAX: f32 = 544.0;
/// Horizontal pane padding (app convention).
const SIDE_PAD: f32 = 16.0;
/// Vertical page padding (mockup `.page` 40px).
const V_PAD: f32 = 40.0;
/// Body text: 16px with 1.85 line height (mockup).
const BASE_SIZE: f32 = 16.0;
const BASE_LH: f32 = 29.6;
/// Monospace runs: 13.5px (mockup code size).
const MONO_SIZE: f32 = 13.5;
const MONO_LH: f32 = 23.0;
/// Paragraph bottom margin (mockup `p` margin-bottom).
const PARA_MB: f32 = 20.0;
/// Tighter block spacing inside lists.
const TIGHT_MB: f32 = 6.0;
/// A family nothing installs, so resolving it yields the text system's
/// missing-family fallback (the presence probe compares resolutions).
const PROBE_MISSING: &str = "slate-md-render-probe-missing-family";
/// Per-render sequence for unique code-block scroll container ids.
static CODE_ID_SEQ: AtomicUsize = AtomicUsize::new(0);
/// Serif families tried, in order, for the mockup's typography.
const SERIF_CANDIDATES: &[&str] = &[
    "Georgia",
    "DejaVu Serif",
    "Liberation Serif",
    "Noto Serif",
    "Times New Roman",
    "FreeSerif",
];

// ----- shared render context -----

/// Everything the block/inline builders need besides the model itself.
struct Ctx<'a> {
    pal: &'a Palette,
    mono: &'a SharedString,
    /// Local PlantUML snapshot for this frame (issue #4): cached
    /// diagram images, per-source failures, and global degradation.
    diagrams: &'a Diagrams,
    /// Offline math/Mermaid snapshot for this frame (issue #5):
    /// cached surface PNGs and per-source engine messages.
    surfaces: &'a Surfaces,
    /// `true` inside list items: tighter block spacing.
    tight: bool,
}

// ----- entry points -----

/// Builds the scrollable rendered-preview pane for `blocks`.
///
/// The pane is a vertically scrolling surface holding the centered,
/// measure-capped [`column`] (mockup option A). Callers own the parse
/// cache; this function is a pure function of
/// `(blocks, palette, diagrams, surfaces, theme)`.
/// Full Rendered uses this standalone pane for an empty document and
/// the per-block edit rows otherwise (issue #10); Split Edit hosts
/// [`column`] inside its own scroll-synced surface (issue #8).
pub fn preview(
    blocks: &[Block],
    palette: &Palette,
    diagrams: &Diagrams,
    surfaces: &Surfaces,
    cx: &App,
) -> impl IntoElement {
    let root = div()
        .id("md-preview")
        .size_full()
        .overflow_y_scroll()
        .bg(rgb(palette.bg))
        .px(px(SIDE_PAD))
        .py(px(V_PAD))
        .flex()
        .flex_col()
        .items_center();
    root.child(column(blocks, palette, diagrams, surfaces, cx))
}

/// Reset per-frame code-block ids. Call once before rendering a set of
/// blocks individually (Full Rendered inline-edit rows, issue #10).
pub fn begin_render() {
    CODE_ID_SEQ.store(0, Ordering::Relaxed);
}

/// Empty measure-capped column with the confirmed body typography.
/// Full Rendered (issue #10) fills this with per-block edit rows.
pub fn measure_column(palette: &Palette, cx: &App) -> Stateful<Div> {
    let mut column = div()
        .id("md-column")
        .w_full()
        .max_w(px(COL_MAX))
        .flex()
        .flex_col()
        .text_color(rgb(palette.ink))
        .text_size(px(BASE_SIZE))
        .line_height(px(BASE_LH));
    // Serif body typography where the machine has a serif installed;
    // otherwise inherit the app's UI font (never name a missing family:
    // gpui panics on it).
    if let Some(serif) = serif_family(cx) {
        column = column.font_family(serif);
    }
    column
}

/// Render one top-level block with the same typography as [`column`].
/// Call [`begin_render`] once before a sequence of these.
pub fn render_block(
    block: &Block,
    palette: &Palette,
    diagrams: &Diagrams,
    surfaces: &Surfaces,
    cx: &App,
) -> AnyElement {
    let mono = Theme::global(cx).mono_font_family.clone();
    let ctx = Ctx {
        pal: palette,
        mono: &mono,
        diagrams,
        surfaces,
        tight: false,
    };
    block_element(block, &ctx)
}

/// The rendered document column: full-width up to the 68ch measure cap
/// (mockup option A — G3: a cap, not a fixed width, so narrow panes
/// cannot clip it) with the confirmed body typography (probed serif,
/// 16px / 1.85 leading, theme ink). Exposed so the Split Edit pane
/// (issue #8) can host the same column inside its scroll-synced
/// surface. Pure function of `(blocks, palette, diagrams, surfaces, theme)`.
pub fn column(
    blocks: &[Block],
    palette: &Palette,
    diagrams: &Diagrams,
    surfaces: &Surfaces,
    cx: &App,
) -> AnyElement {
    // Code-block scroll containers need unique element ids within the
    // frame; a per-render counter keeps them stable across frames for an
    // unchanged document (the render order is deterministic).
    begin_render();
    let mono = Theme::global(cx).mono_font_family.clone();
    let ctx = Ctx {
        pal: palette,
        mono: &mono,
        diagrams,
        surfaces,
        tight: false,
    };

    let mut column = measure_column(palette, cx);
    for block in blocks {
        column = column.child(block_element(block, &ctx));
    }
    column.into_any_element()
}

/// The serif family to use for body text, resolved once per process:
/// the first installed candidate, or `None` to inherit the UI font.
fn serif_family(cx: &App) -> Option<SharedString> {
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
fn family_is_installed(cx: &App, family: &str) -> bool {
    let text_system = cx.text_system();
    let installed = text_system.resolve_font(&font(family));
    let missing = text_system.resolve_font(&font(PROBE_MISSING));
    installed.0 != missing.0
}

// ----- fenced-code syntax highlighting (issue #2) -----

/// Bundled Sublime syntax definitions, parsed once per process (the
/// default dump covers the common languages; rebuilding it per frame
/// would be far too slow).
fn syntax_set() -> &'static SyntaxSet {
    static SS: OnceLock<SyntaxSet> = OnceLock::new();
    SS.get_or_init(SyntaxSet::load_defaults_newlines)
}

/// Bundled highlight themes (`ThemeSet::load_defaults`), once per
/// process; the base16-ocean pair matches the light/dark palettes.
fn theme_set() -> &'static ThemeSet {
    static TS: OnceLock<ThemeSet> = OnceLock::new();
    TS.get_or_init(ThemeSet::load_defaults)
}

/// One highlighted run of a code block. `text` is verbatim source —
/// the runs concatenate back to the block's text, with line breaks as
/// their own `"\n"` runs so callers can rebuild per-line rows.
#[derive(Debug, PartialEq, Eq)]
pub struct Run {
    /// Hex color for the monospace chips (via [`gpui::rgb`]).
    pub color: u32,
    pub bold: bool,
    pub italic: bool,
    pub text: String,
}

/// Map one syntect style to a hex color.
///
/// Pieces the theme does not actually style — i.e. exactly the theme's
/// default style — fall back to `plain`, which keeps unstyled text
/// readable on the dark paper background (syntect's default is pure
/// black, invisible on `Palette::dark().pre_bg`). A transparent
/// foreground also falls back, for themes without opaque colors.
fn run_color(style: &Style, plain: u32, default: &Style) -> u32 {
    if style == default || style.foreground.a == 0 {
        return plain;
    }
    let c = style.foreground;
    ((c.r as u32) << 16) | ((c.g as u32) << 8) | c.b as u32
}

/// Highlight a fenced code block into monospace runs. `info` is the
/// fence's info string; its first whitespace-separated token selects
/// the syntax via `find_syntax_by_token` (name or file extension,
/// case-insensitive — `rust`, `Rust`, and `rs` all resolve). A missing
/// or unknown language yields a single plain run, so ordinary content
/// is never miscolored.
pub fn highlighted_runs(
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
fn code_surface(info: Option<&str>, text: &str, ctx: &Ctx) -> AnyElement {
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

/// One block-level element.
fn block_element(block: &Block, ctx: &Ctx) -> AnyElement {
    match block {
        Block::Paragraph { children, .. } => {
            let mb = if ctx.tight { TIGHT_MB } else { PARA_MB };
            inline_runs(children, ctx, true).mb(px(mb)).into_any_element()
        }
        Block::Heading { level, children, .. } => heading(*level, children, ctx),
        Block::CodeBlock { info, text, .. } => code_block(info.as_deref(), text, ctx),
        Block::BlockQuote { children, .. } => blockquote(children, ctx),
        Block::List { .. } => list_element(block, ctx),
        Block::Table { .. } => table_element(block, ctx),
        Block::Rule { .. } => {
            let my = if ctx.tight { 12.0 } else { 24.0 };
            div()
                .my(px(my))
                .h(px(1.0))
                .w_full()
                .bg(rgb(ctx.pal.border))
                .into_any_element()
        }
        Block::MathBlock { text, .. } => math_block(text, ctx),
        Block::HtmlBlock { text, .. } => {
            let mb = if ctx.tight { TIGHT_MB } else { PARA_MB };
            div()
                .mb(px(mb))
                .font_family(ctx.mono.clone())
                .text_size(px(13.0))
                .line_height(px(20.0))
                .text_color(rgb(ctx.pal.ink_dim))
                .child(text.clone())
                .into_any_element()
        }
    }
}

/// Heading with the mockup's size/measure ladder (1.3 line-height, the
/// margins from `preview-typography-option-a.html`; halved inside lists).
fn heading(level: u32, children: &[Inline], ctx: &Ctx) -> AnyElement {
    let (size, mt, mb) = match (level, ctx.tight) {
        (1, false) => (30.0, 0.0, 18.0),
        (2, false) => (22.0, 34.0, 12.0),
        (3, false) => (18.0, 26.0, 8.0),
        (4, false) => (16.0, 20.0, 8.0),
        (5, false) => (14.0, 18.0, 6.0),
        (_, false) => (13.0, 16.0, 6.0),
        (1, true) => (22.0, 0.0, 6.0),
        (2, true) => (18.0, 12.0, 4.0),
        (3, true) => (16.0, 10.0, 4.0),
        (_, true) => (14.0, 8.0, 4.0),
    };
    div()
        .mt(px(mt))
        .mb(px(mb))
        .text_size(px(size))
        .line_height(px(size * 1.3))
        .font_weight(FontWeight::BOLD)
        .child(inline_runs(children, ctx, true))
        .into_any_element()
}

/// Fenced/indented code block: warm paper surface with a hairline border
/// (1px border via the background-padding trick), horizontally
/// scrollable, and syntax-highlighted through [`highlighted_runs`]
/// (issue #2 acceptance). `info` is the fence's info string; indented
/// blocks carry `None` and render plain.
fn code_block(info: Option<&str>, text: &str, ctx: &Ctx) -> AnyElement {
    // Issue #4: `plantuml` fences route to the local daemon pipeline;
    // issue #5: `mermaid` fences route to the offline pure-Rust
    // renderer. Every other language keeps the highlighted source.
    if is_plantuml(info) {
        return plantuml_block(text, ctx);
    }
    if is_mermaid(info) {
        return mermaid_block(text, ctx);
    }
    let mb = if ctx.tight { 12.0 } else { PARA_MB };
    div()
        .mb(px(mb))
        .child(code_chrome(info, text, ctx))
        .into_any_element()
}

/// The bordered, scrollable, highlighted source surface shared by
/// plain code blocks and preserved `plantuml` sources. No outer
/// margin: callers own spacing.
fn code_chrome(info: Option<&str>, text: &str, ctx: &Ctx) -> AnyElement {
    let scroll_id = format!("md-code-{}", CODE_ID_SEQ.fetch_add(1, Ordering::Relaxed));
    div()
        .bg(rgb(ctx.pal.pre_border))
        .p(px(1.0))
        .rounded(px(8.0))
        .child(
            div()
                .bg(rgb(ctx.pal.pre_bg))
                .rounded(px(7.0))
                .px(px(16.0))
                .py(px(12.0))
                .child(
                    div()
                        .id(scroll_id)
                        .overflow_x_scroll()
                        .font_family(ctx.mono.clone())
                        .text_size(px(MONO_SIZE))
                        .line_height(px(MONO_LH))
                        .text_color(rgb(ctx.pal.code_ink))
                        .child(code_surface(info, text, ctx))
                        .into_any_element(),
                )
                .into_any_element(),
        )
        .into_any_element()
}

/// Fenced `plantuml` block (issue #4): the locally rendered PNG from
/// the daemon's SHA-256 cache on a figure card (issue #24), or — while
/// it renders or when it cannot — the preserved source with a
/// one-line status chip. Never
/// blocks the UI thread; never sends diagram source anywhere.
fn plantuml_block(text: &str, ctx: &Ctx) -> AnyElement {
    let mb = if ctx.tight { 12.0 } else { PARA_MB };
    match ctx.diagrams.view(text) {
        // Issue #24: the same figure card as Mermaid and display math.
        DiagramView::Image(bytes) => figure_card(&bytes, ctx, mb),
        DiagramView::Pending => {
            status_block(text, "Rendering PlantUML diagram…", ctx, mb)
        }
        DiagramView::Unavailable(un) => status_block(text, &un.hint(), ctx, mb),
    }
}

/// Fenced `mermaid` block (issue #5): the locally rendered PNG from
/// the pure-Rust engine's SHA-256 cache, or — while it renders or when
/// the engine rejects it — the preserved source with the engine's
/// message. Never blocks the UI thread; never sends diagram source
/// anywhere.
fn mermaid_block(text: &str, ctx: &Ctx) -> AnyElement {
    let mb = if ctx.tight { TIGHT_MB } else { PARA_MB };
    match ctx.surfaces.view(SurfaceKind::Mermaid, text) {
        RenderView::Image(bytes) => figure_card(&bytes, ctx, mb),
        RenderView::Pending => {
            status_block(text, "Rendering Mermaid diagram…", ctx, mb)
        }
        RenderView::Failed(msg) => status_block(text, &msg, ctx, mb),
    }
}

/// `$$ … $$` display math (issue #5): the locally rendered PNG on a
/// figure card, or — while it renders or when the engine rejects it —
/// the preserved `$$ … $$` source with a status line.
fn math_block(text: &str, ctx: &Ctx) -> AnyElement {
    let mb = if ctx.tight { TIGHT_MB } else { PARA_MB };
    let source = format!("$${text}$$");
    match ctx.surfaces.view(SurfaceKind::MathDisplay, text) {
        RenderView::Image(bytes) => figure_card(&bytes, ctx, mb),
        RenderView::Pending => status_block(&source, "Rendering math…", ctx, mb),
        RenderView::Failed(msg) => status_block(&source, &msg, ctx, mb),
    }
}

/// A rendered figure on a light card: the engines emit dark-ink PNGs
/// (transparent background), so the card keeps them readable on both
/// themes without making the render cache theme-dependent. The 1px
/// border uses the same background-padding trick as [`code_chrome`].
fn figure_card(bytes: &Arc<[u8]>, ctx: &Ctx, mb: f32) -> AnyElement {
    div()
        .mb(px(mb))
        .child(
            div()
                .bg(rgb(ctx.pal.border))
                .p(px(1.0))
                .rounded(px(8.0))
                .child(
                    div()
                        .bg(rgb(0xFFFFFF))
                        .rounded(px(7.0))
                        .p(px(12.0))
                        .max_w(px(COL_MAX))
                        .child(img(ImageSource::Image(Arc::new(Image::from_bytes(
                            ImageFormat::Png,
                            bytes.to_vec(),
                        )))))
                        .into_any_element(),
                )
                .into_any_element(),
        )
        .into_any_element()
}

/// Preserved source + dimmed status chip (rendering / degraded).
fn status_block(text: &str, chip: &str, ctx: &Ctx, mb: f32) -> AnyElement {
    div()
        .mb(px(mb))
        .child(code_chrome(None, text, ctx))
        .child(
            div()
                .pt(px(4.0))
                .text_size(px(12.5))
                .text_color(rgb(ctx.pal.ink_dim))
                .child(chip.to_string()),
        )
        .into_any_element()
}

/// Blockquote: 3px bar + indented content column (bar via a fixed-width
/// flex child, no border API needed).
fn blockquote(children: &[Block], ctx: &Ctx) -> AnyElement {
    let inner = Ctx {
        pal: ctx.pal,
        mono: ctx.mono,
        diagrams: ctx.diagrams,
        surfaces: ctx.surfaces,
        tight: false,
    };
    let mut column = div()
        .flex()
        .flex_col()
        .flex_1()
        .pl(px(16.0))
        .text_color(rgb(ctx.pal.quote_ink));
    for block in children {
        column = column.child(block_element(block, &inner));
    }
    div()
        .mb(px(PARA_MB))
        .flex()
        .flex_row()
        .child(
            div()
                .w(px(3.0))
                .flex_none()
                .bg(rgb(ctx.pal.quote_bar))
                .rounded(px(2.0)),
        )
        .child(column.into_any_element())
        .into_any_element()
}

/// List: marker column (bullet / number / task checkbox) + content
/// column per item; nested lists recurse through the item content.
fn list_element(list: &Block, ctx: &Ctx) -> AnyElement {
    let Block::List {
        ordered,
        start,
        items,
        ..
    } = list
    else {
        return div().into_any_element();
    };
    let tight_ctx = Ctx {
        pal: ctx.pal,
        mono: ctx.mono,
        diagrams: ctx.diagrams,
        surfaces: ctx.surfaces,
        tight: true,
    };
    let mut column = div().flex().flex_col();
    for (index, item) in items.iter().enumerate() {
        column = column.child(list_item_row(item, *ordered, *start, index, &tight_ctx));
    }
    let mb = if ctx.tight { 12.0 } else { PARA_MB };
    column.mb(px(mb)).into_any_element()
}

/// One list item row: marker + content blocks.
fn list_item_row(
    item: &ListItem,
    ordered: bool,
    start: Option<u64>,
    index: usize,
    ctx: &Ctx,
) -> AnyElement {
    let mut row = div().flex().flex_row().items_baseline();
    match item.task {
        Some(checked) => {
            row = row.child(task_checkbox(checked, ctx).mt(px(7.0)).mr(px(8.0)));
        }
        None => {
            let marker = if ordered {
                format!("{}.", start.unwrap_or(1) + index as u64)
            } else {
                "\u{2022}".to_string() // •
            };
            row = row
                .child(div().text_color(rgb(ctx.pal.ink_dim)).mr(px(8.0)).child(marker));
        }
    }
    let mut content = div().flex_1().flex().flex_col();
    for block in &item.blocks {
        content = content.child(block_element(block, ctx));
    }
    row.child(content.into_any_element()).into_any_element()
}

/// GFM task checkbox: a 15px square with a 1px border (background-padding
/// trick) and an accent check mark when checked.
fn task_checkbox(checked: bool, ctx: &Ctx) -> Div {
    let inner = if checked {
        div()
            .w_full()
            .h_full()
            .bg(rgb(ctx.pal.bg))
            .rounded(px(2.0))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .text_size(px(10.0))
                    .text_color(rgb(ctx.pal.accent))
                    .font_weight(FontWeight::BOLD)
                    .child("\u{2713}"), // ✓
            )
    } else {
        div()
            .w_full()
            .h_full()
            .bg(rgb(ctx.pal.bg))
            .rounded(px(2.0))
    };
    div()
        .w(px(15.0))
        .h(px(15.0))
        .bg(rgb(ctx.pal.quote_bar))
        .p(px(1.0))
        .rounded(px(3.0))
        .flex_none()
        .child(inner)
}

/// GFM table: equal-width cells on a hairline grid (1px gaps over the
/// border color), header row bold on a subtle wash, per-column alignment
/// from the delimiter row.
fn table_element(table: &Block, ctx: &Ctx) -> AnyElement {
    let Block::Table { aligns, rows, .. } = table else {
        return div().into_any_element();
    };
    let mb = if ctx.tight { 12.0 } else { PARA_MB };
    let mut grid = div()
        .mb(px(mb))
        .bg(rgb(ctx.pal.border))
        .p(px(1.0))
        .rounded(px(6.0))
        .flex()
        .flex_col();
    for row in rows {
        let mut row_div = div().flex().flex_row().w_full().mb(px(1.0));
        for (column, cell) in row.cells.iter().enumerate() {
            let align = aligns.get(column).copied().unwrap_or(Align::None);
            let mut cell_div = div()
                .flex_1()
                .flex()
                .flex_col()
                .px(px(12.0))
                .py(px(8.0))
                .bg(if row.header {
                    rgb(ctx.pal.table_head_bg)
                } else {
                    rgb(ctx.pal.bg)
                });
            cell_div = match align {
                Align::Center => cell_div.items_center(),
                Align::Right => cell_div.items_end(),
                Align::None | Align::Left => cell_div.items_start(),
            };
            if row.header {
                cell_div = cell_div.font_weight(FontWeight::BOLD);
            }
            let content: AnyElement = if !cell.blocks.is_empty() {
                let mut column_div = div().w_full().flex().flex_col();
                for block in &cell.blocks {
                    column_div = column_div.child(block_element(block, ctx));
                }
                column_div.into_any_element()
            } else {
                inline_runs(&cell.inlines, ctx, false).into_any_element()
            };
            cell_div = cell_div.child(content);
            row_div = row_div.child(cell_div.into_any_element());
        }
        grid = grid.child(row_div.into_any_element());
    }
    grid.into_any_element()
}

// ----- inlines -----

/// A run of inline elements on one wrapping row. `fill` sizes the row to
/// the container (paragraphs, headings); fit-mode rows shrink to content
/// so table-cell alignment can center/end them.
fn inline_runs(children: &[Inline], ctx: &Ctx, fill: bool) -> Div {
    let mut row = div().flex().flex_row().flex_wrap().items_baseline();
    if fill {
        row = row.w_full();
    }
    for inline in children {
        row = row.child(inline_element(inline, ctx));
    }
    row
}

/// One inline run as a flex chip.
fn inline_element(inline: &Inline, ctx: &Ctx) -> AnyElement {
    match inline {
        Inline::Text(text) => div().child(text.clone()).into_any_element(),
        Inline::Code(text) => div()
            .bg(rgb(ctx.pal.code_bg))
            .text_color(rgb(ctx.pal.code_ink))
            .font_family(ctx.mono.clone())
            .text_size(px(MONO_SIZE))
            .px(px(4.0))
            .rounded(px(4.0))
            .child(text.clone())
            .into_any_element(),
        // Issue #5: inline math renders as a small PNG pinned to the
        // body line height (gpui scales the width to the aspect
        // ratio); while it renders — or when the engine rejects it —
        // the raw `$src$` stays visible as a code-style chip. Issue
        // #24: a rejected formula also shows the engine's message
        // next to the chip, on the same inline row.
        Inline::Math(text) => {
            let chip = div()
                .bg(rgb(ctx.pal.code_bg))
                .text_color(rgb(ctx.pal.code_ink))
                .font_family(ctx.mono.clone())
                .text_size(px(MONO_SIZE))
                .px(px(4.0))
                .rounded(px(4.0))
                .child(format!("${text}$"));
            match ctx.surfaces.view(SurfaceKind::MathInline, text) {
                RenderView::Image(bytes) => img(ImageSource::Image(Arc::new(Image::from_bytes(
                    ImageFormat::Png,
                    bytes.to_vec(),
                ))))
                .h(px(24.0))
                .into_any_element(),
                RenderView::Pending => chip.into_any_element(),
                RenderView::Failed(msg) => div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(4.0))
                    .child(chip)
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(rgb(ctx.pal.ink_dim))
                            .child(msg),
                    )
                    .into_any_element(),
            }
        }
        // CommonMark: a soft break reflows as a space — the chip keeps
        // its width so neighbouring words never collide, and the flex
        // row can still wrap there. Only a hard break forces the line,
        // via the full-width zero-height spacer.
        Inline::SoftBreak => div().flex_shrink_0().child(" ").into_any_element(),
        Inline::HardBreak => div().w_full().into_any_element(),
        Inline::Emphasis(children) => {
            inline_container(children, ctx).italic().into_any_element()
        }
        Inline::Strong(children) => inline_container(children, ctx)
            .font_weight(FontWeight::BOLD)
            .into_any_element(),
        Inline::Strikethrough(children) => {
            inline_container(children, ctx).line_through().into_any_element()
        }
        Inline::Link { children, .. } => {
            inline_container(children, ctx)
                .text_color(rgb(ctx.pal.accent))
                .underline()
                .into_any_element()
        }
        Inline::Image { alt, .. } => {
            let label = if alt.is_empty() {
                "[image]".to_string()
            } else {
                format!("[image: {alt}]")
            };
            div()
                .text_color(rgb(ctx.pal.ink_dim))
                .child(label)
                .into_any_element()
        }
        Inline::RawHtml(html) => div()
            .font_family(ctx.mono.clone())
            .text_size(px(12.5))
            .text_color(rgb(ctx.pal.ink_dim))
            .child(html.clone())
            .into_any_element(),
    }
}

/// A non-wrapping inline container (emphasis / strong / strike / link)
/// around its children.
fn inline_container(children: &[Inline], ctx: &Ctx) -> Div {
    let mut container = div().flex().flex_row();
    for inline in children {
        container = container.child(inline_element(inline, ctx));
    }
    container
}

#[cfg(test)]
mod tests {
    use super::{highlighted_runs, Run};

    fn texts(runs: &[Run]) -> String {
        runs.iter().map(|r| r.text.as_str()).collect()
    }

    #[test]
    fn missing_info_renders_plain() {
        let runs = highlighted_runs("# heading\n", None, 0x111111, false);
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].color, 0x111111);
        assert_eq!(runs[0].text, "# heading\n");
    }

    #[test]
    fn unknown_language_falls_back_to_plain() {
        let runs = highlighted_runs("whatever()", Some("nosuchlang-zzz"), 0x222222, true);
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].color, 0x222222);
        assert_eq!(runs[0].text, "whatever()");
    }

    #[test]
    fn known_language_highlighted_case_insensitively() {
        // Name, capitalized name, and file extension all resolve.
        for token in ["rust", "Rust", "rs"] {
            let runs =
                highlighted_runs("fn main() {\n    let x = 1;\n}\n", Some(token), 0x000000, false);
            assert!(runs.len() > 1, "token {token}: expected multiple runs");
            assert!(
                runs.iter().any(|r| r.color != 0x000000),
                "token {token}: expected a theme color"
            );
        }
    }

    #[test]
    fn runs_reconstruct_the_source_exactly() {
        let text = "fn main() {}\nlet y = 2;\n";
        let runs = highlighted_runs(text, Some("rust"), 0x000000, false);
        assert_eq!(texts(&runs), text);
    }

    #[test]
    fn info_string_uses_only_its_first_token() {
        // "rust doubled" still highlights as Rust (first token wins).
        let runs = highlighted_runs("fn main() {}", Some("rust doubled"), 0x000000, false);
        assert!(runs.len() > 1);
    }
}
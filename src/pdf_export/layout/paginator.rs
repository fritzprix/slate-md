//! The page-breaking paginator: flow context, anchors, and the block
//! orchestration plus the `layout` entry point (split out of the
//! `layout` module root).

use super::inline::{collect_inlines, plain_style, wrap_segs};
use super::*;
use crate::markdown::{Align, Block, Inline, ListItem, TableRow};
use crate::pdf_export::fonts::{StyleKey, font_book};
use crate::pdf_export::{DiagramKind, DiagramOutcome, PdfPalette};
use std::path::{Path, PathBuf};

// ----- the paginator -----

struct Paginator<'a> {
    palette: &'a PdfPalette,
    page_w: f32,
    page_h: f32,
    left: f32,
    right: f32,
    top: f32,
    bottom: f32,
    y: f32,
    page_idx: usize,
    pages: Vec<Vec<Op>>,
    cache: DiagramCache,
    header_footer: bool,
    title: String,
    base_dir: Option<PathBuf>,
    /// Issue #170 (REQ-004): the `remote_images` setting at export
    /// time — rides every [`collect_inlines`] call to the image
    /// decode, exactly like `base_dir` rides the local resolution.
    remote_images: bool,
    /// The background region currently open, if any. [`Paginator::ensure`]
    /// closes and re-opens it across every page break automatically.
    seg_anchor: Option<Anchor>,
}

impl<'a> Paginator<'a> {
    fn new(
        palette: &'a PdfPalette,
        page: (f32, f32),
        margins: [f32; 4],
        header_footer: bool,
        title: &str,
        base_dir: Option<&Path>,
        remote_images: bool,
    ) -> Self {
        let (page_w, page_h) = page;
        let [mt, mr, mb, ml] = margins;
        Self {
            palette,
            page_w,
            page_h,
            left: ml,
            right: page_w - mr,
            top: mt,
            bottom: page_h - mb,
            y: mt,
            page_idx: 0,
            pages: Vec::new(),
            cache: DiagramCache::new(),
            header_footer,
            title: title.to_string(),
            base_dir: base_dir.map(Path::to_path_buf),
            remote_images,
            seg_anchor: None,
        }
    }

    // ----- page mechanics -----

    /// Page-breaks when `h` no longer fits, but never leaves an empty
    /// page behind (a block taller than a page starts on it anyway).
    fn ensure(&mut self, h: f32) {
        // A page holding only its background counts as empty: the
        // first block of a document never pushes a blank page.
        let current_empty = self
            .pages
            .get(self.page_idx)
            .map_or(true, |ops| ops.len() <= 1);
        if self.y + h > self.bottom && !current_empty {
            let overflow_y = self.y;
            self.pages.push(Vec::new());
            self.page_idx = self.pages.len() - 1;
            self.y = self.top;
            self.paint_bg();
            if let Some(mut anchor) = self.seg_anchor.take() {
                self.anchor_segment(&anchor, overflow_y);
                anchor.page = self.page_idx;
                // Index 1: the segment sits above the page background.
                anchor.index = 1;
                anchor.y_start = self.top;
                self.seg_anchor = Some(anchor);
            }
        }
    }

    /// Paints the palette background over the full page — the first op
    /// of every page, so every later op layers above it.
    fn paint_bg(&mut self) {
        self.push(Op::FillRect {
            x: 0.0,
            y: 0.0,
            w: self.page_w,
            h: self.page_h,
            color: self.palette.bg,
        });
    }

    fn anchor_open(&mut self, kind: AnchorKind, x: f32, w: f32) {
        self.seg_anchor = Some(Anchor {
            page: self.page_idx,
            index: self.pages[self.page_idx].len(),
            y_start: self.y,
            x,
            w,
            kind,
        });
    }

    /// Inserts the segment covering `[a.y_start, y_end)` at the
    /// recorded index so the background keeps its z-order beneath the
    /// page's text.
    fn anchor_segment(&mut self, a: &Anchor, y_end: f32) {
        let h = y_end - a.y_start;
        if h <= 0.5 {
            return;
        }
        let Some(page) = self.pages.get_mut(a.page) else {
            return;
        };
        let idx = a.index.min(page.len());
        match a.kind {
            AnchorKind::CodeBox => {
                page.insert(
                    idx,
                    Op::FillRect {
                        x: a.x,
                        y: a.y_start,
                        w: a.w,
                        h,
                        color: self.palette.pre_bg,
                    },
                );
                page.insert(
                    idx + 1,
                    Op::StrokeRect {
                        x: a.x,
                        y: a.y_start,
                        w: a.w,
                        h,
                        color: self.palette.pre_border,
                        line_pt: PRE_BORDER_PT,
                    },
                );
            }
            AnchorKind::QuoteBar => {
                page.insert(
                    idx,
                    Op::FillRect {
                        x: a.x,
                        y: a.y_start,
                        w: a.w,
                        h,
                        color: self.palette.quote_bar,
                    },
                );
            }
        }
    }

    fn anchor_close(&mut self) {
        if let Some(anchor) = self.seg_anchor.take() {
            self.anchor_segment(&anchor, self.y);
        }
    }

    fn push(&mut self, op: Op) {
        if let Some(page) = self.pages.get_mut(self.page_idx) {
            page.push(op);
        }
    }

    // ----- block dispatch -----

    fn run(
        &mut self,
        blocks: &[Block],
        resolve: &mut dyn FnMut(DiagramKind, &str) -> DiagramOutcome,
    ) {
        self.pages.push(Vec::new());
        self.paint_bg();
        let ctx = Ctx {
            left: self.left,
            right: self.right,
            tight: false,
            ink: self.palette.ink,
        };
        for block in blocks {
            self.block(block, ctx, resolve);
        }
        let total = self.pages.len().max(1);
        if self.header_footer {
            self.finalize(total);
        }
    }

    fn block(
        &mut self,
        block: &Block,
        ctx: Ctx,
        resolve: &mut dyn FnMut(DiagramKind, &str) -> DiagramOutcome,
    ) {
        match block {
            Block::Paragraph { children, .. } => self.paragraph(children, ctx, resolve),
            Block::Heading {
                level, children, ..
            } => self.heading(*level, children, ctx, resolve),
            Block::CodeBlock { info, text, .. } => {
                if let Some(kind) = info_kind(info) {
                    self.diagram(kind, text, ctx, resolve);
                } else {
                    self.code_block(text, ctx);
                }
            }
            Block::BlockQuote { children, .. } => self.quote(children, ctx, resolve),
            Block::List {
                ordered,
                start,
                items,
                ..
            } => {
                self.list(*ordered, *start, items, ctx, resolve);
            }
            Block::Table { aligns, rows, .. } => self.table(aligns, rows, ctx, resolve),
            Block::Rule { .. } => {
                self.ensure(RULE_GAP);
                self.push(Op::Line {
                    x1: ctx.left,
                    y1: self.y + 2.0,
                    x2: ctx.right,
                    y2: self.y + 2.0,
                    color: self.palette.border,
                    line_pt: TABLE_GRID_PT,
                });
                self.y += RULE_GAP;
            }
            Block::HtmlBlock { text, .. } => self.dim_source(text, ctx),
            Block::MathBlock { text, .. } => {
                self.diagram(DiagramKind::MathDisplay, text, ctx, resolve);
            }
        }
    }

    // ----- text blocks -----

    fn collect(
        &mut self,
        inlines: &[Inline],
        style: SegStyle,
        ink: u32,
        resolve: &mut dyn FnMut(DiagramKind, &str) -> DiagramOutcome,
    ) -> Vec<Seg> {
        let mut segs = Vec::new();
        collect_inlines(
            inlines,
            style,
            self.palette,
            ink,
            &mut segs,
            &mut self.cache,
            resolve,
            self.base_dir.as_deref(),
            self.remote_images,
        );
        segs
    }

    /// Emits placed lines at the cursor, page-breaking between lines.
    fn emit_lines(&mut self, lines: &[PlacedLine], base: f32) {
        for line in lines {
            let h = line.height();
            self.ensure(h);
            let baseline = self.y + BASELINE * base;
            for item in &line.items {
                match item {
                    PlacedItem::Text {
                        x,
                        text,
                        key,
                        size,
                        color,
                        width,
                        underline,
                        strike,
                        chip,
                    } => {
                        self.push(Op::Text {
                            x: *x,
                            baseline,
                            size: *size,
                            color: *color,
                            key: *key,
                            text: text.clone(),
                            width: *width,
                            underline: *underline,
                            strike: *strike,
                            chip: *chip,
                        });
                    }
                    PlacedItem::Image { x, w, h, png } => {
                        // The image floats on the baseline with a small
                        // descender overhang.
                        self.push(Op::Image {
                            x: *x,
                            y: baseline - h + IMG_DESCENT * base,
                            w: *w,
                            h: *h,
                            png: png.clone(),
                        });
                    }
                    PlacedItem::Break => {}
                }
            }
            self.y += h;
        }
    }

    fn paragraph(
        &mut self,
        children: &[Inline],
        ctx: Ctx,
        resolve: &mut dyn FnMut(DiagramKind, &str) -> DiagramOutcome,
    ) {
        let segs = self.collect(children, plain_style(), ctx.ink, resolve);
        let lines = wrap_segs(&segs, ctx.left, ctx.right);
        self.emit_lines(&lines, BODY_PT);
        self.y += ctx.para_mb();
    }

    fn heading(
        &mut self,
        level: u32,
        children: &[Inline],
        ctx: Ctx,
        resolve: &mut dyn FnMut(DiagramKind, &str) -> DiagramOutcome,
    ) {
        let idx = (level.saturating_sub(1)).min(5) as usize;
        let size = HEAD_SIZES[idx];
        // Keep-with-next: the heading and the first line below it stay
        // on the same page.
        self.ensure(HEAD_MT[idx] + size * HEAD_LINE_H + HEAD_MB[idx] + BODY_PT * LINE_H);
        self.y += HEAD_MT[idx];
        let mut style = plain_style();
        style.bold = true;
        let mut segs = self.collect(children, style, ctx.ink, resolve);
        // Headings are bold regardless of source emphasis.
        for seg in &mut segs {
            seg.key = StyleKey::body(true, seg.key.italic);
            seg.size = size;
        }
        let lines = wrap_segs(&segs, ctx.left, ctx.right);
        self.emit_lines(&lines, size);
        self.y += HEAD_MB[idx];
    }

    fn code_block(&mut self, text: &str, ctx: Ctx) {
        let key = StyleKey::mono(false, false);
        let book = font_book();
        let line_h = MONO_PT * LINE_H;
        let inner_left = ctx.left + CODE_PAD;
        let inner_right = ctx.right - CODE_PAD;
        let raw_lines: Vec<&str> = if text.is_empty() {
            vec![""]
        } else {
            text.lines().collect()
        };
        let truncated: Vec<String> = raw_lines
            .iter()
            .map(|line| truncate_to(line, key, MONO_PT, inner_right - inner_left, book))
            .collect();

        // The first line must fit, or the whole box moves to a new
        // page; a box taller than a page still starts there.
        self.ensure(line_h + CODE_PAD);
        self.anchor_open(AnchorKind::CodeBox, ctx.left, ctx.right - ctx.left);
        self.y += CODE_PAD;
        for line in &truncated {
            self.ensure(line_h);
            let baseline = self.y + BASELINE * MONO_PT;
            let width = book.text_width(key, line, MONO_PT);
            if !line.is_empty() {
                self.push(Op::Text {
                    x: inner_left,
                    baseline,
                    size: MONO_PT,
                    color: self.palette.code_ink,
                    key,
                    text: line.clone(),
                    width,
                    underline: false,
                    strike: false,
                    chip: false,
                });
            }
            self.y += line_h;
        }
        self.y += CODE_PAD;
        self.anchor_close();
        self.y += ctx.para_mb();
    }

    fn quote(
        &mut self,
        children: &[Block],
        ctx: Ctx,
        resolve: &mut dyn FnMut(DiagramKind, &str) -> DiagramOutcome,
    ) {
        self.anchor_open(AnchorKind::QuoteBar, ctx.left + 2.0, QUOTE_BAR_PT);
        let inner = Ctx {
            left: ctx.left + QUOTE_INDENT,
            right: (ctx.right - QUOTE_INDENT).max(ctx.left + QUOTE_INDENT + 40.0),
            tight: ctx.tight,
            ink: self.palette.quote_ink,
        };
        for child in children {
            self.block(child, inner, resolve);
        }
        self.anchor_close();
        self.y += ctx.para_mb();
    }

    fn list(
        &mut self,
        ordered: bool,
        start: Option<u64>,
        items: &[ListItem],
        ctx: Ctx,
        resolve: &mut dyn FnMut(DiagramKind, &str) -> DiagramOutcome,
    ) {
        let book = font_book();
        let bullet_key = StyleKey::body(false, false);
        let has_bullet = book.has_glyph(bullet_key, '\u{2022}');
        let number = start.unwrap_or(1);
        for (i, item) in items.iter().enumerate() {
            let marker_x = ctx.left;
            let text_x = ctx.left + LIST_HANG;
            let (marker, marker_color) = match item.task {
                Some(true) => ("[x]".to_string(), self.palette.accent),
                Some(false) => ("[ ]".to_string(), self.palette.ink_dim),
                None if ordered => (format!("{}.", number + i as u64), self.palette.ink_dim),
                None if has_bullet => ("\u{2022}".to_string(), self.palette.ink_dim),
                None => ("-".to_string(), self.palette.ink_dim),
            };
            self.ensure(BODY_PT * LINE_H + TIGHT_MB);
            let baseline = self.y + BASELINE * BODY_PT;
            let marker_width = book.text_width(bullet_key, &marker, BODY_PT);
            self.push(Op::Text {
                x: marker_x,
                baseline,
                size: BODY_PT,
                color: marker_color,
                key: bullet_key,
                text: marker,
                width: marker_width,
                underline: false,
                strike: false,
                chip: false,
            });
            let inner = Ctx {
                left: text_x,
                right: ctx.right,
                tight: true,
                ink: ctx.ink,
            };
            for child in &item.blocks {
                self.block(child, inner, resolve);
            }
            self.y += TIGHT_MB;
        }
        self.y += ctx.para_mb();
    }

    fn table(
        &mut self,
        aligns: &[Align],
        rows: &[TableRow],
        ctx: Ctx,
        resolve: &mut dyn FnMut(DiagramKind, &str) -> DiagramOutcome,
    ) {
        let ncols = rows.iter().map(|r| r.cells.len()).max().unwrap_or(0).max(1);
        let col_w = (ctx.right - ctx.left) / ncols as f32;

        // Measure every cell first: rows are atomic, so the row height
        // must be known before drawing any of it.
        struct PlacedRow {
            header: bool,
            cells: Vec<Vec<PlacedLine>>,
            height: f32,
        }
        let mut placed_rows: Vec<PlacedRow> = Vec::new();
        for row in rows {
            let mut cells: Vec<Vec<PlacedLine>> = Vec::new();
            let mut max_lines = 1usize;
            for (c, cell) in row.cells.iter().enumerate() {
                let left = ctx.left + c as f32 * col_w + CELL_PAD;
                let right = (ctx.left + (c as f32 + 1.0) * col_w - CELL_PAD).max(left + 8.0);
                let mut style = plain_style();
                if row.header {
                    style.bold = true;
                }
                let segs = self.collect(&cell.inlines, style, ctx.ink, resolve);
                let lines = wrap_segs(&segs, left, right);
                max_lines = max_lines.max(lines.len());
                cells.push(lines);
            }
            let height = max_lines as f32 * BODY_PT * LINE_H + 2.0 * ROW_PAD;
            placed_rows.push(PlacedRow {
                header: row.header,
                cells,
                height,
            });
        }

        for placed in &placed_rows {
            self.ensure(placed.height.min(self.bottom - self.top));
            let top = self.y;
            if placed.header {
                self.push(Op::FillRect {
                    x: ctx.left,
                    y: top,
                    w: ctx.right - ctx.left,
                    h: placed.height,
                    color: self.palette.table_head_bg,
                });
            }
            for (c, lines) in placed.cells.iter().enumerate() {
                let left = ctx.left + c as f32 * col_w + CELL_PAD;
                let align = aligns.get(c).copied().unwrap_or(Align::None);
                for (li, line) in lines.iter().enumerate() {
                    // Column alignment shifts the whole line inside
                    // the cell's text box.
                    let shift = match align {
                        Align::Center | Align::Right => {
                            let span = line.right(left) - left;
                            let free = (col_w - 2.0 * CELL_PAD - span).max(0.0);
                            if align == Align::Center {
                                free / 2.0
                            } else {
                                free
                            }
                        }
                        Align::None | Align::Left => 0.0,
                    };
                    let baseline =
                        top + ROW_PAD + li as f32 * BODY_PT * LINE_H + BASELINE * BODY_PT;
                    for item in &line.items {
                        match item {
                            PlacedItem::Text {
                                x,
                                text,
                                key,
                                size,
                                color,
                                width,
                                underline,
                                strike,
                                chip,
                            } => {
                                self.push(Op::Text {
                                    x: *x + shift,
                                    baseline,
                                    size: *size,
                                    color: *color,
                                    key: *key,
                                    text: text.clone(),
                                    width: *width,
                                    underline: *underline,
                                    strike: *strike,
                                    chip: *chip,
                                });
                            }
                            PlacedItem::Image { x, w, h, png } => {
                                self.push(Op::Image {
                                    x: *x + shift,
                                    y: baseline - h + IMG_DESCENT * BODY_PT,
                                    w: *w,
                                    h: *h,
                                    png: png.clone(),
                                });
                            }
                            PlacedItem::Break => {}
                        }
                    }
                }
            }
            // The 1pt grid: every cell gets its own hairline rect, so
            // the table reads as a grid even when rows page-break.
            for c in 0..=ncols {
                let x = ctx.left + c as f32 * col_w;
                self.push(Op::Line {
                    x1: x,
                    y1: top,
                    x2: x,
                    y2: top + placed.height,
                    color: self.palette.border,
                    line_pt: TABLE_GRID_PT,
                });
            }
            self.push(Op::Line {
                x1: ctx.left,
                y1: top + placed.height,
                x2: ctx.right,
                y2: top + placed.height,
                color: self.palette.border,
                line_pt: TABLE_GRID_PT,
            });
            self.y = top + placed.height;
        }
        self.y += ctx.para_mb();
    }

    fn dim_source(&mut self, text: &str, ctx: Ctx) {
        let key = StyleKey::mono(false, false);
        let book = font_book();
        let line_h = MONO_PT * LINE_H;
        for line in text.lines() {
            let clipped = truncate_to(line, key, MONO_PT, ctx.right - ctx.left, book);
            let clipped_width = book.text_width(key, &clipped, MONO_PT);
            self.ensure(line_h);
            self.push(Op::Text {
                x: ctx.left,
                baseline: self.y + BASELINE * MONO_PT,
                size: MONO_PT,
                color: self.palette.ink_dim,
                key,
                text: clipped,
                width: clipped_width,
                underline: false,
                strike: false,
                chip: false,
            });
            self.y += line_h;
        }
        self.y += ctx.para_mb();
    }

    // ----- diagrams -----

    fn diagram(
        &mut self,
        kind: DiagramKind,
        source: &str,
        ctx: Ctx,
        resolve: &mut dyn FnMut(DiagramKind, &str) -> DiagramOutcome,
    ) {
        match self.cache.get(kind, source, resolve) {
            CachedDiagram::Png(decoded) => {
                let w_pt = (decoded.width.max(1) as f32) * IMG_PX_TO_PT;
                let h_pt = (decoded.height.max(1) as f32) * IMG_PX_TO_PT;
                let avail_w = ctx.right - ctx.left;
                // Fit the width first, then the height: page-break for
                // a tall image, and scale it down only when it is
                // taller than a full page.
                let mut scale = (1.0f32).min(avail_w / w_pt);
                self.ensure((h_pt * scale).min(self.bottom - self.top) + IMG_GAP);
                let avail_h = self.bottom - self.y;
                if h_pt * scale > avail_h && avail_h > 0.0 {
                    scale = avail_h / h_pt;
                }
                let (w, h) = (w_pt * scale, h_pt * scale);
                self.push(Op::Image {
                    x: ctx.left,
                    y: self.y,
                    w,
                    h,
                    png: decoded,
                });
                self.y += h + IMG_GAP;
            }
            CachedDiagram::Failed(reason) => self.failed_box(&reason, source, ctx),
        }
    }

    /// A failed diagram degrades in place: the source in a bordered
    /// box with the engine's reason line above it (AC: one bad diagram
    /// never aborts the export).
    fn failed_box(&mut self, reason: &str, source: &str, ctx: Ctx) {
        let key = StyleKey::mono(false, false);
        let book = font_book();
        let line_h = MONO_PT * LINE_H;
        let inner_left = ctx.left + CODE_PAD;
        let inner_right = ctx.right - CODE_PAD;

        let mut lines: Vec<(String, u32)> = Vec::new();
        for line in reason.lines() {
            lines.push((
                truncate_to(line, key, MONO_PT, inner_right - inner_left, book),
                self.palette.ink_dim,
            ));
        }
        lines.push((String::new(), self.palette.ink));
        for line in source.lines() {
            lines.push((
                truncate_to(line, key, MONO_PT, inner_right - inner_left, book),
                self.palette.ink,
            ));
        }

        self.ensure(line_h + CODE_PAD);
        self.anchor_open(AnchorKind::CodeBox, ctx.left, ctx.right - ctx.left);
        self.y += CODE_PAD;
        for (text, color) in &lines {
            self.ensure(line_h);
            if !text.is_empty() {
                self.push(Op::Text {
                    x: inner_left,
                    baseline: self.y + BASELINE * MONO_PT,
                    size: MONO_PT,
                    color: *color,
                    key,
                    text: text.clone(),
                    width: book.text_width(key, text, MONO_PT),
                    underline: false,
                    strike: false,
                    chip: false,
                });
            }
            self.y += line_h;
        }
        self.y += CODE_PAD;
        self.anchor_close();
        self.y += ctx.para_mb();
    }

    // ----- header / footer -----

    fn finalize(&mut self, total: usize) {
        let title = crate::pdf_options::ellipsize(&self.title, 90);
        let key = StyleKey::body(false, false);
        let book = font_book();
        for (i, page) in self.pages.iter_mut().enumerate() {
            // Filename header, top-left in the top margin.
            if !title.is_empty() {
                page.push(Op::Text {
                    x: self.left,
                    baseline: self.top - 10.0,
                    size: HF_PT,
                    color: self.palette.ink_dim,
                    key,
                    text: title.clone(),
                    width: book.text_width(key, &title, HF_PT),
                    underline: false,
                    strike: false,
                    chip: false,
                });
            }
            // "N / M" page footer, bottom-center.
            let footer = format!("{} / {}", i + 1, total);
            let width = book.text_width(key, &footer, HF_PT);
            page.push(Op::Text {
                x: (self.page_w - width) / 2.0,
                baseline: self.bottom + 16.0,
                size: HF_PT,
                color: self.palette.ink_dim,
                key,
                text: footer,
                width,
                underline: false,
                strike: false,
                chip: false,
            });
        }
    }
}

/// The diagram kind a fence info string selects (first-token match,
/// case-sensitive — the same rule as `surfaces::is_mermaid`).
fn info_kind(info: &Option<String>) -> Option<DiagramKind> {
    let first = info.as_deref()?.split_whitespace().next()?;
    match first {
        "mermaid" => Some(DiagramKind::Mermaid),
        "plantuml" => Some(DiagramKind::PlantUml),
        _ => None,
    }
}

/// Clips `text` to `max_w` points, dropping whole trailing characters
/// (PDF pages do not scroll, so overflow would bleed past the margin).
fn truncate_to(
    text: &str,
    key: StyleKey,
    size: f32,
    max_w: f32,
    book: &crate::pdf_export::fonts::FontBook,
) -> String {
    if book.text_width(key, text, size) <= max_w {
        return text.to_string();
    }
    let mut out = String::new();
    let mut w = 0.0;
    for ch in text.chars() {
        let adv = book.advance(key, ch, size);
        if w + adv > max_w {
            break;
        }
        w += adv;
        out.push(ch);
    }
    out
}

/// Lays `blocks` out into per-page op lists. `margins` is
/// `[top, right, bottom, left]` in points; `title` feeds the optional
/// header. Diagram resolution is injected and memoized per
/// `(kind, source)`.
pub(crate) fn layout(
    blocks: &[Block],
    palette: &PdfPalette,
    page: (f32, f32),
    margins: [f32; 4],
    header_footer: bool,
    title: &str,
    resolve: &mut dyn FnMut(DiagramKind, &str) -> DiagramOutcome,
    base_dir: Option<&Path>,
    // Issue #170 (REQ-004): the `remote_images` setting — remote
    // image sources fetch only while it is on (the fetch runs on
    // the export worker thread).
    remote_images: bool,
) -> Vec<Vec<Op>> {
    let mut paginator = Paginator::new(
        palette,
        page,
        margins,
        header_footer,
        title,
        base_dir,
        remote_images,
    );
    paginator.run(blocks, resolve);
    paginator.pages
}

//! Issue #135: the offline pure-Rust PDF export engine (design
//! `render-theming-pdf` §5.5, "direct minimal PDF 1.7 writer").
//!
//! `export_pdf` takes parsed markdown blocks plus a palette and a
//! diagram-resolution callback, lays the document out into pages
//! ([`layout`]), and serializes a complete PDF 1.7 file: Type 3 fonts
//! auto-subset to the document's exact character set ([`fonts`]), PNG
//! diagrams embedded through [`png`], and classic xref tables
//! ([`pdfdoc`]). No JVM, no network, no C toolchain — the whole engine
//! is pure logic over in-memory buffers.
//!
//! The GPUI glue (save dialog, background worker, toast) lives in
//! [`crate::app::pdf_flow`]; this module never touches the window
//! system.

pub(crate) mod fonts;
pub(crate) mod layout;
pub(crate) mod pdfdoc;
pub(crate) mod png;

#[cfg(test)]
mod tests;

use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::markdown::Block;
use crate::pdf_options::{PaperSize, PdfMargins, PdfOptions};

use fonts::{StyleKey, font_book};
use layout::{Op, layout};
use pdfdoc::{PdfDoc, escape_string};

// ----- public API -----

/// A diagram surface the engine needs rendered to PNG. The glue maps
/// these onto the same pure-Rust renderers the preview uses
/// (Mermaid/math through [`crate::surfaces`], PlantUML through the
/// native pipeline).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum DiagramKind {
    Mermaid,
    PlantUml,
    MathInline,
    MathDisplay,
}

/// One diagram's resolution result: PNG bytes, or the engine's own
/// failure reason (the document degrades that one diagram in place).
pub(crate) enum DiagramOutcome {
    Png(Vec<u8>),
    Failed(String),
}

/// The print palette: pure data mirroring
/// [`markdown_render::palette::Palette`]'s fields one-for-one, so the
/// engine stays testable without GPUI theme plumbing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PdfPalette {
    pub bg: u32,
    pub ink: u32,
    pub ink_dim: u32,
    pub accent: u32,
    pub code_bg: u32,
    pub code_ink: u32,
    pub pre_bg: u32,
    pub pre_border: u32,
    pub quote_bar: u32,
    pub quote_ink: u32,
    pub border: u32,
    pub table_head_bg: u32,
}

impl PdfPalette {
    /// The built-in light print palette (design decision #5's default):
    /// a field-for-field mirror of [`markdown_render`]'s `Palette::light`.
    pub(crate) fn light() -> Self {
        Self {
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

    /// The app's active theme, mapped one-for-one (decision #5's
    /// second option).
    pub(crate) fn from_render_palette(p: &crate::markdown_render::Palette) -> Self {
        Self {
            bg: p.bg,
            ink: p.ink,
            ink_dim: p.ink_dim,
            accent: p.accent,
            code_bg: p.code_bg,
            code_ink: p.code_ink,
            pre_bg: p.pre_bg,
            pre_border: p.pre_border,
            quote_bar: p.quote_bar,
            quote_ink: p.quote_ink,
            border: p.border,
            table_head_bg: p.table_head_bg,
        }
    }
}

/// Everything `export_pdf` needs: the parsed document, the persisted
/// options, the title for the PDF `/Info` metadata and optional
/// header, the output palette, and the diagram resolver.
pub(crate) struct ExportRequest<'a> {
    pub blocks: &'a [Block],
    pub options: &'a PdfOptions,
    pub title: &'a str,
    pub palette: PdfPalette,
    pub resolve: &'a mut dyn FnMut(DiagramKind, &str) -> DiagramOutcome,
    /// Issue #169: document directory for relative image paths;
    /// `None` resolves against the process CWD (unsaved buffer).
    pub base_dir: Option<&'a Path>,
    /// Issue #170 (REQ-004): the `remote_images` setting — remote
    /// image sources fetch only while it is on, the same gate the
    /// preview engine applies (the fetch runs on the export worker).
    pub remote_images: bool,
}

/// A finished export: the serialized PDF and its page count (the
/// toast reports both).
pub(crate) struct PdfExport {
    pub bytes: Vec<u8>,
    pub pages: usize,
}

/// An unrecoverable export failure (the toast reports the message).
#[derive(Debug)]
pub(crate) struct ExportError(pub String);

impl std::fmt::Display for ExportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::error::Error for ExportError {}

/// The paper geometry in points, rounded to 0.01pt: A4 is 210×297mm
/// and US Letter 215.9×279.4mm (design §5.5 / issue #134's option
/// model).
pub(crate) fn page_size(paper: PaperSize) -> (f32, f32) {
    let mm = |v: f32| (v * 72.0 / 25.4 * 100.0).round() / 100.0;
    match paper {
        PaperSize::A4 => (mm(210.0), mm(297.0)),
        PaperSize::Letter => (mm(215.9), mm(279.4)),
    }
}

/// One margin value in points for all four sides (design §5.5:
/// Narrow 12mm, Normal 20mm, Wide 28mm).
pub(crate) fn margin_pt(margins: PdfMargins) -> f32 {
    let mm = match margins {
        PdfMargins::Narrow => 12.0,
        PdfMargins::Normal => 20.0,
        PdfMargins::Wide => 28.0,
    };
    (mm as f32 * 72.0 / 25.4 * 100.0).round() / 100.0
}

/// Runs the full export: layout, then serialization. A failing
/// diagram never reaches here as an error — the layout degrades it in
/// place; [`ExportError`] is reserved for structural failures (a PNG
/// embed problem, which in practice means a decoder bug).
pub(crate) fn export_pdf(req: &mut ExportRequest<'_>) -> Result<PdfExport, ExportError> {
    let (page_w, page_h) = page_size(req.options.paper);
    let margin = margin_pt(req.options.margins);
    let pages = layout(
        req.blocks,
        &req.palette,
        (page_w, page_h),
        [margin, margin, margin, margin],
        req.options.header_footer,
        req.title,
        req.resolve,
        req.base_dir,
        req.remote_images,
    );
    let bytes = emit(&pages, &req.palette, (page_w, page_h), req.title)?;
    Ok(PdfExport {
        bytes,
        pages: pages.len().max(1),
    })
}

/// Writes `bytes` to `path` atomically: a temp sibling
/// (`{name}.{pid}-{seq}.tmp`) takes the full write, then a single
/// rename swaps it into place, so a reader never observes a partial
/// file and a crash leaves the previous export intact. A failed
/// rename removes the temp file (AC: no leftovers on failure).
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let tmp = parent.join(format!(
        "{name}.{}-{}.tmp",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::write(&tmp, bytes)?;
    match std::fs::rename(&tmp, path) {
        Ok(()) => Ok(()),
        Err(err) => {
            let _ = std::fs::remove_file(&tmp);
            Err(err)
        }
    }
}

// ----- emit -----

/// Formats a point value for dictionaries and streams: two decimals,
/// with a trailing `.00` stripped so `612.0` serializes as `612` and
/// `595.28` keeps its precision.
fn fmt_pt(v: f32) -> String {
    let s = format!("{v:.2}");
    match s.strip_suffix(".00") {
        Some(trimmed) => trimmed.to_string(),
        None => s,
    }
}

/// `r g b rg` / `r g b RG` for a 0xRRGGBB color.
fn color_ops(color: u32, suffix: &str) -> String {
    let r = ((color >> 16) & 0xff) as f32 / 255.0;
    let g = ((color >> 8) & 0xff) as f32 / 255.0;
    let b = (color & 0xff) as f32 / 255.0;
    format!("{r:.4} {g:.4} {b:.4} {suffix}\n")
}

/// One font-instance run: select `/F{n}` at `size` and show the byte
/// string. Instances whose ID is not in the resource table would be a
/// bug (the table is built from the same walk), so they serialize
/// nothing rather than panic.
fn emit_run(out: &mut String, table: &fonts::FontTable, object: u32, size: f32, bytes: &[u8]) {
    if let Some(index) = table.index_of(object) {
        out.push_str(&format!(
            "/F{} {} Tf ({}) Tj\n",
            index,
            fmt_pt(size),
            escape_string(bytes)
        ));
    }
}

/// Emits one [`Op::Text`]: the chip background, the text-mode and
/// skew synthesis for faux bold/italic, the character runs grouped by
/// font instance, and the underline / strikethrough rules.
#[allow(clippy::too_many_arguments)]
fn emit_text(
    out: &mut String,
    op: &Op,
    page_h: f32,
    table: &fonts::FontTable,
    palette: &PdfPalette,
) {
    let Op::Text {
        x,
        baseline,
        size,
        color,
        key,
        text,
        width,
        underline,
        strike,
        chip,
    } = op
    else {
        return;
    };
    let book = font_book();
    let (faux_bold, faux_italic) = book.faux(*key);
    let y = page_h - baseline;

    if *chip {
        // The inline-code pill sits behind the run.
        let chip_h = size * 1.32;
        let chip_y = baseline - size * 1.02;
        out.push_str(&color_ops(palette.code_bg, "rg"));
        out.push_str(&format!(
            "{} {} {} {} re f\n",
            fmt_pt(x - 2.0),
            fmt_pt(page_h - chip_y - chip_h),
            fmt_pt(width + 4.0),
            fmt_pt(chip_h)
        ));
    }

    out.push_str(&color_ops(*color, "rg"));
    out.push_str("BT\n");
    if faux_bold {
        // Faux bold: fill + stroke with a hairline of the text color
        // (text mode 2), the classic synthetic-bold recipe.
        out.push_str(&color_ops(*color, "RG"));
        out.push_str(&format!("{} w 2 Tr\n", fmt_pt(size * 0.04)));
    } else {
        out.push_str("0 Tr\n");
    }
    if faux_italic {
        // Faux italic: a 12° shear (tan 12° ≈ 0.2126) in the text
        // matrix — the standard oblique synthesis.
        out.push_str(&format!("1 0 0.2126 1 {} {} Tm\n", fmt_pt(*x), fmt_pt(y)));
    } else {
        out.push_str(&format!("1 0 0 1 {} {} Tm\n", fmt_pt(*x), fmt_pt(y)));
    }

    // Characters map to glyph codes; one style key can span several
    // Type 3 instances (the code-point instance plus fallback chunks),
    // so runs switch `/F{n}` mid-string.
    let mut current: Option<u32> = None;
    let mut bytes: Vec<u8> = Vec::new();
    for ch in text.chars() {
        match table.code(*key, ch) {
            Some((object, code)) => {
                if current != Some(object) {
                    if let (Some(object), false) = (current, bytes.is_empty()) {
                        emit_run(out, table, object, *size, &bytes);
                    }
                    current = Some(object);
                    bytes.clear();
                }
                bytes.push(code);
            }
            None => {
                if !bytes.is_empty() {
                    if let Some(object) = current {
                        emit_run(out, table, object, *size, &bytes);
                    }
                    bytes.clear();
                }
                current = None;
            }
        }
    }
    if !bytes.is_empty() {
        if let Some(object) = current {
            emit_run(out, table, object, *size, &bytes);
        }
    }
    out.push_str("ET\n");

    if *underline || *strike {
        out.push_str(&color_ops(*color, "RG"));
        out.push_str(&format!("{} w\n", fmt_pt((size * 0.06).max(0.5))));
        if *underline {
            let uy = y - 0.12 * size;
            out.push_str(&format!(
                "{} {} m {} {} l S\n",
                fmt_pt(*x),
                fmt_pt(uy),
                fmt_pt(*x + *width),
                fmt_pt(uy)
            ));
        }
        if *strike {
            let sy = y + 0.28 * size;
            out.push_str(&format!(
                "{} {} m {} {} l S\n",
                fmt_pt(*x),
                fmt_pt(sy),
                fmt_pt(*x + *width),
                fmt_pt(sy)
            ));
        }
    }
}

/// Serializes one page's ops into a content stream (top-down layout
/// coordinates flip to PDF space here: `y_pdf = page_h − y`).
fn page_content(
    page: &[Op],
    palette: &PdfPalette,
    page_h: f32,
    table: &fonts::FontTable,
    images: &HashMap<usize, EmittedImage>,
) -> Vec<u8> {
    let mut out = String::new();
    for op in page {
        match op {
            Op::FillRect { x, y, w, h, color } => {
                out.push_str(&color_ops(*color, "rg"));
                out.push_str(&format!(
                    "{} {} {} {} re f\n",
                    fmt_pt(*x),
                    fmt_pt(page_h - y - h),
                    fmt_pt(*w),
                    fmt_pt(*h)
                ));
            }
            Op::StrokeRect {
                x,
                y,
                w,
                h,
                color,
                line_pt,
            } => {
                out.push_str(&color_ops(*color, "RG"));
                out.push_str(&format!(
                    "{} w {} {} {} {} re S\n",
                    fmt_pt(*line_pt),
                    fmt_pt(*x),
                    fmt_pt(page_h - y - h),
                    fmt_pt(*w),
                    fmt_pt(*h)
                ));
            }
            Op::Line {
                x1,
                y1,
                x2,
                y2,
                color,
                line_pt,
            } => {
                out.push_str(&color_ops(*color, "RG"));
                out.push_str(&format!(
                    "{} w {} {} m {} {} l S\n",
                    fmt_pt(*line_pt),
                    fmt_pt(*x1),
                    fmt_pt(page_h - *y1),
                    fmt_pt(*x2),
                    fmt_pt(page_h - *y2)
                ));
            }
            Op::Text { .. } => emit_text(&mut out, op, page_h, table, palette),
            Op::Image { x, y, w, h, png } => {
                if let Some(image) = images.get(&(Arc::as_ptr(png) as usize)) {
                    out.push_str(&format!(
                        "q {} 0 0 {} {} {} cm {} Do Q\n",
                        fmt_pt(*w),
                        fmt_pt(*h),
                        fmt_pt(*x),
                        fmt_pt(page_h - y - h),
                        image.name
                    ));
                }
            }
        }
    }
    out.into_bytes()
}

/// One embedded image: its object ID and `/Im{n}` resource name.
struct EmittedImage {
    id: u32,
    name: String,
}

/// The full serialization: fonts, images, per-page content streams,
/// the shared resource dictionary, the page tree, catalog, and `/Info`
/// metadata, assembled through [`PdfDoc::build`].
fn emit(
    pages: &[Vec<Op>],
    palette: &PdfPalette,
    page: (f32, f32),
    title: &str,
) -> Result<Vec<u8>, ExportError> {
    let (page_w, page_h) = page;

    // 1. The exact character set per style slot.
    let mut used: HashMap<StyleKey, BTreeSet<char>> = HashMap::new();
    for page_ops in pages {
        for op in page_ops {
            if let Op::Text { key, text, .. } = op {
                used.entry(*key).or_default().extend(text.chars());
            }
        }
    }

    let mut doc = PdfDoc::new();
    let table = font_book().build_fonts(&mut doc, &used);

    // 2. Image objects, deduplicated by decoded-plane identity; the
    //    first-seen order fixes the `/Im{n}` resource names.
    let mut images: HashMap<usize, EmittedImage> = HashMap::new();
    for page_ops in pages {
        for op in page_ops {
            if let Op::Image { png, .. } = op {
                let ptr = Arc::as_ptr(png) as usize;
                if !images.contains_key(&ptr) {
                    let id = png::embed(&mut doc, png)
                        .map_err(|e| ExportError(format!("image embed failed: {e}")))?;
                    let index = images.len();
                    images.insert(
                        ptr,
                        EmittedImage {
                            id,
                            name: format!("/Im{index}"),
                        },
                    );
                }
            }
        }
    }

    // 3. One FlateDecode content stream per page.
    let mut content_ids: Vec<u32> = Vec::new();
    for page_ops in pages {
        let stream = page_content(page_ops, palette, page_h, &table, &images);
        content_ids.push(doc.add_stream("", &stream));
    }

    // 4. The shared resource dictionary: every font instance plus
    //    every image, under the names the streams reference.
    let mut font_dict = String::from("/Font <<");
    for (index, id) in table.instances().iter().enumerate() {
        font_dict += &format!(" /F{index} {id} 0 R");
    }
    font_dict += " >>";
    let mut xobject_dict = String::from("/XObject <<");
    let mut named: Vec<(&str, u32)> = images
        .iter()
        .map(|(_, image)| (image.name.as_str(), image.id))
        .collect();
    named.sort_by_key(|(name, _)| *name);
    for (name, id) in named {
        xobject_dict += &format!(" {name} {id} 0 R");
    }
    xobject_dict += " >>";
    let resources = doc.add_dict(&format!(
        "<< {font_dict} {xobject_dict} /ProcSet [/PDF /Text /ImageB /ImageC /ImageI] >>"
    ));

    // 5. The page tree: reserve the `/Pages` object so every page can
    //    name its parent, then fill it once the kids exist.
    let pages_id = doc.reserve();
    let mut kids = String::new();
    for content_id in &content_ids {
        let page_id = doc.add_dict(&format!(
            "<< /Type /Page /Parent {pages_id} 0 R /MediaBox [0 0 {} {}] /Resources {resources} 0 R /Contents {content_id} 0 R >>",
            fmt_pt(page_w),
            fmt_pt(page_h)
        ));
        kids += &format!(" {page_id} 0 R");
    }
    doc.fill(
        pages_id,
        format!(
            "<< /Type /Pages /Kids [{kids} ] /Count {} >>",
            content_ids.len()
        )
        .into_bytes(),
    );

    // 6. Catalog + metadata. Every indirect dictionary carries the
    //    `<< ... >>` delimiters (ISO 32000-1 §7.3.7) — `add_dict` and
    //    `fill` write the body verbatim.
    let catalog = doc.add_dict(&format!("<< /Type /Catalog /Pages {pages_id} 0 R >>"));
    let info = doc.add_dict(&format!(
        "<< /Title ({}) /Producer (slate-md offline PDF export) >>",
        escape_string(title.as_bytes())
    ));

    Ok(doc.build(catalog, Some(info)))
}

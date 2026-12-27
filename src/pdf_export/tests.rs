//! Issue #135: end-to-end engine tests. Every test runs the real
//! pipeline — `markdown::parse` → `layout` → `emit` — and asserts
//! against the serialized bytes (raw dictionaries read directly;
//! FlateDecode content streams inflated first), so the acceptance
//! criteria are verified on the artifact a viewer would open.

use super::*;
use flate2::read::ZlibDecoder;
use std::io::Read;

// ----- helpers -----

fn default_options() -> PdfOptions {
    PdfOptions {
        theme: crate::pdf_options::PdfTheme::LightPrint,
        paper: crate::pdf_options::PaperSize::A4,
        margins: crate::pdf_options::PdfMargins::Normal,
        header_footer: false,
    }
}

fn run_export(
    md: &str,
    options: &PdfOptions,
    palette: PdfPalette,
    resolve: &mut dyn FnMut(DiagramKind, &str) -> DiagramOutcome,
) -> Result<PdfExport, ExportError> {
    let blocks = crate::markdown::parse(md);
    let mut req = ExportRequest {
        blocks: &blocks,
        options,
        title: "test doc",
        palette,
        resolve,
        base_dir: None,
        remote_images: false,
    };
    export_pdf(&mut req)
}

fn no_diagrams(_kind: DiagramKind, _source: &str) -> DiagramOutcome {
    DiagramOutcome::Failed("no diagram expected".into())
}

fn export_light(md: &str) -> PdfExport {
    let options = default_options();
    run_export(md, &options, PdfPalette::light(), &mut no_diagrams).expect("export")
}

/// Finds `needle` in `hay`, returning the first offset.
fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// Inflates every FlateDecode stream in a serialized PDF and joins
/// the plaintext (content streams and image planes; assertions only
/// ever look for text-stream content).
fn inflated(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut cursor = 0usize;
    while let Some(start) = find(&bytes[cursor..], b"stream\n") {
        let data_start = cursor + start + b"stream\n".len();
        let Some(end) = find(&bytes[data_start..], b"\nendstream") else {
            break;
        };
        let raw = &bytes[data_start..data_start + end];
        let mut plain = Vec::new();
        if ZlibDecoder::new(raw).read_to_end(&mut plain).is_ok() {
            out.extend_from_slice(&plain);
        }
        cursor = data_start + end + b"\nendstream".len();
    }
    out
}

fn inflated_str(bytes: &[u8]) -> String {
    String::from_utf8_lossy(&inflated(bytes)).into_owned()
}

// ----- PNG fixture crafting (the repo has no PNG encoder dependency) -----

fn crc32(data: &[u8]) -> u32 {
    let mut table = [0u32; 256];
    for (i, slot) in table.iter_mut().enumerate() {
        let mut c = i as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 {
                0xedb8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
        }
        *slot = c;
    }
    let mut crc = 0xffff_ffffu32;
    for &b in data {
        crc = table[((crc ^ b as u32) & 0xff) as usize] ^ (crc >> 8);
    }
    crc ^ 0xffff_ffff
}

fn png_chunk(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut out = (payload.len() as u32).to_be_bytes().to_vec();
    out.extend_from_slice(kind);
    out.extend_from_slice(payload);
    out.extend_from_slice(&crc32(&[kind.as_slice(), payload].concat()).to_be_bytes());
    out
}

/// A minimal non-interlaced PNG: 8-bit, filter-0 rows.
fn make_png(width: u32, height: u32, color_type: u8, pixels: &[u8]) -> Vec<u8> {
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.push(8); // bit depth
    ihdr.push(color_type);
    ihdr.push(0); // compression
    ihdr.push(0); // filter
    ihdr.push(0); // non-interlaced

    let channels = match color_type {
        6 => 4usize,
        2 => 3,
        0 => 1,
        other => panic!("unsupported color type {other}"),
    };
    let mut raw = Vec::new();
    for row in 0..height {
        raw.push(0u8); // filter: none
        let start = (row * width * channels as u32) as usize;
        raw.extend_from_slice(&pixels[start..start + (width * channels as u32) as usize]);
    }
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    std::io::Write::write_all(&mut encoder, &raw).expect("zlib");
    let idat = encoder.finish().expect("zlib finish");

    let mut png = Vec::new();
    png.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]);
    png.extend_from_slice(&png_chunk(b"IHDR", &ihdr));
    png.extend_from_slice(&png_chunk(b"IDAT", &idat));
    png.extend_from_slice(&png_chunk(b"IEND", &[]));
    png
}

/// A 4×4 opaque-red RGBA fixture.
fn red_png() -> Vec<u8> {
    let pixels = vec![0xffu8; 4 * 4 * 4];
    make_png(4, 4, 6, &pixels)
}

// ----- AC: file structure -----

/// The artifact is a PDF 1.7 file: magic header, cross-reference
/// table, trailer, and EOF marker.
#[test]
fn exports_a_pdf_1_7_file() {
    let export = export_light("# Hello\n\nWorld.\n");
    assert!(export.bytes.starts_with(b"%PDF-1.7\n"));
    let tail = &export.bytes[export.bytes.len().saturating_sub(64)..];
    let text = String::from_utf8_lossy(tail);
    assert!(text.contains("xref"), "trailer region: {text}");
    assert!(text.contains("startxref"), "trailer region: {text}");
    assert!(text.contains("%%EOF"), "trailer region: {text}");
    let raw = String::from_utf8_lossy(&export.bytes);
    assert!(raw.contains("/Type /Catalog"));
    assert!(raw.contains("/Type /Pages"));
    assert!(raw.contains("/Title (test doc)"));
}

/// Every indirect object body is a properly delimited dictionary:
/// each `N 0 obj` is immediately followed by `<<` (ISO 32000-1
/// §7.3.7 — page, pages, catalog, and info included; `add_dict` and
/// `fill` write the body verbatim, so the delimiters must come from
/// the call sites).
#[test]
fn every_object_body_is_a_wrapped_dictionary() {
    let export = export_light("# Hello\n\nWorld.\n");
    let bytes = &export.bytes;
    let mut checked = 0usize;
    let mut cursor = 0usize;
    while let Some(start) = find(&bytes[cursor..], b" 0 obj\n") {
        let body = cursor + start + b" 0 obj\n".len();
        assert_eq!(
            &bytes[body..body + 2],
            b"<<",
            "object body at byte {body} must open with '<<': {:?}",
            String::from_utf8_lossy(&bytes[body..(body + 40).min(bytes.len())])
        );
        checked += 1;
        cursor = body;
    }
    assert!(
        checked >= 4,
        "expected at least the page/pages/catalog/info objects, scanned {checked}"
    );
}

/// Every Type 3 CharProcs stream opens with the mandatory `d0` width
/// operator (ISO 32000-1 §9.6.5) — including the space glyph, whose
/// program is width-only and must never be an empty stream. The
/// fixture uses exactly four codes: 'A', ' ', 'a', 'é'.
#[test]
fn every_charproc_opens_with_a_width_operator() {
    let export = export_light("A a é\n\n");
    let content = inflated_str(&export.bytes);
    let d0 = content.matches(" 0 d0\n").count();
    assert_eq!(
        d0, 4,
        "expected one d0-prefixed charproc per code (A, space, a, é), got {d0}"
    );
    // No content-stream operator other than `d0` spells "d0", so the
    // count is exactly the number of charprocs — a shared empty
    // stream for the space would drop it to 3.
    //
    // The same run pins the G3 escaping contract: all four codes share
    // one font instance, so the Tj string carries the Latin-1 code
    // 0xE9 as the single octal-escaped byte `\351` — never the two
    // bytes of a UTF-8 `é`.
    assert!(
        content.contains("(A a \\351) Tj"),
        "latin-1 glyph code must stay one byte: {:?}",
        &content[..content.len().min(200)]
    );
}

/// The reported page count matches the serialized page tree, and the
/// count grows with the document.
#[test]
fn page_count_matches_the_page_tree() {
    let md = "first page text\n\n".repeat(60);
    let export = export_light(&md);
    let raw = String::from_utf8_lossy(&export.bytes);
    let pages = raw.matches("/Type /Page /Parent").count();
    assert_eq!(export.pages, pages, "export.pages must equal the page tree");
    assert!(
        pages >= 2,
        "60 paragraphs must overflow one A4 page, got {pages}"
    );
}

// ----- AC: geometry -----

/// A4 serializes its exact point geometry; Letter likewise. The
/// `.00`-stripping formatter is what makes `612` (not `612.00`)
/// appear, and the design pins these strings.
#[test]
fn media_box_is_exact_for_a4_and_letter() {
    let a4 = export_light("text\n");
    let raw = String::from_utf8_lossy(&a4.bytes);
    assert!(raw.contains("/MediaBox [0 0 595.28 841.89]"), "A4 MediaBox");

    let mut options = default_options();
    options.paper = crate::pdf_options::PaperSize::Letter;
    let letter =
        run_export("text\n", &options, PdfPalette::light(), &mut no_diagrams).expect("export");
    let raw = String::from_utf8_lossy(&letter.bytes);
    assert!(raw.contains("/MediaBox [0 0 612 792]"), "Letter MediaBox");
}

/// The geometry helpers round to 0.01pt exactly as the design's
/// millimetre table demands.
#[test]
fn geometry_helpers_match_the_design_table() {
    use crate::pdf_options::{PaperSize, PdfMargins};
    assert_eq!(super::page_size(PaperSize::A4), (595.28, 841.89));
    assert_eq!(super::page_size(PaperSize::Letter), (612.0, 792.0));
    assert_eq!(super::margin_pt(PdfMargins::Narrow), 34.02);
    assert_eq!(super::margin_pt(PdfMargins::Normal), 56.69);
    assert_eq!(super::margin_pt(PdfMargins::Wide), 79.37);
}

/// Every margin option moves the text origin: the content streams
/// carry the margin value as the left edge.
#[test]
fn margins_appear_in_the_content_streams() {
    for (margins, expected) in [
        (crate::pdf_options::PdfMargins::Narrow, "34.02"),
        (crate::pdf_options::PdfMargins::Normal, "56.69"),
        (crate::pdf_options::PdfMargins::Wide, "79.37"),
    ] {
        let mut options = default_options();
        options.margins = margins;
        let export = run_export(
            "margin probe text\n",
            &options,
            PdfPalette::light(),
            &mut no_diagrams,
        )
        .expect("export");
        let content = inflated_str(&export.bytes);
        assert!(
            content.contains(expected),
            "margin {margins:?} must place text at {expected}, got streams starting: {:?}",
            &content[..content.len().min(120)]
        );
    }
}

// ----- AC: palette policy -----

/// The light print palette paints a white page; the active-theme
/// export paints the dark theme's background — the decision #5
/// contract, verified in the inflated content streams.
#[test]
fn light_and_active_palettes_paint_different_backgrounds() {
    let light = export_light("palette probe\n");
    let light_content = inflated_str(&light.bytes);
    assert!(
        light_content.contains("1.0000 1.0000 1.0000 rg"),
        "light background must be #FFFFFF"
    );

    let dark = crate::markdown_render::Palette::dark();
    assert_eq!(dark.bg, 0x1a1c22);
    let active = PdfPalette::from_render_palette(&dark);
    let active_export = run_export(
        "palette probe\n",
        &default_options(),
        active,
        &mut no_diagrams,
    )
    .expect("export");
    let active_content = inflated_str(&active_export.bytes);
    // 0x1a1c22 → 26/255, 28/255, 34/255 at four decimals.
    assert!(
        active_content.contains("0.1020 0.1098 0.1333 rg"),
        "active background must be #1a1c22"
    );
}

// ----- AC: diagram degradation -----

/// A failing diagram degrades in place: the export succeeds, the box
/// shows the reason and the original source, and the pre surface
/// colors paint the box.
#[test]
fn failed_diagram_degrades_in_place() {
    let md = "```mermaid\ngraph TD;\nA-->B;\n```\n";
    let export = run_export(md, &default_options(), PdfPalette::light(), &mut |_, _| {
        DiagramOutcome::Failed("render engine exploded".into())
    })
    .expect("a failed diagram must not abort the export");

    let content = inflated_str(&export.bytes);
    assert!(content.contains("render engine exploded"), "reason line");
    assert!(content.contains("graph TD;"), "preserved source");
    // pre_bg #f8f5f0 → 248/255, 245/255, 240/255.
    assert!(
        content.contains("0.9725 0.9608 0.9412 rg"),
        "code surface background"
    );
    // pre_border #e7e0d6 → the 1pt stroke color.
    assert!(
        content.contains("0.9059 0.8784 0.8392 RG"),
        "code surface border"
    );
}

/// A resolver that fails once still yields a valid single-page
/// document — the degradation path never panics or truncates.
#[test]
fn failed_math_degrades_to_source_text() {
    let md = "$$\\frac{a}{b}$$\n";
    let export = run_export(md, &default_options(), PdfPalette::light(), &mut |_, _| {
        DiagramOutcome::Failed("latex-rust gave up".into())
    })
    .expect("failed math degrades");
    let content = inflated_str(&export.bytes);
    assert!(content.contains("latex-rust gave up"));
    assert!(content.contains("\\frac{a}{b}"));
}

// ----- AC: PNG embedding -----

/// A resolvable diagram embeds as an image XObject; an RGBA source
/// also carries the grayscale `/SMask`.
#[test]
fn png_diagrams_embed_with_smask() {
    let png = red_png();
    let md = "```mermaid\ngraph TD;\nA-->B;\n```\n";
    let export = run_export(md, &default_options(), PdfPalette::light(), &mut |_, _| {
        DiagramOutcome::Png(png.clone())
    })
    .expect("export");

    let raw = String::from_utf8_lossy(&export.bytes);
    assert!(raw.contains("/Subtype /Image"), "image XObject dict");
    assert!(raw.contains("/Width 4"), "image width");
    assert!(raw.contains("/SMask"), "alpha plane reference");
    // The content stream places it through the resource name.
    let content = inflated_str(&export.bytes);
    assert!(content.contains("Do Q"), "image placement operator");
}

/// Repeating the same fence resolves once: the layout memoizes per
/// `(kind, source)`.
#[test]
fn duplicate_diagrams_resolve_once() {
    // An opaque RGB fixture: the embed carries no /SMask, so the raw
    // file's /Subtype /Image count is exactly the number of embedded
    // image objects — the dedup signal this test pins.
    let png = make_png(4, 4, 2, &vec![0xffu8; 4 * 4 * 3]);
    let calls = std::cell::Cell::new(0usize);
    let md = "```mermaid\ngraph TD;\nA-->B;\n```\n\nmiddle\n\n```mermaid\ngraph TD;\nA-->B;\n```\n";
    let export = run_export(md, &default_options(), PdfPalette::light(), &mut |_, _| {
        calls.set(calls.get() + 1);
        DiagramOutcome::Png(png.clone())
    })
    .expect("export");
    assert_eq!(calls.get(), 1, "identical fences resolve once");
    let raw = String::from_utf8_lossy(&export.bytes);
    assert_eq!(
        raw.matches("/Subtype /Image").count(),
        1,
        "one embed, two placements"
    );
}

/// A diagram taller than a page scales to the content height and is
/// never split across pages.
#[test]
fn tall_image_never_splits() {
    // 100×2000px → 75×1500pt, far taller than the 728.5pt content.
    let png = make_png(100, 2000, 2, &vec![0x80u8; 100 * 2000 * 3]);
    let md = "```mermaid\ngraph TD;\nA-->B;\n```\n";
    let export = run_export(md, &default_options(), PdfPalette::light(), &mut |_, _| {
        DiagramOutcome::Png(png.clone())
    })
    .expect("export");

    let blocks = crate::markdown::parse(md);
    let pages = layout::layout(
        &blocks,
        &PdfPalette::light(),
        (595.28, 841.89),
        [56.69; 4],
        false,
        "",
        &mut |_, _| DiagramOutcome::Png(png.clone()),
        None,
        false,
    );
    assert_eq!(pages.len(), 1, "a scaled image stays on one page");
    let content_h = 841.89 - 2.0 * 56.69;
    for op in &pages[0] {
        if let layout::Op::Image { h, w, .. } = op {
            assert!(
                *h <= content_h + 0.01,
                "image height {h} must fit {content_h}"
            );
            assert!(*w <= 595.28 - 2.0 * 56.69 + 0.01, "image width must fit");
        }
    }
    let _ = export;
}

// ----- AC: text pipeline -----

/// Parentheses and backslashes in the source survive PDF string
/// escaping.
#[test]
fn text_is_escaped_for_pdf_strings() {
    let export = export_light("parens (x) here\n");
    let content = inflated_str(&export.bytes);
    assert!(
        content.contains("(parens \\(x\\) here)"),
        "escaped Tj string"
    );
}

/// Bold and italic runs switch font instances mid-line (the real
/// faces exist on any CI machine through the bundled Cousine at
/// minimum).
#[test]
fn styled_runs_switch_font_instances() {
    let export = export_light("**bold** and *italic* and `code`\n");
    let content = inflated_str(&export.bytes);
    assert!(content.contains("Tf"), "font selections");
    assert!(content.contains("Tj"), "text runs");
}

/// More than 254 unique characters exceed one Type 3 instance and
/// must chunk into several fonts under one style slot.
#[test]
fn over_254_unique_characters_chunk_into_multiple_fonts() {
    let unique: String = (0x41u32..0x41 + 600)
        .map(|c| char::from_u32(c).expect("latin"))
        .collect();
    let md = format!("{unique}\n");
    let export = export_light(&md);
    let raw = String::from_utf8_lossy(&export.bytes);
    assert!(raw.contains("/Subtype /Type3"), "Type 3 fonts");
    // 600+ characters → at least three instances → /F2 must exist.
    assert!(
        raw.contains("/F2"),
        "chunked font resources, raw: {}",
        &raw[..200.min(raw.len())]
    );
}

/// CJK text exports without a panic even when no CJK face exists on
/// the machine (the notdef fallback covers it).
#[test]
fn cjk_document_exports_without_panicking() {
    let export = export_light("안녕 세상 — 中文 テスト\n");
    assert!(export.pages >= 1);
    assert!(export.bytes.starts_with(b"%PDF-1.7\n"));
}

// ----- AC: keep-with-next and pagination -----

/// A heading near the page bottom takes its first line with it to the
/// next page instead of orphaning.
#[test]
fn heading_keeps_with_its_first_line() {
    let mut md = String::new();
    for i in 0..24 {
        md += &format!("filler{i}\n\n");
    }
    md += "# Title Here\n\n";
    md += "first line of the paragraph\n";

    let blocks = crate::markdown::parse(&md);
    let pages = layout::layout(
        &blocks,
        &PdfPalette::light(),
        (595.28, 841.89),
        [56.69; 4],
        false,
        "",
        &mut no_diagrams,
        None,
        false,
    );
    assert_eq!(pages.len(), 2, "the fixture must split exactly once");

    let text_of = |ops: &[layout::Op]| -> Vec<String> {
        ops.iter()
            .filter_map(|op| match op {
                layout::Op::Text { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect()
    };
    let page0 = text_of(&pages[0]);
    let page1 = text_of(&pages[1]);
    // Page 1 holds exactly the 24 filler paragraphs.
    assert_eq!(page0.len(), 24, "fillers only, got {page0:?}");
    assert!(page0.iter().all(|t| t.starts_with("filler")));
    // Page 2 holds the heading AND its first line together.
    assert!(
        page1.iter().any(|t| t == "Title Here"),
        "heading moved down: {page1:?}"
    );
    assert!(
        page1.iter().any(|t| t.starts_with("first line")),
        "first line must follow the heading: {page1:?}"
    );
}

/// Footer and header strings appear when the option is on, with the
/// correct "N / M" numbering on every page.
#[test]
fn header_and_footer_strings_render() {
    let md_two = "second page\n\n".repeat(60);

    let mut options = default_options();
    options.header_footer = true;
    let blocks = crate::markdown::parse(&md_two);
    let mut req = ExportRequest {
        blocks: &blocks,
        options: &options,
        title: "report.md",
        palette: PdfPalette::light(),
        resolve: &mut no_diagrams,
        base_dir: None,
        remote_images: false,
    };
    let export = super::export_pdf(&mut req).expect("export");
    let content = inflated_str(&export.bytes);
    assert!(content.contains("(report.md) Tj"), "filename header");
    let raw = String::from_utf8_lossy(&export.bytes);
    let total = raw.matches("/Type /Page /Parent").count();
    assert!(total >= 2, "fixture must span pages, got {total}");
    for page in 1..=total {
        assert!(
            content.contains(&format!("({page} / {total}) Tj")),
            "footer {page} / {total}"
        );
    }
}

/// With the option off (the #134 default), no header/footer is drawn.
#[test]
fn header_footer_off_by_default() {
    let export = export_light("plain document\n");
    let content = inflated_str(&export.bytes);
    assert!(!content.contains("(test doc) Tj"), "no header");
    assert!(!content.contains("/ 1) Tj"), "no footer");
}

// ----- AC: rich block coverage -----

/// Tables, rules, lists, quotes, and HTML all flow into a valid
/// document with their design colors.
#[test]
fn rich_blocks_render_with_design_colors() {
    let md = concat!(
        "# Report\n",
        "\n",
        "| A | B |\n",
        "| --- | --- |\n",
        "| 1 | 2 |\n",
        "\n",
        "---\n",
        "\n",
        "- one\n",
        "- [x] done\n",
        "\n",
        "> quoted\n",
        "\n",
        "<b>raw</b>\n",
    );
    let export = export_light(md);
    let content = inflated_str(&export.bytes);
    // Table header wash #f9fafb.
    assert!(
        content.contains("0.9765 0.9804 0.9843 rg"),
        "table head wash"
    );
    // Quote bar #d1d5db.
    assert!(content.contains("0.8196 0.8353 0.8588 rg"), "quote bar");
    // The grid hairline color #e5e7eb appears as an RG stroke.
    assert!(content.contains("0.8980 0.9059 0.9216 RG"), "table grid");
    // Task checkbox marker.
    assert!(content.contains("[x]"), "task marker");
}

/// A missing inline image degrades to the muted "[image: alt]" chip
/// plus the REQ-006 reason, and inline code paints its chip background.
#[test]
fn inline_images_and_code_chip() {
    let export = export_light("see ![a diagram](pic.png) and `code`\n");
    let content = inflated_str(&export.bytes);
    assert!(content.contains("[image: a diagram]"), "image chip text");
    assert!(content.contains("file not found"), "missing-image reason");
    // code_bg #f3f4f6 → the chip pill.
    assert!(
        content.contains("0.9529 0.9569 0.9647 rg"),
        "chip background"
    );
}

/// Issue #169: a local PNG embeds as an `/Im` XObject and the page
/// content stream references it.
#[test]
fn local_png_embeds_in_pdf() {
    let dir = std::env::temp_dir().join(format!(
        "slate-md-pdf-img-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).expect("tmp dir");
    let png_path = dir.join("pic.png");
    let mut img = image::RgbaImage::new(4, 3);
    for pixel in img.pixels_mut() {
        *pixel = image::Rgba([255, 0, 0, 255]);
    }
    img.save(&png_path).expect("write png");

    let blocks = crate::markdown::parse("![dot](pic.png)\n");
    let options = default_options();
    let mut req = ExportRequest {
        blocks: &blocks,
        options: &options,
        title: "test doc",
        palette: PdfPalette::light(),
        resolve: &mut no_diagrams,
        base_dir: Some(&dir),
        remote_images: false,
    };
    let export = export_pdf(&mut req).expect("export");
    let raw = String::from_utf8_lossy(&export.bytes);
    assert!(raw.contains("/Subtype /Image"), "image XObject");
    assert!(raw.contains("/Width 4"), "embedded width");
    let content = inflated_str(&export.bytes);
    assert!(
        content.contains("Do Q"),
        "content stream references the image"
    );
    assert!(
        !content.contains("[image: dot]"),
        "resolved image must not degrade to the chip"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

// ----- AC: atomic write -----

/// `write_atomic` round-trips bytes, overwrites cleanly, and leaves
/// no temp file behind when the write fails.
#[test]
fn write_atomic_round_trips_and_cleans_up() {
    let dir = std::env::temp_dir().join(format!("slate-md-wa-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("tmp dir");
    let path = dir.join("out.pdf");

    super::write_atomic(&path, b"first").expect("first write");
    assert_eq!(std::fs::read(&path).expect("read"), b"first");
    super::write_atomic(&path, b"second!").expect("overwrite");
    assert_eq!(std::fs::read(&path).expect("read"), b"second!");
    // No temp siblings survive a success.
    let leftovers: Vec<_> = std::fs::read_dir(&dir)
        .expect("readdir")
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
        .collect();
    assert!(
        leftovers.is_empty(),
        "no temp leftovers, found {leftovers:?}"
    );

    // A failing write (missing parent) leaves nothing behind.
    let missing = dir.join("nope").join("deep.pdf");
    let err = super::write_atomic(&missing, b"x").expect_err("must fail");
    let _ = err;
    assert!(
        !missing.parent().unwrap().exists(),
        "failed write creates no tree"
    );

    std::fs::remove_dir_all(&dir).ok();
}

// ----- AC: issue #141 — /ToUnicode CMap, strikethrough rule -----

/// Issue #141 AC: exported CJK text is selectable/searchable — every
/// Type 3 instance carries a /ToUnicode CMap whose bfchar table maps
/// the assigned codes back to their Unicode scalars (the 1..=31 code
/// pool used to leave viewers guessing).
#[test]
fn tounicode_cmap_makes_cjk_extractable() {
    // "안녕 세상" written as escapes so the assertion targets are
    // transport-proof: U+B108 U+B155 U+0020 U+C138 U+C0C1.
    let export = export_light("\u{b108}\u{b155} \u{c138}\u{c0c1}\n");
    let raw = String::from_utf8_lossy(&export.bytes);
    assert!(
        raw.contains("/ToUnicode"),
        "font dictionaries must reference a /ToUnicode CMap"
    );
    let text = inflated_str(&export.bytes);
    // BMP scalars map as 4-hex-digit UTF-16BE targets.
    assert!(text.contains("beginbfchar"), "bfchar table missing");
    assert!(
        text.contains("<B108>"),
        "ToUnicode bfchar for U+B108 missing"
    );
    assert!(
        text.contains("<B155>"),
        "ToUnicode bfchar for U+B155 missing"
    );
    assert!(
        text.contains("<C138>"),
        "ToUnicode bfchar for U+C138 missing"
    );
}

/// Issue #141 gatekeeper G1: every `beginbfchar … endbfchar` section
/// holds at most 100 mappings (ISO 32000-1 §9.10.3 / Adobe TN #5014)
/// — a pointable instance (32..=255) can carry up to 224 entries, so
/// the CMap must emit them in 100-entry chunks instead of one block.
#[test]
fn to_unicode_bfchar_sections_respect_the_100_entry_limit() {
    // 158 distinct pointable characters: printable ASCII (0x21..=0x7E,
    // 94) plus Latin-1 letters (0xC0..=0xFF, 64) — far above the
    // 100-entry section limit, all within the code-as-point range.
    let mut source = String::new();
    for code in 0x21u32..=0x7E {
        if code == 0x5C {
            // Markdown consumes a lone `\` as an escape character;
            // `\\` renders one literal backslash.
            source.push_str("\\\\");
        } else {
            source.push(char::from_u32(code).unwrap());
        }
    }
    for code in 0xC0u32..=0xFF {
        source.push(char::from_u32(code).unwrap());
    }
    source.push('\n');

    let export = export_light(&source);
    // Parse every bfchar section: declared count vs actual mapping
    // lines, per section.
    let mut sections: Vec<(usize, usize)> = Vec::new();
    let mut current: Option<(usize, usize)> = None;
    for line in inflated_str(&export.bytes).lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_suffix("beginbfchar") {
            let declared: usize = rest
                .trim()
                .parse()
                .unwrap_or_else(|_| panic!("bfchar count {rest:?} is not a number"));
            current = Some((declared, 0));
        } else if t == "endbfchar" {
            let (declared, actual) = current.take().expect("endbfchar without beginbfchar");
            assert_eq!(
                declared, actual,
                "bfchar section declares {declared} entries but maps {actual}"
            );
            sections.push((declared, actual));
        } else if current.is_some() && t.starts_with('<') {
            current.as_mut().unwrap().1 += 1;
        }
    }
    assert!(!sections.is_empty(), "no bfchar sections found");
    for &(declared, _) in &sections {
        assert!(
            declared <= 100,
            "bfchar section declares {declared} entries — the limit is 100"
        );
    }
    let total: usize = sections.iter().map(|&(d, _)| d).sum();
    assert_eq!(
        total,
        94 + 64,
        "every distinct pointable character keeps exactly one mapping"
    );
}

/// Issue #141 AC: strikethrough text is not underlined — the emitter
/// draws exactly one rule for a `~~strike~~` paragraph (it used to
/// draw two: `underline` leaked from `strike`).
#[test]
fn strikethrough_draws_one_rule_not_two() {
    let export = export_light("~~gone~~ and plain\n");
    let text = inflated_str(&export.bytes);
    let rules = text.matches(" l S\n").count();
    assert_eq!(rules, 1, "expected exactly one strike rule, got {rules}");
}

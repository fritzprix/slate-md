//! Unit tests for the surfaces module (engine settle loop, caches,
//! views, theme documents, and block scanning).

use super::engine::{collect_images, collect_surfaces};
use super::worker::{mermaid_theme_document, shared_mermaid_font_context};
use crate::diagram_theme::{DiagramTheme, hex6};
use crate::markdown::Block;

use super::*;
use crate::markdown::parse;
use std::time::Duration;

/// Drive the engine until every collected surface settles (Image
/// or Failed — never Pending), with a generous deadline. Issue
/// #65: the worker's first Mermaid font context runs a bounded
/// system-font scan that measures ~6.5 s on Linux but ~35–40 s on
/// the Windows CI runner (larger font roots, slower per-file
/// metadata reads). Tests that start while the scan runs block on
/// the shared `OnceLock`, so the deadline must cover the slowest
/// platform with headroom — PR #75's first Windows CI run failed
/// three tests at the previous uniform 30 s bound. The bound only
/// caps the wait: tests unblock as soon as the scan finishes, so
/// the larger Windows figure costs nothing on fast machines.
#[cfg(windows)]
const SETTLE_ITERATIONS: u32 = 18_000; // 180 s
#[cfg(not(windows))]
const SETTLE_ITERATIONS: u32 = 3_000; // 30 s

fn settle(engine: &mut SurfaceEngine, blocks: &[Block]) -> Surfaces {
    settle_with(engine, blocks, &light_theme())
}

/// Issue #131: the light palette's theme — the default under
/// which the pre-theming tests run.
fn light_theme() -> DiagramTheme {
    DiagramTheme::from_palette(&crate::markdown_render::Palette::light())
}

/// Issue #165: the dark palette's theme, so the showcase guard
/// covers both variants.
fn dark_theme() -> DiagramTheme {
    DiagramTheme::from_palette(&crate::markdown_render::Palette::dark())
}

/// Count `$$` delimiters in `src`, ignoring fenced and inline
/// code so documentation mentions of the syntax do not inflate the
/// total. Issue #165: every remaining pair must parse into a
/// [`SurfaceKind::MathDisplay`] surface.
fn display_math_delimiter_pairs(src: &str) -> usize {
    let mut delimiters = 0usize;
    let mut in_fence = false;
    let mut fence_ticks = 0usize;
    for line in src.lines() {
        let trimmed = line.trim_start();
        let ticks = trimmed.chars().take_while(|c| *c == '`').count();
        if ticks >= 3 {
            if in_fence {
                if ticks >= fence_ticks {
                    in_fence = false;
                    fence_ticks = 0;
                }
            } else {
                in_fence = true;
                fence_ticks = ticks;
            }
            continue;
        }
        if in_fence {
            continue;
        }
        delimiters += dollar_delimiters_outside_inline_code(line);
    }
    delimiters
}

fn dollar_delimiters_outside_inline_code(line: &str) -> usize {
    let bytes = line.as_bytes();
    let mut i = 0usize;
    let mut count = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            let start = i;
            while i < bytes.len() && bytes[i] == b'`' {
                i += 1;
            }
            let ticks = i - start;
            let mut closed = false;
            while i < bytes.len() {
                if bytes[i] == b'`' {
                    let close_start = i;
                    while i < bytes.len() && bytes[i] == b'`' {
                        i += 1;
                    }
                    if i - close_start == ticks {
                        closed = true;
                        break;
                    }
                } else {
                    i += 1;
                }
            }
            if !closed {
                // Unclosed inline code: treat the rest of the line as code.
                break;
            }
            continue;
        }
        if bytes[i] == b'$' && i + 1 < bytes.len() && bytes[i + 1] == b'$' {
            count += 1;
            i += 2;
            continue;
        }
        i += 1;
    }
    count
}

fn settle_with(engine: &mut SurfaceEngine, blocks: &[Block], theme: &DiagramTheme) -> Surfaces {
    for _ in 0..SETTLE_ITERATIONS {
        engine.ensure_requests(blocks, theme, None, false);
        engine.poll();
        let snap = engine.snapshot(theme, None, false);
        let mut requests = Vec::new();
        collect_surfaces(blocks, &mut requests);
        let mut image_dests = Vec::new();
        collect_images(blocks, &mut image_dests);
        let settled = requests.iter().all(|(kind, src)| {
            if *kind == SurfaceKind::Image {
                !matches!(snap.image_view(src), ImageView::Pending)
            } else {
                snap.view(*kind, src) != RenderView::Pending
            }
        }) && image_dests
            .iter()
            .all(|dest| !matches!(snap.image_view(dest), ImageView::Pending));
        if settled {
            return snap;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("surfaces did not settle in time");
}

/// Unwrap a settled render, asserting it is a real PNG.
fn image(view: RenderView) -> Arc<[u8]> {
    match view {
        RenderView::Image(bytes) => {
            assert!(bytes.starts_with(&[0x89, b'P', b'N', b'G']));
            bytes
        }
        RenderView::Failed(msg) => panic!("render failed: {msg}"),
        RenderView::Pending => panic!("render pending"),
    }
}

// ----- fence detection (mirrors the plantuml first-token rule) -----

#[test]
fn is_mermaid_first_token_rule() {
    assert!(is_mermaid(Some("mermaid")));
    assert!(is_mermaid(Some("mermaid title=flow")));
    assert!(!is_mermaid(Some("Mermaid")));
    assert!(!is_mermaid(Some("mmd")));
    assert!(!is_mermaid(Some("plantuml")));
    assert!(!is_mermaid(None));
}

// ----- cache keying (issue #5, mirrors issue #4 change 1) -----

#[test]
fn cache_key_is_stable_and_separates_kinds() {
    assert_eq!(
        cache_key(SurfaceKind::MathInline, &[0u8; 32], "x"),
        cache_key(SurfaceKind::MathInline, &[0u8; 32], "x")
    );
    assert_ne!(
        cache_key(SurfaceKind::MathInline, &[0u8; 32], "x"),
        cache_key(SurfaceKind::MathDisplay, &[0u8; 32], "x")
    );
    assert_ne!(
        cache_key(SurfaceKind::Mermaid, &[0u8; 32], "graph TD;A-->B;"),
        cache_key(SurfaceKind::MathDisplay, &[0u8; 32], "graph TD;A-->B;")
    );
}

#[test]
fn cache_key_separates_themes() {
    // Issue #131: the theme hash is part of the key, so the same
    // source under two palettes never shares a cache entry.
    let light = light_theme().hash_tag();
    let dark = DiagramTheme::from_palette(&crate::markdown_render::Palette::dark()).hash_tag();
    assert_ne!(light, dark);
    assert_eq!(
        cache_key(SurfaceKind::Mermaid, &light, "x"),
        cache_key(SurfaceKind::Mermaid, &light, "x")
    );
    assert_ne!(
        cache_key(SurfaceKind::Mermaid, &light, "x"),
        cache_key(SurfaceKind::Mermaid, &dark, "x")
    );
    assert_ne!(
        cache_key(SurfaceKind::MathInline, &light, "x"),
        cache_key(SurfaceKind::MathInline, &dark, "x")
    );
}

// ----- block scanning -----

#[test]
fn collect_finds_nested_surfaces() {
    let blocks = parse("> $$x^2$$\n\n- item $y$\n\n```mermaid\ngraph TD;\nA-->B;\n```\n");
    let mut requests = Vec::new();
    collect_surfaces(&blocks, &mut requests);
    assert!(requests.contains(&(SurfaceKind::MathDisplay, "x^2".to_string())));
    assert!(requests.contains(&(SurfaceKind::MathInline, "y".to_string())));
    assert!(requests.contains(&(SurfaceKind::Mermaid, "graph TD;\nA-->B;".to_string())));
}

#[test]
fn collect_finds_math_in_table_cells() {
    let blocks = parse("| a | b |\n| --- | --- |\n| $x$ | y |\n");
    let mut requests = Vec::new();
    collect_surfaces(&blocks, &mut requests);
    assert!(requests.contains(&(SurfaceKind::MathInline, "x".to_string())));
}

// ----- offline rendering (the real engines, no system deps) -----

#[test]
fn mermaid_renders_offline() {
    // Labeled nodes: exercises the bundled-Cousine text raster
    // path, not just edge geometry.
    let source = "graph TD;\nA[Start] --> B[Done];";
    let blocks = parse(&format!("```mermaid\n{source}\n```\n"));
    let mut engine = SurfaceEngine::new();
    let snap = settle(&mut engine, &blocks);
    match snap.view(SurfaceKind::Mermaid, source) {
        RenderView::Image(bytes) => {
            assert!(bytes.starts_with(&[0x89, b'P', b'N', b'G']));
        }
        RenderView::Failed(msg) => panic!("mermaid render failed: {msg}"),
        RenderView::Pending => panic!("mermaid render pending"),
    }
}

#[test]
fn math_renders_offline_inline_and_display() {
    let blocks = parse("Inline $\\frac{1}{2}$ here.\n\n$$\\sqrt{x}$$\n");
    let mut engine = SurfaceEngine::new();
    let snap = settle(&mut engine, &blocks);
    let inline = snap.view(SurfaceKind::MathInline, r"\frac{1}{2}");
    assert!(
        matches!(&inline, RenderView::Image(b) if b.starts_with(&[0x89, b'P', b'N', b'G'])),
        "inline math: {inline:?}"
    );
    let display = snap.view(SurfaceKind::MathDisplay, r"\sqrt{x}");
    assert!(
        matches!(&display, RenderView::Image(b) if b.starts_with(&[0x89, b'P', b'N', b'G'])),
        "display math: {display:?}"
    );
}

#[test]
fn unsupported_math_fails_with_a_readable_message() {
    // latex-rust rejects constructs it cannot lay out with its own
    // error; the surface must carry that message instead of
    // hanging or faking a render.
    let blocks = parse("$$\\notacommand{x}$$\n");
    let mut engine = SurfaceEngine::new();
    let snap = settle(&mut engine, &blocks);
    match snap.view(SurfaceKind::MathDisplay, r"\notacommand{x}") {
        RenderView::Failed(msg) => assert!(msg.contains("math"), "got: {msg}"),
        other => panic!("expected a readable failure, got {other:?}"),
    }
}

// ----- cache / dedupe behavior -----

#[test]
fn cached_surface_is_not_resubmitted() {
    let blocks = parse("$$x$$\n");
    let mut engine = SurfaceEngine::new();
    let _ = settle(&mut engine, &blocks);
    engine.take_done(); // clear the completion that settled it
    engine.ensure_requests(&blocks, &light_theme(), None, false);
    engine.poll();
    assert!(!engine.take_done(), "cached source re-submitted");
}

#[test]
fn failed_surface_is_not_resubmitted() {
    // No render churn: a failed key stays failed for the session.
    let blocks = parse("$$\\notacommand{x}$$\n");
    let mut engine = SurfaceEngine::new();
    let _ = settle(&mut engine, &blocks);
    engine.take_done();
    engine.ensure_requests(&blocks, &light_theme(), None, false);
    engine.poll();
    assert!(!engine.take_done(), "failed source re-submitted");
}

#[test]
fn mermaid_renders_korean_and_emoji() {
    // Issue #65: a diagram with Korean labels and an emoji must
    // render end-to-end through the augmented font context (the
    // system-font fallback faces carry the glyphs). The assertion
    // is a successful, non-trivial PNG — glyph presence on a
    // machine that actually has CJK/emoji fonts is the visual
    // check disclosed in the PR.
    let source = "graph TD;\nA[안녕 세상] --> B[두뇌 🧠];";
    let blocks = parse(&format!("```mermaid\n{source}\n```\n"));
    let mut engine = SurfaceEngine::new();
    let snap = settle(&mut engine, &blocks);
    match snap.view(SurfaceKind::Mermaid, source) {
        RenderView::Image(bytes) => {
            assert!(bytes.starts_with(&[0x89, b'P', b'N', b'G']));
        }
        RenderView::Failed(msg) => panic!("mermaid render failed: {msg}"),
        RenderView::Pending => panic!("mermaid render pending"),
    }
}

#[test]
fn mermaid_font_context_admits_bundled_faces() {
    // Issue #65: the shared context always admits at least the
    // three bundled Cousine faces — the system-augmented path adds
    // platform faces, and the bundled-only fallback path (used
    // when system discovery fails) yields exactly these three.
    let context = shared_mermaid_font_context().expect("font context builds");
    assert!(
        context.face_count() >= 3,
        "bundled faces missing: {}",
        context.face_count()
    );
}

// ----- issue #131: themed rendering -----

#[test]
fn mermaid_theme_document_parses_and_validates() {
    // The document the engine feeds merman must parse as a v2
    // ThemeDocument and pass the compiler's validation for both
    // appearances — otherwise every render would silently degrade
    // to the preset fallback.
    for (theme, appearance) in [
        (light_theme(), merman::theme::Appearance::Light),
        (
            DiagramTheme::from_palette(&crate::markdown_render::Palette::dark()),
            merman::theme::Appearance::Dark,
        ),
    ] {
        let document: merman::theme::ThemeDocument =
            serde_json::from_str(&mermaid_theme_document(&theme)).expect("theme document parses");
        merman::theme::ThemeSelection::document(document, Some(appearance))
            .expect("theme document validates");
        let doc = mermaid_theme_document(&theme);
        // Design §5.1 mapping, pinned: transparent canvas, ink
        // labels, ink_dim edges, surface fills, border strokes.
        assert!(doc.contains("\"canvas\": \"#00000000\""));
        assert!(doc.contains(&format!("\"text.primary\": \"{}\"", hex6(theme.ink))));
        assert!(doc.contains(&format!(
            "\"stroke.connector\": \"{}\"",
            hex6(theme.ink_dim)
        )));
        assert!(doc.contains(&format!("\"surface.node\": \"{}\"", hex6(theme.surface))));
        assert!(doc.contains(&format!("\"stroke.border\": \"{}\"", hex6(theme.border))));
        let expected_appearance = if theme.dark { "dark" } else { "light" };
        assert!(doc.contains(&format!(
            "\"default_appearance\": \"{expected_appearance}\""
        )));
    }
}

#[test]
fn themed_renders_differ_per_theme_and_round_trip_from_cache() {
    // Issue #131 acceptance: offline themed PNGs — the same
    // Mermaid fence and math span render differently under the
    // light and dark themes, and flipping back serves the cached
    // bytes without re-rendering.
    let light = light_theme();
    let dark = DiagramTheme::from_palette(&crate::markdown_render::Palette::dark());
    let mermaid_src = "graph TD;\nA[Start] --> B[Done];";
    let math_src = r"\frac{1}{2}";
    let blocks = parse(&format!(
        "```mermaid\n{mermaid_src}\n```\nInline ${math_src}$.\n"
    ));
    let mut engine = SurfaceEngine::new();

    let light_snap = settle_with(&mut engine, &blocks, &light);
    let light_mermaid = image(light_snap.view(SurfaceKind::Mermaid, mermaid_src));
    let light_math = image(light_snap.view(SurfaceKind::MathInline, math_src));
    engine.take_done();

    let dark_snap = settle_with(&mut engine, &blocks, &dark);
    let dark_mermaid = image(dark_snap.view(SurfaceKind::Mermaid, mermaid_src));
    let dark_math = image(dark_snap.view(SurfaceKind::MathInline, math_src));
    assert_ne!(light_mermaid, dark_mermaid, "Mermaid must render per theme");
    assert_ne!(light_math, dark_math, "math must render per theme");

    // Round trip: the light render is served from cache — no new
    // work, identical bytes.
    engine.take_done();
    engine.ensure_requests(&blocks, &light, None, false);
    engine.poll();
    assert!(
        !engine.take_done(),
        "light renders must be served from cache after the round trip"
    );
    let snap = engine.snapshot(&light, None, false);
    assert_eq!(
        snap.view(SurfaceKind::Mermaid, mermaid_src),
        RenderView::Image(light_mermaid)
    );
    assert_eq!(
        snap.view(SurfaceKind::MathInline, math_src),
        RenderView::Image(light_math)
    );
}

// ----- docs/showcase.md guard -----

/// Every PlantUML fence in a parsed document, at any nesting
/// (Mirrors [`collect_surfaces`], which covers Mermaid and math).
fn collect_plantuml_fences(blocks: &[Block], out: &mut Vec<String>) {
    for block in blocks {
        match block {
            Block::CodeBlock { info, text, .. }
                if crate::plantuml::is_plantuml(info.as_deref()) =>
            {
                out.push(text.clone());
            }
            Block::BlockQuote { children, .. } => collect_plantuml_fences(children, out),
            Block::List { items, .. } => {
                for item in items {
                    collect_plantuml_fences(&item.blocks, out);
                }
            }
            Block::Table { rows, .. } => {
                for row in rows {
                    for cell in &row.cells {
                        collect_plantuml_fences(&cell.blocks, out);
                    }
                }
            }
            _ => {}
        }
    }
}

/// `docs/showcase.md` is the shipped feature demo: every Mermaid,
/// PlantUML, and math surface in it must render offline with the
/// real engines, so the document never shows a broken block.
/// PlantUML families `plantuml-core` does not implement are the
/// documented JVM-fallback case and are reported, not failed.
#[test]
fn showcase_document_renders_every_surface_offline() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/docs/showcase.md");
    let src = std::fs::read_to_string(path).expect("docs/showcase.md must exist");
    let blocks = parse(&src);

    let mut surfaces = Vec::new();
    collect_surfaces(&blocks, &mut surfaces);
    let mut plantuml = Vec::new();
    collect_plantuml_fences(&blocks, &mut plantuml);
    assert!(
        surfaces.len() >= 10,
        "expected the showcase's mermaid/math surfaces, found {}",
        surfaces.len()
    );
    assert!(
        plantuml.len() >= 8,
        "expected the showcase's plantuml fences, found {}",
        plantuml.len()
    );

    let math_display = surfaces
        .iter()
        .filter(|(kind, _)| *kind == SurfaceKind::MathDisplay)
        .count();
    let delimiters = display_math_delimiter_pairs(&src);
    assert_eq!(
        delimiters % 2,
        0,
        "docs/showcase.md has an unpaired $$ delimiter ({delimiters} found)"
    );
    assert_eq!(
        math_display * 2,
        delimiters,
        "every $$ pair in docs/showcase.md must parse into MathDisplay \
             (found {math_display} MathDisplay surfaces, {delimiters} $$ delimiters)"
    );

    let snippet = |s: &str| -> String {
        let flat = s.replace('\n', "\\n");
        if flat.chars().count() > 90 {
            format!("{}…", flat.chars().take(90).collect::<String>())
        } else {
            flat
        }
    };
    for (label, theme) in [("light", light_theme()), ("dark", dark_theme())] {
        let mut engine = SurfaceEngine::new();
        let snap = settle_with(&mut engine, &blocks, &theme);
        engine.take_done();

        let mut failed: Vec<(String, String)> = Vec::new();
        for (kind, source) in &surfaces {
            if *kind == SurfaceKind::Image {
                // Image surfaces are asserted after the theme loop,
                // with the document folder as base_dir — settle_with
                // resolves relative paths against the crate root.
                continue;
            }
            match snap.view(*kind, source) {
                RenderView::Image(bytes) if !bytes.is_empty() => {}
                RenderView::Image(_) => failed.push((
                    format!("{label} {kind:?} {}", snippet(source)),
                    "empty PNG".to_string(),
                )),
                RenderView::Failed(msg) => {
                    failed.push((format!("{label} {kind:?} {}", snippet(source)), msg))
                }
                RenderView::Pending => failed.push((
                    format!("{label} {kind:?} {}", snippet(source)),
                    "still pending".into(),
                )),
            }
        }

        let mut degraded = Vec::new();
        for source in &plantuml {
            match crate::plantuml::render_native_themed(source, &theme) {
                Ok(bytes) if !bytes.is_empty() => {}
                Ok(_) => failed.push((format!("{label} PlantUML"), "empty PNG".into())),
                Err(reason) => {
                    if reason.contains("does not implement") {
                        degraded.push(reason);
                    } else {
                        failed.push((format!("{label} PlantUML"), reason));
                    }
                }
            }
        }

        println!(
            "showcase ({label}): {} mermaid/math surfaces + {} plantuml fences, {} native-miss (JVM path)",
            surfaces.len(),
            plantuml.len(),
            degraded.len()
        );
        for reason in &degraded {
            println!("  JVM-fallback family: {reason}");
        }
        assert!(
            failed.is_empty(),
            "showcase surfaces failed to render under {label}: {failed:#?}"
        );
    }

    // Issue #171 (M3, REQ-011): the showcase's image references
    // resolve against the document folder — the committed
    // placeholder renders, and the intentionally dangling reference
    // (docs/showcase.md §4.7) degrades to the "file not found"
    // chip instead of breaking the document.
    let docs_dir = std::path::Path::new(path)
        .parent()
        .expect("docs/showcase.md lives in docs/");
    let mut image_engine = SurfaceEngine::new();
    let img_snap = settle_images(&mut image_engine, &blocks, Some(docs_dir), false);
    let mut dests = Vec::new();
    collect_images(&blocks, &mut dests);
    assert_eq!(
        dests.len(),
        2,
        "the showcase carries one resolving and one dangling image reference"
    );
    let mut rendered = 0;
    let mut dangling = 0;
    for dest in &dests {
        match img_snap.image_view(dest) {
            ImageView::Ready(img) => {
                assert!(
                    img.width > 0 && img.height > 0,
                    "{dest} decoded to an empty surface"
                );
                rendered += 1;
            }
            ImageView::Failed(msg) => {
                assert_eq!(
                    msg, "file not found",
                    "only the intentional dangling reference may degrade ({dest}): {msg:?}"
                );
                dangling += 1;
            }
            ImageView::Pending => panic!("image {dest} should settle offline"),
        }
    }
    assert_eq!(
        (rendered, dangling),
        (1, 1),
        "the committed showcase image renders and exactly one dangling reference degrades"
    );
}

// ----- issue #169: inline images -----

fn write_temp_png(dir: &std::path::Path, name: &str, w: u32, h: u32, alpha: u8) {
    let mut img = image::RgbaImage::new(w, h);
    for pixel in img.pixels_mut() {
        *pixel = image::Rgba([200, 40, 40, alpha]);
    }
    img.save(dir.join(name)).expect("write png");
}

fn settle_images(
    engine: &mut SurfaceEngine,
    blocks: &[Block],
    base_dir: Option<&std::path::Path>,
    remote_images: bool,
) -> Surfaces {
    let theme = light_theme();
    for _ in 0..SETTLE_ITERATIONS {
        engine.ensure_requests(blocks, &theme, base_dir, remote_images);
        engine.poll();
        let snap = engine.snapshot(&theme, base_dir, remote_images);
        let mut dests = Vec::new();
        collect_images(blocks, &mut dests);
        if dests
            .iter()
            .all(|dest| !matches!(snap.image_view(dest), ImageView::Pending))
        {
            return snap;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("image surfaces did not settle in time");
}

#[test]
fn local_png_decodes_on_the_worker() {
    let dir = std::env::temp_dir().join(format!(
        "slate-md-surf-img-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    write_temp_png(&dir, "pic.png", 8, 4, 255);
    let blocks = parse("![dot](pic.png)\n");
    let mut engine = SurfaceEngine::new();
    let snap = settle_images(&mut engine, &blocks, Some(&dir), false);
    match snap.image_view("pic.png") {
        ImageView::Ready(image) => {
            assert_eq!((image.width, image.height), (8, 4));
            assert!(
                image
                    .render_image
                    .as_bytes(0)
                    .is_some_and(|b| !b.is_empty())
            );
        }
        ImageView::Failed(msg) => panic!("image failed: {msg}"),
        ImageView::Pending => panic!("image pending"),
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn data_uri_png_renders_through_the_engine() {
    let mut img = image::RgbaImage::new(2, 2);
    for pixel in img.pixels_mut() {
        *pixel = image::Rgba([0, 255, 0, 128]);
    }
    let mut bytes = Vec::new();
    img.write_to(
        &mut std::io::Cursor::new(&mut bytes),
        image::ImageFormat::Png,
    )
    .unwrap();
    let b64 = {
        const TABLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in bytes.chunks(3) {
            let a = chunk[0];
            let b = if chunk.len() > 1 { chunk[1] } else { 0 };
            let c = if chunk.len() > 2 { chunk[2] } else { 0 };
            out.push(TABLE[(a >> 2) as usize] as char);
            out.push(TABLE[(((a & 0x03) << 4) | (b >> 4)) as usize] as char);
            if chunk.len() > 1 {
                out.push(TABLE[(((b & 0x0f) << 2) | (c >> 6)) as usize] as char);
            } else {
                out.push('=');
            }
            if chunk.len() > 2 {
                out.push(TABLE[(c & 0x3f) as usize] as char);
            } else {
                out.push('=');
            }
        }
        out
    };
    let dest = format!("data:image/png;base64,{b64}");
    let blocks = parse(&format!("![embed]({dest})\n"));
    let mut engine = SurfaceEngine::new();
    let snap = settle_images(&mut engine, &blocks, None, false);
    match snap.image_view(&dest) {
        ImageView::Ready(image) => {
            assert_eq!((image.width, image.height), (2, 2));
            // BGRA: the alpha byte sits at offset 3.
            assert_eq!(image.render_image.as_bytes(0).unwrap()[3], 128);
        }
        ImageView::Failed(msg) => panic!("data uri failed: {msg}"),
        ImageView::Pending => panic!("data uri pending"),
    }
}

#[test]
fn missing_image_degrades_with_file_not_found() {
    let blocks = parse("![gone](missing-image-169.png)\n");
    let mut engine = SurfaceEngine::new();
    let snap = settle_images(&mut engine, &blocks, None, false);
    match snap.image_view("missing-image-169.png") {
        ImageView::Failed(msg) => assert_eq!(msg, "file not found"),
        other => panic!(
            "expected failure, got {:?}",
            matches!(other, ImageView::Pending)
        ),
    }
}

/// Issue #170 (REQ-004): the setting defaults off — a remote
/// destination degrades to chip + reason. The snapshot gate
/// answers before any worker submission (no failure entry is
/// recorded), so flipping the setting on retries without a cache
/// clear; M1's worker-recorded degradation becomes immediate and
/// retry-safe.
#[test]
fn remote_image_degrades_with_remote_disabled() {
    let dest = "https://example.invalid/pic.png";
    let blocks = parse(&format!("![remote]({dest})\n"));
    let mut engine = SurfaceEngine::new();
    let snap = settle_images(&mut engine, &blocks, None, false);
    match snap.image_view(dest) {
        ImageView::Failed(msg) => assert_eq!(msg, "remote images disabled"),
        ImageView::Ready(_) => panic!("remote image must not render while off"),
        ImageView::Pending => panic!("remote image should settle as failed"),
    }
}

/// Issue #187 acceptance: a document whose decoded RGBA total
/// exceeds the old 64 MiB compressed-budget cache renders
/// steadily — every image settles, nothing cycles back to
/// `Pending` on a later frame, and the same `Arc` pixel/render
/// handles come back (no re-decode, no per-frame texture churn).
#[test]
fn multi_image_document_over_64mib_settles_and_stays_settled() {
    let dir = temp_fixture_dir("thrash");
    for name in ["a.png", "b.png", "c.png"] {
        write_temp_png(&dir, name, 3000, 3000, 255);
    }
    let blocks = parse("![a](a.png)\n![b](b.png)\n![c](c.png)\n");
    let mut engine = SurfaceEngine::new();
    let snap = settle_images(&mut engine, &blocks, Some(&dir), false);
    let theme = light_theme();
    let mut dests = Vec::new();
    collect_images(&blocks, &mut dests);
    assert_eq!(dests.len(), 3);
    let first: Vec<DecodedSurfaceImage> = dests
        .iter()
        .map(|dest| match snap.image_view(dest) {
            ImageView::Ready(img) => img,
            _ => panic!("image {dest} should settle in one document pass"),
        })
        .collect();
    assert!(
        !engine.has_pending(),
        "a settled document must leave nothing in flight"
    );
    // 3 × 3000×3000 RGBA = 108 MiB — over the old 64 MiB budget;
    // with issue #187's pinning and separate budget nothing
    // cycles out and back.
    engine.ensure_requests(&blocks, &theme, Some(&dir), false);
    engine.poll();
    let snap2 = engine.snapshot(&theme, Some(&dir), false);
    for (dest, first_img) in dests.iter().zip(&first) {
        match snap2.image_view(dest) {
            ImageView::Ready(img) => {
                assert!(
                    Arc::ptr_eq(&img.render_image, &first_img.render_image),
                    "{dest} rebuilt its RenderImage across frames"
                );
            }
            _ => panic!("image {dest} regressed after settling"),
        }
    }
    assert!(!engine.has_pending());
}

/// Issue #187: the dimensions map backs the layout-stable pending
/// box — populated on every successful decode and retired per
/// document on every `ensure_requests`, so it cannot grow
/// unbounded across document switches.
#[test]
fn image_dimensions_track_the_open_document() {
    let dir = temp_fixture_dir("dims");
    write_temp_png(&dir, "small.png", 8, 6, 255);
    let blocks = parse("![s](small.png)\n");
    let mut engine = SurfaceEngine::new();
    let _snap = settle_images(&mut engine, &blocks, Some(&dir), false);
    let snap = engine.snapshot(&light_theme(), Some(&dir), false);
    assert_eq!(snap.image_dimensions("small.png"), Some((8, 6)));
    // A different document leaves: its dimensions retire.
    let other = temp_fixture_dir("dims-other");
    write_temp_png(&other, "other.png", 4, 4, 255);
    let blocks2 = parse("![o](other.png)\n");
    engine.ensure_requests(&blocks2, &light_theme(), Some(&other), false);
    let snap2 = engine.snapshot(&light_theme(), Some(&other), false);
    assert_eq!(snap2.image_dimensions("small.png"), None);
    assert_eq!(snap2.image_dimensions("other.png"), None, "not decoded yet");
}

// ----- issue #170: M2 formats through the engine (REQ-009) -----

/// A unique-per-test fixture directory (the
/// `local_png_decodes_on_the_worker` pattern).
fn temp_fixture_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "slate-md-surf-{}-{}-{}",
        tag,
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Issue #170 (REQ-009): one headless render per format — SVG
/// rasterizes through usvg on the worker at its natural size
/// (ADR-02), with the bundled font database available for text.
#[test]
fn svg_renders_through_the_engine() {
    let dir = temp_fixture_dir("svg");
    std::fs::write(
            dir.join("pic.svg"),
            b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"6\" height=\"4\"><rect width=\"6\" height=\"4\" fill=\"#ff0000\"/></svg>",
        )
        .unwrap();
    let blocks = parse("![dot](pic.svg)\n");
    let mut engine = SurfaceEngine::new();
    let snap = settle_images(&mut engine, &blocks, Some(&dir), false);
    match snap.image_view("pic.svg") {
        ImageView::Ready(image) => {
            assert_eq!((image.width, image.height), (6, 4));
            let pixel = image.render_image.as_bytes(0).unwrap();
            assert_eq!(&pixel[..3], &[0, 0, 255], "fill color (BGRA)");
        }
        ImageView::Failed(msg) => panic!("image failed: {msg}"),
        ImageView::Pending => panic!("image pending"),
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Issue #170 (REQ-009): WebP decodes through the `image` crate's
/// pure-Rust codec on the worker.
#[test]
fn webp_renders_through_the_engine() {
    let dir = temp_fixture_dir("webp");
    let mut img = image::RgbaImage::new(3, 2);
    for pixel in img.pixels_mut() {
        *pixel = image::Rgba([10, 200, 90, 255]);
    }
    let mut bytes = Vec::new();
    image::codecs::webp::WebPEncoder::new_lossless(&mut bytes)
        .encode(img.as_raw(), 3, 2, image::ExtendedColorType::Rgba8)
        .unwrap();
    std::fs::write(dir.join("pic.webp"), &bytes).unwrap();
    let blocks = parse("![dot](pic.webp)\n");
    let mut engine = SurfaceEngine::new();
    let snap = settle_images(&mut engine, &blocks, Some(&dir), false);
    match snap.image_view("pic.webp") {
        ImageView::Ready(image) => {
            assert_eq!((image.width, image.height), (3, 2));
            assert_eq!(
                &image.render_image.as_bytes(0).unwrap()[..4],
                &[90, 200, 10, 255],
                "BGRA pixel"
            );
        }
        ImageView::Failed(msg) => panic!("image failed: {msg}"),
        ImageView::Pending => panic!("image pending"),
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Issue #170 (REQ-009): an animated GIF shows its **first
/// frame** (ADR-03) — the engine test asserts frame 0's
/// dimensions and color, never frame 1's.
#[test]
fn gif_first_frame_renders_through_the_engine() {
    let dir = temp_fixture_dir("gif");
    use image::codecs::gif::{GifEncoder, Repeat};
    let mut bytes = Vec::new();
    {
        let mut encoder = GifEncoder::new(&mut bytes);
        encoder.set_repeat(Repeat::Finite(1)).unwrap();
        // Frame 0: 6×4 red. Frame 1: 6×4 blue — a playback or
        // ordering leak would surface as the blue pixel.
        let mut frame0 = vec![0u8; 6 * 4 * 4];
        for px in frame0.chunks_exact_mut(4) {
            px.copy_from_slice(&[255, 0, 0, 255]);
        }
        let mut frame1 = vec![0u8; 6 * 4 * 4];
        for px in frame1.chunks_exact_mut(4) {
            px.copy_from_slice(&[0, 0, 255, 255]);
        }
        encoder
            .encode(&frame0, 6, 4, image::ExtendedColorType::Rgba8)
            .unwrap();
        encoder
            .encode(&frame1, 6, 4, image::ExtendedColorType::Rgba8)
            .unwrap();
    }
    std::fs::write(dir.join("pic.gif"), &bytes).unwrap();
    let blocks = parse("![dot](pic.gif)\n");
    let mut engine = SurfaceEngine::new();
    let snap = settle_images(&mut engine, &blocks, Some(&dir), false);
    match snap.image_view("pic.gif") {
        ImageView::Ready(image) => {
            assert_eq!((image.width, image.height), (6, 4), "frame-0 dims");
            let pixel = image.render_image.as_bytes(0).unwrap();
            assert_eq!(&pixel[..3], &[0, 0, 255], "frame-0 color (BGRA)");
        }
        ImageView::Failed(msg) => panic!("image failed: {msg}"),
        ImageView::Pending => panic!("image pending"),
    }
    let _ = std::fs::remove_dir_all(&dir);
}

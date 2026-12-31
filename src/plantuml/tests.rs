use crate::diagram_theme::DiagramTheme;
use crate::markdown::Block;
use std::env;
use std::path::{Path, PathBuf};

use super::cache::cache_key;
use super::png::{PNG_IEND, PNG_SIG, scan_png};
use super::probe::{APP_DIR, JAR_FILENAME, PLANTUML_RELEASES_URL, find_on_path, jar_path};
use super::smetana::{collect_plantuml, ensure_smetana};
use super::*;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

mod daemon;
mod native;
mod theming;

// Test sections split into focused submodules by concern (issue #232,
// move-only). The shared helpers (temp_dir/fake_png/puml_block/
// light_theme), source constants, and the engine poll/settle helpers
// stay in this root; submodules reach everything through `use super::*;`.

/// A temp directory unique per test (parallel-safe), removed at
/// the end of each test that creates one.
fn temp_dir(tag: &str) -> PathBuf {
    static SEQ: AtomicUsize = AtomicUsize::new(0);
    let dir = env::temp_dir().join(format!(
        "slate-plantuml-{}-{}-{}",
        std::process::id(),
        tag,
        SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn fake_png(payload: &[u8]) -> Vec<u8> {
    let mut v = PNG_SIG.to_vec();
    v.extend_from_slice(payload);
    v.extend_from_slice(PNG_IEND);
    v
}

fn puml_block(info: Option<&str>, text: &str) -> Block {
    Block::CodeBlock {
        info: info.map(str::to_string),
        text: text.to_string(),
        range: 0..10,
    }
}

/// Issue #131: the light palette's theme — the default under which
/// the pre-theming tests run.
fn light_theme() -> DiagramTheme {
    DiagramTheme::from_palette(&crate::markdown_render::Palette::light())
}

const SRC: &str = "@startuml\nA->B\n@enduml\n";
const CLASS_SRC: &str = "@startuml\nclass Alpha\nclass Beta\nAlpha <|-- Beta\n@enduml\n";
const COMPONENT_SRC: &str = "@startuml\ncomponent A\ncomponent B\nA --> B\n@enduml\n";

/// A diagram type `plantuml-core` 0.6 does not implement (probe-verified).
const UNSUPPORTED_SRC: &str = "@starttiming\nf0 is {build 1}\n@endtiming\n";

/// `plantuml-core` rejects remote includes as a syntax error
/// (offline-first, issue #47) — probe/spike-verified message.
const URL_INCLUDE_SRC: &str =
    "@startuml\n!include https://example.com/remote.puml\nA->B\n@enduml\n";

// ----- cache keying (issue #4 change 5) -----

#[test]
fn cache_key_is_stable_for_identical_input() {
    let config = RenderConfig { smetana: false };
    assert_eq!(
        cache_key(SRC, &config, &[0u8; 32]),
        cache_key(SRC, &config, &[0u8; 32])
    );
}

#[test]
fn cache_key_separates_sources() {
    let config = RenderConfig::default();
    assert_ne!(
        cache_key(SRC, &config, &[0u8; 32]),
        cache_key("@startuml\nX->Y\n@enduml\n", &config, &[0u8; 32])
    );
}

#[test]
fn cache_key_separates_smetana_config() {
    let off = RenderConfig { smetana: false };
    let on = RenderConfig { smetana: true };
    // Same source, different layout engine ⇒ different bytes ⇒ different key.
    assert_ne!(
        cache_key(SRC, &off, &[0u8; 32]),
        cache_key(SRC, &on, &[0u8; 32])
    );
}

#[test]
fn cache_key_separates_themes() {
    // Issue #131: the theme hash is part of the key, so the same
    // source under two palettes never shares a cache entry.
    let config = RenderConfig::default();
    let light = light_theme().hash_tag();
    let dark = DiagramTheme::from_palette(&crate::markdown_render::Palette::dark()).hash_tag();
    assert_ne!(light, dark);
    assert_eq!(
        cache_key(SRC, &config, &light),
        cache_key(SRC, &config, &light)
    );
    assert_ne!(
        cache_key(SRC, &config, &light),
        cache_key(SRC, &config, &dark)
    );
}

// ----- Smetana fallback (issue #4 change 3) -----

#[test]
fn smetana_inserted_after_start_line() {
    let out = ensure_smetana("@startuml\nA->B\n@enduml\n", true);
    assert_eq!(out, "@startuml\n!pragma layout smetana\nA->B\n@enduml\n");
}

#[test]
fn smetana_appended_when_start_line_has_no_newline() {
    let out = ensure_smetana("@startuml A->B @enduml", true);
    assert!(out.starts_with("@startuml A->B @enduml"));
    assert!(out.contains("!pragma layout smetana"));
}

#[test]
fn smetana_keeps_user_pinned_layout() {
    let src = "@startuml\n!pragma layout dot\nA->B\n@enduml\n";
    assert_eq!(ensure_smetana(src, true), src);
}

#[test]
fn smetana_prepended_without_start_marker() {
    let out = ensure_smetana("A->B", true);
    assert_eq!(out, "!pragma layout smetana\nA->B");
}

#[test]
fn smetana_noop_when_disabled() {
    let src = "@startuml\nA->B\n@enduml\n";
    assert_eq!(ensure_smetana(src, false), src);
}

#[test]
fn smetana_injection_is_idempotent() {
    let once = ensure_smetana(SRC, true);
    let twice = ensure_smetana(&once, true);
    assert_eq!(once, twice);
}

// ----- pipe framing (issue #4 change 5) -----

#[test]
fn scan_png_extracts_image_from_junk() {
    let img = fake_png(b"payload-one");
    let mut stream = b"WARNING: something\n".to_vec();
    stream.extend_from_slice(&img);
    stream.extend_from_slice(b"trailing noise");
    let (found, consumed) = scan_png(&stream).expect("one complete PNG");
    assert_eq!(found, img);
    assert_eq!(consumed, b"WARNING: something\n".len() + img.len());
}

#[test]
fn scan_png_finds_two_images_in_sequence() {
    let a = fake_png(b"first");
    let b = fake_png(b"second");
    let mut stream = a.clone();
    stream.extend_from_slice(&b);
    let (found_a, consumed_a) = scan_png(&stream).expect("first");
    assert_eq!(found_a, a);
    let (found_b, _) = scan_png(&stream[consumed_a..]).expect("second");
    assert_eq!(found_b, b);
}

#[test]
fn scan_png_none_for_partial_stream() {
    // Signature + payload, but no IEND yet: not a complete image.
    let partial = [PNG_SIG, b"\x00\x00\x00\x13IHDR..."].concat();
    assert!(scan_png(&partial).is_none());
}

#[test]
fn scan_png_none_for_empty_and_garbage() {
    assert!(scan_png(&[]).is_none());
    assert!(scan_png(b"plain text error, no png here").is_none());
}

// ----- system probes (issue #4 change 4) -----

#[test]
fn find_on_path_locates_bare_and_exe_names() {
    let dir = temp_dir("path-probe");
    std::fs::write(dir.join("slate-probe-bare"), b"").unwrap();
    std::fs::write(dir.join("slate-probe-exe.exe"), b"").unwrap();
    let var = dir.as_os_str().to_os_string();
    assert_eq!(
        find_on_path(Some(var.as_os_str()), "slate-probe-bare"),
        Some(dir.join("slate-probe-bare"))
    );
    // The `.exe` candidate is checked on every platform, so a
    // bare name with only an `.exe` file still resolves.
    assert_eq!(
        find_on_path(Some(var.as_os_str()), "slate-probe-exe"),
        Some(dir.join("slate-probe-exe.exe"))
    );
    assert!(find_on_path(Some(var.as_os_str()), "slate-probe-absent").is_none());
    assert!(find_on_path(None, "slate-probe-bare").is_none());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn jar_path_follows_app_dir_convention() {
    let p = jar_path(Path::new("base"));
    assert_eq!(p.file_name().unwrap(), JAR_FILENAME);
    assert_eq!(p.parent().unwrap().file_name().unwrap(), APP_DIR);
}

// ----- info-string routing -----

#[test]
fn is_plantuml_matches_first_token_only() {
    assert!(is_plantuml(Some("plantuml")));
    assert!(is_plantuml(Some("plantuml foo")));
    assert!(is_plantuml(Some("  plantuml\tx")));
    assert!(!is_plantuml(Some("plantuml-x")));
    assert!(!is_plantuml(Some("PlantUML"))); // exact, case-sensitive token
    assert!(!is_plantuml(Some("rust")));
    assert!(!is_plantuml(None));
}

#[test]
fn collect_plantuml_finds_nested_sources() {
    let blocks = vec![
        puml_block(Some("plantuml"), "top"),
        Block::BlockQuote {
            children: vec![puml_block(Some("plantuml svg"), "quoted")],
            range: 0..0,
        },
        Block::List {
            ordered: false,
            start: None,
            items: vec![crate::markdown::ListItem {
                task: None,
                blocks: vec![puml_block(Some("plantuml"), "listed")],
                range: 0..0,
            }],
            range: 0..0,
        },
        puml_block(Some("rust"), "not-a-diagram"),
    ];
    let mut out = Vec::new();
    collect_plantuml(&blocks, &mut out);
    assert_eq!(out, vec!["top", "quoted", "listed"]);
}

/// poll + snapshot + view in one helper (mirrors the app's frame
/// loop) under the light theme — the pre-theming default.
fn snap_view(engine: &mut PlantumlEngine, source: &str, theme: &DiagramTheme) -> DiagramView {
    engine.poll();
    engine.snapshot(theme).view(source)
}

/// poll until `source` leaves `Pending` (or the attempt budget runs
/// out), mirroring the app's frame loop.
fn settle_view(engine: &mut PlantumlEngine, source: &str, theme: &DiagramTheme) -> DiagramView {
    let mut view = snap_view(engine, source, theme);
    for _ in 0..200 {
        if !matches!(view, DiagramView::Pending) {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
        view = snap_view(engine, source, theme);
    }
    view
}

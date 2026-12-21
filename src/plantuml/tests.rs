use std::env;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use crate::markdown::Block;

use super::*;
use super::cache::cache_key;
use super::png::{scan_png, PNG_IEND, PNG_SIG};
use super::probe::{find_on_path, jar_path, APP_DIR, JAR_FILENAME};
use super::smetana::{collect_plantuml, ensure_smetana};

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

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

const SRC: &str = "@startuml\nA->B\n@enduml\n";

// ----- cache keying (issue #4 change 5) -----

#[test]
fn cache_key_is_stable_for_identical_input() {
    let config = RenderConfig { smetana: false };
    assert_eq!(cache_key(SRC, &config), cache_key(SRC, &config));
}

#[test]
fn cache_key_separates_sources() {
    let config = RenderConfig::default();
    assert_ne!(cache_key(SRC, &config), cache_key("@startuml\nX->Y\n@enduml\n", &config));
}

#[test]
fn cache_key_separates_smetana_config() {
    let off = RenderConfig { smetana: false };
    let on = RenderConfig { smetana: true };
    // Same source, different layout engine ⇒ different bytes ⇒ different key.
    assert_ne!(cache_key(SRC, &off), cache_key(SRC, &on));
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

// ----- degradation (issue #4 acceptance 3) -----

#[test]
fn missing_java_degrades_to_java_missing_hint() {
    let mut engine = PlantumlEngine::with_probes(Probes::default());
    engine.ensure_requests(&[puml_block(Some("plantuml"), SRC)]);
    let snap = engine.snapshot();
    assert!(matches!(
        snap.view(SRC),
        DiagramView::Unavailable(Unavailable::JavaMissing)
    ));
    assert!(snap.view(SRC).hint_text().contains("Java"));
}

#[test]
fn missing_jar_degrades_to_jar_missing_with_path() {
    let dir = temp_dir("jar-missing");
    let fake_java = dir.join("java");
    std::fs::write(&fake_java, b"").unwrap();
    let expected = dir.join("slate-md").join("plantuml.jar");
    let mut engine = PlantumlEngine::with_probes(Probes {
        java: Some(fake_java),
        dot: true,
        jar_expected: Some(expected.clone()),
        jar: None,
    });
    engine.ensure_requests(&[puml_block(Some("plantuml"), SRC)]);
    let snap = engine.snapshot();
    assert_eq!(
        snap.view(SRC),
        DiagramView::Unavailable(Unavailable::JarMissing { path: expected })
    );
    let hint = snap.view(SRC).hint_text();
    assert!(hint.contains("plantuml.jar"));
    assert!(hint.contains(PLANTUML_RELEASES_URL));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn spawn_failure_becomes_render_failed_without_java() {
    // Point the engine at a definitely-missing java and a fake jar:
    // the worker's spawn fails at the OS level and the request
    // comes back RenderFailed — no JVM needed on any machine.
    let dir = temp_dir("spawn-fail");
    let fake_java = dir.join("definitely-not-java");
    let fake_jar = dir.join("plantuml.jar");
    std::fs::write(&fake_jar, b"not a real jar").unwrap();
    let mut engine = PlantumlEngine::with_probes(Probes {
        java: Some(fake_java),
        dot: false,
        jar_expected: Some(fake_jar.clone()),
        jar: Some(fake_jar),
    });
    engine.ensure_requests(&[puml_block(Some("plantuml"), SRC)]);
    // Spawn failure is immediate; poll generously anyway.
    let mut view = snap_view(&mut engine, SRC);
    for _ in 0..200 {
        if matches!(view, DiagramView::Unavailable(_)) {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
        view = snap_view(&mut engine, SRC);
    }
    assert!(
        matches!(view, DiagramView::Unavailable(Unavailable::RenderFailed(_))),
        "expected RenderFailed, got {view:?}"
    );
    std::fs::remove_dir_all(&dir).ok();
}

/// poll + snapshot + view in one helper (mirrors the app's frame loop).
fn snap_view(engine: &mut PlantumlEngine, source: &str) -> DiagramView {
    engine.poll();
    engine.snapshot().view(source)
}

#[test]
fn hint_messages_carry_actionable_detail() {
    let java = Unavailable::JavaMissing;
    assert!(java.hint().contains("Java"));
    let path = PathBuf::from("/tmp/x/plantuml.jar");
    let jar = Unavailable::JarMissing { path: path.clone() };
    let hint = jar.hint();
    assert!(hint.contains(&path.display().to_string()));
    assert!(hint.contains(PLANTUML_RELEASES_URL));
    let failed = Unavailable::RenderFailed("boom".into());
    assert!(failed.hint().contains("boom"));
}

#[test]
fn cached_image_wins_over_pending_and_blocked() {
    let config = RenderConfig::default();
    let key = cache_key(SRC, &config);
    let mut diagrams = Diagrams::new(config);
    diagrams.entries.insert(key, Arc::from(&b"png-bytes"[..]));
    assert!(matches!(diagrams.view(SRC), DiagramView::Image(_)));
    // Unknown source reads as Pending while nothing is blocked.
    assert!(matches!(diagrams.view("other"), DiagramView::Pending));
}

impl DiagramView {
    /// Hint text for the degraded views (empty for images/pending).
    fn hint_text(&self) -> String {
        match self {
            DiagramView::Unavailable(u) => u.hint(),
            _ => String::new(),
        }
    }
}

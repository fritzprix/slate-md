use crate::diagram_theme::DiagramTheme;
use crate::markdown::Block;
use std::env;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::cache::cache_key;
use super::daemon::{Jvm, extract_plantuml_error};
use super::framing::validate_daemon_framing;
use super::native::{self, NativeError, Route};
use super::png::{PNG_IEND, PNG_SIG, scan_png};
use super::probe::{APP_DIR, JAR_FILENAME, PLANTUML_RELEASES_URL, find_on_path, jar_path};
use super::smetana::{collect_plantuml, ensure_smetana};
use super::*;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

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

// ----- native rendering (issue #47) -----

#[test]
fn native_renders_common_families_without_jvm() {
    // No JVM and no jar anywhere (default probes): sequence, class,
    // and component diagrams still render, because plantuml-core +
    // resvg need neither (issue #47).
    let mut engine = PlantumlEngine::with_probes(Probes::default());
    let blocks = [
        puml_block(Some("plantuml"), SRC),
        puml_block(Some("plantuml"), CLASS_SRC),
        puml_block(Some("plantuml"), COMPONENT_SRC),
    ];
    engine.ensure_requests(&blocks, &light_theme());
    let mut rendered = 0;
    for _ in 0..200 {
        engine.poll();
        let snap = engine.snapshot(&light_theme());
        rendered = [SRC, CLASS_SRC, COMPONENT_SRC]
            .iter()
            .filter(|src| {
                matches!(
                    snap.view(src),
                    DiagramView::Image(bytes) if bytes.starts_with(PNG_SIG) && bytes.len() > 500
                )
            })
            .count();
        if rendered == 3 {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    assert_eq!(
        rendered, 3,
        "sequence, class, and component diagrams should render natively without a JVM"
    );
}

#[test]
fn syntax_error_surfaces_without_jvm() {
    // `!include https://…` never fetches (offline-first): plantuml-core
    // reports it as a syntax error and the worker surfaces it without
    // spawning a JVM (issue #47).
    let mut engine = PlantumlEngine::with_probes(Probes::default());
    engine.ensure_requests(
        &[puml_block(Some("plantuml"), URL_INCLUDE_SRC)],
        &light_theme(),
    );
    match settle_view(&mut engine, URL_INCLUDE_SRC, &light_theme()) {
        DiagramView::Unavailable(Unavailable::RenderFailed(msg)) => {
            assert!(msg.contains("Cannot open URL"), "unexpected message: {msg}");
        }
        other => panic!("expected RenderFailed, got {other:?}"),
    }
}

#[test]
fn empty_diagram_source_hits_the_empty_render_guard() {
    // Issue #131 changed the contract here: the worker injects the
    // theme's skinparams into every source without one, so a bare
    // `@startuml @enduml` is no longer an "Empty description" syntax
    // error — the parser accepts the injected block, produces an
    // elementless SVG, and the issue #47 empty-render guard rejects
    // it (surfaced without any JVM work).
    let src = "@startuml\n@enduml\n";
    let mut engine = PlantumlEngine::with_probes(Probes::default());
    engine.ensure_requests(&[puml_block(Some("plantuml"), src)], &light_theme());
    match settle_view(&mut engine, src, &light_theme()) {
        DiagramView::Unavailable(Unavailable::RenderFailed(msg)) => {
            assert!(msg.contains("empty diagram"), "unexpected message: {msg}");
        }
        other => panic!("expected RenderFailed, got {other:?}"),
    }
}

#[test]
fn empty_render_guard_rejects_elementless_svg() {
    // The guard is a tag heuristic: a bare SVG root is empty, real
    // diagram SVGs (any drawable element) are not (issue #47).
    assert!(native::is_empty_render(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"6\" height=\"6\"/>"
    ));
    assert!(!native::is_empty_render(
        "<svg><rect width=\"2\" height=\"2\"/></svg>"
    ));
    assert!(!native::is_empty_render(
        &plantuml_core::render(SRC).unwrap()
    ));
}

#[test]
fn unsupported_diagram_degrades_with_install_hint_without_jvm() {
    // No JVM: a diagram type the native renderer lacks keeps its
    // source with a hint quoting the expected jar path and the
    // releases URL (the old `JarMissing` hint, issue #47).
    let dir = temp_dir("no-jvm-unsupported");
    let expected = dir.join("slate-md").join("plantuml.jar");
    let mut engine = PlantumlEngine::with_probes(Probes {
        // java present, jar absent ⇒ the jar-missing note (path + URL).
        java: Some(dir.join("java")),
        dot: true,
        jar_expected: Some(expected.clone()),
        ..Probes::default()
    });
    engine.ensure_requests(
        &[puml_block(Some("plantuml"), UNSUPPORTED_SRC)],
        &light_theme(),
    );
    match settle_view(&mut engine, UNSUPPORTED_SRC, &light_theme()) {
        DiagramView::Unavailable(Unavailable::RenderFailed(msg)) => {
            assert!(msg.contains("timing"), "unexpected message: {msg}");
            assert!(msg.contains(&expected.display().to_string()));
            assert!(msg.contains(PLANTUML_RELEASES_URL));
        }
        other => panic!("expected RenderFailed, got {other:?}"),
    }
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn route_falls_back_only_for_jvm_candidate_failures() {
    // (issue #47) pure routing: `Unsupported`/`Empty` go to the JVM
    // when one is ready; everything else surfaces.
    let unsupported = NativeError::Unsupported("timing".into());
    let empty = NativeError::Empty;
    assert_eq!(native::route(&unsupported, true), Route::FallbackJvm);
    assert_eq!(native::route(&empty, true), Route::FallbackJvm);
    assert_eq!(native::route(&unsupported, false), Route::Surface);
    assert_eq!(native::route(&empty, false), Route::Surface);
    assert_eq!(
        native::route(&NativeError::Syntax("boom".into()), true),
        Route::Surface
    );
    assert_eq!(native::route(&NativeError::NoDiagram, true), Route::Surface);
    assert_eq!(
        native::route(&NativeError::Raster("x".into()), true),
        Route::Surface
    );
}

#[test]
fn jvm_missing_notes_carry_install_detail() {
    // The old `JavaMissing`/`JarMissing` hints live on as install
    // details inside the degraded message (issue #47).
    let no_java = Jvm {
        java: None,
        jar: None,
        jar_expected: None,
    };
    assert!(no_java.missing_note().contains("Java"));
    let dir = temp_dir("jvm-note");
    let expected = dir.join("slate-md").join("plantuml.jar");
    let no_jar = Jvm {
        java: Some(PathBuf::from("/usr/bin/java")),
        jar: None,
        jar_expected: Some(expected.clone()),
    };
    let note = no_jar.missing_note();
    assert!(note.contains(&expected.display().to_string()));
    assert!(note.contains(PLANTUML_RELEASES_URL));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn unsupported_falls_back_to_jvm_and_reports_spawn_failure() {
    // SRC renders natively since issue #47, so the JVM spawn-failure
    // path needs a diagram type the native renderer lacks. The worker
    // routes it to the JVM, the OS-level spawn of the missing `java`
    // fails, and the request comes back RenderFailed — no JVM needed
    // on any machine.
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
    engine.ensure_requests(
        &[puml_block(Some("plantuml"), UNSUPPORTED_SRC)],
        &light_theme(),
    );
    let view = settle_view(&mut engine, UNSUPPORTED_SRC, &light_theme());
    assert!(
        matches!(view, DiagramView::Unavailable(Unavailable::RenderFailed(_))),
        "expected RenderFailed, got {view:?}"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn hint_messages_carry_actionable_detail() {
    let failed = Unavailable::RenderFailed("boom".into());
    assert!(failed.hint().contains("boom"));
    assert!(failed.hint().contains("source above is kept"));
}

#[test]
fn cached_image_wins_over_pending() {
    let config = RenderConfig::default();
    let key = cache_key(SRC, &config, &[0u8; 32]);
    let mut diagrams = Diagrams::new(config, [0u8; 32]);
    diagrams.entries.insert(key, Arc::from(&b"png-bytes"[..]));
    assert!(matches!(diagrams.view(SRC), DiagramView::Image(_)));
    // Unknown source reads as Pending while nothing is in flight.
    assert!(matches!(diagrams.view("other"), DiagramView::Pending));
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
// ----- themed rendering (issue #131) -----

#[test]
fn themed_renders_differ_per_theme_and_round_trip_from_cache() {
    // Issue #131 acceptance: offline themed PNGs — the same PlantUML
    // source renders differently under the light and dark themes (the
    // worker injects each theme's skinparams), and flipping back
    // serves the cached bytes without re-rendering.
    let light = light_theme();
    let dark = DiagramTheme::from_palette(&crate::markdown_render::Palette::dark());
    let mut engine = PlantumlEngine::with_probes(Probes::default());
    let blocks = [puml_block(Some("plantuml"), SRC)];

    engine.ensure_requests(&blocks, &light);
    let DiagramView::Image(light_png) = settle_view(&mut engine, SRC, &light) else {
        panic!("light render did not settle");
    };
    assert!(
        light_png.starts_with(PNG_SIG) && light_png.len() > 200,
        "light render must be a real PNG"
    );
    engine.take_done();

    // The dark theme is a cache miss: it must render fresh bytes.
    engine.ensure_requests(&blocks, &dark);
    let mut dark_png = None;
    for _ in 0..200 {
        engine.poll();
        if let DiagramView::Image(bytes) = engine.snapshot(&dark).view(SRC) {
            dark_png = Some(bytes);
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    let dark_png = dark_png.expect("dark render did not settle");
    assert_ne!(
        light_png, dark_png,
        "the theme must change the rendered bytes"
    );
    engine.take_done();

    // Round trip: the light render is served from cache — no new
    // work, identical bytes.
    engine.ensure_requests(&blocks, &light);
    engine.poll();
    assert!(
        !engine.take_done(),
        "light render must be served from cache after the round trip"
    );
    let DiagramView::Image(cached) = engine.snapshot(&light).view(SRC) else {
        panic!("cached light render missing");
    };
    assert_eq!(cached, light_png);
}

// ----- JVM daemon stderr ERROR detection (issue #168) -----

#[test]
fn extract_plantuml_error_reads_the_probe_verified_block() {
    // Real plantuml 1.2023.12 `-pipe -tpng` stderr for a syntax error:
    // marker line, error-count line, message lines.
    let stderr = "ERROR\n1\nSyntax Error?\nSome diagram description contains errors\n";
    assert_eq!(
        extract_plantuml_error(stderr).as_deref(),
        Some("plantuml: Syntax Error? Some diagram description contains errors")
    );
}

#[test]
fn extract_plantuml_error_reads_include_failures() {
    let stderr =
        "ERROR\n1\ncannot include /tmp/missing.puml\nSome diagram description contains errors\n";
    assert_eq!(
        extract_plantuml_error(stderr).as_deref(),
        Some("plantuml: cannot include /tmp/missing.puml Some diagram description contains errors")
    );
}

#[test]
fn extract_plantuml_error_ignores_clean_stderr() {
    // A valid render's stderr is empty (probe-verified); JVM chatter
    // never matches the bare `ERROR` marker line.
    assert_eq!(extract_plantuml_error(""), None);
    assert_eq!(extract_plantuml_error("WARNING: something\n"), None);
    assert_eq!(extract_plantuml_error("ERROR: not the marker\n"), None);
}

#[test]
fn extract_plantuml_error_handles_a_missing_count_line() {
    assert_eq!(
        extract_plantuml_error("ERROR\nSyntax Error?\n").as_deref(),
        Some("plantuml: Syntax Error?")
    );
}

#[test]
fn extract_plantuml_error_takes_the_first_block_and_stays_bounded() {
    let stderr = "ERROR\n2\nfirst message\nsecond line\nERROR\n1\nlater block\n";
    assert_eq!(
        extract_plantuml_error(stderr).as_deref(),
        Some("plantuml: first message second line")
    );
    let long = format!("ERROR\n1\n{}\n", "x".repeat(500));
    let msg = extract_plantuml_error(&long).expect("a message");
    assert!(msg.chars().count() <= "plantuml: ".chars().count() + 200);
}

#[test]
fn extract_plantuml_error_survives_a_bare_marker() {
    assert_eq!(
        extract_plantuml_error("ERROR\n").as_deref(),
        Some("plantuml: diagram rejected")
    );
}

/// Issue #168: a fake `java -jar plantuml.jar -pipe -tpng` daemon —
/// a POSIX shell script that behaves like PlantUML for exactly the
/// two cases the fix must distinguish: a source containing `error-me`
/// gets the error PNG plus the stderr `ERROR` report (and keeps
/// running), everything else gets a valid PNG with silent stderr.
/// Every spawn appends a line to the log path embedded in the script,
/// so the test can prove the persistent daemon survives a diagram
/// error and is reused.
#[cfg(unix)]
fn write_fake_plantuml_java(dir: &Path, log: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let script = dir.join("fake-java");
    std::fs::write(
        &script,
        format!(
            r#"#!/bin/sh
# Fake PlantUML daemon (issue #168 test double).
echo "spawn $$" >> "{log}"
buf=""
while IFS= read -r line; do
    buf="$buf$line
"
    case "$line" in
        *"@enduml"*|*"@endtiming"*)
            case "$buf" in
                *"error-me"*)
                    printf '\211PNG\r\n\032\nerror-image-payload'
                    printf '\000\000\000\000IEND\256B\140\202'
                    printf 'ERROR\n1\nSyntax Error?\nSome diagram description contains errors\n' >&2
                    ;;
                *)
                    printf '\211PNG\r\n\032\nvalid-image-payload'
                    printf '\000\000\000\000IEND\256B\140\202'
                    ;;
            esac
            buf=""
            ;;
    esac
done
"#,
            log = log.display()
        ),
    )
    .unwrap();
    let mut perms = std::fs::metadata(&script).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&script, perms).unwrap();
    script
}

#[cfg(unix)]
#[test]
fn jvm_daemon_surfaces_stderr_error_and_reuses_itself() {
    // Issue #168 acceptance: a syntax-invalid diagram routed to the
    // JVM daemon surfaces as RenderFailed with the concise one-line
    // message (the error PNG is not cached), and the next valid
    // diagram renders from the SAME persistent daemon — one spawn
    // for both requests.
    let dir = temp_dir("daemon-stderr");
    let log = dir.join("spawns.log");
    let fake_java = write_fake_plantuml_java(&dir, &log);
    let fake_jar = dir.join("plantuml.jar");
    std::fs::write(&fake_jar, b"not a real jar").unwrap();
    let mut engine = PlantumlEngine::with_probes(Probes {
        java: Some(fake_java),
        dot: false,
        jar_expected: Some(fake_jar.clone()),
        jar: Some(fake_jar),
    });

    // `@starttiming` is `Unsupported` natively, so the worker routes
    // it to the fake daemon (issue #47 routing).
    let bad_src = "@starttiming\nerror-me now\n@endtiming\n";
    engine.ensure_requests(&[puml_block(Some("plantuml"), bad_src)], &light_theme());
    match settle_view(&mut engine, bad_src, &light_theme()) {
        DiagramView::Unavailable(Unavailable::RenderFailed(msg)) => {
            assert!(msg.starts_with("plantuml:"), "unexpected message: {msg}");
            assert!(msg.contains("Syntax Error?"), "unexpected message: {msg}");
        }
        other => panic!("expected RenderFailed for the error diagram, got {other:?}"),
    }

    // The valid diagram must render from the same daemon process.
    let good_src = "@starttiming\nperfectly fine\n@endtiming\n";
    engine.ensure_requests(&[puml_block(Some("plantuml"), good_src)], &light_theme());
    match settle_view(&mut engine, good_src, &light_theme()) {
        DiagramView::Image(bytes) => {
            assert!(bytes.starts_with(PNG_SIG), "expected a PNG signature");
            let text = String::from_utf8_lossy(&bytes);
            assert!(
                text.contains("valid-image-payload"),
                "expected the fake valid image"
            );
        }
        other => panic!("expected Image for the valid diagram, got {other:?}"),
    }

    let spawns = std::fs::read_to_string(&log).unwrap_or_default();
    assert_eq!(
        spawns.lines().count(),
        1,
        "the persistent daemon must be reused after a diagram error, spawns: {spawns:?}"
    );
    std::fs::remove_dir_all(&dir).ok();
}

// ----- issue #189: the JVM `-pipe` framing guard (pure) -----

#[test]
fn framing_accepts_a_single_matched_block() {
    // The exact framing the jar requires: one @start<kind> closed by
    // the matching @end<kind>.
    assert!(validate_daemon_framing("@startuml\nA->B\n@enduml\n").is_ok());
    assert!(validate_daemon_framing("@starttiming\nf0 is {build 1}\n@endtiming\n").is_ok());
    // Backslash directive variants are directives too.
    assert!(validate_daemon_framing("\\startuml\nA->B\n\\enduml\n").is_ok());
    // The kind match is case-insensitive (the directive keywords
    // themselves stay case-sensitive, exactly as plantuml-core and
    // the jar parse them).
    assert!(validate_daemon_framing("@startuml\nA->B\n@endUml\n").is_ok());
    // A stray non-matching end between the start and the matching end
    // is ignored by the jar (probe-verified) — accepted.
    assert!(
        validate_daemon_framing("@starttiming\nf0 is {build 1}\n@enduml\n@endtiming\n").is_ok()
    );
    // A trailing stray end after the matched pair is harmless.
    assert!(validate_daemon_framing("@startuml\nA->B\n@enduml\n@enduml\n").is_ok());
    // An end directive before any start is ignored.
    assert!(validate_daemon_framing("@enduml\n@startuml\nA->B\n@enduml\n").is_ok());
    // Commented-out markers are not directives; the real pair stands.
    assert!(validate_daemon_framing("' @startuml\n@startuml\nA->B\n@enduml\n").is_ok());
    // An @end inside a block comment does not close the diagram — the
    // real @enduml does.
    assert!(validate_daemon_framing("@startuml\nA->B\n/' @enduml '/\n@enduml\n").is_ok());
}

#[test]
fn framing_rejects_mismatched_and_unclosed_blocks() {
    // The issue's wedge cases — probe-verified against plantuml.jar
    // 1.2023.12 with a persistent daemon: the jar consumes these
    // without a single stdout byte, and every later request is
    // swallowed behind them.
    let err = validate_daemon_framing("@startumll\nAlice -> Bob\n@enduml\n").unwrap_err();
    assert!(
        err.contains("@startumll") && err.contains("@enduml"),
        "{err}"
    );
    let err = validate_daemon_framing("@startmindmap\n* root\n@enduml\n").unwrap_err();
    assert!(err.contains("@startmindmap"), "{err}");
    let err = validate_daemon_framing("@startgantt\n[A] lasts 1 day\n@enduml\n").unwrap_err();
    assert!(err.contains("@startgantt"), "{err}");
    // Unclosed: no end at all.
    let err = validate_daemon_framing("@startuml\nA->B\n").unwrap_err();
    assert!(err.contains("unclosed") && err.contains("@enduml"), "{err}");
    // A phantom unclosed @start after a closed block (probe-verified:
    // the jar swallows it until EOF, desyncing later requests).
    let err =
        validate_daemon_framing("@starttiming\nf0 is {build 1}\n@endtiming\n@startuml\nA->B\n")
            .unwrap_err();
    assert!(
        err.contains("unclosed") && err.contains("@startuml"),
        "{err}"
    );
    // A bare "@start" (no kind character) is content, not a directive.
    let err = validate_daemon_framing("@start\nA->B\n").unwrap_err();
    assert!(err.contains("no @start"), "{err}");
}

#[test]
fn framing_rejects_multi_block_sources() {
    // Two matched pairs: the jar emits two PNGs but the bounded
    // reader keeps the first — the trailing bytes desync the next
    // request, so the input is rejected (probe-verified).
    let err = validate_daemon_framing("@startuml\nA->B\n@enduml\n@startuml\nC->D\n@enduml\n")
        .unwrap_err();
    assert!(err.contains("multiple"), "{err}");
}

// ----- issue #189: the engine-level wedge/timeout/respawn flow -----

/// Issue #189: a fake `java -jar plantuml.jar -pipe -tpng` whose
/// daemon wedges like the real jar on bad framing — a consumed block
/// containing `wedge-me` is followed by an endless sleep with no PNG
/// and no EOF (the probe-verified jar behavior). Every other matched
/// block gets a valid PNG. Spawns and consumed blocks are logged so
/// tests can prove daemon kill/respawn, native isolation, and job
/// dedupe without a real JVM.
#[cfg(unix)]
fn write_wedge_aware_plantuml_java(dir: &Path, spawn_log: &Path, block_log: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let script = dir.join("fake-wedge-java");
    std::fs::write(
        &script,
        format!(
            r#"#!/bin/sh
# Fake PlantUML daemon (issue #189 test double).
echo "spawn $$" >> "{spawn_log}"
buf=""
while IFS= read -r line; do
    buf="$buf$line
"
    case "$line" in
        *"@end"*)
            printf '%s\n---\n' "$buf" >> "{block_log}"
            case "$buf" in
                *wedge-me*) exec sleep 30 ;;
                *)
                    printf '\211PNG\r\n\032\nvalid-image-payload'
                    printf '\000\000\000\000IEND\256B\140\202'
                    ;;
            esac
            buf=""
            ;;
    esac
done
"#,
            spawn_log = spawn_log.display(),
            block_log = block_log.display()
        ),
    )
    .unwrap();
    let mut perms = std::fs::metadata(&script).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&script, perms).unwrap();
    script
}

#[cfg(unix)]
fn wedge_probe_engine(dir: &Path, spawn_log: &Path, block_log: &Path) -> PlantumlEngine {
    let fake_java = write_wedge_aware_plantuml_java(dir, spawn_log, block_log);
    let fake_jar = dir.join("plantuml.jar");
    std::fs::write(&fake_jar, b"not a real jar").unwrap();
    PlantumlEngine::with_probes(Probes {
        java: Some(fake_java),
        dot: false,
        jar_expected: Some(fake_jar.clone()),
        jar: Some(fake_jar),
    })
}

#[cfg(unix)]
#[test]
fn wedged_jvm_job_times_out_kills_the_daemon_and_respawns() {
    // Issue #189 acceptance: a daemon that consumes stdin without
    // emitting a PNG or EOF settles the diagram as RenderFailed
    // within the configured timeout, kills the wedged daemon, and a
    // subsequent valid JVM job spawns a fresh daemon and succeeds.
    let dir = temp_dir("jvm-wedge");
    let spawn_log = dir.join("spawns.log");
    let block_log = dir.join("blocks.log");
    let mut engine = wedge_probe_engine(&dir, &spawn_log, &block_log);
    engine.set_jvm_render_timeout(Duration::from_millis(400));

    // `@starttiming` is natively Unsupported, so the job routes to
    // the daemon; the framing is matched, so the guard passes it.
    let wedge_src = "@starttiming\nwedge-me now\n@endtiming\n";
    engine.ensure_requests(&[puml_block(Some("plantuml"), wedge_src)], &light_theme());
    let started = Instant::now();
    match settle_view(&mut engine, wedge_src, &light_theme()) {
        DiagramView::Unavailable(Unavailable::RenderFailed(msg)) => {
            assert!(msg.contains("timed out"), "unexpected message: {msg}");
        }
        other => panic!("expected a render timeout, got {other:?}"),
    }
    // The 400 ms timeout must fire well inside the settle budget —
    // the unbounded read would have hung here forever.
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "timeout took {:?}",
        started.elapsed()
    );

    // The wedged daemon was killed and a fresh one respawns for the
    // next valid JVM job (one spawn per daemon).
    let good_src = "@starttiming\nperfectly fine\n@endtiming\n";
    engine.ensure_requests(&[puml_block(Some("plantuml"), good_src)], &light_theme());
    match settle_view(&mut engine, good_src, &light_theme()) {
        DiagramView::Image(bytes) => {
            assert!(bytes.starts_with(PNG_SIG), "expected a PNG signature");
            assert!(
                String::from_utf8_lossy(&bytes).contains("valid-image-payload"),
                "expected the fake valid image"
            );
        }
        other => panic!("expected Image after respawn, got {other:?}"),
    }
    let spawns = std::fs::read_to_string(&spawn_log).unwrap_or_default();
    assert_eq!(
        spawns.lines().count(),
        2,
        "expected kill + respawn (one spawn per daemon), spawns: {spawns:?}"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[cfg(unix)]
#[test]
fn wedged_jvm_does_not_block_native_diagrams() {
    // Issue #189 acceptance: a wedged JVM fallback job never delays
    // native plantuml-core diagrams. The JVM timeout stays at its
    // long default; the native diagram must still settle inside the
    // settle_view window — a single serial worker would only reach
    // it after the full 30 s JVM timeout.
    let dir = temp_dir("jvm-native-isolation");
    let spawn_log = dir.join("spawns.log");
    let block_log = dir.join("blocks.log");
    let mut engine = wedge_probe_engine(&dir, &spawn_log, &block_log);

    let wedge_src = "@starttiming\nwedge-me now\n@endtiming\n";
    let blocks = [
        puml_block(Some("plantuml"), wedge_src),
        puml_block(Some("plantuml"), SRC),
    ];
    engine.ensure_requests(&blocks, &light_theme());
    let started = Instant::now();
    match settle_view(&mut engine, SRC, &light_theme()) {
        DiagramView::Image(bytes) => {
            assert!(bytes.starts_with(PNG_SIG), "expected a PNG signature");
        }
        other => {
            panic!("the native diagram did not settle while the JVM was wedged, got {other:?}")
        }
    }
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "native render waited on the JVM, took {:?}",
        started.elapsed()
    );
    // The wedge is still wedged (the JVM worker is occupied) — the
    // native render got through without waiting for it.
    assert!(
        matches!(
            engine.snapshot(&light_theme()).view(wedge_src),
            DiagramView::Pending
        ),
        "the wedged JVM job must still be in flight"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[cfg(unix)]
#[test]
fn failed_key_is_not_resubmitted_and_duplicates_collapse() {
    // Issue #189 acceptance: ensure_requests skips keys already in
    // `failed` (no infinite re-submit/kill/respawn loop after a
    // timeout) and deduplicates identical blocks within one call
    // (the daemon sees the block once).
    let dir = temp_dir("jvm-resubmit");
    let spawn_log = dir.join("spawns.log");
    let block_log = dir.join("blocks.log");
    let mut engine = wedge_probe_engine(&dir, &spawn_log, &block_log);
    engine.set_jvm_render_timeout(Duration::from_millis(400));

    let wedge_src = "@starttiming\nwedge-me now\n@endtiming\n";
    // Two IDENTICAL blocks in one document: the dedupe queues one job.
    let blocks = [
        puml_block(Some("plantuml"), wedge_src),
        puml_block(Some("plantuml"), wedge_src),
    ];
    engine.ensure_requests(&blocks, &light_theme());
    assert!(engine.has_pending(), "the job must be in flight");
    match settle_view(&mut engine, wedge_src, &light_theme()) {
        DiagramView::Unavailable(Unavailable::RenderFailed(msg)) => {
            assert!(msg.contains("timed out"), "unexpected message: {msg}");
        }
        other => panic!("expected a render timeout, got {other:?}"),
    }
    // The daemon saw the block exactly once (dedupe within the call).
    let blocks_logged = std::fs::read_to_string(&block_log).unwrap_or_default();
    assert_eq!(
        blocks_logged.matches("@starttiming").count(),
        1,
        "duplicate blocks must collapse into one job, log: {blocks_logged:?}"
    );
    // A later frame re-submitting the same document must not re-queue
    // the failed key (the old code spun timeout → kill → respawn).
    engine.ensure_requests(&blocks, &light_theme());
    assert!(
        !engine.has_pending(),
        "a failed key must not be re-submitted"
    );
    let spawns = std::fs::read_to_string(&spawn_log).unwrap_or_default();
    assert_eq!(
        spawns.lines().count(),
        1,
        "no respawn loop for the failed key, spawns: {spawns:?}"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[cfg(unix)]
#[test]
fn bad_framing_fails_before_the_daemon_is_invoked() {
    // Issue #189 acceptance: mismatched and unclosed sources are
    // rejected before anything is written to the persistent -pipe
    // daemon — even while a previous JVM job is wedged, because the
    // guard runs in the dispatcher, not in the occupied JVM worker.
    let dir = temp_dir("jvm-framing");
    let spawn_log = dir.join("spawns.log");
    let block_log = dir.join("blocks.log");
    let mut engine = wedge_probe_engine(&dir, &spawn_log, &block_log);
    // The long default timeout on purpose: if the guard ran behind
    // the wedge in the JVM worker, these jobs would only fail after
    // 30 s — outside the settle_view window.
    let wedge_src = "@starttiming\nwedge-me now\n@endtiming\n";
    let mismatch_src = "@starttiming\nf0 is {build 1}\n@enduml\n";
    engine.ensure_requests(
        &[
            puml_block(Some("plantuml"), wedge_src),
            puml_block(Some("plantuml"), mismatch_src),
        ],
        &light_theme(),
    );
    let started = Instant::now();
    match settle_view(&mut engine, mismatch_src, &light_theme()) {
        DiagramView::Unavailable(Unavailable::RenderFailed(msg)) => {
            assert!(msg.contains("mismatched"), "unexpected message: {msg}");
        }
        other => panic!("expected an immediate framing rejection, got {other:?}"),
    }
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "framing rejection waited on the daemon, took {:?}",
        started.elapsed()
    );
    // A phantom unclosed @start after a closed block fails the same
    // way while the wedge is still in flight.
    let phantom_src = "@starttiming\nf0 is {build 1}\n@endtiming\n@startuml\nA->B\n";
    engine.ensure_requests(&[puml_block(Some("plantuml"), phantom_src)], &light_theme());
    match settle_view(&mut engine, phantom_src, &light_theme()) {
        DiagramView::Unavailable(Unavailable::RenderFailed(msg)) => {
            assert!(msg.contains("unclosed"), "unexpected message: {msg}");
        }
        other => panic!("expected an immediate framing rejection, got {other:?}"),
    }
    // The daemon was spawned once (for the wedge job) — the rejected
    // jobs never reached it.
    let spawns = std::fs::read_to_string(&spawn_log).unwrap_or_default();
    assert_eq!(
        spawns.lines().count(),
        1,
        "rejected jobs must not invoke the daemon, spawns: {spawns:?}"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn poll_clears_pending_when_every_worker_is_gone() {
    // Issue #189 (defensive): if a worker dies unexpectedly and a
    // queued job is lost with it, the result channel disconnects;
    // poll() must clear `pending` so has_pending() cannot stay
    // permanently true — the render-wake poller (issue #151) would
    // otherwise spin forever on a job that will never land.
    let mut engine = PlantumlEngine::with_probes(Probes::default());
    engine.spawn_worker();
    // Simulate a submitted job whose outcome was lost with a dead
    // worker: nothing but the Disconnected arm can clear it.
    engine.pending.insert([7u8; 32]);
    assert!(engine.has_pending());
    // Drop the only job sender: the dispatcher exits, its JVM channel
    // drops, the JVM worker exits — every result sender is gone.
    let tx = engine.tx.take();
    drop(tx);
    for _ in 0..200 {
        engine.poll();
        if !engine.has_pending() {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(
        !engine.has_pending(),
        "the Disconnected arm must clear pending"
    );
}

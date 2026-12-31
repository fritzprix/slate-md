//! Native rendering tests (issue #47): section moved verbatim from the
//! `plantuml::tests` module root (issue #232, move-only split).

use super::*;
// Names the root no longer imports (their only users moved here); the
// root keeps `mod native;` so `super::native` would self-refer — hence
// the explicit crate path.
use crate::plantuml::daemon::Jvm;
use crate::plantuml::native::{self, NativeError, Route};
use std::sync::Arc;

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

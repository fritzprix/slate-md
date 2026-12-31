//! Themed rendering tests (issue #131): section moved verbatim from the
//! `plantuml::tests` module root (issue #232, move-only split).

use super::*;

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

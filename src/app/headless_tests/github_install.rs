//! Issue #149: the Install-from-GitHub theme flow and the manual Update
//! (mock HTTP transport, phases, error states, scroll behaviour).

use super::helpers::{
    draw_frame, menu_message, menu_theme_ids, open_settings, px_f32, seed, select_theme,
    theme_fixture, themes_dir, write_user_theme,
};
use super::settings::{click_probe, select_settings_tab};
use crate::app::{GithubInstallPhase, SlateApp, ThemeColors};
use crate::recent;
use crate::theme::{self, VariantKind};
use crate::theme_github::{GitHubError, HttpResponse, HttpTransport};
use crate::theme_manage;
use crate::theme_state::ThemeState;
use gpui::{
    Entity, Modifiers, Point, ScrollDelta, ScrollEvent, ScrollSource, Size, TestAppContext,
    TouchPhase, VisualTestContext, px,
};
use std::fs;
use std::sync::{Arc, Mutex};
use std::time::Duration;

// ---------------------------------------------------------------------------
// Issue #149: the `Install from GitHub…` flow and the manual `Update`
// action — headless UI tests over a scripted mock `HttpTransport`
// (design §4 "HTTP testability": every GitHub flow runs 100% offline;
// the transport injection is the acceptance seam).
// ---------------------------------------------------------------------------

/// Issue #149: a scripted [`HttpTransport`] — every URL is answered by
/// the handler and recorded, so the tests can assert both the flows and
/// the REQ-009 opt-in boundary (zero calls outside explicit clicks).
struct GithubMockTransport {
    handler: Arc<dyn Fn(&str) -> Result<HttpResponse, GitHubError> + Send + Sync>,
    calls: Mutex<Vec<String>>,
}

impl GithubMockTransport {
    fn new(
        handler: impl Fn(&str) -> Result<HttpResponse, GitHubError> + Send + Sync + 'static,
    ) -> Arc<Self> {
        Arc::new(Self {
            handler: Arc::new(handler),
            calls: Mutex::new(Vec::new()),
        })
    }

    fn call_count(&self) -> usize {
        self.calls.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    fn urls(&self) -> Vec<String> {
        self.calls.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

impl HttpTransport for GithubMockTransport {
    fn get(
        &self,
        url: &str,
        _max_bytes: usize,
        _timeout: Duration,
    ) -> Result<HttpResponse, GitHubError> {
        self.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(url.to_string());
        (self.handler)(url)
    }
}

fn mock_http(status: u16, retry_after: Option<u64>, body: &[u8]) -> HttpResponse {
    HttpResponse {
        status,
        location: None,
        retry_after,
        body: body.to_vec(),
    }
}

/// A Contents API JSON listing of one manifest file entry.
fn contents_json(name: &str) -> HttpResponse {
    mock_http(
        200,
        None,
        format!(r#"[{{"name":"{name}","path":"{name}","type":"file"}}]"#).as_bytes(),
    )
}

/// A Contents API JSON listing of several manifest file entries.
fn contents_json_multi(names: &[&str]) -> HttpResponse {
    let entries: Vec<String> = names
        .iter()
        .map(|name| format!(r#"{{"name":"{name}","path":"{name}","type":"file"}}"#))
        .collect();
    mock_http(200, None, format!("[{}]", entries.join(",")).as_bytes())
}

/// The repository API response carrying `default_branch`.
fn repo_json(branch: &str) -> HttpResponse {
    mock_http(
        200,
        None,
        format!(r#"{{"default_branch":"{branch}"}}"#).as_bytes(),
    )
}

/// A raw manifest response (the fixture theme — schema 1, one accent).
fn theme_http_response(id: &str, name: &str, accent: &str) -> HttpResponse {
    mock_http(200, None, theme_fixture(id, name, accent).as_bytes())
}

/// Inject the mock as the app's GitHub transport (design §4's seam).
fn inject_github_transport(
    app: &Entity<SlateApp>,
    transport: Arc<GithubMockTransport>,
    cx: &mut VisualTestContext,
) {
    cx.update(|_, app_cx| app.update(app_cx, |shell, _| shell.github_transport = transport));
}

/// Open the install form and set its input text through the real state
/// (the [`set_pending_input`] seam — the headless platform has no IME,
/// so programmatic value writes stand in for typing).
fn open_github_form_and_type(app: &Entity<SlateApp>, value: &str, cx: &mut VisualTestContext) {
    cx.update(|window, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.open_github_install(window, shell_cx);
            let input = shell
                .github_install
                .as_ref()
                .expect("the install form is open")
                .input
                .clone();
            input.update(shell_cx, |state, state_cx| {
                state.set_value(value.to_string(), window, state_cx)
            });
        })
    });
}

/// Submit the install form through the real handler (the Enter path's
/// landing point).
fn submit_github_form(app: &Entity<SlateApp>, cx: &mut VisualTestContext) {
    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.submit_github_install(shell_cx)
        })
    });
}

/// The install form's phase as a test-facing string (`None` = closed).
fn gh_phase(app: &Entity<SlateApp>, cx: &mut VisualTestContext) -> Option<String> {
    cx.update(|_, app_cx| {
        app.read(app_cx)
            .github_install
            .as_ref()
            .map(|install| match &install.phase {
                GithubInstallPhase::Form => "form".to_string(),
                GithubInstallPhase::Fetching => "fetching".to_string(),
                GithubInstallPhase::Selection { themes, .. } => {
                    format!("selection:{}", themes.len())
                }
            })
    })
}

/// The in-flight update's theme id (`None` = idle).
fn gh_updating(app: &Entity<SlateApp>, cx: &mut VisualTestContext) -> Option<String> {
    cx.update(|_, app_cx| app.read(app_cx).theme_updating.clone())
}

/// Issue #149: park until `done` holds — the GitHub workers complete on
/// the background executor, so a single park can return before the
/// foreground completion lands. Bounded: 200 × (park + 5 ms).
fn park_until_done(
    cx: &mut VisualTestContext,
    mut done: impl FnMut(&mut VisualTestContext) -> bool,
) {
    for _ in 0..200 {
        cx.run_until_parked();
        if done(cx) {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Issue #149 (REQ-007/REQ-009): `owner/repo` with one manifest
/// installs directly after validation — the `[source]` provenance is
/// recorded (including the resolved default-branch ref), the theme
/// shows in the picker immediately with an activation hint, the form
/// closes, and the opt-in boundary holds: startup, picker open, and
/// theme selection make zero transport calls before the explicit
/// submit.
#[gpui::test]
fn github_install_single_theme_records_source_and_lists(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let transport = GithubMockTransport::new(|url| {
        if url.starts_with("https://api.github.com/repos/o/r/contents") {
            Ok(contents_json("frost.slate-theme.toml"))
        } else if url.starts_with("https://api.github.com/repos/o/r") {
            Ok(repo_json("main"))
        } else if url
            .starts_with("https://raw.githubusercontent.com/o/r/main/frost.slate-theme.toml")
        {
            Ok(theme_http_response("frost", "Frost", "#aabbcc"))
        } else {
            Err(GitHubError::NotFound(url.to_string()))
        }
    });
    inject_github_transport(&app, transport.clone(), cx);

    open_settings(&app, cx);
    select_theme(&app, None, cx);
    // REQ-009: zero background network calls on startup/open/selection.
    assert_eq!(transport.call_count(), 0);

    open_github_form_and_type(&app, "o/r", cx);
    submit_github_form(&app, cx);
    park_until_done(cx, |cx| {
        menu_message(&app, cx).is_some_and(|message| message.contains("Installed"))
    });

    let path = themes_dir().join(format!("frost{}", theme_manage::THEME_FILE_SUFFIX));
    let text = fs::read_to_string(&path).expect("the installed theme file");
    // REQ-008: the install records the `[source]` provenance.
    assert!(text.contains("provider = \"github\""), "{text}");
    assert!(text.contains("repo = \"o/r\""), "{text}");
    assert!(text.contains("ref = \"main\""), "{text}");
    assert!(text.contains("path = \"frost.slate-theme.toml\""), "{text}");
    // REQ-007: the theme shows in the picker immediately; the form closed.
    assert_eq!(gh_phase(&app, cx), None);
    assert_eq!(menu_theme_ids(&app, cx), vec!["frost".to_string()]);
    let message = menu_message(&app, cx).expect("the install message");
    assert!(message.contains("Installed Frost"), "{message}");
    assert!(message.contains("activate"), "{message}");
}

/// Issue #149 (REQ-007): a multi-theme repository presents the
/// selection list before any file is written; the chosen candidate
/// installs and the unchosen one stays out until picked.
#[gpui::test]
fn github_install_multi_theme_presents_selection_list(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let transport = GithubMockTransport::new(|url| {
        if url.starts_with("https://api.github.com/repos/o/r/contents") {
            Ok(contents_json_multi(&[
                "aurora.slate-theme.toml",
                "frost.slate-theme.toml",
            ]))
        } else if url.starts_with("https://api.github.com/repos/o/r") {
            Ok(repo_json("main"))
        } else if url.contains("raw.githubusercontent.com") {
            if url.contains("frost") {
                Ok(theme_http_response("frost", "Frost", "#aabbcc"))
            } else {
                Ok(theme_http_response("aurora", "Aurora", "#ddeeff"))
            }
        } else {
            Err(GitHubError::NotFound(url.to_string()))
        }
    });
    inject_github_transport(&app, transport.clone(), cx);

    open_settings(&app, cx);
    open_github_form_and_type(&app, "o/r", cx);
    submit_github_form(&app, cx);
    park_until_done(cx, |cx| {
        gh_phase(&app, cx).as_deref() == Some("selection:2")
    });
    assert_eq!(gh_phase(&app, cx).as_deref(), Some("selection:2"));
    // REQ-007: nothing is written before the user picks.
    assert!(
        !themes_dir()
            .join(format!("aurora{}", theme_manage::THEME_FILE_SUFFIX))
            .exists()
    );
    assert!(
        !themes_dir()
            .join(format!("frost{}", theme_manage::THEME_FILE_SUFFIX))
            .exists()
    );

    // The discovery sorts by path: aurora = 0, frost = 1. Pick frost.
    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.install_selected_github_theme(1, shell_cx)
        })
    });
    park_until_done(cx, |cx| {
        menu_message(&app, cx).is_some_and(|message| message.contains("Installed Frost"))
    });

    let text =
        fs::read_to_string(themes_dir().join(format!("frost{}", theme_manage::THEME_FILE_SUFFIX)))
            .expect("the installed theme file");
    assert!(text.contains("repo = \"o/r\""), "{text}");
    assert_eq!(menu_theme_ids(&app, cx), vec!["frost".to_string()]);
    // The unchosen candidate stays out.
    assert!(
        !themes_dir()
            .join(format!("aurora{}", theme_manage::THEME_FILE_SUFFIX))
            .exists()
    );
}

/// Issue #149 (REQ-008): the manual `Update` re-fetches the recorded
/// `[source]` (pinned ref → exactly one raw call), replaces the local
/// file in place with the id preserved, and a failed update leaves the
/// existing file byte-for-byte intact with an actionable error.
#[gpui::test]
fn github_update_refreshes_in_place_and_preserves_on_failure(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    // A GitHub-installed theme: schema 2 with [source] pinned to v1.0.0.
    let dir = themes_dir();
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("nord{}", theme_manage::THEME_FILE_SUFFIX));
    fs::write(
        &path,
        "schema = 2\nid = \"nord\"\nname = \"Nord\"\n\n[source]\nprovider = \"github\"\nrepo = \"janedoe/nord\"\nref = \"v1.0.0\"\npath = \"nord.slate-theme.toml\"\n\n[light]\n\n[light.chrome]\naccent = \"#111111\"\n",
    )
    .unwrap();

    open_settings(&app, cx);
    assert_eq!(menu_theme_ids(&app, cx), vec!["nord".to_string()]);
    // Review G1: commit the theme first so the update lands on the
    // active slot — the repaint reads the slot, and the stale
    // pre-update theme must not survive the update.
    select_theme(&app, Some("nord"), cx);

    // Success: the pinned ref resolves without a default-branch call.
    let ok = GithubMockTransport::new(|url| {
        if url.starts_with(
            "https://raw.githubusercontent.com/janedoe/nord/v1.0.0/nord.slate-theme.toml",
        ) {
            Ok(theme_http_response("nord", "Nord", "#222222"))
        } else {
            Err(GitHubError::NotFound(url.to_string()))
        }
    });
    inject_github_transport(&app, ok.clone(), cx);
    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.update_theme("nord".to_string(), shell_cx)
        })
    });
    park_until_done(cx, |cx| {
        menu_message(&app, cx).is_some_and(|message| message.contains("Updated"))
    });
    let updated = fs::read_to_string(&path).expect("the theme file");
    assert!(updated.contains("#222222"), "{updated}");
    assert!(updated.contains("id = \"nord\""), "{updated}");
    assert!(updated.contains("provider = \"github\""), "{updated}");
    assert_eq!(
        ok.urls(),
        vec![
            "https://raw.githubusercontent.com/janedoe/nord/v1.0.0/nord.slate-theme.toml"
                .to_string()
        ]
    );
    assert_eq!(gh_updating(&app, cx), None);
    // Review G1: the committed slot holds the UPDATED theme — a stale
    // pre-update theme would keep the old colors on screen.
    let slot = theme::active_user_theme().expect("the active theme slot");
    assert_eq!(slot.id, "nord");
    assert_eq!(
        slot.light
            .as_ref()
            .and_then(|variant| variant.chrome.as_ref())
            .and_then(|chrome| chrome.accent.as_deref()),
        Some("#222222"),
        "the slot reflects the updated theme's content"
    );

    // Failure: the file stays byte-for-byte intact; the error surfaces.
    let failing = GithubMockTransport::new(|url| Err(GitHubError::NotFound(url.to_string())));
    inject_github_transport(&app, failing.clone(), cx);
    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.set_theme_menu_message("idle".to_string(), shell_cx);
            shell.update_theme("nord".to_string(), shell_cx)
        })
    });
    park_until_done(cx, |cx| {
        menu_message(&app, cx).is_some_and(|message| message.contains("Update failed"))
    });
    let after = fs::read_to_string(&path).expect("the theme file");
    assert_eq!(updated, after, "the failed update left the file intact");
    assert_eq!(gh_updating(&app, cx), None);
}

/// Issue #149 (REQ-010): invalid input, a 404, and a rate limit each
/// render a distinct actionable message; the rate-limit message carries
/// the raw-URL workaround hint (M4's deferred-risk mitigation); an
/// invalid spec makes zero transport calls; a failed fetch returns the
/// form to `Form` so the input survives for a retry.
#[gpui::test]
fn github_install_error_states_render_actionable_messages(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));

    open_settings(&app, cx);

    // Invalid spec — parse fails on the UI thread; no network at all.
    let transport = GithubMockTransport::new(|url| Err(GitHubError::NotFound(url.to_string())));
    inject_github_transport(&app, transport.clone(), cx);
    open_github_form_and_type(&app, "not a spec", cx);
    submit_github_form(&app, cx);
    cx.run_until_parked();
    let message = menu_message(&app, cx).expect("the invalid-spec message");
    assert!(message.contains("invalid GitHub theme input"), "{message}");
    assert_eq!(transport.call_count(), 0);

    // 404 from the Contents API.
    open_github_form_and_type(&app, "o/r", cx);
    submit_github_form(&app, cx);
    park_until_done(cx, |cx| {
        menu_message(&app, cx).is_some_and(|message| message.contains("not found"))
    });
    let message = menu_message(&app, cx).expect("the 404 message");
    assert!(message.contains("not found"), "{message}");
    assert_eq!(gh_phase(&app, cx).as_deref(), Some("form"));

    // Rate limit — the message carries the raw-URL workaround hint.
    let limited = GithubMockTransport::new(|url| {
        if url.starts_with("https://api.github.com") {
            Ok(mock_http(403, Some(30), b"{}"))
        } else {
            Err(GitHubError::NotFound(url.to_string()))
        }
    });
    inject_github_transport(&app, limited.clone(), cx);
    open_github_form_and_type(&app, "o/r", cx);
    submit_github_form(&app, cx);
    park_until_done(cx, |cx| {
        menu_message(&app, cx).is_some_and(|message| message.contains("rate limit"))
    });
    let message = menu_message(&app, cx).expect("the rate-limit message");
    assert!(message.contains("rate limit"), "{message}");
    assert!(
        message.contains("raw.githubusercontent.com"),
        "the rate-limit message must carry the raw-URL workaround hint: {message}"
    );
    assert_eq!(gh_phase(&app, cx).as_deref(), Some("form"));
}

/// Issue #175 (REQ-011): deleting the active user theme from the
/// Settings Themes row falls back to the built-in, restores colors,
/// and records `builtin-light` in `theme-state.toml`.
#[gpui::test]
fn settings_delete_active_theme_falls_back_to_builtin(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    write_user_theme("nord", "Nord", "#ff0000");
    let builtin = cx.update(|_, app_cx| ThemeColors::active(app_cx));
    select_theme(&app, Some("nord"), cx);
    draw_frame(&app, cx);

    click_probe(cx, "settings-button");
    cx.run_until_parked();
    draw_frame(&app, cx);
    // Issue #199: the theme rows live in the Appearance tab.
    select_settings_tab(&app, cx, "settings-tab-appearance");
    click_probe(cx, "settings-delete-nord");
    cx.run_until_parked();
    draw_frame(&app, cx);

    cx.update(|_, app_cx| {
        assert!(theme::active_user_theme().is_none());
        assert_eq!(theme::active_theme_id(VariantKind::Light), "builtin-light");
        assert_eq!(ThemeColors::active(app_cx), builtin);
        assert!(app.read(app_cx).settings_open, "Settings stays open");
    });
    let dir = recent::config_dir().expect("config dir under test override");
    let state = ThemeState::load(&dir).expect("theme-state.toml saved");
    assert_eq!(state.theme_id, "builtin-light");
    assert!(
        !themes_dir()
            .join(format!("nord{}", theme_manage::THEME_FILE_SUFFIX))
            .exists(),
        "the deleted theme file is gone"
    );
    let message = menu_message(&app, cx).unwrap_or_default();
    assert!(message.contains("Deleted nord"), "message: {message}");
}

/// Issue #175 (REQ-011): a short window keeps the Settings (300px) and
/// Customizer (360px) panels at their fixed widths, and the lower
/// sections stay reachable through the panels' vertical scroll.
#[gpui::test]
fn narrow_window_keeps_settings_and_customizer_scrollable(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    write_user_theme("nord", "Nord", "#2e3440");
    draw_frame(&app, cx);

    open_settings(&app, cx);
    cx.run_until_parked();
    draw_frame(&app, cx);

    cx.simulate_resize(Size {
        width: px(720.),
        height: px(360.),
    });
    draw_frame(&app, cx);

    let settings = cx
        .debug_bounds("settings-overlay")
        .expect("settings overlay probed");
    // Issue #199: the overlay clamps to min(920, 720-48)=672 wide on the
    // narrow window.
    assert!(
        (px_f32(settings.size.width) - 672.0).abs() <= 2.5,
        "Settings clamps to the narrow window, got {:?}",
        settings.size.width
    );
    assert!(
        px_f32(settings.size.height) <= 360.0,
        "Settings is clipped to the short window, got {:?}",
        settings.size.height
    );
    // Issue #199: the Files & Import tab replaces the fold — its rows
    // appear on tab switch and stay reachable by scrolling. A 360px-tall
    // window hides rows below the fold; "still reachable" means
    // scroll-into-view works (issue #193 CI).
    click_probe(cx, "settings-tab-files");
    cx.run_until_parked();
    draw_frame(&app, cx);
    scroll_probe_into_panel(&app, cx, "settings-overlay", "settings-import");
    assert!(
        cx.debug_bounds("settings-import").is_some(),
        "the Files & Import rows remain reachable in a short window"
    );

    // Issue #199: the theme rows live in the Appearance tab.
    click_probe(cx, "settings-tab-appearance");
    cx.run_until_parked();
    draw_frame(&app, cx);
    scroll_probe_into_panel(&app, cx, "settings-overlay", "settings-edit-nord");
    click_probe(cx, "settings-edit-nord");
    cx.run_until_parked();
    draw_frame(&app, cx);

    let customizer = cx
        .debug_bounds("theme-customizer-panel")
        .expect("customizer panel probed");
    assert!(
        (px_f32(customizer.size.width) - 360.0).abs() <= 2.5,
        "Customizer stays ~360px wide, got {:?}",
        customizer.size.width
    );
    assert!(
        px_f32(customizer.size.height) <= 360.0,
        "Customizer is clipped to the short window, got {:?}",
        customizer.size.height
    );
    for selector in [
        "theme-customizer-section-typography",
        "theme-customizer-section-preview",
        "theme-customizer-section-details",
        "theme-customizer-actions",
    ] {
        assert!(
            cx.debug_bounds(selector).is_some(),
            "customizer probe {selector:?} stays laid out for scrolling"
        );
    }
    scroll_probe_into_panel(
        &app,
        cx,
        "theme-customizer-panel",
        "theme-customizer-section-details",
    );
}

/// Scroll `panel` until `selector` sits inside the panel's visible
/// bounds. A short window clips the lower Settings / Customizer rows;
/// overflow_y_scroll is what keeps them reachable.
pub(super) fn scroll_probe_into_panel(
    app: &Entity<SlateApp>,
    cx: &mut VisualTestContext,
    panel: &'static str,
    selector: &'static str,
) {
    // The scroll budget covers the tallest Keybindings-section layout
    // (issue #201: the save row + wrapped long-action rows pushed the
    // bottom probes past the old 24×80px budget).
    for _ in 0..48 {
        draw_frame(app, cx);
        let panel_bounds = cx
            .debug_bounds(panel)
            .unwrap_or_else(|| panic!("no panel probe for {panel:?}"));
        let panel_top = px_f32(panel_bounds.origin.y);
        let panel_bottom = panel_top + px_f32(panel_bounds.size.height);
        let center = Point::new(
            px(px_f32(panel_bounds.origin.x) + px_f32(panel_bounds.size.width) / 2.0),
            px(panel_top + px_f32(panel_bounds.size.height) / 2.0),
        );
        let Some(target) = cx.debug_bounds(selector) else {
            // Not laid out yet — below the fold or inside a collapsed
            // section. Scroll down and retry; the post-loop panic covers
            // exhaustion.
            cx.simulate_event(ScrollEvent {
                position: center,
                delta: ScrollDelta::Pixels(Point::new(px(0.), px(-80.))),
                modifiers: Modifiers::none(),
                touch_phase: TouchPhase::Moved,
                source: ScrollSource::Pointer,
            });
            cx.run_until_parked();
            continue;
        };
        let target_top = px_f32(target.origin.y);
        let target_bottom = target_top + px_f32(target.size.height);
        // Require FULL visibility: click_probe fires at the bounds centre,
        // and a row that is only partially clipped can put that centre
        // under the panel's clipped edge, where the click misses. Row
        // metrics differ per platform, so the fold boundary is not a
        // stable contract (issue #193 — CI failures on ubuntu and
        // windows). Rows taller than the panel fall back to centre
        // visibility, which is the best a click can do for them.
        let fully_visible = target_top >= panel_top - 2.0 && target_bottom <= panel_bottom + 2.0;
        let taller_than_panel = px_f32(target.size.height) >= px_f32(panel_bounds.size.height);
        let centre_visible = target_bottom > panel_top && target_top < panel_bottom;
        if fully_visible || (taller_than_panel && centre_visible) {
            return;
        }
        // Scroll toward the target: down when it sits below the fold or is
        // clipped at the bottom, up when it is above or clipped at the top.
        let delta_y = if target_bottom > panel_bottom || target_top >= panel_bottom {
            px(-80.)
        } else {
            px(80.)
        };
        cx.simulate_event(ScrollEvent {
            position: center,
            delta: ScrollDelta::Pixels(Point::new(px(0.), delta_y)),
            modifiers: Modifiers::none(),
            touch_phase: TouchPhase::Moved,
            source: ScrollSource::Pointer,
        });
        cx.run_until_parked();
    }
    panic!("{selector:?} never scrolled into {panel:?}");
}

//! slate-md — a lightweight native Markdown editor.
//!
//! Issue #6: the design-aligned app shell (design doc §5.1, v0.5) — a
//! native window with the two-column 1:4 layout (file explorer : document
//! pane), the centered segmented mode-switcher bar with keycaps inside
//! each button (decision #1, option C), the minimal document top bar
//! (filename + dirty dot, decision #3, option B), the single-pane
//! document model (decision #8, option A) with the per-file
//! unsaved-changes confirmation dialog (decision #12, option A), and the
//! quiet empty states in both panes (decision #9, option B).
//!
//! Issue #7 layers the file-explorer panel onto this shell: an expandable
//! `.md`/`.markdown` tree with the open-file row state and both
//! create-file entry points (header button + folder context menu; Escape
//! dismisses the menu via `CancelMenu`).
//!
//! Issue #117 adds command-line startup: `slate-md <path>...` parses in
//! `src/cli.rs` (pure, unit-tested) before GPUI starts, so `--help`,
//! `--version` and invalid paths exit without a window; a validated
//! directory / Markdown-file target rides into `SlateApp::new_with_target`.

mod app;
mod bundled_fonts;
mod cli;
mod close_flow;
mod diagram_theme;
mod doc;
mod editor_highlight;
mod editor_theme;
mod explorer_search;
mod fs_ops;
mod image_surface;
mod ime_env;
mod keybinding_editor;
mod keybindings;
mod keymap_layer;
mod link_routing;
mod markdown;
mod markdown_render;
mod pdf_export;
mod pdf_options;
mod plantuml;
mod recent;
mod render_cache;
mod rendered;
mod scroll_sync;
mod session;
mod surfaces;
mod theme;
mod theme_github;
mod theme_manage;
mod theme_presets;
mod theme_state;
mod theme_watch;
mod ui_state;
mod view_mode;
mod workspace;

use std::sync::Arc;

use gpui::prelude::*;
use gpui::{App, Bounds, KeyBinding, WindowBounds, WindowOptions, actions, px, size};
use gpui_component::{Theme, ThemeMode};
use gpui_kit_assets::Assets;
use gpui_platform::application;

use app::SlateApp;

// Keyboard-driven actions, bound below. `None` context = application-wide.
actions!(
    slate_md,
    [
        OpenFolder,
        NewFile,
        SaveFile,
        CloseFile,
        ModeSplit,
        ModeRaw,
        ModeRendered,
        QuitApp,
        CancelMenu,
        ToggleExplorer,
        ExportPdf
    ]
);

fn main() {
    // Issue #203: install the `log` subscriber before anything logs —
    // gpui, gpui_platform_linux, zed-xim, and gpui-component all write
    // through the `log` facade, and without a subscriber their IME /
    // font / XIM diagnostics are dropped even under `RUST_LOG`. The
    // default filter is `warn`, so a normal launch stays quiet; any
    // `RUST_LOG` value (e.g. `RUST_LOG=info` or
    // `RUST_LOG=zed_xim=debug,gpui_platform_linux=debug`) overrides it.
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    // Issue #117: CLI parsing runs before GPUI starts — `--help`,
    // `--version` and invalid paths exit here without opening a window;
    // only a validated `Run` action reaches `application()`.
    let action = cli::parse_args(&std::env::args_os().skip(1).collect::<Vec<_>>());
    let initial_target = match action {
        cli::CliAction::Help => {
            print!("{}", cli::USAGE);
            std::process::exit(0);
        }
        cli::CliAction::Version => {
            println!("{} {}", env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"));
            std::process::exit(0);
        }
        cli::CliAction::Fail(message) => {
            eprintln!("slate-md: {message}");
            std::process::exit(1);
        }
        cli::CliAction::Run { target, ignored } => {
            // Multiple paths: the last one wins; the earlier ones are
            // reported as ignored on stderr.
            for path in &ignored {
                eprintln!("slate-md: ignoring {} — the last path wins", path.display());
            }
            target
        }
    };
    // Issue #214: register the bundled gpui-component icon assets
    // before the app runs — every `IconName` SVG (the search panel's
    // close / prev-next chevrons / Aa / W / replace toggles, and every
    // other component icon) loads through `cx.asset_source()`, and
    // with no `AssetSource` registered GPUI draws blank space for the
    // unresolved paths. The default `Assets` bundle embeds the 101
    // component icons, covering everything gpui-component draws.
    application()
        .with_assets(Assets)
        .run(move |cx: &mut App| {
        // Initialize the gpui-component design system (themes, input
        // engine, menus, ...). Required before any component is rendered.
        gpui_component::init(cx);
        // Issue #156 (M1): register the bundled OFL font families
        // (`src/bundled_fonts.rs`) so the built-in theme presets'
        // typography resolves on machines without those fonts installed.
        // A failure only degrades to the platform fonts — never fatal.
        if let Err(err) = bundled_fonts::register_bundled_fonts(cx) {
            eprintln!("slate-md: {err}");
        }
        // Decision #7 (option B): light is the first-run default; the
        // design mockups and §6 visual guidelines are light-first.
        // Issue #82 (design §6.3): a persisted `theme-state.toml`
        // overrides the pin — restore its variant before the window
        // opens; with no state file the Light pin stays. The mode-bar
        // segment (decision #16) is the single variant control; OS
        // appearance is not a theme source (issue #31).
        let restored = recent::config_dir().and_then(|dir| theme_state::ThemeState::load(&dir));
        let mode = match restored.as_ref().map(|state| state.variant) {
            Some(theme::VariantKind::Dark) => ThemeMode::Dark,
            _ => ThemeMode::Light,
        };
        Theme::change(mode, None, cx);
        // Issue #91: restore the selected user theme named by
        // `theme-state.toml` — a built-in id, a missing file, or an
        // invalid file all keep the built-in (the slot stays empty), and
        // the state file is never rewritten at startup. The slot must be
        // set before the editor-theme overlay below so the editor colors
        // resolve through it too.
        if let Some(user_theme) = restored
            .as_ref()
            .and_then(|state| theme_manage::restore_selected_theme(&state.theme_id))
        {
            theme::set_active_user_theme(Some(user_theme));
        }
        // Issue #81: overlay the resolved editor + syntax colors of the
        // active variant on the registered config `Theme::change` just
        // loaded. Every later `Theme::change` reloads that config *over*
        // the overrides, so it must be followed by
        // `editor_theme::apply_active_editor_theme` again — the #82
        // mode-bar segment drives the same contract.
        editor_theme::apply_active_editor_theme(cx);

        cx.bind_keys([
            // File operations (Ctrl/Cmd).
            KeyBinding::new("ctrl-o", OpenFolder, None),
            KeyBinding::new("cmd-o", OpenFolder, None),
            KeyBinding::new("ctrl-n", NewFile, None),
            KeyBinding::new("cmd-n", NewFile, None),
            KeyBinding::new("ctrl-s", SaveFile, None),
            KeyBinding::new("cmd-s", SaveFile, None),
            // Close the open document (issue #113). A dirty document
            // confirms first (decision #12); the File menu's "Close
            // File" row dispatches the same action.
            KeyBinding::new("cmd-w", CloseFile, None),
            KeyBinding::new("ctrl-w", CloseFile, None),
            // View-mode switching (Ctrl/Cmd + 1..3). The keycaps inside
            // the mode buttons show the ⌘ notation from the mockups
            // (decision #1, option C); both platform modifiers work.
            KeyBinding::new("ctrl-1", ModeSplit, None),
            KeyBinding::new("cmd-1", ModeSplit, None),
            KeyBinding::new("ctrl-2", ModeRaw, None),
            KeyBinding::new("cmd-2", ModeRaw, None),
            KeyBinding::new("ctrl-3", ModeRendered, None),
            KeyBinding::new("cmd-3", ModeRendered, None),
            // Explorer collapse/expand (issue #99). Cmd+B is the macOS
            // entry point next to the mode bar's ☰ button; Ctrl+B is
            // scoped to Linux/Windows because gpui-base's Input context
            // binds ctrl-b to MoveLeft in a focused macOS editor, and
            // app-level bindings win equal-depth keymap ties by
            // registration order (gpui 0.3.0 `src/keymap.rs` — the last
            // binding added is the highest-precedence one), which would
            // silently steal cursor-left from every macOS editor.
            KeyBinding::new("cmd-b", ToggleExplorer, None),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("ctrl-b", ToggleExplorer, None),
            // Issue #134: ⇧⌘E / Ctrl+Shift+E toggles the PDF export
            // popover (design §5.4, decision #2 option C — the
            // mode-bar `PDF ▾` button and the File ▸ Export PDF… row
            // open the same popover; the popover caption documents
            // the shortcut).
            KeyBinding::new("shift-cmd-e", ExportPdf, None),
            KeyBinding::new("shift-ctrl-e", ExportPdf, None),
            // Quit (⌘Q). A dirty document confirms first (decision #12).
            KeyBinding::new("cmd-q", QuitApp, None),
            KeyBinding::new("ctrl-q", QuitApp, None),
            // Dismiss the folder context menu (issue #7).
            KeyBinding::new("escape", CancelMenu, None),
        ]);

        // Issue #192 (keybindings M2, DESIGN C2): snapshot the keymap
        // above (component built-ins + the app bindings just registered)
        // and layer the resolved preset + user `keybindings.toml`
        // bindings on top in the editor ("Input") context, so they win
        // same-depth ties while the editor is focused (issue #99). Runs
        // once per app start; the Settings rows drive the live rebuilds.
        keymap_layer::init(cx);

        let bounds = Bounds::centered(None, size(px(1280.), px(800.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                focus: true,
                show: true,
                // Issue #102: desktop-shell identity + icon. `app_id` is
                // written to WM_CLASS on X11 and passed to
                // `xdg_toplevel.set_app_id` on Wayland — how the shell
                // matches the installed `slate-md.desktop`
                // (`StartupWMClass=slate-md`). `icon` feeds `_NET_WM_ICON`
                // on X11. A decode failure yields `None`: the window
                // still opens, iconless.
                app_id: Some("slate-md".to_string()),
                icon: load_window_icon(),
                ..Default::default()
            },
            |window, cx| {
                // Issue #117: the validated CLI target (if any) rides
                // into the startup constructor; `None` keeps the current
                // empty-state startup.
                let app = cx.new(|cx| SlateApp::new_with_target(window, cx, initial_target));
                // Native title-bar close (✕): interrupt the close while a
                // document is dirty and ask via the dialog; the dialog's
                // Save / Don't Save finishes the quit. (⌘Q goes through
                // the same confirmation via the QuitApp action.)
                let weak = app.downgrade();
                window.on_window_should_close(cx, move |window, cx| {
                    let Some(app) = weak.upgrade() else {
                        return true;
                    };
                    // Issue #10: the window is threaded through so an
                    // open inline block edit can be committed into the
                    // buffer before the dirty check runs.
                    app.update(cx, |app, cx| app.on_native_close_request(window, cx))
                });
                app
            },
        )
        .detach_and_log_err(cx);

        cx.activate(true);
    });
}

/// Issue #102: decode the checked-in window icon for
/// `WindowOptions.icon` (`Option<Arc<image::RgbaImage>>` → X11
/// `_NET_WM_ICON`). The PNG is embedded at compile time, so a decode
/// failure means a corrupt asset — never panic in the window path:
/// return `None` and let the window open without an icon.
fn load_window_icon() -> Option<Arc<image::RgbaImage>> {
    let decoded = image::load_from_memory_with_format(
        include_bytes!("../assets/slate-md-icon.png"),
        image::ImageFormat::Png,
    )
    .ok()?;
    Some(Arc::new(decoded.into_rgba8()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Issue #102: the embedded icon decodes to the 256×256 RGBA PNG
    /// checked in at `assets/slate-md-icon.png`.
    #[test]
    fn window_icon_decodes_to_256x256() {
        let icon = load_window_icon().expect("assets/slate-md-icon.png must decode");
        assert_eq!(icon.dimensions(), (256, 256));
    }

    /// Issue #214: the asset source `main()` registers through
    /// `application().with_assets(Assets)` resolves every icon path
    /// the editor search panel draws — gpui-component's `input::search`
    /// panel uses exactly `Close`, `ChevronLeft`, `ChevronRight`,
    /// `CaseSensitive`, `WholeWord`, and `Replace` — to non-empty SVG
    /// bytes. Without the registration each load returns `Ok(None)`
    /// and GPUI silently draws blank space.
    #[test]
    fn registered_assets_resolve_search_panel_icons() {
        use gpui::AssetSource;
        use gpui_component::{IconName, IconNamed};
        // The exact value `main()` hands to `with_assets`.
        let source = Assets;
        for (name, expected) in [
            (IconName::Close, "icons/close.svg"),
            (IconName::ChevronLeft, "icons/chevron-left.svg"),
            (IconName::ChevronRight, "icons/chevron-right.svg"),
            (IconName::CaseSensitive, "icons/case-sensitive.svg"),
            (IconName::WholeWord, "icons/whole-word.svg"),
            (IconName::Replace, "icons/replace.svg"),
        ] {
            let path = name.path();
            assert_eq!(path, expected);
            let data = source
                .load(&path)
                .unwrap_or_else(|err| panic!("{} must load: {err}", path))
                .unwrap_or_else(|| panic!("{} must resolve", path));
            assert!(
                data.starts_with(b"<svg"),
                "{path} must hold an SVG document ({} bytes)",
                data.len()
            );
        }
    }
}

/// Issue #202: the vendored `gpui_platform_linux` XIM fix routes the X11
/// event pump's error branch through `is_fatal_xim_error` (re-exported at
/// the crate root). These table tests pin the classification: transport-
/// level errors tear the client down (upstream behavior); protocol-level
/// errors keep it alive instead of disabling the IME for the rest of the
/// process lifetime. Linux/FreeBSD only — the vendored crate compiles
/// nowhere else (the dev-dependencies are target-gated accordingly).
#[cfg(all(test, any(target_os = "linux", target_os = "freebsd")))]
mod vendored_xim_tests {
    use gpui_platform_linux::is_fatal_xim_error;
    use xim::{ClientError, ErrorCode, ReadError};

    #[test]
    fn fatal_xim_errors_tear_down_the_client() {
        assert!(is_fatal_xim_error(&ClientError::NoXimServer));
        assert!(is_fatal_xim_error(&ClientError::UnsupportedTransport));
    }

    #[test]
    fn protocol_level_xim_errors_keep_the_client_alive() {
        // The exact failure the pre-fix build hit on this machine: fcitx5's
        // `Error { code: 0 }` reply to the premature `CreateIc { im_id: 0 }`
        // fails ErrorCode parsing (the zed-xim enum starts at 1) and
        // surfaces as ReadProtocol — which used to permanently discard the
        // XIM client (qa/ime-korean-input-analysis.md §3-C1-a).
        assert!(!is_fatal_xim_error(&ClientError::ReadProtocol(
            ReadError::InvalidData("ErrorCode", "0".to_string())
        )));
        assert!(!is_fatal_xim_error(&ClientError::ReadProtocol(
            ReadError::EndOfStream
        )));
        assert!(!is_fatal_xim_error(&ClientError::XimError(
            ErrorCode::BadAlloc,
            "test".to_string()
        )));
        assert!(!is_fatal_xim_error(&ClientError::InvalidReply));
        assert!(!is_fatal_xim_error(&ClientError::Other("boom".into())));
    }
}

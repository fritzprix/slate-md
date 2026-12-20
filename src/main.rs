//! slate-md — a lightweight native Markdown editor.
//!
//! Issue #1: the GPUI application shell — a two-column landscape layout with
//! a 1:4 default width ratio (Markdown file explorer on the left, document
//! pane on the right) and three view modes: Split Edit (1:1), Raw Markdown,
//! and Full Rendered. Full Markdown rendering arrives with issue #2; the
//! preview surfaces are placeholders here.

mod app;
mod doc;
mod view_mode;
mod workspace;

use gpui::prelude::*;
use gpui::{App, Bounds, KeyBinding, WindowBounds, WindowOptions, actions, px, size};
use gpui_platform::application;

use app::SlateApp;

// Keyboard-driven actions, bound below. `None` context = application-wide.
actions!(
    slate_md,
    [OpenFolder, NewFile, SaveFile, ModeSplit, ModeRaw, ModeRendered, QuitApp]
);

fn main() {
    application().run(|cx: &mut App| {
        // Initialize the gpui-component design system (themes, input
        // engine, menus, ...). Required before any component is rendered.
        gpui_component::init(cx);

        cx.bind_keys([
            // File operations (Ctrl/Cmd).
            KeyBinding::new("ctrl-o", OpenFolder, None),
            KeyBinding::new("cmd-o", OpenFolder, None),
            KeyBinding::new("ctrl-n", NewFile, None),
            KeyBinding::new("cmd-n", NewFile, None),
            KeyBinding::new("ctrl-s", SaveFile, None),
            KeyBinding::new("cmd-s", SaveFile, None),
            // View-mode switching (Ctrl/Cmd + 1..3).
            KeyBinding::new("ctrl-1", ModeSplit, None),
            KeyBinding::new("cmd-1", ModeSplit, None),
            KeyBinding::new("ctrl-2", ModeRaw, None),
            KeyBinding::new("cmd-2", ModeRaw, None),
            KeyBinding::new("ctrl-3", ModeRendered, None),
            KeyBinding::new("cmd-3", ModeRendered, None),
            // Quit.
            KeyBinding::new("cmd-q", QuitApp, None),
            KeyBinding::new("ctrl-q", QuitApp, None),
        ]);

        let bounds = Bounds::centered(None, size(px(1280.), px(800.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                focus: true,
                show: true,
                ..Default::default()
            },
            |window, cx| cx.new(|cx| SlateApp::new(window, cx)),
        )
        .detach_and_log_err(cx);

        cx.activate(true);
    });
}
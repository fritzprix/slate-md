//! Issue #89: headless structural UI tests for the app shell.
//!
//! `#[gpui::test]` + `TestAppContext` run the real `SlateApp` on gpui's
//! test platform — `NoopTextSystem`, no renderer, no OS window server —
//! so boot, typing, the preview debounce, mode switches, theme switches,
//! and file open are verified without a display server (no Xvfb on CI).
//!
//! Config isolation: [`recent::set_config_dir_override`] redirects
//! `config_dir()` to a fresh temp dir per test, so `theme-state.toml`
//! and recent-folder writes never touch the real user config directory.
//! [`ConfigIsolation`] removes the dir and clears the override on drop —
//! even on panic, so a later test on the same thread never inherits a
//! stale override.
//!
//! Every import here is by name — no `use super::*;`, no `use gpui::*;`.
//! gpui re-exports the `test` attribute macro, so a glob import would
//! make the `#[test]` that `#[gpui::test]` generates resolve back to
//! `#[gpui::test]` ("recursion limit reached while expanding `#[test]`").
//!
//! Issue #218: the suite lives in feature submodules under
//! `src/app/headless_tests/`; each keeps the by-name import rule above and
//! imports shared harness items from `helpers` (or the owning feature module)
//! explicitly — no glob imports anywhere.

mod boot;
mod customizer;
mod customizer_controls;
mod dnd_external;
mod dnd_internal;
mod editor_search;
mod explorer;
mod explorer_context_menu;
mod explorer_delete;
mod explorer_search;
mod file_menu;
mod folder_switch;
mod github_install;
mod helpers;
mod ime_composition;
mod keybinding_editor;
mod keybinding_save;
mod keybindings_section;
mod pdf_export;
mod preview_perf;
mod rendered_layout;
mod session_restore;
mod settings;
mod theme_picker;
mod theme_presets;
mod vim;
mod zoom_viewer;

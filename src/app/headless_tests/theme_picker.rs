//! Issues #91/#146: the Themes picker, user-theme import/duplicate/export/
//! delete, startup restore, variant switching, and typography wiring.

use super::helpers::{
    ConfigIsolation, cleanup_temp_md, close_theme_menu, draw_frame, menu_invalid_count,
    menu_message, menu_theme_ids, open_file, open_theme_menu, preview_theme,
    restore_committed_theme, seed, seed_in, select_theme, themes_dir, unique_temp_dir,
    write_broken_theme_source, write_temp_md, write_theme_source, write_user_theme,
};
use crate::app::{SlateApp, ThemeColors};
use crate::editor_theme;
use crate::recent;
use crate::theme::{self, VariantKind};
use crate::theme_manage;
use crate::theme_state::ThemeState;
use gpui::{Entity, TestAppContext, VisualTestContext, px};
use gpui_component::{Theme, ThemeMode};
use std::fs;

/// Issue #91 test 1: the picker lists the scanned user themes sorted by
/// file name; invalid files land in the error list, not the theme list.
/// No user theme is selected, so the "Built-in" row is the active one
/// (`active_user_theme()` is `None`).
#[gpui::test]
fn theme_picker_lists_user_themes(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    write_user_theme("nord", "Nord", "#2e3440");
    write_user_theme("zebra", "Zebra", "#111111");
    fs::write(
        themes_dir().join(format!("broken{}", theme_manage::THEME_FILE_SUFFIX)),
        "not toml [[[\n",
    )
    .unwrap();

    open_theme_menu(&app, cx);
    assert_eq!(
        menu_theme_ids(&app, cx),
        vec!["nord".to_string(), "zebra".to_string()]
    );
    assert_eq!(menu_invalid_count(&app, cx), 1);
    cx.update(|_, _| assert!(theme::active_user_theme().is_none()));
}

/// Issue #91 test 2: `select_theme` swaps the active theme — the colors
/// follow the user theme's accent, the active id follows the slot, and
/// `theme-state.toml` records the id + variant.
#[gpui::test]
fn select_theme_updates_colors_id_and_state(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    write_user_theme("nord", "Nord", "#ff0000");
    let builtin = cx.update(|_, app_cx| ThemeColors::active(app_cx));

    select_theme(&app, Some("nord"), cx);

    cx.update(|_, app_cx| {
        assert_eq!(theme::active_theme_id(VariantKind::Light), "nord");
        let after = ThemeColors::active(app_cx);
        assert_ne!(after, builtin);
        assert_eq!(after.accent, 0xff0000);
    });
    let dir = recent::config_dir().expect("config dir under test override");
    let state = ThemeState::load(&dir).expect("theme-state.toml saved");
    assert_eq!(state.theme_id, "nord");
    assert_eq!(state.variant, VariantKind::Light);
}

/// Issue #91 test 3: a valid import lands in the themes dir and the
/// list; an invalid source shows its errors, writes nothing, and the
/// list stays unchanged (item 9: errors render, nothing changes).
#[gpui::test]
fn import_theme_valid_adds_invalid_errors(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    open_theme_menu(&app, cx);

    let source = write_theme_source("nord", "Nord", "#2e3440");
    cx.update(|_, app_cx| {
        let source = source.clone();
        app.update(app_cx, |shell, shell_cx| {
            shell.import_theme(source, shell_cx)
        })
    });
    assert_eq!(menu_theme_ids(&app, cx), vec!["nord".to_string()]);
    let message = menu_message(&app, cx).unwrap_or_default();
    assert!(message.contains("Imported nord"), "message: {message}");
    assert!(
        themes_dir()
            .join(format!("nord{}", theme_manage::THEME_FILE_SUFFIX))
            .is_file()
    );

    let broken = write_broken_theme_source();
    let before = fs::read_dir(themes_dir()).unwrap().count();
    cx.update(|_, app_cx| {
        let broken = broken.clone();
        app.update(app_cx, |shell, shell_cx| {
            shell.import_theme(broken, shell_cx)
        })
    });
    let message = menu_message(&app, cx).unwrap_or_default();
    assert!(message.contains("invalid theme"), "message: {message}");
    assert_eq!(fs::read_dir(themes_dir()).unwrap().count(), before);
    assert_eq!(menu_theme_ids(&app, cx), vec!["nord".to_string()]);
    cleanup_temp_md(&source);
    cleanup_temp_md(&broken);
}

/// Issue #91 test 4: duplicating a built-in writes the editable user
/// copy (first duplicate keeps the `builtin-light` id) and the list
/// picks it up.
#[gpui::test]
fn duplicate_builtin_adds_user_copy(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    open_theme_menu(&app, cx);

    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.duplicate_builtin_theme(VariantKind::Light, shell_cx)
        })
    });
    assert_eq!(menu_theme_ids(&app, cx), vec!["builtin-light".to_string()]);
    assert!(
        themes_dir()
            .join(format!("builtin-light{}", theme_manage::THEME_FILE_SUFFIX))
            .is_file()
    );
    let message = menu_message(&app, cx).unwrap_or_default();
    assert!(message.contains("Duplicated"), "message: {message}");
}

/// Issue #91 test 5: export copies the theme file verbatim to the
/// destination the save dialog would have produced.
#[gpui::test]
fn export_theme_writes_destination_file(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    open_theme_menu(&app, cx);
    write_user_theme("nord", "Nord", "#2e3440");

    let dest_dir = unique_temp_dir("slate-md-headless-export");
    fs::create_dir_all(&dest_dir).unwrap();
    let dest = dest_dir.join("nord-backup.toml");
    cx.update(|_, app_cx| {
        let dest = dest.clone();
        app.update(app_cx, |shell, shell_cx| {
            shell.export_theme("nord".to_string(), dest, shell_cx)
        })
    });
    assert!(dest.is_file(), "export must write the destination file");
    let source =
        fs::read_to_string(themes_dir().join(format!("nord{}", theme_manage::THEME_FILE_SUFFIX)))
            .unwrap();
    assert_eq!(fs::read_to_string(&dest).unwrap(), source);
    let message = menu_message(&app, cx).unwrap_or_default();
    assert!(message.contains("Exported nord"), "message: {message}");
    cleanup_temp_md(&dest);
}

/// Issue #91 test 6: deleting the active user theme falls back to the
/// built-in through the same steps as selection — slot cleared, colors
/// restored, the list and message updated, and the state file records
/// the built-in id.
#[gpui::test]
fn delete_active_theme_falls_back_to_builtin(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    open_theme_menu(&app, cx);
    write_user_theme("nord", "Nord", "#ff0000");
    let builtin = cx.update(|_, app_cx| ThemeColors::active(app_cx));
    select_theme(&app, Some("nord"), cx);
    cx.update(|_, _| {
        assert_eq!(theme::active_theme_id(VariantKind::Light), "nord");
    });

    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.delete_theme("nord".to_string(), shell_cx)
        })
    });
    cx.update(|_, app_cx| {
        assert!(theme::active_user_theme().is_none());
        assert_eq!(theme::active_theme_id(VariantKind::Light), "builtin-light");
        assert_eq!(ThemeColors::active(app_cx), builtin);
    });
    let dir = recent::config_dir().expect("config dir under test override");
    let state = ThemeState::load(&dir).expect("theme-state.toml saved");
    assert_eq!(state.theme_id, "builtin-light");
    assert!(menu_theme_ids(&app, cx).is_empty());
    let message = menu_message(&app, cx).unwrap_or_default();
    assert!(message.contains("Deleted nord"), "message: {message}");
    assert!(
        !themes_dir()
            .join(format!("nord{}", theme_manage::THEME_FILE_SUFFIX))
            .exists()
    );
}

/// Issue #91 test 7a: startup with a `theme-state.toml` naming a valid
/// user theme applies it — slot, id, and colors follow; startup never
/// rewrites the state file. No window needed: the restore is pre-window
/// setup, exactly as `main.rs` runs it.
#[gpui::test]
fn startup_applies_stored_user_theme(cx: &mut TestAppContext) {
    let isolation = ConfigIsolation::install();
    write_user_theme("nord", "Nord", "#ff0000");
    let dir = recent::config_dir().expect("config dir under test override");
    ThemeState::new("nord".to_string(), VariantKind::Light)
        .save(&dir)
        .unwrap();

    seed_in(cx);

    cx.update(|app_cx| {
        assert_eq!(theme::active_theme_id(VariantKind::Light), "nord");
        assert_eq!(
            theme::active_user_theme().map(|t| t.id).as_deref(),
            Some("nord")
        );
        assert_eq!(ThemeColors::active(app_cx).accent, 0xff0000);
    });
    let state = ThemeState::load(&dir).unwrap();
    assert_eq!(state.theme_id, "nord");
    drop(isolation);
}

/// Issue #91 test 7b: startup with a state file naming a missing user
/// theme applies the built-in and leaves the state file untouched.
#[gpui::test]
fn startup_with_missing_user_theme_applies_builtin(cx: &mut TestAppContext) {
    let isolation = ConfigIsolation::install();
    let dir = recent::config_dir().expect("config dir under test override");
    ThemeState::new("ghost".to_string(), VariantKind::Light)
        .save(&dir)
        .unwrap();

    seed_in(cx);

    cx.update(|app_cx| {
        assert!(theme::active_user_theme().is_none());
        assert_eq!(theme::active_theme_id(VariantKind::Light), "builtin-light");
        assert_eq!(ThemeColors::active(app_cx).accent, 0x2563eb);
    });
    let state = ThemeState::load(&dir).unwrap();
    assert_eq!(state.theme_id, "ghost", "startup must not rewrite state");
    drop(isolation);
}

/// Issue #91 test 8: switching the variant keeps the selected user
/// theme — the slot survives, the new variant's colors resolve from it,
/// and the state file records the new variant with the same id.
#[gpui::test]
fn set_variant_keeps_selected_user_theme(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    write_user_theme("nord", "Nord", "#ff0000");
    select_theme(&app, Some("nord"), cx);

    cx.update(|_, app_cx| {
        app.update(app_cx, |shell, shell_cx| {
            shell.set_variant(VariantKind::Dark, shell_cx)
        })
    });
    cx.update(|_, _| {
        assert_eq!(
            theme::active_user_theme().map(|t| t.id).as_deref(),
            Some("nord")
        );
        assert_eq!(theme::active_theme_id(VariantKind::Dark), "nord");
    });
    let dir = recent::config_dir().expect("config dir under test override");
    let state = ThemeState::load(&dir).expect("theme-state.toml saved");
    assert_eq!(state.theme_id, "nord");
    assert_eq!(state.variant, VariantKind::Dark);
}

// ── Issue #146: theme typography wiring ──────────────────────────────

/// Issue #146: a `schema = 2` theme's `[typography]` rescales the
/// rendered column immediately. Issue #258 virtualized the column —
/// its height is now the viewport — so the probe reads the measured
/// height of the first paragraph (block 1; block 0 is a heading on
/// the fixed size ladder). `NoopTextSystem` lays text out at a
/// size-proportional advance, so a paragraph's height tracks the body
/// size × line height on every platform while the font families (all
/// reported missing under the noop text system) cannot interfere.
/// Switching back to the built-in — and to a `schema = 2` theme
/// without `[typography]` — restores the identical built-in layout,
/// the omission-identity criterion.
#[gpui::test]
fn typography_theme_rescales_the_preview_column(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let file = write_temp_md(
        "typography.md",
        "# Title\n\nFirst paragraph of body text.\n\nSecond paragraph.\n",
    );
    open_file(&app, cx, &file);
    draw_frame(&app, cx);
    // Issue #258: the measured height of the first paragraph item —
    // the virtualized column's stand-in for the old content-height
    // probe.
    let paragraph_height = |app: &Entity<SlateApp>, cx: &mut VisualTestContext| -> f32 {
        cx.update(|_, app_cx| {
            app.update(app_cx, |shell, shell_cx| {
                shell.preview_view.update(shell_cx, |pv, _| {
                    pv.preview_list
                        .bounds_for_item(1)
                        .map(|b| f32::from(b.size.height))
                        .unwrap_or(0.0)
                })
            })
        })
    };
    let base = paragraph_height(&app, cx);
    assert!(
        base > 0.0,
        "the built-in paragraph must have height: {base}"
    );

    // The production apply contract (repaint_theme): slot swap,
    // `Theme::change` refresh, editor overlay, notify.
    let apply = |app: &Entity<SlateApp>, cx: &mut VisualTestContext, theme| {
        cx.update(|_, app_cx| {
            theme::set_active_user_theme(theme);
            Theme::change(ThemeMode::Light, None, app_cx);
            editor_theme::apply_active_editor_theme(app_cx);
            app.update(app_cx, |shell, shell_cx| {
                shell.preview_view.update(shell_cx, |_, cx| cx.notify());
                shell_cx.notify();
            });
        });
    };

    let big = theme::Theme::from_toml(
        "schema = 2\nid = \"big\"\nname = \"Big\"\n[typography]\nbody_size_px = 24.0\nline_height = 2.0\n[light]\n",
    )
    .expect("valid schema-2 theme");
    apply(&app, cx, Some(big));
    draw_frame(&app, cx);
    let scaled = paragraph_height(&app, cx);
    assert!(
        scaled > base * 1.2,
        "the paragraph must grow with body_size_px/line_height: {base} -> {scaled}"
    );

    // Back to the built-in: the identical built-in layout.
    apply(&app, cx, None);
    draw_frame(&app, cx);
    let restored = paragraph_height(&app, cx);
    assert!(
        (restored - base).abs() < 0.5,
        "omitting [typography] must restore the built-in layout: {base} -> {restored}"
    );

    // A schema-2 theme without `[typography]` renders identically too.
    let plain = theme::Theme::from_toml("schema = 2\nid = \"plain\"\nname = \"Plain\"\n[light]\n")
        .expect("valid schema-2 theme");
    apply(&app, cx, Some(plain));
    draw_frame(&app, cx);
    let plain_height = paragraph_height(&app, cx);
    assert!(
        (plain_height - base).abs() < 0.5,
        "a theme without [typography] must render the built-in layout: {base} -> {plain_height}"
    );
    cleanup_temp_md(&file);
}

/// Issue #146: the editor's mono size follows an explicit
/// `body_size_px` through `apply_active_editor_theme` (the editor
/// renders the global theme's mono per frame), and an omitted size —
/// or an omitted `[typography]` — restores the gpui-component default,
/// so a theme without typography edits exactly as before. The family
/// probe keeps the component default when the theme's `mono_font` is
/// not installed (under `NoopTextSystem` no family ever is).
#[gpui::test]
fn editor_theme_reflects_the_typography_size(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (_app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));

    let baseline = cx.update(|_, app_cx| {
        let theme = Theme::global(app_cx);
        (theme.mono_font_size, theme.mono_font_family.to_string())
    });

    let apply = |cx: &mut VisualTestContext, theme| {
        cx.update(|_, app_cx| {
            theme::set_active_user_theme(theme);
            Theme::change(ThemeMode::Light, None, app_cx);
            editor_theme::apply_active_editor_theme(app_cx);
        });
    };

    let sized = theme::Theme::from_toml(
        "schema = 2\nid = \"sized\"\nname = \"Sized\"\n[typography]\nbody_size_px = 22.0\nmono_font = \"ZzMono-Zz\"\n[light]\n",
    )
    .expect("valid schema-2 theme");
    apply(cx, Some(sized));
    let (scaled_size, scaled_family) = cx.update(|_, app_cx| {
        let theme = Theme::global(app_cx);
        (theme.mono_font_size, theme.mono_font_family.to_string())
    });
    assert_eq!(
        scaled_size,
        px(22.0),
        "an explicit body_size_px must scale the editor mono"
    );
    // The noop text system reports every family missing, so the probe
    // keeps the component default (resolved, never the missing name).
    assert_eq!(scaled_family, baseline.1);

    // An omitted `[typography]` restores the component default.
    let plain = theme::Theme::from_toml("schema = 2\nid = \"plain2\"\nname = \"Plain\"\n[light]\n")
        .expect("valid schema-2 theme");
    apply(cx, Some(plain));
    let restored = cx.update(|_, app_cx| {
        let theme = Theme::global(app_cx);
        (theme.mono_font_size, theme.mono_font_family.to_string())
    });
    assert_eq!(
        restored.0, baseline.0,
        "an omitted size must restore the default"
    );
    assert_eq!(restored.1, baseline.1);
}

/// Issue #146: a theme naming families the machine lacks degrades
/// cleanly — the built-in defaults serve (no panic, the column still
/// renders) and the shared bottom-right toast names the font that fell
/// back, once per theme change.
#[gpui::test]
fn missing_theme_font_surfaces_a_fallback_notice(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    let file = write_temp_md("fonts.md", "# Title\n\nBody text.\n");
    open_file(&app, cx, &file);

    let themed = theme::Theme::from_toml(
        "schema = 2\nid = \"themed\"\nname = \"Themed\"\n[typography]\nbody_font = \"ZzNoSuch-Zz\"\nheading_font = \"ZzNope-Zz\"\nmono_font = \"ZzMono-Zz\"\n[light]\n",
    )
    .expect("valid schema-2 theme");
    cx.update(|_, app_cx| {
        theme::set_active_user_theme(Some(themed));
        Theme::change(ThemeMode::Light, None, app_cx);
        editor_theme::apply_active_editor_theme(app_cx);
        app.update(app_cx, |shell, shell_cx| {
            shell.preview_view.update(shell_cx, |_, cx| cx.notify());
            shell_cx.notify();
        });
    });
    draw_frame(&app, cx);

    // No panic, and the column still renders on the fallback fonts...
    assert!(
        cx.debug_bounds("md-column").is_some(),
        "the preview must still render with the fallback fonts"
    );
    // ...and the notice names the first missing font.
    let toast = cx.update(|_, app_cx| app.read(app_cx).toast.clone());
    let message = toast.as_deref().unwrap_or_default().to_string();
    assert!(
        message.contains("ZzNoSuch-Zz"),
        "the toast must name the missing font, got: {message:?}"
    );
    assert!(
        message.contains("not installed"),
        "the toast must explain the fallback, got: {message:?}"
    );
    cleanup_temp_md(&file);
}

/// Issue #92 item 2 (test 1): hovering a row previews the theme at
/// once — the slot and the resolved colors follow the hovered theme —
/// while `theme-state.toml` keeps the committed id (no write) and the
/// menu's committed id stays put.
#[gpui::test]
fn hover_preview_shows_theme_without_writing_state(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    write_user_theme("nord", "Nord", "#ff0000");
    write_user_theme("zebra", "Zebra", "#00ff00");
    open_theme_menu(&app, cx);
    select_theme(&app, Some("nord"), cx);

    preview_theme(&app, Some("zebra"), cx);

    cx.update(|_, app_cx| {
        assert_eq!(theme::active_theme_id(VariantKind::Light), "zebra");
        assert_eq!(ThemeColors::active(app_cx).accent, 0x00ff00);
        let menu = app.read(app_cx).theme_menu.as_ref().expect("menu open");
        assert_eq!(menu.committed_id, "nord");
        assert!(menu.previewing);
        assert_eq!(menu.preview_id.as_deref(), Some("zebra"));
    });
    let dir = recent::config_dir().expect("config dir under test override");
    let state = ThemeState::load(&dir).expect("theme-state.toml saved");
    assert_eq!(state.theme_id, "nord", "preview must not write state");
}

/// Issue #92 items 2–3 (test 2): previewing the built-in row and then
/// leaving the list restores the committed user theme — colors and id
/// follow, still with no state write.
#[gpui::test]
fn leave_list_restores_committed_theme(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    write_user_theme("nord", "Nord", "#ff0000");
    open_theme_menu(&app, cx);
    select_theme(&app, Some("nord"), cx);
    let committed = cx.update(|_, app_cx| ThemeColors::active(app_cx));

    preview_theme(&app, None, cx);
    cx.update(|_, app_cx| {
        assert!(theme::active_user_theme().is_none());
        assert_eq!(ThemeColors::active(app_cx).accent, 0x2563eb);
    });

    restore_committed_theme(&app, cx);

    cx.update(|_, app_cx| {
        assert_eq!(theme::active_theme_id(VariantKind::Light), "nord");
        assert_eq!(ThemeColors::active(app_cx), committed);
        let menu = app.read(app_cx).theme_menu.as_ref().expect("menu open");
        assert!(!menu.previewing);
    });
    let dir = recent::config_dir().expect("config dir under test override");
    let state = ThemeState::load(&dir).expect("theme-state.toml saved");
    assert_eq!(state.theme_id, "nord", "restore must not write state");
}

/// Issue #92 item 4 (test 3): closing the picker mid-preview shows the
/// committed theme again and clears the menu — the catcher, Escape,
/// and the "Themes" button all route through this handler.
#[gpui::test]
fn close_menu_restores_committed_theme(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    write_user_theme("nord", "Nord", "#ff0000");
    write_user_theme("zebra", "Zebra", "#00ff00");
    open_theme_menu(&app, cx);
    select_theme(&app, Some("nord"), cx);

    preview_theme(&app, Some("zebra"), cx);
    close_theme_menu(&app, cx);

    cx.update(|_, app_cx| {
        assert!(app.read(app_cx).theme_menu.is_none());
        assert_eq!(theme::active_theme_id(VariantKind::Light), "nord");
        assert_eq!(ThemeColors::active(app_cx).accent, 0xff0000);
    });
    let dir = recent::config_dir().expect("config dir under test override");
    let state = ThemeState::load(&dir).expect("theme-state.toml saved");
    assert_eq!(state.theme_id, "nord", "close must not write state");
}

/// Issue #92 item 5 (test 4): a selection click commits — the state
/// file records the clicked theme and the menu's committed id follows;
/// a later hover preview restores to that new committed theme on close.
#[gpui::test]
fn click_commit_writes_state_and_committed_follows(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    write_user_theme("nord", "Nord", "#ff0000");
    write_user_theme("zebra", "Zebra", "#00ff00");
    open_theme_menu(&app, cx);

    preview_theme(&app, Some("zebra"), cx);
    select_theme(&app, Some("zebra"), cx);

    cx.update(|_, app_cx| {
        let menu = app.read(app_cx).theme_menu.as_ref().expect("menu open");
        assert_eq!(menu.committed_id, "zebra");
        assert!(!menu.previewing, "a commit ends the preview");
    });
    let dir = recent::config_dir().expect("config dir under test override");
    assert_eq!(ThemeState::load(&dir).expect("saved").theme_id, "zebra");

    // A later hover previews nord; closing restores the new commit.
    preview_theme(&app, Some("nord"), cx);
    cx.update(|_, app_cx| {
        assert_eq!(ThemeColors::active(app_cx).accent, 0xff0000);
    });
    close_theme_menu(&app, cx);
    cx.update(|_, app_cx| {
        assert_eq!(theme::active_theme_id(VariantKind::Light), "zebra");
        assert_eq!(ThemeColors::active(app_cx).accent, 0x00ff00);
    });
    let state = ThemeState::load(&dir).expect("saved");
    assert_eq!(state.theme_id, "zebra", "close must not rewrite state");
}

/// Review (G2) regression: deleting a theme that was only hover-previewed
/// (never committed) keeps the committed theme — the slot, id, and colors
/// stay on the commit, `theme-state.toml` is untouched, and the picker's
/// committed id does not move.
#[gpui::test]
fn delete_previewed_theme_keeps_committed(cx: &mut TestAppContext) {
    let _isolation = seed(cx);
    let (app, cx) = cx.add_window_view(|window, cx| SlateApp::new(window, cx));
    write_user_theme("nord", "Nord", "#ff0000");
    write_user_theme("zebra", "Zebra", "#00ff00");
    open_theme_menu(&app, cx);
    select_theme(&app, Some("nord"), cx);

    // Hover zebra (preview only), then delete it from its row.
    preview_theme(&app, Some("zebra"), cx);
    cx.update(|_, app_cx| {
        let id = "zebra".to_string();
        app.update(app_cx, |shell, shell_cx| shell.delete_theme(id, shell_cx))
    });

    cx.update(|_, app_cx| {
        // The committed theme survives: slot, id, and colors unchanged.
        assert_eq!(theme::active_theme_id(VariantKind::Light), "nord");
        assert_eq!(ThemeColors::active(app_cx).accent, 0xff0000);
        let menu = app.read(app_cx).theme_menu.as_ref().expect("menu open");
        assert_eq!(menu.committed_id, "nord");
        assert!(!menu.previewing);
        let ids: Vec<String> = menu.themes.iter().map(|t| t.id.clone()).collect();
        assert_eq!(ids, vec!["nord".to_string()]);
    });
    let dir = recent::config_dir().expect("config dir under test override");
    let state = ThemeState::load(&dir).expect("theme-state.toml saved");
    assert_eq!(
        state.theme_id, "nord",
        "deleting a previewed theme must not write state"
    );
    let message = menu_message(&app, cx).unwrap_or_default();
    assert!(message.contains("Deleted zebra"), "message: {message}");
}

//! Theme Customizer lifecycle, edit, and persistence handlers (issue #219
//! split of `src/app/theme_customizer.rs`; the `impl SlateApp` methods moved
//! verbatim from the module root, under the original section banner).

// ---------------------------------------------------------------------------
// The SlateApp handlers
// ---------------------------------------------------------------------------

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use gpui::{AppContext, Context, Window};
use gpui_component::ThemeMode;
use gpui_component::input::InputState;

use crate::app::SlateApp;
use crate::editor_theme;
use crate::theme::{self, Theme, VariantKind};
use crate::theme_manage;

use super::helpers::{
    apply_color_override, apply_meta_field, apply_typography_field, normalize_color,
    open_path_with_default_app, sha256_hex, trim_to_none, upgrade_schema_to_v2,
};
use super::state::{ColorBlock, CustomizerState, ExternalChange, default_expanded_sections};

impl SlateApp {
    /// The core open (design §2): close the mutually exclusive menus,
    /// capture the cancel/restore state, spawn one input per field, and
    /// start the live preview. `dir` is the themes dir the file lives
    /// in; `theme` is the parsed file (user theme or a fresh duplicate).
    fn open_customizer(
        &mut self,
        theme: Theme,
        dir: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // REQ-004: opening the customizer dismisses the menus it
        // competes with. `close_theme_menu` also ends any hover
        // preview, so the slot capture below sees the committed state.
        self.close_theme_menu(cx);
        self.close_file_menu(cx);
        self.close_pdf_menu(cx);
        self.close_context_menu(cx);
        // Issue #172 (REQ-004): the customizer replaces Settings in the
        // shared right-side slot. Closing Settings also drops the GitHub
        // install form so it cannot outlive the panel that hosts it.
        self.close_settings(cx);

        let file_path = theme_manage::theme_file_path(&dir, &theme.id);
        let slot_at_open = crate::theme::active_user_theme();
        let variant = editor_theme::active_variant(cx);
        let committed_id = crate::theme::active_theme_id(variant);
        let last_saved_hash = fs::read(&file_path).ok().map(|bytes| sha256_hex(&bytes));
        let draft = theme.clone();
        let syntax_key_input = cx.new(|cx| InputState::new(window, cx).placeholder("key"));
        let syntax_value_input = cx.new(|cx| InputState::new(window, cx).placeholder("#rrggbb"));
        let picker_query = cx.new(|cx| InputState::new(window, cx).placeholder("Filter"));
        self.theme_customizer = Some(CustomizerState {
            theme_id: theme.id.clone(),
            file_path,
            original: theme,
            draft: draft.clone(),
            dirty: false,
            edit_variant: variant,
            external_conflict: None,
            last_saved_hash,
            slot_at_open,
            variant_at_open: variant,
            committed_id_at_open: committed_id,
            message: None,
            inputs: BTreeMap::new(),
            syntax_key_input,
            syntax_value_input,
            expanded_sections: default_expanded_sections(),
            active_popover: None,
            picker_query: picker_query.clone(),
            pending_return_to_settings: false,
            saved_in_session: false,
        });
        self.spawn_field_inputs(window, cx);
        self.subscribe_picker_query(&picker_query, window, cx);
        self.apply_customizer_preview(cx);
        cx.notify();
    }

    /// REQ-004 entry point — the Themes picker's `Edit` on a user row.
    /// A vanished file (deleted between the rescan and the click)
    /// toasts instead of opening.
    pub(crate) fn edit_theme(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dir) = theme_manage::themes_dir() else {
            self.show_toast("theme directory unavailable", cx);
            return;
        };
        match theme_manage::rescan(&dir)
            .themes
            .into_iter()
            .find(|t| t.id == id)
        {
            Some(theme) => self.open_customizer(theme, dir, window, cx),
            None => self.show_toast(format!("no theme file for id {id:?}"), cx),
        }
    }

    /// REQ-003 entry point — `Duplicate & Edit` on a built-in: the
    /// built-in stays pristine, the unique user copy
    /// ([`theme_manage::duplicate_builtin`]'s collision rule) opens in
    /// the customizer.
    pub(crate) fn duplicate_and_edit_builtin(
        &mut self,
        kind: VariantKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(dir) = theme_manage::themes_dir() else {
            self.show_toast("theme directory unavailable", cx);
            return;
        };
        match theme_manage::duplicate_builtin(&dir, kind) {
            Ok(theme) => self.open_customizer(theme, dir, window, cx),
            Err(err) => self.show_toast(err.to_string(), cx),
        }
    }

    /// REQ-004 entry point — the Settings panel's `Customize…` row:
    /// the committed user theme opens directly; the built-in goes
    /// through `Duplicate & Edit` (a built-in has no file to edit).
    /// A preset also has no file, so it duplicates into a user copy.
    #[allow(dead_code)] // headless tests still call the Settings customizer entry
    pub(crate) fn customize_active_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let variant = editor_theme::active_variant(cx);
        let id = crate::theme::active_theme_id(variant);
        if id.starts_with("builtin-") {
            self.duplicate_and_edit_builtin(variant, window, cx);
        } else if crate::theme_presets::is_builtin_preset_id(&id) {
            self.duplicate_and_edit_preset(id, window, cx);
        } else {
            self.edit_theme(id, window, cx);
        }
    }

    /// Issue #172 (REQ-003): `Duplicate & Edit` on a preset — the
    /// registry preset stays read-only; the unique user copy opens in
    /// the customizer.
    pub(crate) fn duplicate_and_edit_preset(
        &mut self,
        preset_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(dir) = theme_manage::themes_dir() else {
            self.show_toast("theme directory unavailable", cx);
            return;
        };
        match theme_manage::duplicate_preset(&dir, &preset_id) {
            Ok(theme) => self.open_customizer(theme, dir, window, cx),
            Err(err) => self.show_toast(err.to_string(), cx),
        }
    }

    /// Issue #172 (REQ-003): `+ New Theme` duplicates the active theme
    /// (or the built-in when no user/preset theme is active) and opens
    /// the new copy in the customizer.
    pub(crate) fn new_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let variant = editor_theme::active_variant(cx);
        let id = crate::theme::active_theme_id(variant);
        if id.starts_with("builtin-") {
            self.duplicate_and_edit_builtin(variant, window, cx);
            return;
        }
        if crate::theme_presets::is_builtin_preset_id(&id) {
            self.duplicate_and_edit_preset(id, window, cx);
            return;
        }
        let Some(dir) = theme_manage::themes_dir() else {
            self.show_toast("theme directory unavailable", cx);
            return;
        };
        let source = theme_manage::theme_file_path(&dir, &id);
        match theme_manage::import(&dir, &source) {
            Ok(imported) => self.open_customizer(imported.theme, dir, window, cx),
            Err(err) => self.show_toast(err.to_string(), cx),
        }
    }

    /// Design §2 Cancel: restore the slot and the mode exactly as they
    /// stood at open — zero disk writes, zero `theme-state.toml`
    /// writes. The inputs die with the state.
    pub(crate) fn cancel_customizer(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.theme_customizer.take() else {
            return;
        };
        crate::theme::set_active_user_theme(state.slot_at_open);
        let mode = match state.variant_at_open {
            VariantKind::Light => ThemeMode::Light,
            VariantKind::Dark => ThemeMode::Dark,
        };
        gpui_component::Theme::change(mode, None, cx);
        editor_theme::apply_active_editor_theme(cx);
        cx.notify();
    }

    /// The panel's variant switcher: switches which mood the draft edits
    /// **and** what the app live-previews (the document repaints in the
    /// new mood without a `theme-state.toml` write), then re-syncs every
    /// input to the new variant's effective values.
    pub(crate) fn set_edit_variant(
        &mut self,
        kind: VariantKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        {
            let Some(state) = self.theme_customizer.as_mut() else {
                return;
            };
            if state.edit_variant == kind {
                return;
            }
            state.edit_variant = kind;
            state.message = None;
        }
        self.apply_customizer_preview(cx);
        self.resync_inputs(window, cx);
        cx.notify();
    }

    /// The live-preview half of every mutation (design §2): the slot
    /// holds the draft and every window repaints — no disk write, no
    /// state write. The mode follows `edit_variant` so the panel's
    /// variant switcher previews that mood on the document.
    pub(super) fn apply_customizer_preview(&mut self, cx: &mut Context<Self>) {
        let (draft, variant) = match self.theme_customizer.as_ref() {
            Some(state) => (state.draft.clone(), state.edit_variant),
            None => return,
        };
        let mode = match variant {
            VariantKind::Light => ThemeMode::Light,
            VariantKind::Dark => ThemeMode::Dark,
        };
        crate::theme::set_active_user_theme(Some(draft));
        gpui_component::Theme::change(mode, None, cx);
        editor_theme::apply_active_editor_theme(cx);
        cx.notify();
    }

    /// Applies one field's raw input text to the draft and live-previews
    /// it. `Err` = the value did not apply (invalid color/number) — the
    /// subscription surfaces it inline on Enter/Blur; the `Change`
    /// subscription ignores it silently while the user is mid-typing.
    pub(crate) fn apply_field(
        &mut self,
        field_id: &str,
        raw: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let result = {
            let Some(state) = self.theme_customizer.as_mut() else {
                return Err("the customizer is closed".to_string());
            };
            if field_id == "name" {
                state.draft.name = raw.trim().to_string();
                state.dirty = true;
                Ok(())
            } else if let Some(key) = field_id.strip_prefix("typography:") {
                match key {
                    "body_font" | "heading_font" | "mono_font" => {
                        apply_typography_field(&mut state.draft, key, trim_to_none(raw));
                        state.dirty = true;
                        Ok(())
                    }
                    "body_size_px" | "line_height" => match normalize_number(raw) {
                        Ok(Some(value)) => {
                            apply_typography_field(&mut state.draft, key, Some(value));
                            state.dirty = true;
                            Ok(())
                        }
                        Ok(None) => {
                            apply_typography_field(&mut state.draft, key, None);
                            state.dirty = true;
                            Ok(())
                        }
                        Err(message) => Err(message),
                    },
                    _ => Ok(()),
                }
            } else if let Some(key) = field_id.strip_prefix("meta:") {
                apply_meta_field(&mut state.draft, key, trim_to_none(raw));
                state.dirty = true;
                Ok(())
            } else {
                let Some((block_id, key)) = field_id.split_once(':') else {
                    return Err(format!("unknown field {field_id:?}"));
                };
                let Some(block) = ColorBlock::from_id(block_id) else {
                    return Err(format!("unknown color block {block_id:?}"));
                };
                match normalize_color(raw) {
                    Ok(value) => {
                        apply_color_override(
                            &mut state.draft,
                            state.edit_variant,
                            block,
                            key,
                            value,
                        );
                        state.dirty = true;
                        Ok(())
                    }
                    Err(message) => Err(message),
                }
            }
        };
        if result.is_ok() {
            self.apply_customizer_preview(cx);
        }
        result
    }

    /// The test seam for one color edit (the subscription routes
    /// through the same path): empty clears the override, a bare hex
    /// gains its `#`, invalid input is `Err`.
    #[cfg(test)]
    pub(crate) fn set_draft_color(
        &mut self,
        block: ColorBlock,
        key: &str,
        raw: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let field_id = format!("{}:{key}", block.id());
        self.apply_field(&field_id, raw, cx)
    }

    /// The test seam for one `[typography]` edit.
    #[cfg(test)]
    pub(crate) fn set_draft_typography(
        &mut self,
        field: &str,
        raw: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.apply_field(&format!("typography:{field}"), raw, cx)
    }

    /// The test seam for one `[meta]` edit (the UI goes through
    /// [`apply_field`](Self::apply_field)'s `meta:<key>` ids).
    #[cfg(test)]
    pub(crate) fn set_draft_meta(
        &mut self,
        field: &str,
        raw: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.apply_field(&format!("meta:{field}"), raw, cx)
    }

    /// The test seam for the theme name edit.
    #[cfg(test)]
    pub(crate) fn set_draft_name(
        &mut self,
        raw: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.apply_field("name", raw, cx)
    }

    /// The syntax section's add row: validates the pair, writes the
    /// override into the draft, clears both inputs, and live-previews.
    pub(crate) fn commit_syntax_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (key, value) = {
            let Some(state) = self.theme_customizer.as_ref() else {
                return;
            };
            (
                state.syntax_key_input.read(cx).value().to_string(),
                state.syntax_value_input.read(cx).value().to_string(),
            )
        };
        let key = key.trim().to_string();
        if key.is_empty() {
            self.set_customizer_message("the syntax key must not be empty".to_string(), cx);
            return;
        }
        let normalized = match normalize_color(&value) {
            Ok(Some(value)) => value,
            Ok(None) => {
                self.set_customizer_message("the syntax color must not be empty".to_string(), cx);
                return;
            }
            Err(message) => {
                self.set_customizer_message(message, cx);
                return;
            }
        };
        {
            let Some(state) = self.theme_customizer.as_mut() else {
                return;
            };
            apply_color_override(
                &mut state.draft,
                state.edit_variant,
                ColorBlock::Syntax,
                &key,
                Some(normalized),
            );
            state.dirty = true;
            state.message = None;
        }
        let key_input = self
            .theme_customizer
            .as_ref()
            .map(|state| state.syntax_key_input.clone());
        let value_input = self
            .theme_customizer
            .as_ref()
            .map(|state| state.syntax_value_input.clone());
        if let Some(input) = key_input {
            input.update(cx, |state, state_cx| {
                state.set_value(String::new(), window, state_cx)
            });
        }
        if let Some(input) = value_input {
            input.update(cx, |state, state_cx| {
                state.set_value(String::new(), window, state_cx)
            });
        }
        self.apply_customizer_preview(cx);
        // The added key needs its own input row (spawn skips existing
        // ids and subscribes the new one).
        self.spawn_field_inputs(window, cx);
        cx.notify();
    }

    /// Design §2 Save: validate → schema upgrade → serialize → atomic
    /// write → record the hash → `original = draft`, `dirty = false` →
    /// commit the active theme (repaint + `theme-state.toml`). Validation
    /// errors block the write and surface inline; contrast/font warnings
    /// never do (REQ-010).
    pub(crate) fn save_customizer(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        if let Some(message) = self.pending_customizer_input_error(cx) {
            self.set_customizer_message(message.clone(), cx);
            return Err(message);
        }
        let (id, dir, text) = {
            let Some(state) = self.theme_customizer.as_mut() else {
                return Err("the customizer is closed".to_string());
            };
            if state.draft.name.trim().is_empty() {
                let message = "name must not be empty".to_string();
                state.message = Some(message.clone());
                cx.notify();
                return Err(message);
            }
            // The v2 upgrade runs **before** validation: a `schema = 1`
            // file that gains its first `[typography]`/`[meta]` edit is
            // a valid v2 theme, and `theme::validate` would otherwise
            // reject the v2 fields on the stale `schema = 1`.
            upgrade_schema_to_v2(&mut state.draft);
            let errors = theme::validate(&state.draft);
            if !errors.is_empty() {
                state.message = Some(errors.join("; "));
                cx.notify();
                return Err(errors.join("; "));
            }
            let text = toml::to_string(&state.draft).map_err(|err| format!("serialize: {err}"))?;
            let dir = state
                .file_path
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| PathBuf::from("."));
            (state.theme_id.clone(), dir, text)
        };
        if let Err(err) = theme_manage::write_theme_atomic(&dir, &id, &text) {
            let message = err.to_string();
            self.set_customizer_message(message.clone(), cx);
            return Err(message);
        }
        {
            let Some(state) = self.theme_customizer.as_mut() else {
                return Ok(());
            };
            state.last_saved_hash = Some(sha256_hex(text.as_bytes()));
            state.original = state.draft.clone();
            state.dirty = false;
            state.external_conflict = None;
            state.pending_return_to_settings = false;
            state.saved_in_session = true;
            state.message = Some(format!("Saved {id}"));
        }
        // The commit: the slot holds the saved draft, the #91
        // `refresh_theme` contract repaints every window and persists
        // `theme-state.toml` (the acceptance criterion "persists across
        // restarts").
        if let Some(draft) = self
            .theme_customizer
            .as_ref()
            .map(|state| state.draft.clone())
        {
            crate::theme::set_active_user_theme(Some(draft));
        }
        self.refresh_theme(cx);
        // The Settings panel's theme list follows a renamed theme.
        if self.settings_open {
            if let Some(dir) = theme_manage::themes_dir() {
                let out = theme_manage::rescan(&dir);
                self.settings_themes = out.themes;
                self.settings_invalid = out.invalid;
            }
        }
        cx.notify();
        Ok(())
    }

    // ----- Issue #150: hot-reload & conflict handlers (design §3) -------

    /// Issue #150 (design §3): capture an external change on the
    /// edited file while the customizer holds it and is dirty — the
    /// disk version lands in [`ExternalChange`]; the conflict banner
    /// renders from it and the draft stays untouched until the user
    /// chooses (REQ-006: never silently overwrite either side).
    pub(crate) fn watch_raise_conflict(&mut self, path: &Path, cx: &mut Context<Self>) {
        let Some(state) = self.theme_customizer.as_mut() else {
            return;
        };
        let disk = fs::read_to_string(path)
            .map_err(|err| vec![format!("cannot read {}: {err}", path.display())])
            .and_then(|text| Theme::from_toml(&text));
        state.external_conflict = Some(ExternalChange {
            path: path.to_path_buf(),
            disk,
        });
        cx.notify();
    }

    /// Design §3: load the disk version into the open customizer —
    /// `original = draft = disk`, the dirty flag and the conflict
    /// banner clear, the inputs resync, and the live preview repaints.
    /// `Err` = the disk version did not load; the draft, the message
    /// line, and (when up) the banner stay untouched.
    fn reload_customizer_from_disk(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let (path, id) = match self.theme_customizer.as_ref() {
            Some(state) => (state.file_path.clone(), state.theme_id.clone()),
            None => return Ok(()),
        };
        let bytes = fs::read(&path).map_err(|err| format!("cannot read {id}: {err}"))?;
        let text = String::from_utf8(bytes.clone())
            .map_err(|_| format!("{id} on disk is not valid UTF-8"))?;
        let theme = Theme::from_toml(&text)
            .map_err(|errors| format!("{id} on disk is invalid: {}", errors.join("; ")))?;
        let hash = sha256_hex(&bytes);
        {
            let state = self
                .theme_customizer
                .as_mut()
                .expect("the customizer is open");
            state.original = theme.clone();
            state.draft = theme.clone();
            state.dirty = false;
            state.external_conflict = None;
            // The disk bytes become the self-write baseline: a later
            // event carrying the same content is the app's own state,
            // never a second external edit (design §3).
            state.last_saved_hash = Some(hash);
            state.message = Some(format!("Reloaded {id} from disk"));
        }
        self.apply_customizer_preview(cx);
        self.resync_inputs(window, cx);
        cx.notify();
        Ok(())
    }

    /// REQ-006 **Reload from Disk** — and the design §3 clean-path
    /// reload the watcher drives when the customizer holds the changed
    /// file with no unsaved edits. The disk version replaces the draft;
    /// a disk version that still does not load keeps the banner (when
    /// up) and explains inline.
    pub(crate) fn reload_from_disk(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(message) = self.reload_customizer_from_disk(window, cx) {
            self.set_customizer_message(message, cx);
        }
    }

    /// REQ-006 **Keep My Edits**: dismiss the banner; the draft stays
    /// dirty and untouched — a later Save writes it over the disk
    /// version.
    pub(crate) fn keep_my_edits(&mut self, cx: &mut Context<Self>) {
        if let Some(state) = self.theme_customizer.as_mut() {
            state.external_conflict = None;
        }
        cx.notify();
    }

    /// REQ-004 — `Open Themes Folder`: create the directory when absent
    /// and reveal it with the OS default handler.
    pub(crate) fn open_themes_folder(&mut self, cx: &mut Context<Self>) {
        let Some(dir) = theme_manage::themes_dir() else {
            self.show_toast("theme directory unavailable", cx);
            return;
        };
        if let Err(err) = fs::create_dir_all(&dir) {
            self.show_toast(format!("cannot create the themes dir: {err}"), cx);
            return;
        }
        open_path_with_default_app(&dir);
    }

    /// REQ-004 — `Open in External Editor`: open the committed theme's
    /// file with the OS default handler. The built-in has no file, so
    /// the established built-in-edit path runs first (`Duplicate &
    /// Edit`'s duplicate) and the fresh copy opens.
    pub(crate) fn open_theme_file_externally(&mut self, cx: &mut Context<Self>) {
        let Some(dir) = theme_manage::themes_dir() else {
            self.show_toast("theme directory unavailable", cx);
            return;
        };
        let variant = editor_theme::active_variant(cx);
        let id = crate::theme::active_theme_id(variant);
        let mut path = theme_manage::theme_file_path(&dir, &id);
        if !path.is_file() {
            match theme_manage::duplicate_builtin(&dir, variant) {
                Ok(theme) => path = theme_manage::theme_file_path(&dir, &theme.id),
                Err(err) => {
                    self.show_toast(err.to_string(), cx);
                    return;
                }
            }
        }
        open_path_with_default_app(&path);
    }
}

/// Parses a numeric field's raw text: empty clears, otherwise `f32`
/// (range violations are `validate`'s job at Save time, not here — the
/// live preview must keep working while the value is fixed).
fn normalize_number(raw: &str) -> Result<Option<String>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    match trimmed.parse::<f32>() {
        Ok(_) => Ok(Some(trimmed.to_string())),
        Err(_) => Err(format!("invalid number {trimmed:?}")),
    }
}

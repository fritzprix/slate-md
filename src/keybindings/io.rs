//! Portable `keybindings.toml` loader/saver (REQ-002, ADR-02), split
//! out of `src/keybindings.rs`.

#![allow(dead_code)]

use super::{Binding, CATALOG, FILE_NAME, LoadResult, PresetId, Warning, basic_keystroke_syntax};
use std::fs;
use std::path::Path;
use toml_edit::DocumentMut;

/// Load `<dir>/keybindings.toml` with the conservative built-in
/// keystroke-syntax stub ([`basic_keystroke_syntax`]).
///
/// M2 (C2) calls [`load_with_validator`] with `gpui::Keystroke::parse`
/// for exact parity with the runtime; the stub keeps this module
/// GPUI-free until then (DESIGN C1).
pub fn load(dir: &Path) -> LoadResult {
    load_with_validator(dir, basic_keystroke_syntax)
}

/// Load `<dir>/keybindings.toml` (REQ-002), validating every `keys`
/// value with `is_valid_keystroke` (C2 injects `gpui::Keystroke::parse`;
/// M1 tests and the stub use a lightweight syntax check).
///
/// Best-effort, never fatal (REQ-007, F4):
/// - missing file → silent defaults;
/// - read or parse failure → [`Warning::FileUnreadable`] + defaults;
/// - unknown top-level fields → [`Warning::FieldIgnored`], the rest
///   still loads (ADR-02);
/// - unknown `preset` value → [`Warning::UnknownPreset`], Default is
///   used, the bindings still load;
/// - per-entry problems (invalid keys, unknown action, unknown entry
///   fields) skip just that entry or that field.
pub fn load_with_validator(dir: &Path, is_valid_keystroke: impl Fn(&str) -> bool) -> LoadResult {
    let path = dir.join(FILE_NAME);
    let raw = match fs::read_to_string(&path) {
        Ok(raw) => raw,
        // First run: no file yet, nothing to warn about (REQ-002).
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return LoadResult::default(),
        Err(_) => return unreadable(),
    };
    let document: DocumentMut = match raw.parse() {
        Ok(document) => document,
        Err(_) => return unreadable(),
    };

    let mut result = LoadResult::default();
    // Walk the root table in document order (toml_edit preserves it via
    // indexmap) so the warnings come out in file order (DESIGN: "in
    // file order"). `toml::Value`'s map is key-sorted, so it cannot
    // carry the file order — hence toml_edit here and in the saver.
    for (field, item) in document.iter() {
        match field {
            "preset" => match item.as_value().and_then(toml_edit::Value::as_str) {
                Some(spelling) => match PresetId::parse(spelling) {
                    Some(preset) => result.preset = preset,
                    None => result.warnings.push(Warning::UnknownPreset {
                        value: spelling.to_string(),
                    }),
                },
                // A non-string `preset` cannot name a preset; report the
                // rendered value and fall back to Default.
                None => result.warnings.push(Warning::UnknownPreset {
                    value: item
                        .as_value()
                        .map(toml_edit::Value::to_string)
                        .unwrap_or_default(),
                }),
            },
            "binding" => load_binding_field(item, &is_valid_keystroke, &mut result),
            _ => result.warnings.push(Warning::FieldIgnored {
                field: field.to_string(),
            }),
        }
    }
    result
}

fn unreadable() -> LoadResult {
    LoadResult {
        warnings: vec![Warning::FileUnreadable],
        ..LoadResult::default()
    }
}

/// Process the `binding` field: the canonical `[[binding]]` form (array
/// of tables) and the inline `binding = [ { ... } ]` form; anything
/// else is reported and ignored, and the rest of the file still loads
/// (ADR-02).
fn load_binding_field(
    item: &toml_edit::Item,
    is_valid_keystroke: &impl Fn(&str) -> bool,
    result: &mut LoadResult,
) {
    if let Some(tables) = item.as_array_of_tables() {
        for table in tables.iter() {
            let fields = table
                .iter()
                .map(|(field, entry)| {
                    (
                        field.to_string(),
                        entry
                            .as_value()
                            .and_then(toml_edit::Value::as_str)
                            .map(str::to_string),
                    )
                })
                .collect();
            load_binding_entry(fields, is_valid_keystroke, result);
        }
        return;
    }
    if let Some(array) = item.as_array() {
        for value in array.iter() {
            match value.as_inline_table() {
                Some(inline) => {
                    let fields = inline
                        .iter()
                        .map(|(field, entry)| {
                            (field.to_string(), entry.as_str().map(str::to_string))
                        })
                        .collect();
                    load_binding_entry(fields, is_valid_keystroke, result);
                }
                None => result.warnings.push(Warning::FieldIgnored {
                    field: "binding".to_string(),
                }),
            }
        }
        return;
    }
    // `binding = "x"` and friends: the whole field is unusable; report
    // it and keep whatever else loaded.
    result.warnings.push(Warning::FieldIgnored {
        field: "binding".to_string(),
    });
}

/// Validate and convert one `[[binding]]` entry (DESIGN data contract):
/// unknown entry fields are ignored with a warning (ADR-02), invalid
/// keys or an unknown action skip just this entry, and the rest of the
/// file still loads (D6). `fields` are the entry's `(field, string
/// value)` pairs in document order; a non-string value reads as absent.
fn load_binding_entry(
    fields: Vec<(String, Option<String>)>,
    is_valid_keystroke: &impl Fn(&str) -> bool,
    result: &mut LoadResult,
) {
    let mut keys: Option<String> = None;
    let mut action: Option<String> = None;
    for (field, value) in &fields {
        match field.as_str() {
            "keys" => keys = value.clone(),
            "action" => action = value.clone(),
            // DESIGN's `keybindings.toml` contract: `context` is
            // optional and `"editor"` in v1 (every binding targets
            // `Context::Editor`). Accept it silently; only an
            // unsupported value degrades to a warning (ADR-02), and
            // the entry still loads.
            "context"
                if value
                    .as_deref()
                    .is_some_and(|v| v.eq_ignore_ascii_case("editor")) => {}
            "context" => result.warnings.push(Warning::FieldIgnored {
                field: "binding.context".to_string(),
            }),
            _ => result.warnings.push(Warning::FieldIgnored {
                field: format!("binding.{field}"),
            }),
        }
    }
    let keys = keys.unwrap_or_default();
    let action = action.unwrap_or_default();
    if !is_valid_keystroke(&keys) {
        result.warnings.push(Warning::UnparseableKeys { keys });
        return;
    }
    if !CATALOG.contains(&action.as_str()) {
        result
            .warnings
            .push(Warning::UnknownAction { keys, action });
        return;
    }
    result.user_bindings.push(Binding::new(&keys, action));
}

/// The commented starter template [`ensure_template_file`] writes when
/// no `keybindings.toml` exists (the settings "Open file" action,
/// REQ-005).
pub const TEMPLATE: &str = r#"# slate-md keybindings — portable user configuration (issue #191).
#
# One file migrates the whole setup across machines and OSes: copy it
# to the config directory as keybindings.toml. No absolute paths, no
# per-OS sections (D8).
#
# preset selects the built-in scheme: "default" | "eclipse" | "emacs"
# | "vim". The vim preset's modal layer arrives with M3.
preset = "default"

# User overrides. Precedence: this file > preset > built-in; on a
# duplicate (same keys + context) the first occurrence wins and a
# warning is recorded. `keys` uses gpui keystroke syntax ("ctrl-k",
# "cmd-left"); `action` is a catalog ID ("DeleteToEndOfLine",
# "SelectLeft", ... — see CATALOG in src/keybindings.rs).
#
# [[binding]]
# keys = "ctrl-k"
# action = "DeleteToEndOfLine"
"#;

/// Create `<dir>/keybindings.toml` from [`TEMPLATE`] when missing; an
/// existing file is never touched (REQ-005 "Open file" first-run).
pub fn ensure_template_file(dir: &Path) -> Result<(), String> {
    let path = dir.join(FILE_NAME);
    if path.exists() {
        return Ok(());
    }
    fs::create_dir_all(dir).map_err(|err| format!("could not create {}: {err}", dir.display()))?;
    fs::write(&path, TEMPLATE).map_err(|err| format!("could not write {}: {err}", path.display()))
}

/// Patch only the `preset` field of `<dir>/keybindings.toml` via
/// `toml_edit`, preserving user comments, formatting, and manual
/// `[[binding]]` entries (REQ-005). A missing file gets the commented
/// template first ([`ensure_template_file`]), so a first-run switch
/// still leaves a documented file behind.
///
/// Best-effort (F4): an `Err` never panics and never blocks the
/// in-session preset switch — the M2 layer applies the switch regardless
/// and surfaces the error. A corrupt file is reported, not overwritten
/// (its contents stay recoverable by hand).
pub fn save_preset(dir: &Path, preset: PresetId) -> Result<(), String> {
    let path = dir.join(FILE_NAME);
    let mut document = match fs::read_to_string(&path) {
        Ok(raw) => parse_document(&raw)?,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            ensure_template_file(dir)?;
            let raw = fs::read_to_string(&path)
                .map_err(|err| format!("could not read {}: {err}", path.display()))?;
            parse_document(&raw)?
        }
        Err(err) => {
            return Err(format!("could not read {}: {err}", path.display()));
        }
    };
    document["preset"] = toml_edit::Item::Value(toml_edit::Value::from(preset.as_str()));
    fs::create_dir_all(dir).map_err(|err| format!("could not create {}: {err}", dir.display()))?;
    fs::write(&path, document.to_string())
        .map_err(|err| format!("could not write {}: {err}", path.display()))
}

/// Issue #201 (M3, DESIGN Decision 3): the explicit-save write — patch
/// the `preset` field **and** replace the user `[[binding]]` entries
/// with `user` (in draft order) via `toml_edit`, preserving the
/// document's comments, key order, and formatting exactly like
/// [`save_preset`]. An existing `binding` key keeps its document
/// position (the replacement value swaps in place); when the file has
/// no `binding` key the entries are appended after the other fields.
/// An empty `user` removes the `binding` key entirely — the committed
/// per-action Restore (the file then carries no stale override).
///
/// A missing file gets the commented template first
/// ([`ensure_template_file`]); a corrupt file is reported and never
/// overwritten (its contents stay recoverable by hand).
pub fn save_bindings(dir: &Path, preset: PresetId, user: &[Binding]) -> Result<(), String> {
    let path = dir.join(FILE_NAME);
    let mut document = match fs::read_to_string(&path) {
        Ok(raw) => parse_document(&raw)?,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            ensure_template_file(dir)?;
            let raw = fs::read_to_string(&path)
                .map_err(|err| format!("could not read {}: {err}", path.display()))?;
            parse_document(&raw)?
        }
        Err(err) => {
            return Err(format!("could not read {}: {err}", path.display()));
        }
    };
    document["preset"] = toml_edit::Item::Value(toml_edit::Value::from(preset.as_str()));
    if user.is_empty() {
        // A committed Restore: drop the `binding` key completely so
        // the saved file carries no stale override entries.
        document.remove("binding");
    } else {
        let mut entries = toml_edit::ArrayOfTables::new();
        for binding in user {
            let keys: &str = &binding.keys;
            let action: &str = &binding.action;
            let mut entry = toml_edit::Table::new();
            entry["keys"] = toml_edit::Item::Value(toml_edit::Value::from(keys));
            entry["action"] = toml_edit::Item::Value(toml_edit::Value::from(action));
            entries.push(entry);
        }
        // IndexTable insert-or-modify: an existing `binding` key keeps
        // its position and the replacement value swaps in place. Carry
        // the old section's leading decor (the comments and blank lines
        // above `[[binding]]`) onto the first replacement entry so the
        // user's comments survive the explicit save.
        if let Some(old_first) = document
            .get("binding")
            .and_then(|item| item.as_array_of_tables())
            .and_then(|array| array.iter().next())
        {
            if let Some(new_first) = entries.iter_mut().next() {
                if let Some(prefix) = old_first.decor().prefix() {
                    new_first.decor_mut().set_prefix(prefix.clone());
                }
            }
        }
        document["binding"] = toml_edit::Item::ArrayOfTables(entries);
    }
    fs::create_dir_all(dir).map_err(|err| format!("could not create {}: {err}", dir.display()))?;
    fs::write(&path, document.to_string())
        .map_err(|err| format!("could not write {}: {err}", path.display()))
}

fn parse_document(raw: &str) -> Result<DocumentMut, String> {
    raw.parse::<DocumentMut>()
        .map_err(|err| format!("{FILE_NAME} could not be parsed: {err}"))
}

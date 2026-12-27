//! Theme management core: copy-import, duplicate-builtin, export, delete,
//! and rescan of the user theme directory (issue #83, design doc §7,
//! decisions #11/#17).
//!
//! User themes are single-file TOML — `<id>.slate-theme.toml`, no font
//! assets (decision #11) — stored under [`themes_dir`], a sibling of
//! `theme-state.toml` in the config dir (issue #63 helper, `src/recent.rs`).
//! This module implements the §7 management flows that do not need a UI
//! yet:
//!
//! - **Copy import** ([`import`]): read a theme file from anywhere, parse
//!   and validate it, copy it into the themes dir. ID collisions get a
//!   numeric suffix (§7: `nord` → `nord-2`). Import is always a *copy* —
//!   §7 resolves "reference vs import" as copy, so no references or
//!   symlinks are ever produced.
//! - **Duplicate built-in** ([`duplicate_builtin`]): write the code-side
//!   built-in out as an editable user copy (§7: "duplicate built-in →
//!   editable copy"); the built-in itself stays in code (ThemeRegistry is
//!   reserved for phase 2, decision #17).
//! - **Duplicate / export built-in presets** ([`duplicate_preset`],
//!   [`export_preset`], issue #156, REQ-007): the four curated presets
//!   live in the compiled-in registry ([`crate::theme_presets`]), not in
//!   the themes dir. Duplicating one writes its manifest out as an
//!   editable user copy under the stripped base id (`preset-nord` →
//!   `nord`, then `nord-2`, … — the [`duplicate_builtin`] collision
//!   rule); exporting writes the registry manifest verbatim. The
//!   `preset-*` namespace is reserved (REQ-005): [`import`] suffixes a
//!   user file that reuses a registry id, and [`delete`] can never
//!   remove a preset — there is no file behind a registry id.
//! - **Export any theme** ([`export`]): copy a theme file from the dir to
//!   an arbitrary destination (§7 amends v0.5 decision #10 "active only";
//!   pristine built-ins go through duplicate → export).
//! - **Delete user theme** ([`delete`]): remove `<id>.slate-theme.toml`.
//!   Built-ins live in code and are never files here, so delete can only
//!   remove user copies. Deregistering a deleted id from the active theme
//!   state belongs to the UI/state unit (a later #83 unit).
//! - **Rescan / reload** ([`rescan`]): list + parse + validate the dir;
//!   one bad file is reported per-file and never aborts the scan.
//!
//! Offline-first by construction: filesystem only, no network. Pure logic —
//! no GPUI dependency; every function takes an explicit themes dir, so it
//! is unit-testable.
//!
//! Issue #91 wired this module into the binary: the theme picker
//! (`src/app/theme_menu.rs`) calls [`rescan`], [`import`],
//! [`duplicate_builtin`], [`export`], and [`delete`] through `SlateApp`
//! handlers, and startup ([`restore_selected_theme`] from `main.rs` and
//! the headless `seed`) resolves the persisted theme id here — so every
//! public item has a production call site and the former
//! `#![allow(dead_code)]` is gone.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use crate::theme::{Theme, VariantKind, builtin_for};

/// File-name suffix of a theme file: `<id>.slate-theme.toml` (design §3.1).
pub const THEME_FILE_SUFFIX: &str = ".slate-theme.toml";

/// The user themes directory: `<config_dir>/themes` — a sibling of
/// `theme-state.toml` under the config dir (issue #63 helper). `None` when
/// the platform config dir cannot be resolved (same best-effort rule as
/// the theme state).
pub fn themes_dir() -> Option<PathBuf> {
    crate::recent::config_dir().map(|dir| dir.join("themes"))
}

/// Why a management operation failed.
#[derive(Debug)]
pub enum ManageError {
    /// The filesystem refused the operation (source unreadable, write failed, …).
    Io(std::io::Error),
    /// A theme file failed to parse or validate (field-path errors, issue
    /// #79), or an id cannot be used as a file name.
    Invalid(Vec<String>),
    /// No theme file exists for this id in the themes dir.
    Missing(String),
}

impl std::fmt::Display for ManageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ManageError::Io(err) => write!(f, "theme filesystem error: {err}"),
            ManageError::Invalid(errors) => write!(f, "invalid theme: {}", errors.join("; ")),
            ManageError::Missing(id) => write!(f, "no theme file for id {id:?}"),
        }
    }
}

impl std::error::Error for ManageError {}

/// Path of the theme file for `id` inside `dir`: `<dir>/<id>.slate-theme.toml`.
pub fn theme_file_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}{THEME_FILE_SUFFIX}"))
}

/// Whether `id` is safe as a single path component. Theme ids come from
/// files of unknown origin, so the management layer must never let one
/// escape the themes dir (`/`, `\`, `.`, `..` are rejected).
fn is_safe_id(id: &str) -> bool {
    !id.is_empty() && id != "." && id != ".." && !id.contains('/') && !id.contains('\\')
}

fn unsafe_id_error(id: &str) -> ManageError {
    ManageError::Invalid(vec![format!("id: {id:?} cannot be used as a file name")])
}

/// The next free id in `dir`: `base` when free, else `base-2`, `base-3`, …
/// (design §7: copy-import suffix `nord` → `nord-2`). Issue #156
/// (REQ-005): built-in preset ids
/// ([`crate::theme_presets::is_builtin_preset_id`]) are reserved too — a
/// user file that reuses one would be unreachable at restore time (the
/// registry resolves `preset-*` ids before the dir is scanned), so a
/// registry id counts as taken here and gets a numeric suffix.
pub fn unique_id(dir: &Path, base: &str) -> String {
    if !theme_file_path(dir, base).exists() && !crate::theme_presets::is_builtin_preset_id(base) {
        return base.to_string();
    }
    let mut n = 2;
    loop {
        let candidate = format!("{base}-{n}");
        if !theme_file_path(dir, &candidate).exists() {
            return candidate;
        }
        n += 1;
    }
}

/// A theme file that failed to parse or validate during [`rescan`].
#[derive(Debug)]
pub struct InvalidFile {
    /// Path of the offending file.
    pub path: PathBuf,
    /// Field-path errors (issue #79) or the read failure.
    pub errors: Vec<String>,
}

/// Result of a directory rescan: valid themes + per-file error reports.
#[derive(Debug, Default)]
pub struct Rescan {
    /// Parsed and validated themes, sorted by file name.
    pub themes: Vec<Theme>,
    /// Files that could not be loaded, each with its errors.
    pub invalid: Vec<InvalidFile>,
}

/// Re-read the themes dir: parse + validate every `*.slate-theme.toml`
/// (design §7 "reload / rescan"). A missing dir yields an empty result (no
/// user themes yet); one bad file never aborts the scan.
pub fn rescan(dir: &Path) -> Rescan {
    let mut out = Rescan::default();
    let Ok(entries) = fs::read_dir(dir) else {
        // Missing (or unreadable) dir = no user themes yet.
        return out;
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.ends_with(THEME_FILE_SUFFIX))
        })
        .collect();
    // Deterministic order regardless of filesystem enumeration order.
    files.sort();
    for path in files {
        match load_theme_file(&path) {
            Ok(theme) => out.themes.push(theme),
            Err(errors) => out.invalid.push(InvalidFile { path, errors }),
        }
    }
    out
}

/// Parse + validate one theme file; errors carry field paths (issue #79).
fn load_theme_file(path: &Path) -> Result<Theme, Vec<String>> {
    let text =
        fs::read_to_string(path).map_err(|err| vec![format!("cannot read {path:?}: {err}")])?;
    Theme::from_toml(&text)
}

/// Outcome of a copy import ([`import`]).
#[derive(Debug)]
pub struct Imported {
    /// The theme as written — `id` already carries any collision suffix.
    pub theme: Theme,
    /// `true` when the id had to be suffixed (`nord` → `nord-2`).
    pub renamed: bool,
}

/// Copy-import a theme file from `source` into the themes dir (design §7:
/// import is always a **copy** — no references, no symlinks; the source is
/// left untouched). The source is parsed and validated first; an invalid
/// file is rejected with its field-path errors and nothing is written.
/// Without a collision the source bytes are preserved verbatim (comments
/// included); on an id collision a numeric suffix is assigned
/// (`nord` → `nord-2`) and the copy is re-serialized with the new `id`
/// (the original file keeps the old id).
pub fn import(dir: &Path, source: &Path) -> Result<Imported, ManageError> {
    let text = fs::read_to_string(source).map_err(ManageError::Io)?;
    let mut theme = Theme::from_toml(&text).map_err(ManageError::Invalid)?;
    if !is_safe_id(&theme.id) {
        return Err(unsafe_id_error(&theme.id));
    }
    let final_id = unique_id(dir, &theme.id);
    let renamed = final_id != theme.id;
    let bytes = if renamed {
        theme.id = final_id;
        toml::to_string(&theme)
            .map_err(|err| ManageError::Invalid(vec![format!("serialize: {err}")]))?
    } else {
        text
    };
    write_theme_file(dir, &theme.id, &bytes)?;
    Ok(Imported { theme, renamed })
}

/// Write the built-in theme for `kind` into the themes dir as an editable
/// user copy (design §7: "duplicate built-in → editable copy"). The
/// built-in itself stays in code; the copy follows the same collision rule
/// as [`import`] (the first duplicate keeps `builtin-light`, the next one
/// becomes `builtin-light-2`, …). Built-in ids are code constants, so no
/// file-name safety check is needed here.
pub fn duplicate_builtin(dir: &Path, kind: VariantKind) -> Result<Theme, ManageError> {
    let mut theme = builtin_for(kind);
    theme.id = unique_id(dir, &theme.id);
    let bytes = toml::to_string(&theme)
        .map_err(|err| ManageError::Invalid(vec![format!("serialize: {err}")]))?;
    write_theme_file(dir, &theme.id, &bytes)?;
    Ok(theme)
}

/// Write a built-in preset out of the registry ([`crate::theme_presets`])
/// into the themes dir as an editable user copy (issue #156, REQ-007).
/// The `preset-` prefix is stripped for the copy's id
/// (`preset-nord` → `nord`), then the usual collision rule applies
/// (`nord` → `nord-2`, … — the [`duplicate_builtin`] pattern). The
/// registry manifest keeps its comments; only its `id = ` line changes,
/// and the rewritten manifest is re-validated before it is written. The
/// preset itself stays in code and is never modified here.
#[allow(dead_code)] // issue #158 wires the theme-manager UI to this.
pub fn duplicate_preset(dir: &Path, preset_id: &str) -> Result<Theme, ManageError> {
    let manifest = crate::theme_presets::builtin_preset_toml(preset_id)
        .ok_or_else(|| ManageError::Missing(preset_id.to_string()))?;
    let base = crate::theme_presets::preset_base_id(preset_id);
    let final_id = unique_id(dir, base);
    let bytes = manifest.replacen(
        &format!("id = \"{preset_id}\""),
        &format!("id = \"{final_id}\""),
        1,
    );
    let theme = Theme::from_toml(&bytes).map_err(ManageError::Invalid)?;
    if theme.id != final_id {
        return Err(ManageError::Invalid(vec![format!(
            "id: registry asset {preset_id:?} has no matching `id = ` line to rename to {final_id:?}"
        )]));
    }
    write_theme_file(dir, &final_id, &bytes)?;
    Ok(theme)
}

/// Copy a built-in preset's registry manifest verbatim to `dest`
/// (issue #156, REQ-007). No themes-dir write and no id rewrite: the
/// exported file is exactly what the registry holds (`preset-*` id and
/// all), so re-importing it exercises the reserved-namespace suffix rule
/// ([`unique_id`]) instead of silently claiming a registry id. An
/// existing `dest` is overwritten (same semantics as [`export`]).
#[allow(dead_code)] // issue #158 wires the theme-manager UI to this.
pub fn export_preset(preset_id: &str, dest: &Path) -> Result<(), ManageError> {
    let manifest = crate::theme_presets::builtin_preset_toml(preset_id)
        .ok_or_else(|| ManageError::Missing(preset_id.to_string()))?;
    fs::write(dest, manifest).map_err(ManageError::Io)
}

/// Copy a theme file from the themes dir to `dest` (design §7: "export any
/// theme" — amends v0.5 decision #10 "active only"). Both user themes and
/// duplicated built-ins live as files here; a pristine built-in goes
/// through [`duplicate_builtin`] → [`export`]. An existing `dest` is
/// overwritten (same semantics as `cp`).
pub fn export(dir: &Path, id: &str, dest: &Path) -> Result<(), ManageError> {
    if !is_safe_id(id) {
        return Err(unsafe_id_error(id));
    }
    let src = theme_file_path(dir, id);
    if !src.is_file() {
        return Err(ManageError::Missing(id.to_string()));
    }
    fs::copy(&src, dest).map_err(ManageError::Io)?;
    Ok(())
}

/// Delete a user theme (design §7: "delete user themes"): remove
/// `<dir>/<id>.slate-theme.toml`. Built-ins live in code and are never
/// files here, so delete can only remove user copies — including a copy
/// that reused a built-in id. Deregistering a deleted id from the active
/// theme state belongs to the UI/state unit (a later #83 unit).
pub fn delete(dir: &Path, id: &str) -> Result<(), ManageError> {
    if !is_safe_id(id) {
        return Err(unsafe_id_error(id));
    }
    let path = theme_file_path(dir, id);
    if !path.is_file() {
        return Err(ManageError::Missing(id.to_string()));
    }
    fs::remove_file(&path).map_err(ManageError::Io)?;
    Ok(())
}

/// Issue #91 (startup restore): resolve a persisted `theme_id` to the
/// theme it names. `None` covers every case where the caller keeps the
/// built-in: a built-in id (`builtin-light` / `builtin-dark` — including
/// a first duplicate that reused such an id, per the issue's rule order),
/// a missing file, or an invalid file. Issue #156 (DESIGN §3) fixes the
/// resolution order: built-in ids → `None`; a built-in **preset** id →
/// the compiled-in registry ([`crate::theme_presets`]), never the themes
/// dir, so a user file can never shadow a preset; anything else →
/// [`rescan`]. Resolution of dir ids goes through [`rescan`], so an
/// untrusted id never constructs a path and can never escape the themes
/// dir.
pub fn restore_selected_theme_in(dir: &Path, id: &str) -> Option<Theme> {
    if id == builtin_for(VariantKind::Light).id || id == builtin_for(VariantKind::Dark).id {
        return None;
    }
    if let Some(preset) = crate::theme_presets::builtin_preset_by_id(id) {
        return Some(preset);
    }
    rescan(dir).themes.into_iter().find(|theme| theme.id == id)
}

/// Issue #91: [`restore_selected_theme_in`] against [`themes_dir`];
/// `None` when the dir cannot be resolved (the caller keeps the
/// built-in). Startup (`main.rs` + the headless `seed`) calls this after
/// restoring the variant and never rewrites the state file here.
pub fn restore_selected_theme(id: &str) -> Option<Theme> {
    restore_selected_theme_in(&themes_dir()?, id)
}

/// Create `dir` when needed and write one theme file through
/// [`write_theme_atomic`] (callers surface the error).
fn write_theme_file(dir: &Path, id: &str, text: &str) -> Result<(), ManageError> {
    write_theme_atomic(dir, id, text)
}

/// Write one theme file **atomically** (issue #144, item 2): a sibling
/// temp file `<id>.slate-theme.toml.<pid>-<seq>.tmp` receives the
/// content and is renamed onto `<dir>/<id>.slate-theme.toml` — the same
/// shape as `pdf_export::write_atomic` — so a concurrent reader (the
/// #150 watcher) never observes a half-written file. Any write or
/// rename failure removes the temp file and leaves an existing theme
/// file untouched. `id` must be a single safe path component.
pub fn write_theme_atomic(dir: &Path, id: &str, text: &str) -> Result<(), ManageError> {
    if !is_safe_id(id) {
        return Err(unsafe_id_error(id));
    }
    fs::create_dir_all(dir).map_err(ManageError::Io)?;
    let final_path = theme_file_path(dir, id);
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let tmp = dir.join(format!(
        "{id}{THEME_FILE_SUFFIX}.{}-{}.tmp",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    if let Err(err) = fs::write(&tmp, text) {
        let _ = fs::remove_file(&tmp);
        return Err(ManageError::Io(err));
    }
    match fs::rename(&tmp, &final_path) {
        Ok(()) => Ok(()),
        Err(err) => {
            let _ = fs::remove_file(&tmp);
            Err(ManageError::Io(err))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Unique scratch dir under the OS temp (theme_state.rs test pattern).
    fn tmp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir()
            .join("slate-md-theme-manage-tests")
            .join(name);
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Minimal valid theme file in the design §3.1 shape: top-level
    /// `schema`/`id`/`name`, one `[light]` variant with a partial preview
    /// block. A leading comment pins the verbatim-copy behaviour.
    fn theme_toml(id: &str) -> String {
        format!(
            "# {id} fixture theme\nschema = 1\nid = \"{id}\"\nname = \"Theme {id}\"\n\n[light]\n\n[light.preview]\nbg = \"#ffffff\"\nink = \"#1f2937\"\n"
        )
    }

    /// Write a fixture source file in its own scratch dir; returns the dir
    /// and the source path.
    fn write_source(name: &str, id: &str) -> (PathBuf, PathBuf) {
        let dir = tmp_dir(name);
        let source = dir.join(format!("{id}{THEME_FILE_SUFFIX}"));
        fs::write(&source, theme_toml(id)).unwrap();
        (dir, source)
    }

    #[test]
    fn import_copies_verbatim_without_collision() {
        let root = tmp_dir("import-verbatim");
        let dir = root.join("themes");
        let (_, source) = write_source("import-verbatim-src", "nord");
        let original = fs::read_to_string(&source).unwrap();

        let imported = import(&dir, &source).unwrap();
        assert!(!imported.renamed);
        assert_eq!(imported.theme.id, "nord");
        // The copy preserves the source bytes verbatim (comments included).
        assert_eq!(
            fs::read_to_string(theme_file_path(&dir, "nord")).unwrap(),
            original
        );
        // The source is left untouched (import is a copy, never a move).
        assert_eq!(fs::read_to_string(&source).unwrap(), original);
    }

    #[test]
    fn import_suffixes_colliding_ids() {
        let root = tmp_dir("import-collision");
        let dir = root.join("themes");
        for attempt in 0..3 {
            let (_, source) = write_source(&format!("import-collision-src{attempt}"), "nord");
            let imported = import(&dir, &source).unwrap();
            let expected = match attempt {
                0 => "nord".to_string(),
                n => format!("nord-{}", n + 1),
            };
            assert_eq!(imported.theme.id, expected);
            assert_eq!(imported.renamed, attempt > 0);
            let file = theme_file_path(&dir, &expected);
            assert!(file.is_file(), "missing {file:?}");
            // The written file re-parses with the suffixed id.
            let reloaded = Theme::from_toml(&fs::read_to_string(file).unwrap()).unwrap();
            assert_eq!(reloaded.id, expected);
        }
    }

    #[test]
    fn import_rejects_invalid_theme() {
        let root = tmp_dir("import-invalid");
        let dir = root.join("themes");
        let src = tmp_dir("import-invalid-src");
        let source = src.join("broken.slate-theme.toml");
        // Unknown key: caught by scan_unknown_keys (issue #79).
        fs::write(
            &source,
            "schema = 1\nid = \"broken\"\nname = \"B\"\nbogus = 1\n\n[light]\n",
        )
        .unwrap();

        let err = import(&dir, &source).unwrap_err();
        match err {
            ManageError::Invalid(errors) => {
                assert!(errors.iter().any(|e| e.contains("bogus")), "{errors:?}");
            }
            other => panic!("expected Invalid, got {other:?}"),
        }
        // Nothing was written: the themes dir was never created.
        assert!(!dir.exists());
    }

    #[test]
    fn import_rejects_path_separator_id() {
        let root = tmp_dir("import-unsafe-id");
        let dir = root.join("themes");
        let src = tmp_dir("import-unsafe-id-src");
        let source = src.join("evil.slate-theme.toml");
        // The id passes Theme validation (non-empty) but must not escape
        // the themes dir.
        fs::write(
            &source,
            "schema = 1\nid = \"a/b\"\nname = \"Evil\"\n\n[light]\n",
        )
        .unwrap();

        let err = import(&dir, &source).unwrap_err();
        assert!(matches!(err, ManageError::Invalid(_)), "{err:?}");
        assert!(!dir.exists());
    }

    #[test]
    fn duplicate_builtin_writes_editable_copy() {
        let dir = tmp_dir("duplicate-builtin").join("themes");
        let theme = duplicate_builtin(&dir, VariantKind::Light).unwrap();
        assert_eq!(theme.id, "builtin-light");
        let path = theme_file_path(&dir, "builtin-light");
        assert!(path.is_file());
        // The copy round-trips through the parser and validates; the
        // absent dark variant is omitted, not serialized as null.
        let reloaded = Theme::from_toml(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(reloaded.id, "builtin-light");
        assert_eq!(reloaded.name, "Built-in Light");
        assert!(reloaded.light.is_some());
        assert!(reloaded.dark.is_none());
    }

    #[test]
    fn duplicate_builtin_second_gets_suffix() {
        let dir = tmp_dir("duplicate-builtin-2").join("themes");
        let first = duplicate_builtin(&dir, VariantKind::Dark).unwrap();
        let second = duplicate_builtin(&dir, VariantKind::Dark).unwrap();
        assert_eq!(first.id, "builtin-dark");
        assert_eq!(second.id, "builtin-dark-2");
        assert!(theme_file_path(&dir, "builtin-dark").is_file());
        assert!(theme_file_path(&dir, "builtin-dark-2").is_file());
    }

    #[test]
    fn export_copies_theme_file() {
        let root = tmp_dir("export");
        let dir = root.join("themes");
        let (_, source) = write_source("export-src", "nord");
        import(&dir, &source).unwrap();

        let dest = root.join("nord-backup.toml");
        export(&dir, "nord", &dest).unwrap();
        assert_eq!(
            fs::read_to_string(&dest).unwrap(),
            fs::read_to_string(&source).unwrap()
        );

        match export(&dir, "ghost", &dest) {
            Err(ManageError::Missing(id)) => assert_eq!(id, "ghost"),
            other => panic!("expected Missing, got {other:?}"),
        }
    }

    #[test]
    fn export_and_delete_reject_unsafe_ids() {
        let dir = tmp_dir("unsafe-ids").join("themes");
        assert!(matches!(
            export(&dir, "../evil", &PathBuf::from("x")),
            Err(ManageError::Invalid(_))
        ));
        assert!(matches!(delete(&dir, "a/b"), Err(ManageError::Invalid(_))));
        assert!(matches!(
            delete(&dir, "ghost"),
            Err(ManageError::Missing(_))
        ));
    }

    #[test]
    fn delete_removes_user_theme() {
        let root = tmp_dir("delete");
        let dir = root.join("themes");
        let (_, source) = write_source("delete-src", "nord");
        import(&dir, &source).unwrap();

        delete(&dir, "nord").unwrap();
        assert!(!theme_file_path(&dir, "nord").exists());
        assert!(matches!(delete(&dir, "nord"), Err(ManageError::Missing(_))));
        // The original source file is untouched.
        assert!(source.is_file());
    }

    #[test]
    fn rescan_reports_valid_and_invalid() {
        let dir = tmp_dir("rescan").join("themes");
        fs::create_dir_all(&dir).unwrap();
        for id in ["zebra", "nord"] {
            fs::write(theme_file_path(&dir, id), theme_toml(id)).unwrap();
        }
        fs::write(dir.join("broken.slate-theme.toml"), "this is not toml [[[").unwrap();
        // Non-theme files are ignored.
        fs::write(dir.join("notes.txt"), "ignore me").unwrap();
        fs::write(dir.join("plain.toml"), "ignore me too").unwrap();

        let out = rescan(&dir);
        // Valid themes come back sorted by file name.
        let ids: Vec<&str> = out.themes.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, ["nord", "zebra"]);
        assert_eq!(out.invalid.len(), 1);
        assert_eq!(out.invalid[0].path, dir.join("broken.slate-theme.toml"));
        assert!(!out.invalid[0].errors.is_empty());
    }

    #[test]
    fn rescan_missing_dir_is_empty() {
        let dir = tmp_dir("rescan-missing").join("does-not-exist");
        let out = rescan(&dir);
        assert!(out.themes.is_empty());
        assert!(out.invalid.is_empty());
    }

    #[test]
    fn unique_id_walks_suffixes() {
        let dir = tmp_dir("unique-id").join("themes");
        fs::create_dir_all(&dir).unwrap();
        assert_eq!(unique_id(&dir, "nord"), "nord");
        fs::write(theme_file_path(&dir, "nord"), "").unwrap();
        assert_eq!(unique_id(&dir, "nord"), "nord-2");
        fs::write(theme_file_path(&dir, "nord-2"), "").unwrap();
        assert_eq!(unique_id(&dir, "nord"), "nord-3");
    }

    #[test]
    fn themes_dir_lives_under_config_dir() {
        // Shape-only assertion; skipped when the config dir does not
        // resolve (CI without a home dir).
        if let Some(dir) = themes_dir() {
            assert!(dir.ends_with("themes"));
        }
    }

    #[test]
    fn restore_selected_theme_resolves_the_stored_id() {
        // Issue #91 startup rules: a valid file resolves; a built-in id,
        // a missing file, an invalid file, or a missing dir all keep the
        // built-in (`None`).
        let root = tmp_dir("restore");
        let dir = root.join("themes");
        fs::create_dir_all(&dir).unwrap();
        fs::write(theme_file_path(&dir, "nord"), theme_toml("nord")).unwrap();
        assert_eq!(
            restore_selected_theme_in(&dir, "nord").map(|t| t.id),
            Some("nord".to_string())
        );
        assert!(restore_selected_theme_in(&dir, "builtin-light").is_none());
        assert!(restore_selected_theme_in(&dir, "builtin-dark").is_none());
        assert!(restore_selected_theme_in(&dir, "ghost").is_none());
        fs::write(dir.join("broken.slate-theme.toml"), "not toml [[[").unwrap();
        assert!(restore_selected_theme_in(&dir, "broken").is_none());
        assert!(restore_selected_theme_in(&dir.join("nope"), "nord").is_none());
    }

    // ----- issue #156: built-in preset management (REQ-005/006/007) -----

    #[test]
    fn duplicate_preset_writes_editable_copy_with_stripped_id() {
        let root = tmp_dir("dup-preset");
        let dir = root.join("themes");
        let copied = duplicate_preset(&dir, "preset-nord").unwrap();
        assert_eq!(copied.id, "nord");
        assert_eq!(copied.name, "Nord");
        assert_eq!(copied.schema, crate::theme::SCHEMA_V2);
        let file = theme_file_path(&dir, "nord");
        assert!(file.is_file(), "missing {file:?}");
        let text = fs::read_to_string(&file).unwrap();
        // The registry manifest's comments survive; only the id line
        // changed.
        assert!(text.contains("# Built-in theme preset"));
        assert!(text.contains("id = \"nord\""));
        assert!(!text.contains("id = \"preset-nord\""));
        // The registry entry itself is untouched.
        assert!(crate::theme_presets::is_builtin_preset_id("preset-nord"));
        assert_eq!(
            crate::theme_presets::builtin_preset_by_id("preset-nord").map(|t| t.id),
            Some("preset-nord".to_string())
        );
    }

    #[test]
    fn duplicate_preset_second_gets_suffix() {
        let root = tmp_dir("dup-preset-suffix");
        let dir = root.join("themes");
        assert_eq!(duplicate_preset(&dir, "preset-nord").unwrap().id, "nord");
        assert_eq!(duplicate_preset(&dir, "preset-nord").unwrap().id, "nord-2");
        // A different preset is unaffected by the existing nord copies.
        assert_eq!(
            duplicate_preset(&dir, "preset-catppuccin").unwrap().id,
            "catppuccin"
        );
    }

    #[test]
    fn duplicate_preset_unknown_id_is_missing() {
        let root = tmp_dir("dup-preset-unknown");
        let dir = root.join("themes");
        let err = duplicate_preset(&dir, "preset-ghost").unwrap_err();
        assert!(matches!(err, ManageError::Missing(id) if id == "preset-ghost"));
    }

    #[test]
    fn export_preset_writes_registry_manifest_verbatim() {
        let root = tmp_dir("export-preset");
        let dest = root.join("preset-nord-export.slate-theme.toml");
        export_preset("preset-nord", &dest).unwrap();
        assert_eq!(
            fs::read_to_string(&dest).unwrap(),
            crate::theme_presets::builtin_preset_toml("preset-nord").unwrap()
        );
        let theme = Theme::from_toml(&fs::read_to_string(&dest).unwrap()).unwrap();
        assert_eq!(theme.id, "preset-nord");
        // Unknown preset → Missing; nothing written.
        let err = export_preset("preset-ghost", &dest).unwrap_err();
        assert!(matches!(err, ManageError::Missing(_)));
    }

    #[test]
    fn import_suffixes_reserved_preset_ids() {
        // Issue #156 (REQ-005/007): a user file that reuses a registry
        // id would be unreachable at restore time (the registry resolves
        // `preset-*` ids first), so import suffixes it like any other
        // collision — and the suffixed file stays rescan-visible.
        let root = tmp_dir("import-preset-id");
        let dir = root.join("themes");
        for attempt in 0..2 {
            let src = tmp_dir(&format!("import-preset-id-src{attempt}"));
            let source = src.join("x.slate-theme.toml");
            fs::write(&source, theme_toml("preset-nord")).unwrap();
            let imported = import(&dir, &source).unwrap();
            let expected = match attempt {
                0 => "preset-nord-2".to_string(),
                n => format!("preset-nord-{}", n + 2),
            };
            assert_eq!(imported.theme.id, expected);
            assert!(imported.renamed);
            let reloaded =
                Theme::from_toml(&fs::read_to_string(theme_file_path(&dir, &expected)).unwrap())
                    .unwrap();
            assert_eq!(reloaded.id, expected);
            assert_eq!(
                restore_selected_theme_in(&dir, &expected).map(|t| t.id),
                Some(expected)
            );
        }
        // A non-registry `preset-` id is not reserved and stays verbatim.
        let src = tmp_dir("import-preset-id-src2");
        let source = src.join("x.slate-theme.toml");
        fs::write(&source, theme_toml("preset-mine")).unwrap();
        let imported = import(&dir, &source).unwrap();
        assert_eq!(imported.theme.id, "preset-mine");
        assert!(!imported.renamed);
    }

    #[test]
    fn delete_cannot_remove_a_registry_preset() {
        // Presets live in code — no file sits behind a `preset-*`
        // registry id, so delete can only ever fail with Missing. A
        // duplicated copy (a real file) deletes normally.
        let root = tmp_dir("delete-preset");
        let dir = root.join("themes");
        fs::create_dir_all(&dir).unwrap();
        let err = delete(&dir, "preset-nord").unwrap_err();
        assert!(matches!(err, ManageError::Missing(id) if id == "preset-nord"));
        duplicate_preset(&dir, "preset-nord").unwrap();
        delete(&dir, "nord").unwrap();
        assert!(!theme_file_path(&dir, "nord").exists());
    }

    #[test]
    fn restore_prefers_registry_for_preset_ids() {
        // Issue #156 (DESIGN §3 restore order): builtin-* → None;
        // preset-* → registry; anything else → themes-dir rescan.
        let root = tmp_dir("restore-preset");
        let dir = root.join("themes");
        fs::create_dir_all(&dir).unwrap();
        // A user file with a suffixed id coexists with the registry.
        fs::write(
            theme_file_path(&dir, "preset-nord-2"),
            theme_toml("preset-nord-2"),
        )
        .unwrap();
        let restored = restore_selected_theme_in(&dir, "preset-nord").unwrap();
        assert_eq!(restored.id, "preset-nord");
        assert_eq!(restored.name, "Nord");
        assert_eq!(restored.schema, crate::theme::SCHEMA_V2);
        // The suffixed user file still resolves from the dir.
        assert_eq!(
            restore_selected_theme_in(&dir, "preset-nord-2").map(|t| t.id),
            Some("preset-nord-2".to_string())
        );
        // Unknown ids keep the built-in; every registry id resolves.
        assert!(restore_selected_theme_in(&dir, "preset-ghost").is_none());
        for id in crate::theme_presets::PRESET_IDS {
            assert!(restore_selected_theme_in(&dir, id).is_some());
        }
    }

    // ----- issue #144: atomic theme persistence -----

    /// Count `*.tmp` siblings in `dir` (the atomic write's temp files).
    fn temp_leftovers(dir: &Path) -> Vec<String> {
        fs::read_dir(dir)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".tmp"))
            .collect()
    }

    #[test]
    fn write_theme_atomic_round_trips_and_leaves_no_temp() {
        let dir = tmp_dir("atomic-ok");
        write_theme_atomic(&dir, "atomic", &theme_toml("atomic")).expect("atomic write");
        let path = theme_file_path(&dir, "atomic");
        assert!(path.is_file());
        let reloaded = Theme::from_toml(&fs::read_to_string(&path).unwrap()).expect("valid");
        assert_eq!(reloaded.id, "atomic");
        // A second write replaces the file in place, still atomically.
        write_theme_atomic(&dir, "atomic", &theme_toml("atomic")).expect("atomic rewrite");
        assert!(path.is_file());
        assert!(
            temp_leftovers(&dir).is_empty(),
            "temp files left behind: {:?}",
            temp_leftovers(&dir)
        );
    }

    #[test]
    fn write_theme_atomic_cleans_up_when_rename_fails() {
        let dir = tmp_dir("atomic-rename-fail");
        // A directory at the final path makes the rename fail (file →
        // directory on every supported platform).
        fs::create_dir(theme_file_path(&dir, "blocked")).unwrap();
        let err = write_theme_atomic(&dir, "blocked", &theme_toml("blocked"))
            .expect_err("rename onto a directory must fail");
        assert!(matches!(err, ManageError::Io(_)), "{err:?}");
        assert!(
            temp_leftovers(&dir).is_empty(),
            "temp files left behind: {:?}",
            temp_leftovers(&dir)
        );
        // The failing target is untouched.
        assert!(theme_file_path(&dir, "blocked").is_dir());
    }

    #[test]
    fn write_theme_atomic_rejects_unsafe_id() {
        let dir = tmp_dir("atomic-unsafe");
        for bad in ["../escape", "a/b", "", "."] {
            let err = write_theme_atomic(&dir, bad, &theme_toml("x")).expect_err(bad);
            assert!(matches!(err, ManageError::Invalid(_)), "{bad}: {err:?}");
        }
        assert!(temp_leftovers(&dir).is_empty());
    }

    #[test]
    fn import_and_duplicate_use_the_atomic_writer() {
        let dir = tmp_dir("atomic-callers");
        let root = tmp_dir("atomic-source");
        let source = root.join("nord.slate-theme.toml");
        fs::write(&source, theme_toml("nord")).unwrap();
        let imported = import(&dir, &source).expect("import");
        assert_eq!(imported.theme.id, "nord");
        assert!(theme_file_path(&dir, "nord").is_file());
        let dup = duplicate_builtin(&dir, VariantKind::Light).expect("duplicate");
        assert_eq!(dup.id, "builtin-light");
        assert!(theme_file_path(&dir, "builtin-light").is_file());
        assert!(temp_leftovers(&dir).is_empty());
    }
}

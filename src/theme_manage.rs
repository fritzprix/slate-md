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

#[cfg(test)]
mod tests;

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
    /// A GitHub source operation failed while installing or updating
    /// (issue #145): fetch, allowlist, rate-limit, or validation error.
    Remote(crate::theme_github::GitHubError),
}

impl std::fmt::Display for ManageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ManageError::Io(err) => write!(f, "theme filesystem error: {err}"),
            ManageError::Invalid(errors) => write!(f, "invalid theme: {}", errors.join("; ")),
            ManageError::Missing(id) => write!(f, "no theme file for id {id:?}"),
            ManageError::Remote(err) => write!(f, "theme source error: {err}"),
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
#[derive(Debug, Clone)]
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

/// The result of a successful [`install_with_source`] (issue #145).
///
/// #149 consumes these fields from the `Install from GitHub…` flow.
#[allow(dead_code)]
#[derive(Debug)]
pub struct Installed {
    /// The theme as written — `id` already carries any collision suffix.
    pub theme: Theme,
    /// `true` when the id had to be suffixed (`nord` → `nord-2`).
    pub renamed: bool,
    /// The written theme file.
    pub path: PathBuf,
}

/// Install a fetched remote theme with `[source]` provenance (issue #145,
/// REQ-007/REQ-008): inject (or replace) the `[source]` table, upgrade
/// `schema = 1` → `2` when required (`[source]` is a v2 table), resolve id
/// collisions with the same numeric-suffix rule as [`import`], and write
/// atomically via [`write_theme_atomic`]. The document is edited as a TOML
/// AST, so the remote file's comments and formatting survive. Any failure
/// leaves the themes dir untouched.
///
/// #149 wires this into the `Install from GitHub…` flow.
#[allow(dead_code)]
pub fn install_with_source(
    dir: &Path,
    text: &str,
    source: &crate::theme::Source,
) -> Result<Installed, ManageError> {
    let theme = Theme::from_toml(text).map_err(ManageError::Invalid)?;
    if !is_safe_id(&theme.id) {
        return Err(unsafe_id_error(&theme.id));
    }
    let final_id = unique_id(dir, &theme.id);
    let renamed = final_id != theme.id;
    let rendered = render_with_source(text, &final_id, source)?;
    // The written document must re-parse to exactly the intended state.
    let installed = Theme::from_toml(&rendered).map_err(ManageError::Invalid)?;
    write_theme_atomic(dir, &final_id, &rendered)?;
    Ok(Installed {
        theme: installed,
        renamed,
        path: theme_file_path(dir, &final_id),
    })
}

/// Update an installed theme from its recorded `[source]` (issue #145,
/// REQ-008): re-fetch the exact `(repo, ref, path)` — resolving the default
/// branch when the source pins no ref — validate the new file, preserve the
/// local `id` and local `[source]`, and atomically replace the local file.
/// On any failure (transport error, invalid remote TOML, missing or
/// non-GitHub `[source]`) the existing file is left byte-for-byte intact.
/// Updates are strictly manual — this function is only ever called from an
/// explicit user click.
///
/// #149 wires this into the `Update` action of the `Themes` picker.
#[allow(dead_code)]
pub fn update_installed(
    dir: &Path,
    id: &str,
    transport: &dyn crate::theme_github::HttpTransport,
) -> Result<Updated, ManageError> {
    // Review G2: the id gates the file path and read — an unsafe id must
    // not reach `theme_file_path`/`fs::read_to_string` at all.
    if !is_safe_id(id) {
        return Err(unsafe_id_error(id));
    }
    let path = theme_file_path(dir, id);
    let text = fs::read_to_string(&path).map_err(|_| ManageError::Missing(id.to_string()))?;
    let local = Theme::from_toml(&text).map_err(ManageError::Invalid)?;
    let source = local.source.clone().ok_or_else(|| {
        ManageError::Invalid(vec![format!(
            "theme {id:?} has no [source] — only GitHub-installed themes can be updated"
        )])
    })?;
    if source.provider.as_deref() != Some("github") {
        return Err(ManageError::Invalid(vec![format!(
            "theme {id:?}: unsupported [source] provider {:?}",
            source.provider
        )]));
    }
    // Review G2: every `[source]` component is validated against
    // `parse_spec`'s slug/ref/manifest-path rules *before* any transport
    // call — a hand-edited or corrupted `[source]` must never reach the
    // network with an unvalidated URL fragment.
    let repo = source
        .repo
        .as_deref()
        .filter(|repo| !repo.is_empty())
        .ok_or_else(|| ManageError::Invalid(vec![format!("[source] repo of {id:?} is empty")]))?;
    let (owner, repo_name) = repo
        .split_once('/')
        .filter(|(owner, repo_name)| {
            crate::theme_github::is_slug(owner) && crate::theme_github::is_slug(repo_name)
        })
        .ok_or_else(|| {
            ManageError::Invalid(vec![format!("[source] repo {repo:?} is not owner/repo")])
        })?;
    let rel_path = source
        .path
        .as_deref()
        .filter(|path| !path.is_empty())
        .ok_or_else(|| ManageError::Invalid(vec![format!("[source] path of {id:?} is empty")]))?;
    if !crate::theme_github::is_manifest_path(rel_path) {
        return Err(ManageError::Invalid(vec![format!(
            "[source] path {rel_path:?} of {id:?} is not a usable manifest path"
        )]));
    }
    let git_ref = match source
        .r#ref
        .as_deref()
        .filter(|git_ref| !git_ref.is_empty())
    {
        Some(git_ref) => {
            if !crate::theme_github::is_git_ref(git_ref) {
                return Err(ManageError::Invalid(vec![format!(
                    "[source] ref {git_ref:?} of {id:?} is not a usable ref (tag, branch, or SHA)"
                )]));
            }
            git_ref.to_string()
        }
        None => crate::theme_github::default_branch(transport, owner, repo_name)
            .map_err(ManageError::Remote)?,
    };
    let spec = crate::theme_github::GitHubSpec::DirectFile {
        owner: owner.to_string(),
        repo: repo_name.to_string(),
        git_ref,
        path: rel_path.to_string(),
    };
    let fetched =
        crate::theme_github::fetch_theme(transport, &spec).map_err(ManageError::Remote)?;
    // The remote content wins, but the local id and local [source] are
    // preserved; a schema-1 remote is upgraded so [source] stays valid.
    let rendered = render_with_source(&fetched.text, id, &source)?;
    let updated = Theme::from_toml(&rendered).map_err(ManageError::Invalid)?;
    if !is_safe_id(&updated.id) {
        return Err(unsafe_id_error(&updated.id));
    }
    write_theme_atomic(dir, id, &rendered)?;
    Ok(Updated {
        theme: updated,
        path,
    })
}

/// The result of a successful [`update_installed`] (issue #145).
///
/// #149 consumes these fields from the `Update` action.
#[allow(dead_code)]
#[derive(Debug)]
pub struct Updated {
    /// The updated theme — `id` is the preserved local id.
    pub theme: Theme,
    /// The replaced theme file.
    pub path: PathBuf,
}

/// Rewrite one theme document as a `schema = 2` file carrying `id` and the
/// `[source]` table: `schema = 1` is upgraded (the v2 tables are rejected
/// under schema 1, issue #144), `id` is replaced (collision suffix from
/// [`unique_id`], or the preserved local id on updates), and `[source]` is
/// inserted or replaced at the end of the document. Comments, key order of
/// untouched entries, and formatting survive (toml_edit AST edit).
fn render_with_source(
    text: &str,
    id: &str,
    source: &crate::theme::Source,
) -> Result<String, ManageError> {
    let mut doc = text
        .parse::<toml_edit::DocumentMut>()
        .map_err(|err| ManageError::Invalid(vec![format!("invalid TOML: {err}")]))?;
    // Mutate the existing values in place: `Table::insert` reformats the
    // key and would drop the prefix comments of the replaced lines.
    if let Some(toml_edit::Item::Value(value)) = doc.get_mut("schema") {
        if value.as_integer() == Some(i64::from(crate::theme::SCHEMA_VERSION)) {
            *value = toml_edit::Value::from(i64::from(crate::theme::SCHEMA_V2));
        }
    }
    if let Some(toml_edit::Item::Value(value)) = doc.get_mut("id") {
        *value = toml_edit::Value::from(id);
    }
    let mut table = toml_edit::Table::new();
    for (key, value) in [
        ("provider", source.provider.as_deref()),
        ("repo", source.repo.as_deref()),
        ("ref", source.r#ref.as_deref()),
        ("path", source.path.as_deref()),
    ] {
        if let Some(value) = value.filter(|value| !value.is_empty()) {
            table.insert(key, toml_edit::value(value));
        }
    }
    doc.insert("source", toml_edit::Item::Table(table));
    Ok(doc.to_string())
}

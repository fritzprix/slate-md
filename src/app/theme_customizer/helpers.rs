//! Pure, GPUI-free Theme Customizer helpers (issue #219 split of
//! `src/app/theme_customizer.rs`; moved verbatim — the banner below is the
//! original section header).

use std::collections::BTreeMap;
use std::path::Path;
#[cfg(test)]
use std::path::PathBuf;

use sha2::{Digest, Sha256};

use crate::theme::{
    self, Chrome, Editor, Meta, Preview, SCHEMA_V2, Syntax, Theme, Typography, Variant, VariantKind,
};

use super::state::{
    CHROME_KEYS, ColorBlock, CustomizerSection, EDITOR_KEYS, META_KEYS, PREVIEW_KEYS,
    TYPOGRAPHY_NUMBER_KEYS, TYPOGRAPHY_TEXT_KEYS,
};

// ---------------------------------------------------------------------------
// Pure helpers (unit-tested below; no GPUI dependency)
// ---------------------------------------------------------------------------

/// `Ok(None)` = the field clears its override (empty input), `Ok(Some)`
/// = the normalized `#rrggbb` value, `Err` = an invalid color the user
/// must fix (the message names their input).
pub(super) fn normalize_color(raw: &str) -> Result<Option<String>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let candidate = if trimmed.starts_with('#') {
        trimmed.to_string()
    } else {
        format!("#{trimmed}")
    };
    match theme::parse_hex_color(&candidate) {
        Some(_) => Ok(Some(candidate.to_lowercase())),
        None => Err(format!("invalid color {trimmed:?}")),
    }
}

/// Empty-after-trim text clears the override (`None`); otherwise the
/// trimmed string.
pub(super) fn trim_to_none(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

/// SHA-256 of `bytes` — the `last_saved_hash` key (sha2 is already a
/// direct dependency for the #145 installer). `pub(crate)` for the
/// headless tests' save-hash assertion.
pub(crate) fn sha256_hex(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

/// The design's save rule: a `schema = 1` draft that carries v2 fields
/// (`[meta]` / `[typography]` / `[source]`) upgrades to `schema = 2`
/// before serialization — `validate` rejects those tables on schema 1.
pub(super) fn upgrade_schema_to_v2(draft: &mut Theme) {
    if draft.schema < SCHEMA_V2
        && (draft.typography.is_some() || draft.meta.is_some() || draft.source.is_some())
    {
        draft.schema = SCHEMA_V2;
    }
}

/// The effective (override-merged, built-in-filled) color map of one
/// resolved block — the panel's display values.
pub(super) fn resolved_colors(
    resolved: &theme::Resolved,
    block: ColorBlock,
) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    let mut push = |key: &str, value: &Option<String>| {
        if let Some(value) = value {
            map.insert(key.to_string(), value.clone());
        }
    };
    match block {
        ColorBlock::Preview => {
            let p = &resolved.preview;
            push("bg", &p.bg);
            push("ink", &p.ink);
            push("ink_dim", &p.ink_dim);
            push("accent", &p.accent);
            push("code_bg", &p.code_bg);
            push("code_ink", &p.code_ink);
            push("pre_bg", &p.pre_bg);
            push("pre_border", &p.pre_border);
            push("quote_bar", &p.quote_bar);
            push("quote_ink", &p.quote_ink);
            push("border", &p.border);
            push("table_head_bg", &p.table_head_bg);
        }
        ColorBlock::Chrome => {
            let c = &resolved.chrome;
            push("accent", &c.accent);
            push("active_keycap_bg", &c.active_keycap_bg);
            push("active_keycap_fg", &c.active_keycap_fg);
            push("active_keycap_border", &c.active_keycap_border);
            push("panel_bg", &c.panel_bg);
            push("hairline", &c.hairline);
            push("control_border", &c.control_border);
            push("surface", &c.surface);
            push("ink", &c.ink);
            push("hover_wash", &c.hover_wash);
            push("keycap_bg", &c.keycap_bg);
            push("keycap_fg", &c.keycap_fg);
            push("muted", &c.muted);
        }
        ColorBlock::Editor => {
            let e = &resolved.editor;
            push("background", &e.background);
            push("foreground", &e.foreground);
            push("selection", &e.selection);
            push("caret", &e.caret);
            push("active_line", &e.active_line);
            push("gutter_background", &e.gutter_background);
            push("line_number", &e.line_number);
            push("active_line_number", &e.active_line_number);
        }
        ColorBlock::Syntax => {
            for (key, value) in &resolved.syntax.0 {
                map.insert(key.clone(), value.clone());
            }
        }
    }
    map
}

/// Writes (or clears, `None`) one color override into the draft's
/// variant block for `kind` — the other variant is never touched (the
/// design's "adds overrides for that mood without corrupting the
/// existing variant").
pub(super) fn apply_color_override(
    draft: &mut Theme,
    kind: VariantKind,
    block: ColorBlock,
    key: &str,
    value: Option<String>,
) {
    let variant = match kind {
        VariantKind::Light => draft.light.get_or_insert_with(Variant::default),
        VariantKind::Dark => draft.dark.get_or_insert_with(Variant::default),
    };
    match block {
        ColorBlock::Preview => {
            let block = variant.preview.get_or_insert_with(Preview::default);
            match key {
                "bg" => block.bg = value,
                "ink" => block.ink = value,
                "ink_dim" => block.ink_dim = value,
                "accent" => block.accent = value,
                "code_bg" => block.code_bg = value,
                "code_ink" => block.code_ink = value,
                "pre_bg" => block.pre_bg = value,
                "pre_border" => block.pre_border = value,
                "quote_bar" => block.quote_bar = value,
                "quote_ink" => block.quote_ink = value,
                "border" => block.border = value,
                "table_head_bg" => block.table_head_bg = value,
                _ => {}
            }
        }
        ColorBlock::Chrome => {
            let block = variant.chrome.get_or_insert_with(Chrome::default);
            match key {
                "accent" => block.accent = value,
                "active_keycap_bg" => block.active_keycap_bg = value,
                "active_keycap_fg" => block.active_keycap_fg = value,
                "active_keycap_border" => block.active_keycap_border = value,
                "panel_bg" => block.panel_bg = value,
                "hairline" => block.hairline = value,
                "control_border" => block.control_border = value,
                "surface" => block.surface = value,
                "ink" => block.ink = value,
                "hover_wash" => block.hover_wash = value,
                "keycap_bg" => block.keycap_bg = value,
                "keycap_fg" => block.keycap_fg = value,
                "muted" => block.muted = value,
                _ => {}
            }
        }
        ColorBlock::Editor => {
            let block = variant.editor.get_or_insert_with(Editor::default);
            match key {
                "background" => block.background = value,
                "foreground" => block.foreground = value,
                "selection" => block.selection = value,
                "caret" => block.caret = value,
                "active_line" => block.active_line = value,
                "gutter_background" => block.gutter_background = value,
                "line_number" => block.line_number = value,
                "active_line_number" => block.active_line_number = value,
                _ => {}
            }
        }
        ColorBlock::Syntax => {
            let block = variant.syntax.get_or_insert_with(Syntax::default);
            match value {
                Some(value) => {
                    block.0.insert(key.to_string(), value);
                }
                None => {
                    block.0.remove(key);
                }
            }
        }
    }
}

/// Writes (or clears) one `[typography]` field of the draft.
pub(super) fn apply_typography_field(draft: &mut Theme, key: &str, value: Option<String>) {
    let table = draft.typography.get_or_insert_with(Typography::default);
    match key {
        "body_font" => table.body_font = value,
        "heading_font" => table.heading_font = value,
        "mono_font" => table.mono_font = value,
        "body_size_px" => table.body_size_px = value.and_then(|v| v.parse().ok()),
        "line_height" => table.line_height = value.and_then(|v| v.parse().ok()),
        _ => {}
    }
}

/// Writes (or clears) one `[meta]` field of the draft.
pub(super) fn apply_meta_field(draft: &mut Theme, key: &str, value: Option<String>) {
    let table = draft.meta.get_or_insert_with(Meta::default);
    match key {
        "author" => table.author = value,
        "version" => table.version = value,
        "description" => table.description = value,
        _ => {}
    }
}

/// The display value of one field id — what its input shows. Pure (no
/// entities, no GPUI) so the unit tests exercise it directly.
pub(super) fn field_value_for(draft: &Theme, edit_variant: VariantKind, field_id: &str) -> String {
    if let Some(key) = field_id.strip_prefix("syntax:") {
        let resolved = draft.resolve(edit_variant);
        return resolved.syntax.0.get(key).cloned().unwrap_or_default();
    }
    match field_id {
        "name" => draft.name.clone(),
        "typography:body_font" | "typography:heading_font" | "typography:mono_font" => {
            let key = field_id
                .strip_prefix("typography:")
                .and_then(|k| k.split_once('_').map(|(head, _)| head))
                .unwrap_or("body");
            draft
                .typography
                .as_ref()
                .and_then(|t| match key {
                    "body" => t.body_font.clone(),
                    "heading" => t.heading_font.clone(),
                    _ => t.mono_font.clone(),
                })
                .unwrap_or_default()
        }
        "typography:body_size_px" => draft
            .typography
            .as_ref()
            .and_then(|t| t.body_size_px)
            .map(|v| v.to_string())
            .unwrap_or_else(|| theme::DEFAULT_BODY_SIZE_PX.to_string()),
        "typography:line_height" => draft
            .typography
            .as_ref()
            .and_then(|t| t.line_height)
            .map(|v| v.to_string())
            .unwrap_or_else(|| theme::DEFAULT_LINE_HEIGHT.to_string()),
        "meta:author" | "meta:version" | "meta:description" => draft
            .meta
            .as_ref()
            .and_then(|m| match field_id {
                "meta:author" => m.author.clone(),
                "meta:version" => m.version.clone(),
                _ => m.description.clone(),
            })
            .unwrap_or_default(),
        other => {
            let Some((block_id, key)) = other.split_once(':') else {
                return String::new();
            };
            let Some(block) = ColorBlock::from_id(block_id) else {
                return String::new();
            };
            let resolved = draft.resolve(edit_variant);
            resolved_colors(&resolved, block)
                .get(key)
                .cloned()
                .unwrap_or_default()
        }
    }
}

/// The draft variant for `kind`, if the theme file carries one.
fn draft_variant(draft: &Theme, kind: VariantKind) -> Option<&Variant> {
    match kind {
        VariantKind::Light => draft.light.as_ref(),
        VariantKind::Dark => draft.dark.as_ref(),
    }
}

/// The explicit color override of one key in the draft's `kind` variant,
/// or `None` when the field is showing a resolved default.
fn color_override(
    draft: &Theme,
    kind: VariantKind,
    block: ColorBlock,
    key: &str,
) -> Option<String> {
    let variant = draft_variant(draft, kind)?;
    match block {
        ColorBlock::Preview => {
            let preview = variant.preview.as_ref()?;
            match key {
                "bg" => preview.bg.clone(),
                "ink" => preview.ink.clone(),
                "ink_dim" => preview.ink_dim.clone(),
                "accent" => preview.accent.clone(),
                "code_bg" => preview.code_bg.clone(),
                "code_ink" => preview.code_ink.clone(),
                "pre_bg" => preview.pre_bg.clone(),
                "pre_border" => preview.pre_border.clone(),
                "quote_bar" => preview.quote_bar.clone(),
                "quote_ink" => preview.quote_ink.clone(),
                "border" => preview.border.clone(),
                "table_head_bg" => preview.table_head_bg.clone(),
                _ => None,
            }
        }
        ColorBlock::Chrome => {
            let chrome = variant.chrome.as_ref()?;
            match key {
                "accent" => chrome.accent.clone(),
                "active_keycap_bg" => chrome.active_keycap_bg.clone(),
                "active_keycap_fg" => chrome.active_keycap_fg.clone(),
                "active_keycap_border" => chrome.active_keycap_border.clone(),
                "panel_bg" => chrome.panel_bg.clone(),
                "hairline" => chrome.hairline.clone(),
                "control_border" => chrome.control_border.clone(),
                "surface" => chrome.surface.clone(),
                "ink" => chrome.ink.clone(),
                "hover_wash" => chrome.hover_wash.clone(),
                "keycap_bg" => chrome.keycap_bg.clone(),
                "keycap_fg" => chrome.keycap_fg.clone(),
                "muted" => chrome.muted.clone(),
                _ => None,
            }
        }
        ColorBlock::Editor => {
            let editor = variant.editor.as_ref()?;
            match key {
                "background" => editor.background.clone(),
                "foreground" => editor.foreground.clone(),
                "selection" => editor.selection.clone(),
                "caret" => editor.caret.clone(),
                "active_line" => editor.active_line.clone(),
                "gutter_background" => editor.gutter_background.clone(),
                "line_number" => editor.line_number.clone(),
                "active_line_number" => editor.active_line_number.clone(),
                _ => None,
            }
        }
        ColorBlock::Syntax => variant
            .syntax
            .as_ref()
            .and_then(|syntax| syntax.0.get(key).cloned()),
    }
}

/// Issue #173 (REQ-006): true when the active draft carries an explicit
/// override for `field_id` in `edit_variant`.
pub(crate) fn is_field_overridden(
    draft: &Theme,
    edit_variant: VariantKind,
    field_id: &str,
) -> bool {
    if let Some(key) = field_id.strip_prefix("typography:") {
        return draft
            .typography
            .as_ref()
            .is_some_and(|typography| match key {
                "body_font" => typography.body_font.is_some(),
                "heading_font" => typography.heading_font.is_some(),
                "mono_font" => typography.mono_font.is_some(),
                "body_size_px" => typography.body_size_px.is_some(),
                "line_height" => typography.line_height.is_some(),
                _ => false,
            });
    }
    if let Some(key) = field_id.strip_prefix("syntax:") {
        return color_override(draft, edit_variant, ColorBlock::Syntax, key).is_some();
    }
    let Some((block_id, key)) = field_id.split_once(':') else {
        return false;
    };
    let Some(block) = ColorBlock::from_id(block_id) else {
        return false;
    };
    color_override(draft, edit_variant, block, key).is_some()
}

/// Override count shown on a section badge for the current variant.
pub(super) fn section_override_count(
    draft: &Theme,
    edit_variant: VariantKind,
    section: CustomizerSection,
) -> usize {
    match section {
        CustomizerSection::Typography => TYPOGRAPHY_TEXT_KEYS
            .iter()
            .chain(TYPOGRAPHY_NUMBER_KEYS.iter())
            .filter(|(key, _)| {
                is_field_overridden(draft, edit_variant, &format!("typography:{key}"))
            })
            .count(),
        CustomizerSection::Preview => PREVIEW_KEYS
            .iter()
            .filter(|(key, _)| is_field_overridden(draft, edit_variant, &format!("preview:{key}")))
            .count(),
        CustomizerSection::Chrome => CHROME_KEYS
            .iter()
            .filter(|(key, _)| is_field_overridden(draft, edit_variant, &format!("chrome:{key}")))
            .count(),
        CustomizerSection::Editor => EDITOR_KEYS
            .iter()
            .filter(|(key, _)| is_field_overridden(draft, edit_variant, &format!("editor:{key}")))
            .count(),
        CustomizerSection::Syntax => draft_variant(draft, edit_variant)
            .and_then(|variant| variant.syntax.as_ref())
            .map(|syntax| syntax.0.len())
            .unwrap_or(0),
        CustomizerSection::Details => 1 + META_KEYS.len(),
    }
}

/// Paths recorded by [`open_path_with_default_app`] while tests run
/// (PR #159 finding G1): the test harness must not spawn desktop
/// processes (`xdg-open` / `open` / `explorer`) — it records the
/// requested path instead, so tests can assert on it.
#[cfg(test)]
static RECORDED_OPENS: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

/// The paths [`open_path_with_default_app`] recorded since the last
/// [`clear_recorded_opens`], in call order. Test-only (PR #159 G1).
#[cfg(test)]
pub(crate) fn recorded_opens() -> Vec<PathBuf> {
    RECORDED_OPENS
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .clone()
}

/// Empties the [`RECORDED_OPENS`] log. Test-only (PR #159 G1).
#[cfg(test)]
pub(crate) fn clear_recorded_opens() {
    RECORDED_OPENS
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .clear();
}

/// Opens `path` with the OS default handler (REQ-004 — the themes
/// folder and the theme file itself). A failed spawn is silent, the
/// same contract as [`crate::app::pdf_flow`]'s reveal helper. Under
/// `#[cfg(test)]` the path is recorded in [`RECORDED_OPENS`] instead of
/// spawned — `cargo test` must never launch desktop file-manager or
/// editor processes on the host (PR #159 finding G1); see
/// [`recorded_opens`].
pub(crate) fn open_path_with_default_app(path: &Path) {
    #[cfg(test)]
    {
        RECORDED_OPENS
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .push(path.to_path_buf());
        return;
    }
    #[cfg(not(test))]
    {
        #[cfg(target_os = "macos")]
        let mut command = {
            let mut command = std::process::Command::new("open");
            command.arg(path);
            command
        };
        #[cfg(target_os = "windows")]
        let mut command = {
            let mut command = std::process::Command::new("explorer");
            command.arg(path.display().to_string());
            command
        };
        #[cfg(all(unix, not(target_os = "macos")))]
        let mut command = {
            let mut command = std::process::Command::new("xdg-open");
            command.arg(path);
            command
        };
        let _ = command.spawn();
    }
}

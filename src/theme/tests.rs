//! Unit tests for the theme module, grouped by subject; the shared
//! fixtures (`hex`, `FULL_THEME`, `schema_two_manifest`) live here.

use super::resolve::{
    builtin_editor_dark, builtin_editor_light, builtin_preview_light, builtin_syntax_dark,
    builtin_syntax_light, contrast_ratio,
};
use super::types::{CHROME_KEYS, EDITOR_KEYS, PREVIEW_KEYS};
use super::validate::{is_semver, is_valid_color, is_valid_syntax_name, semver_newer};
use super::*;

mod contrast;
mod parse;
mod resolution;
mod validation;

/// `#rrggbb` → `0xRRGGBB` for the byte-identity assertions.
fn hex(value: &str) -> u32 {
    u32::from_str_radix(value.trim_start_matches('#'), 16).expect("valid test color")
}

/// A complete two-variant theme exercising every block and key.
const FULL_THEME: &str = r##"
schema = 1
id = "nord"
name = "Nord"

[light]
[light.preview]
bg = "#ffffff"
ink = "#1f2937"
ink_dim = "#6b7280"
accent = "#2563eb"
code_bg = "#f3f4f6"
code_ink = "#111827"
pre_bg = "#f8f5f0"
pre_border = "#e7e0d6"
quote_bar = "#d1d5db"
quote_ink = "#4b5563"
border = "#e5e7eb"
table_head_bg = "#f9fafb"

[light.chrome]
accent = "#2563eb"
active_keycap_bg = "#1d4ed8"
active_keycap_fg = "#dbeafe"
active_keycap_border = "#93c5fd"
panel_bg = "#fafafa"
hairline = "#e5e7eb"
control_border = "#d1d5db"
surface = "#ffffff"
ink = "#374151"
hover_wash = "#f3f4f6"
keycap_bg = "#f9fafb"
keycap_fg = "#6b7280"
muted = "#9ca3af"

[light.editor]
background = "#ffffff"
foreground = "#1f2937"
selection = "#55a0fc"
caret = "#0a0a0a"
active_line = "#f5f5f5"
gutter_background = "#ffffff"
line_number = "#737373"
active_line_number = "#0a0a0a"

[light.syntax]
comment = "#6b7280"
keyword = "#2563eb"
string = "#059669"
number = "#b45309"
type = "#7c3aed"
function = "#2563eb"

[dark]
[dark.preview]
bg = "#1a1c22"
ink = "#e5e7eb"
[dark.chrome]
panel_bg = "#1a1c22"
[dark.editor]
background = "#0a0a0a"
[dark.syntax]
comment = "#9d9d9d"
"##;

// ----- issue #144: schema-2 manifest (REQ-001/REQ-002) -----

/// A complete `schema = 2` manifest: all three v2 tables plus a
/// light variant with one preview color (design §1 contract).
fn schema_two_manifest() -> String {
    r##"schema = 2
id = "nord-slate"
name = "Nord Slate"

[meta]
author = "Jane Doe"
version = "1.0.0"
description = "Calm Arctic palette."
license = "MIT"
homepage = "https://example.invalid/nord-slate"
repository = "https://github.com/janedoe/nord-slate-theme"
min_slate_version = "0.3.0"
tags = ["dark", "nord"]

[typography]
body_font = "Inter"
heading_font = "Merriweather"
mono_font = "JetBrains Mono"
body_size_px = 16.0
line_height = 1.6

[source]
provider = "github"
repo = "janedoe/nord-slate-theme"
ref = "v1.0.0"
path = "nord-slate.slate-theme.toml"

[light]
[light.preview]
bg = "#ffffff"
"##
    .to_string()
}

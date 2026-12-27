# Theme Authoring & GitHub Sharing Guide

- **Status**: Confirmed
- **Feature slug**: `theme-customization`
- **Companion SSOT**: [SPEC.md](SPEC.md) · [DESIGN.md](DESIGN.md) · [MILESTONES.md](MILESTONES.md)

This guide is the user-facing documentation for writing a `slate-md`
theme and sharing it through GitHub (issue #149, milestone M4). It
covers the in-app Themes popover, Settings hub, and Theme Customizer,
the manifest format, the starter template, repository layouts, the
`Install from GitHub…` flow, manual updates, and the security
guardrails every fetch obeys.

---

## Using themes in the app

The mode bar keeps `[PDF ▾] [Themes ▾] [Light | Dark] [⚙]`.

- **Themes** is the quick-switch popover. It lists `Built-in`,
  `Presets`, and `User Themes`. Hovering a row previews that theme;
  leaving the list or closing the popover restores the committed
  theme. The footer action `Manage & Customize Themes…` closes the
  popover (restoring any hover preview) and opens Settings.
- **Settings** (`⚙`) is the management hub. `Reading` holds the
  reading-width presets. `Themes` holds `+ New Theme` plus per-row
  `Edit`, `Duplicate & Edit`, `Export…`, `Delete`, and `Update` for
  GitHub-installed themes. The collapsible `Theme Files & Import`
  subsection holds `Import…`, `Install from GitHub…`,
  `Open Themes Folder`, `Open in External Editor`, and `Rescan`.
  Light/Dark switching stays on the mode bar.
- **Theme Customizer** replaces Settings in the same right-side slot.
  `Typography` and `Preview Colors` start expanded; `Chrome Colors`,
  `Editor Colors`, `Syntax Colors`, and `Details` start collapsed.
  Font fields open a searchable picker (`Default`, `Bundled`,
  `System`). `body_size_px` and `line_height` use bounded steppers.
  Color swatches open a picker synced with the `#rrggbb` field.
  Syntax keys are chosen from a filterable schema list. `Escape`
  closes an open picker first and does not close the customizer;
  leave with `Save`, `Cancel`, or `← Settings`.

---

## 1. The manifest file

A theme is a single TOML file named `<id>.slate-theme.toml`:

- `id` — a stable slug (`^[a-z0-9][a-z0-9_-]*$`); it becomes the file
  name and the theme's identity. ID collisions on install are resolved
  with a numeric suffix (`nord` → `nord-2`), never by overwriting.
- `name` — the human-readable label shown in the `Themes` picker.
- `schema = 2` — current manifest version (issue #144). `schema = 1`
  files keep working; `schema = 2` adds the optional `[meta]`,
  `[typography]`, and `[source]` tables below.
- `[light]` / `[dark]` — at least one variant is required. Each
  variant optionally carries `preview`, `chrome`, `editor`, and
  `syntax` color blocks; every key is `#rrggbb` and every block is
  optional (omitted colors fall back to the built-in palette).

## 2. Starter template (`schema = 2`)

Copy this as `<your-id>.slate-theme.toml` and edit the colors, fonts,
and metadata. Every key shown is optional except `schema`, `id`,
`name`, and one of `[light]`/`[dark]` — the template is validated by
`Theme::from_toml` on every `cargo test` run
(`guide_starter_template_is_valid` in `src/theme.rs`), so what you see
here is exactly what ships:

```toml
schema = 2
id = "my-theme"
name = "My Theme"

[meta]
author = "Jane Doe"
version = "1.0.0"
description = "A calm, low-contrast palette for long-form Markdown."
license = "MIT"
repository = "https://github.com/janedoe/my-theme"
tags = ["calm", "low-contrast"]

[typography]
body_font = "Inter"
heading_font = "Inter"
mono_font = "JetBrains Mono"
body_size_px = 16.0
line_height = 1.6

[light]

[light.preview]
bg = "#fbfbfa"
ink = "#24292f"
code_bg = "#f3f4f6"
code_ink = "#111827"

[light.chrome]
accent = "#0969da"

[dark]

[dark.preview]
bg = "#0d1117"
ink = "#e6edf3"
code_bg = "#161b22"
code_ink = "#e6edf3"

[dark.chrome]
accent = "#58a6ff"
```

### Field reference

| Table | Key | Notes |
|---|---|---|
| *(root)* | `schema` | `1` or `2`; `2` enables `[meta]`/`[typography]`/`[source]`. |
| *(root)* | `id`, `name` | Slug-safe id; display name. |
| `[meta]` | `author`, `version`, `description`, `license`, `homepage`, `repository`, `min_slate_version`, `tags` | All optional. `version` and `min_slate_version` are SemVer (`MAJOR.MINOR.PATCH`, optional pre-release); a `min_slate_version` newer than your app shows a non-blocking warning. |
| `[typography]` | `body_font`, `heading_font`, `mono_font` | **System-installed** font family names only — no font binaries are bundled or downloaded. A missing family degrades to the built-in fallback with a non-blocking notice. |
| `[typography]` | `body_size_px` | `11.0..=28.0`. |
| `[typography]` | `line_height` | `1.1..=2.2`. |
| `[light]`/`[dark]` | `preview`, `chrome`, `editor`, `syntax` | Optional color blocks; omitted colors fall back to the built-in palette. Unknown keys are rejected with a field-path error (`deny_unknown_fields`). |
| `[source]` | `provider`, `repo`, `ref`, `path` | Written automatically by the GitHub installer — you normally never hand-write it. |

## 3. Repository layouts

`Install from GitHub…` scans a repository's **root** first and falls
back to a **`themes/`** directory. Three layouts work:

```text
# A — one theme at the repository root (simplest; installs directly)
my-theme/
└── my-theme.slate-theme.toml

# B — several themes under themes/ (a selection list is shown)
my-themes/
├── README.md
└── themes/
    ├── nord.slate-theme.toml
    └── solarized.slate-theme.toml

# C — several themes at the root (also a selection list)
my-themes/
├── nord.slate-theme.toml
└── solarized.slate-theme.toml
```

Only `*.slate-theme.toml` files are considered; a repository without
any reports "no theme found". Non-manifest files (`README.md`, images,
`themes/` as a directory entry) are ignored.

## 4. Installing from GitHub

Open **Settings → Theme Files & Import → Install from GitHub…** and paste any of:

| Input | Example | Behavior |
|---|---|---|
| `owner/repo` | `janedoe/nord-slate-theme` | Resolves the default branch, scans root then `themes/`. |
| `owner/repo@ref` | `janedoe/nord-slate-theme@v1.0.0` | Pins to a tag, branch, or commit SHA. |
| GitHub `blob` URL | `https://github.com/janedoe/nord-slate-theme/blob/v1.0.0/nord.slate-theme.toml` | Fetches that one file directly (no API call). |
| `raw` URL | `https://raw.githubusercontent.com/janedoe/nord-slate-theme/v1.0.0/nord.slate-theme.toml` | Same, straight from the CDN. |

- **Single-theme repositories** install directly after validation and
  appear in the picker immediately — select the row to activate.
- **Multi-theme repositories** show a selection list; pick the theme(s)
  you want before anything is written.
- Every install runs the same strict validation as a local import and
  records the origin in `[source]` (`provider = "github"`, `repo`,
  pinned `ref`, `path`).

## 5. Updating an installed theme

Themes installed from GitHub expose a manual **Update** button on
their Settings Themes row. Update:

- re-fetches the exact recorded `repo` / `ref` / `path` (resolving the
  default branch when the source pins no ref),
- validates the new file, and replaces the local file atomically —
  the local `id` is preserved, so nothing duplicates,
- leaves the existing file **byte-for-byte intact** on any failure
  (network error, invalid remote TOML) and shows the error message,
- repaints automatically when the updated theme is the active one.

Updates are **strictly manual** — `slate-md` never polls GitHub in the
background.

## 6. Rate limits and the raw-URL workaround

Unauthenticated GitHub API requests are limited to **60 per hour per
IP**. When you hit the limit (HTTP 403/429), `slate-md` says so and
suggests the workaround: paste the theme's **direct
`raw.githubusercontent.com` URL** instead — raw URLs bypass the
Contents API entirely and cost nothing against the limit. Pinning a
`@ref` and using blob/raw URLs minimizes API calls the same way.

## 7. Security guardrails

Every GitHub fetch obeys the offline-first boundary (REQ-009):

- **Opt-in only** — no request is ever made on startup, theme
  switching, or rescan; the network is touched exclusively by an
  explicit **Install** / selection / **Update** click.
- **HTTPS + allowlist** — only `https://` to `github.com`,
  `api.github.com`, and `raw.githubusercontent.com`; redirects to
  other hosts (max 3 hops) are rejected.
- **Bounded I/O** — 256 KiB per theme file and a 10-second timeout;
  oversized or slow responses abort cleanly without partial writes.
- **Declarative only** — strict TOML with unknown fields rejected; no
  scripts, no binaries, no path-traversal ids.
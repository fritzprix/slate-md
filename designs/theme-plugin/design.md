# Theme Plugin System — Design Document

- status: confirmed
- version: 0.4
- feature-slug: theme-plugin
- created: 2026-12-23
- updated: 2026-12-23
- source-issue: user task text (2026-12-23, no GitHub issue yet): "사용자 theme plugin이 가능하도록 theme을 정의하는 타입을 정의하고 이를 추출 공유 적용할 수 있도록"

## 1. Requirement Summary

User request: define a **theme definition type** that makes **user theme plugins** possible, so themes can be
**extracted (exported), shared (imported/distributed), and applied**.

Codebase survey (main `174f277`, 2026-12-23) — current theme model:

- Theme = two hardcoded variants only: `markdown_render/palette.rs` `Palette` (13 hex `u32` color fields +
  `dark: bool`; `light()` / `dark()` / `for_theme(dark)`).
- App chrome colors are hardcoded constants (`app/chrome.rs`); explorer open-row tints hardcoded (`app/explorer.rs`).
- Syntax highlighting: syntect `ThemeSet::load_defaults()`, theme chosen by the `dark` bool (`markdown_render/code.rs`).
- gpui-component design system initialized at startup (`main.rs`); light is default (slate-md design doc decision #7).
- No serialization, no user-theme storage, no theme picker beyond the light/dark toggle.

Implication: introduce a serializable, schema-versioned `Theme` type as the single source of truth; migrate the
built-in light/dark themes to instances of it; add extract (export), share (import / drop-in), and apply (settings view).

## 2. Goals and Non-Goals

### Goals

- Data theme schema (Rust type + **TOML** file format, `.slate-theme.toml`), schema-versioned, validated with
  clear per-field errors (decision #3).
- **Full-surface** scope: a theme defines editor colors, syntax-highlight choice, preview palette, app chrome
  colors, and typography (decision #1).
- **Light+dark pair per theme**; the existing app dark toggle (and OS dark mode) picks the variant of the active
  theme (decision #2). Built-in light/dark migrate to schema instances (one source of truth).
- **Plugin = theme folder bundle**: `themes/<id>/<name>.slate-theme.toml` + optional font assets referenced by
  the TOML; no executable code (decision #4).
- **Dedicated settings view** (full page, section nav) is the home for theme management and all theme settings
  (decisions #5, #6).
- Install/share = **both** paths: in-app import/export dialogs and app-data `themes/` folder drop-in with rescan
  (decision #7).
- Validation = **structural checks + WCAG-style contrast warnings** (warnings only; applying a low-contrast theme
  is allowed) (decision #9).
- **Global scope only**: one active theme at app level (decision #8).
- Extract: **export the active theme only** (decision #10) to a bundle folder (TOML + referenced font assets).
- Apply: theme selection in the settings view; applying updates every themed surface immediately and persists.
- Offline-first: no network access anywhere in the theme pipeline (consistent with project rules).

### Non-Goals

- Executable/code plugins (WASM, scripting) — confirmed out by decision #4 (data folder bundles only).
- Remote theme gallery or any download/fetch of themes.
- Per-document themes — confirmed out by decision #8 (global only).
- Exporting built-in themes as user bundles — confirmed out by decision #10 (active theme only).

## 3. Users and Flows

Primary users: slate-md users wanting a personal/branded look; theme authors distributing theme bundles.

Flows (confirmed after rounds 1–3):

1. **Apply** — open Settings → Appearance → choose theme (card + variant segment) → all themed surfaces update
   live → choice persists. Global scope: one active theme.
2. **Extract** — Settings → Appearance → Export active… → save dialog writes a bundle folder
   (`<name>.slate-theme.toml` + copied font assets) next to the chosen location. Active theme only.
3. **Share** — author exports/edits a bundle and distributes it through any channel (git, chat, gist).
4. **Import** — Settings → Appearance → Import… → file dialog picks a bundle or lone `.toml` → validate
   (structural + contrast warnings) → theme appears in the list → apply.
5. **Drop-in** — place a bundle into app-data `themes/` → rescan on startup and when Settings opens; status line
   reports additions/removals/invalid bundles.
6. **Error** — invalid/incompatible bundle → validation report listing field errors (+ contrast warnings); theme
   not applied; app unaffected; bad drop-ins listed with the same report.

## 4. Screen Inventory

| # | Screen | Purpose | New/Modified | Issues |
|---|--------|---------|--------------|--------|
| 1 | Settings view — Appearance section | theme list / apply / variant / import / export / folder status | New | #69 |
| 2 | Import & export dialogs + validation report | bundle in/out + field-level errors + contrast warnings | New | #70 |
| 3 | All themed surfaces | editor / preview / chrome consume the Theme type | Modified | #68 |

## 5. Per-Screen Design

### 5.0 Theme type & file format (schema sketch)

```toml
# themes/<id>/<name>.slate-theme.toml  (+ optional font files next to it)
schema = 1                      # schema-version integer for forward migrations

[theme]
id   = "nord"                   # stable id used for persistence + bundle dir name
name = "Nord"

[theme.light]                   # variant block; mirrors today's Palette + new surfaces
bg = "#ffffff"  ink = "#1f2937"  ink_dim = "#6b7280"  accent = "#2563eb"
code_bg = "#f3f4f6"  code_ink = "#111827"
pre_bg = "#f8f5f0"  pre_border = "#e7e0d6"
quote_bar = "#d1d5db"  quote_ink = "#4b5563"
border = "#e5e7eb"  table_head_bg = "#f9fafb"

[theme.light.editor]            # editor pane (full-surface scope)
bg = "#…"  fg = "#…"  gutter = "#…"  selection = "#…"  caret = "#…"

[theme.light.chrome]            # app chrome (top bar / explorer / status bar / borders)
bar_bg = "#…"  bar_fg = "#…"  row_hover = "#…"  row_active = "#…"

[theme.light.syntax]            # syntect theme name; falls back to built-in pair if absent
name = "base16-ocean.light"

[theme.light.typography]        # optional; absent = app defaults
body_family = "…"  body_size = 16  mono_family = "…"

[theme.dark]                    # second variant; same keys as [theme.light]
bg = "#1a1c22"  # …

[fonts]                         # optional assets, paths relative to the bundle dir
body = "fonts/Inter-Regular.ttf"
mono = "fonts/JetBrainsMono-Regular.ttf"
```

Rust side: `Theme { schema, id, name, light: Variant, dark: Variant }`, `Variant { palette, editor, chrome, syntax, typography }`;
serde with strict validation + per-field error paths; contrast warnings computed post-parse (WCAG-style ratios on
key pairs: ink/bg, code_ink/code_bg, accent/bg). Built-ins compiled in as `Theme` constants (no parallel constants
remain).

### 5.1 Settings view — Appearance section (decisions #5, #6, #8)

- Purpose: single home for theme management: list, apply, variant switch, import/export, themes-folder status.
- Layout: full-page settings view with left section nav (General / Appearance / Editor / Diagrams / About);
  Appearance holds: Theme cards grid (pair thumbnails + Light/Dark segment per card), action row
  (Import… / Export active… / Open themes folder), folder status line (path · N user themes · last scan),
  Dark-mode section (follow OS toggle + variant override), Typography section.
- Components and behavior: cards show both variants; selecting a card applies immediately (live repaint of all
  surfaces); segment picks variant; one active theme globally (decision #8); invalid bundles never become cards —
  they appear in the validation report; Export exports the active theme only (decision #10).
- States (empty/loading/error/success): empty = built-ins only + hint to import; error = validation report block
  listing bundle path + field errors + contrast warnings; success = card highlight + status line refresh after scan.
- Interaction notes: theme choice persists to app state; OS dark switch flips variant of the active theme without
  changing the chosen theme.
- Mockups: `mockups/theme-settings-view-option-a.html` (chosen), `mockups/theme-picker-option-a.html` (rejected B),
  `mockups/theme-settings-view-option-c.html` (rejected C)

### 5.2 Import & export dialogs + validation report (decisions #7, #9, #10)

- Purpose: guided bundle in/out (dialogs) plus folder drop-in with shared validation and rescan.
- Layout: Import = file dialog scoped to bundles/lone `.toml`; Export = save dialog choosing a destination for the
  bundle folder (active theme only); drop-in = `themes/` folder rescanned at startup and on Settings open; status
  line + report list results.
- Components and behavior: one shared validation routine for both paths — schema version, required fields, color
  format, font paths exist inside bundle — plus WCAG-style contrast warnings (ink/bg, code_ink/code_bg, accent/bg)
  shown as warnings, not blockers (decision #9); report lists per-field errors with paths.
- States (empty/loading/error/success): error = report block (bundle, field, message, warning flag) with
  "Dismiss" and "Re-scan"; success = theme card appears / status line update.
- Interaction notes: export copies referenced font assets into the bundle; import of a lone `.toml` without fonts
  falls back to app-default fonts.
- Mockups: `mockups/theme-install-option-{a,b,c}.html`

## 6. Visual Guidelines

Built-in light/dark hex values in `markdown_render/palette.rs` are the reference baseline for the schema and for
picker thumbnails (the TOML sketch above reuses them verbatim for the light variant). Theme UI chrome follows the
existing slate-md design doc §6 tokens (light default, blue accent `#2563eb`). Contrast warnings reuse the built-in
palette pairs as the reference sanity baseline.

## 7. Decision Log

| # | Decision | Options | Choice | Rationale | Mockups | Date |
|---|----------|---------|--------|-----------|---------|------|
| 1 | Themed surface scope | A full surface / B document-only / C colors-only | A — full surface (editor+syntax+preview+chrome+typography) | user: coherent branding everywhere; accepts wider schema | theme-surface-option-{a,b,c}.html | 2026-12-23 |
| 2 | Dark mode model | A light+dark pair per theme / B flat variants + dark flag | A — pair per theme; app toggle & OS dark pick the variant | variant coherence; existing toggle semantics preserved | theme-pairing-option-{a,b}.html | 2026-12-23 |
| 3 | Theme file format | JSON / TOML / JSONC | TOML (`.slate-theme.toml`) | comments allowed; human-author friendly | — | 2026-12-23 |
| 4 | Plugin boundary | data-only / data+font folder bundle / code API (WASM) | data + font assets folder bundle | no executable code (offline-first, security); fonts optional per theme | — | 2026-12-23 |
| 5 | Settings view for theme config | none / side panel / dedicated settings view | a settings view for theme configuration must exist (shape in #6) | user directive 2026-12-23: "이것을 설정하기 위한 settings view가 있어야 될듯" | round-2 mockups | 2026-12-23 |
| 6 | Settings view shape | A dedicated full page + section nav / B side panel / C modal + status-bar chip | A — dedicated settings view | room for theme management + future sections; management shouldn't crowd editor | theme-settings-view-option-a.html | 2026-12-23 |
| 7 | Install/share flow | A dialogs only / B folder drop-in only / C both | C — both | guided flow for casual users + zero-click drop-in for power users; one shared validation | theme-install-option-{a,b,c}.html | 2026-12-23 |
| 8 | Theme scope | global only / per-document override | global only — one active theme | matches current toggle level; simplest persistence | — | 2026-12-23 |
| 9 | Validation strictness | structural only / structural + contrast warnings / structural + hard block | structural + WCAG-style contrast warnings (apply allowed) | catches unreadable themes without rejecting author intent | — | 2026-12-23 |
| 10 | Export scope | active only / active + built-ins | active theme only | built-ins ship with the app; exporting them adds little | — | 2026-12-23 |

## 8. Open Questions

- None — all resolved in interview rounds 1–3 (2026-12-23).

## 9. Registered Issues

| # | Issue | Title | URL |
|---|-------|-------|-----|
| 1 | #67 | feat(theme): Theme type + TOML schema + validation | https://github.com/fritzprix/slate-md/issues/67 |
| 2 | #68 | feat(theme): apply Theme type to all surfaces | https://github.com/fritzprix/slate-md/issues/68 |
| 3 | #69 | feat(ui): settings view with Appearance section | https://github.com/fritzprix/slate-md/issues/69 |
| 4 | #70 | feat(theme): import/export dialogs + themes-folder rescan + validation report | https://github.com/fritzprix/slate-md/issues/70 |

## Change Log

- v0.1 2026-12-23 — initial draft (Phase 1 grasp: requirement + codebase survey)
- v0.2 2026-12-23 — round 1 decisions recorded (#1 surface, #2 pairing, #3 TOML, #4 folder bundle); schema sketch §5.0 added
- v0.3 2026-12-23 — round 2 decisions recorded (#5 settings view required, #6 dedicated view, #7 both install paths); §5.1/§5.2 drafted
- v0.4 2026-12-23 — round 3 decisions recorded (#8 global scope, #9 contrast warnings, #10 export active only); open questions cleared; §5 finalized
- v0.5 2026-12-23 — document confirmed by user; implementation issues #67–#70 registered (§9)

## Appendix A — Maintainer review findings (2026-12-23, issues held)

Issues #67–#70 are NOT to be approved until a minimal-spec rework lands (verified against main `174f277`):

1. `designs/` (this doc + mockups) is untracked locally — references in #67–#70 do not resolve on GitHub.
2. Editor syntax coloring is gpui-component semantic `HighlightTheme`, not syntect (only preview fences use
   syntect ThemeSet, `markdown_render/code.rs:144-147`) — a syntect theme name cannot drive the editor;
   an editor semantic color table (or separate preview/editor syntax split) must be decided.
3. Built-in dark chrome/editor values are undefined: light-only constants (`app/chrome.rs:7-38`), startup pins
   `ThemeMode::Light` (`main.rs:51`), OS-follow deliberately off (#31, `app/explorer.rs:92-94`), figure cards
   fixed white (`markdown_render/blocks.rs:169,183`).
4. #68 too large for one PR (split 3–4); missing #71 PreviewView notify + #63 config-dir integrations; platform
   gaps: Windows dialog file-vs-folder, no font-unload API (`text_system.rs:304`), OnceLock serif (`code.rs:16-18`).
5. UX: optional dark variant with built-in fallback (single-mood themes); lighter switcher than full-page
   5-section settings with a decided entry point; single dark-mode control precedence; built-in duplication flow
   (export any theme or "duplicate built-in"); import copy-into-themes vs reference + ID collisions; delete/
   reload + pre-apply preview; body_size scaling must scale heading ladder + COL_MAX or be rejected.

Rework trigger: after #63, #71, #72 merge → v0.6 minimal spec (built-in dark + simple schema + lightweight
switcher), import/export/fonts as phase 2. Supersede or reissue #67–#70 then.
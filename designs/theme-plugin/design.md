# Theme Plugin System — Design Document

- status: confirmed (v0.6 minimal-spec rework)
- version: 0.6
- feature-slug: theme-plugin
- created: 2026-12-23
- updated: 2026-12-24
- verified-against: main `68b21dd`
- source-issue: user task text (2026-12-23, no GitHub issue yet): "사용자 theme plugin이 가능하도록 theme을 정의하는 타입을 정의하고 이를 추출 공유 적용할 수 있도록"

## 1. Requirement Summary

User request: define a **theme definition type** that makes **user theme plugins** possible, so themes can be
**extracted (exported), shared (imported/distributed), and applied**.

Codebase survey (main `68b21dd`, 2026-12-24 — supersedes the v0.5 survey at `174f277`) — current theme model:

- Preview theme = two hardcoded variants: `src/markdown_render/palette.rs` `Palette` (13 hex `u32` color fields +
  `dark: bool`; struct `:10-32`, `light()` `:39`, `dark()` `:59`, `for_theme(dark)` `:78`).
- App chrome colors are **light-only** constants (`src/app/chrome.rs:9-38` — 14 constants, no dark values).
- Explorer open-row tint: built-in pair (`src/app/explorer.rs:9` `OPEN_ROW_TINT` `#dbeafe`, `:17` `OPEN_ROW_TINT_DARK`
  `#1e3a5f`, selected `:99-109`).
- Editor syntax: app-side semantic highlighter (`src/editor_highlight.rs`, issue #72 — module doc `:1-26`, factory
  `:66-70`) resolving highlight names through gpui-component's `HighlightStyleResolver` (`resolve_styles`
  `:308-336`); colors come from the gpui-component semantic `HighlightTheme`/`HighlightThemeStyle`
  (gpui-component-1.0.0 `src/highlighter/registry.rs:468-530`), **not** from a syntect theme name.
- Preview fenced code: syntect `ThemeSet` (`src/markdown_render/code.rs:49-53`), base16-ocean pair selected by the
  `dark` flag (`:144-152`), memoized runs keyed by (token, ink, dark, content hash) (`:76-86`, `highlighted_runs`
  `:106-131`).
- Figure cards: fixed white card + theme-aware 1px border (`src/markdown_render/blocks.rs:186-204`).
- Single theme source (issue #31): `Theme::global(cx).mode.is_dark()` (`src/app.rs:694-697`; also
  `src/app/panes.rs:36`, `src/app/preview_view.rs:198`).
- Startup pins light: `Theme::change(ThemeMode::Light, None, cx)` (`src/main.rs:47-54`, decision #7). **No runtime
  toggle exists** — `ThemeMode::Dark` is never set anywhere in `src/`; the dark values are plumbed but unreachable.
- gpui-component already ships theme machinery the app does not use yet: `ThemeRegistry` with directory watching
  (`watch_dir`, gpui-component-1.0.0 `src/theme/registry.rs:112`; `*.json` scan `:282`; `load_themes_from_str`
  `:178`), the serde-JSON `ThemeConfig` schema (`src/theme/schema.rs:40`, `highlight` field `:86`), and
  `Theme.highlight_theme` (`src/theme/mod.rs:162-174`, field `:170`; `Theme::change` `:419`).
- Config-dir helper exists (issue #63): `src/recent.rs:104` `config_dir()`, used for recent folders
  (`src/app.rs:269`).
- No serialization, no user-theme storage, no theme picker beyond the (unwired) light/dark flag.

Implication: introduce a serializable, schema-versioned, **minimal** `Theme` type as the single source of truth for
the preview + chrome + editor surfaces; migrate the built-in light/dark themes to instances of it — defining the
missing built-in **dark** chrome/editor values — add a lightweight mode-bar variant switcher with persistence, and
defer import/export/typography to phase 2 (§7).

## 2. v0.6 Minimal Scope

Rework trigger (Appendix A): "after #63, #71, #72 merge → v0.6 minimal spec (built-in dark + simple schema +
lightweight switcher), import/export/fonts as phase 2. Supersede or reissue #67–#70 then." All three issues merged
(2026-12-24) — this rework lands that spec.

### Goals (v0.6)

- **Simple schema** (decision #11): `Theme { schema, id, name, light, dark? }`; each variant carries four optional
  surface blocks — **preview palette** (13 keys mirroring `Palette`), **chrome** (12 themed keys mirroring the
  `chrome.rs` constants), **minimal editor colors** (gpui-component `HighlightThemeStyle` `editor.*` keys), and the
  **editor syntax semantic color table** (gpui-component syntax names).
- **Optional dark variant with built-in fallback** (decision #12): a missing block resolves to the built-in value
  for the active variant, so single-mood (light-only) themes still render a complete built-in dark.
- TOML `.slate-theme.toml`, **single file, no font assets** (decision #11; amends v0.5 decision #4's font bundle).
- **Built-in dark value pass** (decision #14): concrete dark chrome values (§4.1, derived from `Palette::dark()`);
  built-in dark editor/syntax = gpui-component default dark (§4.2); built-in dark preview = existing
  `Palette::dark()` (§4.3).
- **Editor syntax as a semantic color table, separate from preview syntect names** (decision #13, §5).
- **Lightweight mode-bar switcher**: a single Light|Dark variant segment (decision #16, §6.1) — replaces v0.5's
  full-page settings view (decisions #5/#6 superseded).
- **Persistence**: active theme id + variant in the config dir (issue #63 helper, §6.3).
- Structural validation + WCAG-style contrast warnings, warnings only (decision #9 carried).
- **Global scope**: one active theme (decision #8 carried).
- Offline-first: no network access anywhere in the theme pipeline.

### Non-Goals (v0.6 → phase 2, §7)

- Import/export dialogs, themes-folder rescan, and the management flows (export any card, duplicate built-in,
  delete, reload, pre-apply preview, import copy with ID-collision suffix) — tracked as #83.
- Typography: font families, `body_size`, font assets (decisions #11, #17).
- User preview-fence syntax names (syntect) — preview keeps the built-in base16-ocean pair (decision #13).
- Full-page settings view (superseded by the mode-bar segment, decision #16).
- Executable/code plugins, remote theme gallery, per-document themes (carried from v0.5).
- Theming the explorer open-row tint or the figure-card fill (documented exceptions, §4.4).

## 3. Theme Schema (Minimal)

### 3.1 File format (TOML)

```toml
# <id>.slate-theme.toml — v0.6 minimal theme; single file, no font assets
schema = 1
id   = "nord"
name = "Nord"

[light]                  # required mood
[light.preview]          # optional; absent → built-in light preview (Palette::light())
bg = "#ffffff"  ink = "#1f2937"  ink_dim = "#6b7280"  accent = "#2563eb"
code_bg = "#f3f4f6"  code_ink = "#111827"
pre_bg = "#f8f5f0"  pre_border = "#e7e0d6"
quote_bar = "#d1d5db"  quote_ink = "#4b5563"
border = "#e5e7eb"  table_head_bg = "#f9fafb"

[light.chrome]           # optional; absent → built-in light chrome (§4.1)
panel_bg = "#fafafa"  surface = "#ffffff"  hairline = "#e5e7eb"
control_border = "#d1d5db"  ink = "#374151"  muted = "#9ca3af"
hover_wash = "#f3f4f6"  keycap_bg = "#f9fafb"  keycap_fg = "#6b7280"
accent = "#2563eb"  active_keycap_bg = "#1d4ed8"
active_keycap_fg = "#dbeafe"  active_keycap_border = "#93c5fd"

[light.editor]           # optional; gpui-component HighlightThemeStyle editor.* keys
background = "#ffffff"  foreground = "#1f2937"
active_line = "#f3f4f6"  line_number = "#9ca3af"
gutter_background = "#fafafa"

[light.syntax]           # optional; EDITOR-only semantic color table (§5)
comment = "#6b7280"  keyword = "#2563eb"  string = "#059669"
number = "#b45309"  type = "#7c3aed"  function = "#2563eb"
# full key list = gpui-component syntax names (syntect_backend.rs:148-265):
# comment, comment.doc, string, string.escape, string.regex, number, boolean,
# constant, operator, preproc, keyword, type, function, tag, attribute, label,
# title, variable, variable.special, property, emphasis, emphasis.strong,
# link_uri, text.literal, punctuation.list_marker, punctuation.bracket,
# punctuation.delimiter, punctuation

[dark]                   # optional — absent or partial → built-in dark fallback (decision #12)
[dark.preview]
bg = "#1a1c22"  # ... same keys as [light.preview]
```

Rules:

- `schema` is a required version integer; unknown or missing → reject with a clear message.
- `[light]` is required; `[dark]` is optional. Within a variant, **all four surface blocks are optional** — a
  missing block falls back to the built-in value *for the active variant* (per-block fallback, decision #12).
- Colors are `#rrggbb`; validation reports per-field error paths; WCAG-style contrast warnings (ink/bg,
  code_ink/code_bg, accent/bg) are warnings, never blockers (decision #9 carried).
- **No typography, font, or `body_size` keys in v0.6** (phase 2, §7; decision #11).

### 3.2 Rust types

`Theme { schema, id, name, light: Variant, dark: Option<Variant> }`;
`Variant { preview: Option<Preview>, chrome: Option<Chrome>, editor: Option<Editor>, syntax: Option<Syntax> }`;
serde with strict validation. Built-in light **and** dark compile as `Theme` constants (including the built-in dark
chrome values, §4.1) — after migration no parallel color constants remain.

### 3.3 Resolution rules (apply time, active variant `v ∈ {light, dark}`)

- preview: `theme.v.preview` else built-in `Palette::light()` / `Palette::dark()` (`palette.rs:39,59`)
- chrome: `theme.v.chrome` else built-in light chrome (`chrome.rs:9-38`) / built-in dark chrome table (§4.1)
- editor + syntax: start from the gpui-component default `HighlightTheme` for `v`
  (`HighlightTheme::default_light/dark()`, gpui-component-1.0.0 `src/highlighter/registry.rs:513-527`), then
  override **key-by-key** from `theme.v.editor` / `theme.v.syntax`
- explorer open-row tint: built-in pair (exception, §4.4)
- figure cards: fixed white + themed border (policy, §4.4)
- preview fence syntax: built-in base16-ocean pair by `v` (`code.rs:144-152`) — **never** themed in v0.6

## 4. Built-in Dark Value Pass

v0.5 left built-in dark chrome/editor undefined (Appendix A finding 3). v0.6 closes the pass:

### 4.1 Chrome dark values (derived from `Palette::dark()`, `palette.rs:59-72`)

| chrome key | light (`chrome.rs`) | built-in dark | source |
|---|---|---|---|
| panel_bg | `#fafafa` (`:19`) | `#1a1c22` | `dark().bg` |
| surface | `#ffffff` (`:25`) | `#22262e` | `dark().table_head_bg` (elevated surface) |
| ink | `#374151` (`:27`) | `#e5e7eb` | `dark().ink` |
| muted | `#9ca3af` (`:35`) | `#9ca3af` | `dark().ink_dim` (identical) |
| hairline | `#e5e7eb` (`:21`) | `#2e3340` | `dark().border` |
| control_border | `#d1d5db` (`:23`) | `#4b5563` | `dark().quote_bar` |
| hover_wash | `#f3f4f6` (`:29`) | `#262a33` | `dark().code_bg` |
| keycap_bg | `#f9fafb` (`:31`) | `#262a33` | `dark().code_bg` |
| keycap_fg | `#6b7280` (`:33`) | `#9ca3af` | `dark().ink_dim` |
| accent | `#2563eb` (`:9`) | `#2563eb` | **unchanged** — chrome accent sits behind white text (mode-button active fill, `chrome.rs:173-175`); `#60a5fa` would fail contrast. Preview links use `preview.accent` (`#60a5fa` dark) instead |
| active_keycap_bg | `#1d4ed8` (`:11`) | `#1d4ed8` | unchanged (keeps `#dbeafe` fg contrast) |
| active_keycap_fg | `#dbeafe` (`:13`) | `#dbeafe` | unchanged |
| active_keycap_border | `#93c5fd` (`:15`) | `#60a5fa` | `dark().accent` |

Built-in, **not** themed in v0.6: `DIRTY_AMBER` `#f59e0b` (`:17`), `BACKDROP` `0x00000066` (`:38`).

### 4.2 Editor dark values

Built-in dark editor + syntax = the gpui-component default dark theme (`HighlightTheme::default_dark()`,
gpui-component-1.0.0 `src/highlighter/registry.rs:521-524`, plus the `ThemeConfig` dark defaults). No new
slate-side values: the component already ships a complete dark set; a theme's `editor`/`syntax` blocks override it
per key (§3.3).

### 4.3 Preview dark values

The existing `Palette::dark()` (`palette.rs:59-72`) — already complete; migrates into the built-in dark `Theme`
constant byte-identically.

### 4.4 Figure-card policy (decision #15)

Figure cards (Mermaid, PlantUML, display-math PNGs) stay on a **fixed white card on both variants**, with the
theme-aware 1px border:

- Rationale (code comment, `src/markdown_render/blocks.rs:186-189`): the render engines emit dark-ink PNGs with
  transparent backgrounds, so the white card keeps them readable on both themes **and** keeps the render cache
  theme-independent.
- Implementation: white fill `:200`, border via `ctx.pal.border` `:197` (already theme-aware).
- v0.6 exception: the figure-card fill is **not** themed; revisit in phase 2 (§7).
- The explorer open-row tint is likewise a built-in pair, not themed in v0.6 (`src/app/explorer.rs:9,17,99-109`).

## 5. Two Syntax Systems (Editor vs Preview)

Appendix A finding 2: editor syntax coloring is gpui-component semantic `HighlightTheme`, not syntect. v0.6 keeps
the two systems strictly separate (decision #13):

| | Editor (source pane) | Preview (fenced code) |
|---|---|---|
| Engine | app-side highlighter (`src/editor_highlight.rs`, issue #72): syntect parse → semantic highlight names | syntect `ThemeSet` styling (`src/markdown_render/code.rs:49-53`) |
| Colors | gpui-component semantic table `HighlightThemeStyle.syntax` (Zed-compatible names — `keyword`, `string`, `comment`, `type`, `function`, `property`, …; mapping `syntect_backend.rs:148-265`) resolved via `HighlightStyleResolver` (`src/editor_highlight.rs:308-336`) | syntect theme name — built-in `base16-ocean.light` / `base16-ocean.dark` pair selected by the variant (`code.rs:144-152`) |
| Themed by | the theme's `[*.syntax]` semantic table (v0.6) | **never** in v0.6 (built-in pair only); user syntect names → phase 2 (§7) |
| Cache | editor highlight runs, invalidated on theme switch (issue #81) | memoized runs keyed by (token, ink, dark, content hash) — `code.rs:76-86,106-131` |

Schema consequence: `[syntax]` keys are gpui-component **semantic names**, never syntect theme names; the two
systems share no keys and no resolution path.

## 6. Switcher, Persistence, Repaint

### 6.1 Mode-bar variant segment (decision #16)

- The mode bar (`src/app/chrome.rs:130-156` — 46px bar, centered ViewMode buttons) gains a **Light|Dark variant
  segment on the right**: the decided, lightweight entry point that replaces v0.5's full-page settings view
  (decisions #5/#6 superseded; Appendix A finding 5).
- The ViewMode buttons (`src/view_mode.rs`, `src/app/chrome.rs:158-186`) stay untouched; the segment is visually
  distinct (a variant control, not a view mode).
- The segment sets the gpui-component `ThemeMode` — preserving issue #31's single theme source
  (`src/app.rs:694-697`).

### 6.2 Single-control precedence

- The segment is the **only** dark-mode control in v0.6: no follow-OS (issue #31 invariant —
  `src/app/explorer.rs:103-104`), no settings-view toggle, no per-theme override control.
- A theme without a dark block + Dark selected → built-in dark values (decision #12 fallback); the control never
  disables itself.

### 6.3 Persistence

- Active theme id + variant persist to the config dir (`src/recent.rs:104` `config_dir()`; precedent: recent
  folders `src/app.rs:269`, issue #63), e.g. `<config>/theme-state.toml`.
- Startup: restore the persisted state; with no state present, keep the current Light pin (`src/main.rs:47-54`).

### 6.4 Repaint wiring

- A switch notifies the app + `PreviewView` (issue #71 machinery — `src/app/preview_view.rs:198` reads the variant
  per render).
- The preview fence highlight cache already keys on the variant (`code.rs:76-86`); user-theme switches must add
  theme identity to the cache key (implementation requirement — issues #80/#81).
- Editor highlight runs invalidate on theme switch (issue #81).
- Chrome reads per frame → repaint follows the notify.

## 7. Phase 2 Backlog (Out of v0.6 Scope)

Tracked as **#83** (reissue of #70). Flows + constraints carried from Appendix A findings 4–5:

**Management**: export **any** theme card (amends decision #10 "active only"); duplicate built-in → editable user
copy; delete user themes; reload/rescan (candidate ride: gpui-component `ThemeRegistry::watch_dir`,
gpui-component-1.0.0 `src/theme/registry.rs:112`, `*.json` scan `:282` — a format bridge is needed since slate
themes are TOML); import as **copy** into the themes dir with ID-collision suffix (`nord` → `nord-2`),
reference-vs-copy resolved as copy; pre-apply preview (hover/preview before commit).

**Typography** (decisions #11, #17): `body_size` must scale the heading ladder **and** `COL_MAX`
(`src/markdown_render/palette.rs:90`) or be rejected. Font embedding is blocked by: gpui `add_fonts` has **no
unload** counterpart (gpui-0.3.0 `src/text_system.rs:303-310`); the `OnceLock` serif (`src/markdown_render/code.rs:17`)
blocks runtime family swap. `ThemeConfig` already declares `font.size` / `font.family` / `mono_font.*` fields for
the future bridge (gpui-component-1.0.0 `src/theme/schema.rs:48-66`).

**Platform**: Windows file dialog file-vs-folder pick for bundle import. **Preview fences**: user syntect theme
names (separate from the editor semantic table — decision #13). **Figure cards**: policy revisit (§4.4).

## 8. Decision Log

| # | Decision | Options | Choice | Rationale | Date | v0.6 status |
|---|----------|---------|--------|-----------|------|-------------|
| 1 | Themed surface scope | A full surface / B document-only / C colors-only | A — full surface | user: coherent branding everywhere | 2026-12-23 | amended → #11 |
| 2 | Dark mode model | A light+dark pair / B flat variants + dark flag | A — pair per theme | variant coherence | 2026-12-23 | amended → #12 |
| 3 | Theme file format | JSON / TOML / JSONC | TOML (`.slate-theme.toml`) | comments allowed; human-author friendly | 2026-12-23 | kept |
| 4 | Plugin boundary | data-only / data+font bundle / code API | data + font assets folder bundle | no executable code | 2026-12-23 | amended → #11 (single file; fonts phase 2) |
| 5 | Settings view for theme config | none / side panel / dedicated settings view | a settings view must exist | user directive 2026-12-23 | 2026-12-23 | superseded → #16 |
| 6 | Settings view shape | A dedicated page + nav / B side panel / C modal | A — dedicated settings view | room for management | 2026-12-23 | superseded → #16 |
| 7 | Install/share flow | A dialogs / B drop-in / C both | C — both | casual + power users | 2026-12-23 | deferred → phase 2 (#83) |
| 8 | Theme scope | global / per-document | global only — one active theme | simplest persistence | 2026-12-23 | kept |
| 9 | Validation strictness | structural / + contrast warnings / hard block | structural + WCAG-style warnings (apply allowed) | catch unreadable themes without rejecting author intent | 2026-12-23 | kept |
| 10 | Export scope | active only / active + built-ins | active theme only | built-ins ship with the app | 2026-12-23 | amended → phase 2: export any |
| 11 | v0.6 minimal surface | full v0.5 scope / minimal | preview + chrome + editor + editor-syntax; typography/fonts/body_size → phase 2 | Appendix A rework trigger | 2026-12-24 | new |
| 12 | Dark variant model | required pair / optional + fallback | optional dark; per-block built-in fallback | single-mood themes; Dark always renders something complete | 2026-12-24 | new |
| 13 | Editor syntax model | syntect theme name / semantic color table | semantic color table (gpui-component `HighlightThemeStyle.syntax`), separate from preview syntect names | editor is semantic, not syntect (Appendix A #2); preview keeps the base16-ocean pair | 2026-12-24 | new |
| 14 | Built-in dark values | undefined / derived pass | chrome dark derived from `Palette::dark()` (§4.1); editor dark = component default (§4.2) | closes Appendix A #3; chrome accent stays `#2563eb` for white-text contrast | 2026-12-24 | new |
| 15 | Figure-card policy | themed / fixed white | fixed white card + themed border on both variants; phase-2 revisit | dark-ink transparent PNGs; theme-independent render cache | 2026-12-24 | new |
| 16 | Theme control | full settings view / mode-bar segment | mode-bar Light\|Dark variant segment — the single control; OS-follow stays off (#31) | Appendix A #5: lighter switcher with a decided entry point | 2026-12-24 | new |
| 17 | gpui-component integration | parallel system / build on component | build on component: `HighlightThemeStyle` per-key overrides; `ThemeRegistry` reserved for phase 2 | no parallel editor-color system; future drop-in theme dir | 2026-12-24 | new |

## 9. Issue Map (v0.6 Reissues)

| New | Title | Replaces | Blocked by (native) |
|-----|-------|----------|---------------------|
| #79 | feat(theme): minimal Theme type + TOML schema + validation + built-in dark values | #67 | — |
| #80 | feat(theme): apply active theme to preview palette + chrome | #68 (1/3) | #79 |
| #81 | feat(theme): apply editor colors + semantic syntax table via HighlightTheme | #68 (2/3) | #79 |
| #82 | feat(ui): mode-bar Light/Dark variant segment + theme persistence + repaint wiring | #68 (3/3), #69 | #80, #81 |
| #83 | feat(theme) [phase 2]: import/export + theme management flows | #70 | #79–#82 |

Old issues #67–#70 were closed (not planned) with supersede comments on 2026-12-24. Blocked-by links are native
GitHub issue dependencies. None of #79–#83 carries `approved` yet — maintainer approval gates the devloops worker
(Appendix A held the old issues until this rework landed; the rework has now landed).

## Change Log

- v0.1 2026-12-23 — initial draft (Phase 1 grasp: requirement + codebase survey)
- v0.2 2026-12-23 — round 1 decisions recorded (#1 surface, #2 pairing, #3 TOML, #4 folder bundle); schema sketch §5.0 added
- v0.3 2026-12-23 — round 2 decisions recorded (#5 settings view required, #6 dedicated view, #7 both install paths); §5.1/§5.2 drafted
- v0.4 2026-12-23 — round 3 decisions recorded (#8 global scope, #9 contrast warnings, #10 export active only); open questions cleared; §5 finalized
- v0.5 2026-12-23 — document confirmed by user; implementation issues #67–#70 registered (§9)
- v0.6 2026-12-24 — minimal-spec rework per Appendix A (trigger met: #63/#71/#72 merged): scope reduced to preview + chrome + editor + editor-syntax (§2, decision #11); optional dark variant with per-block built-in fallback (§3, #12); built-in dark value pass incl. chrome dark table + figure-card policy (§4, #14, #15); editor-vs-preview syntax separation (§5, #13); mode-bar Light|Dark segment replaces the settings view (§6, #16); gpui-component integration strategy (#17); typography/fonts/import-export/management → phase 2 (§7); #67–#70 superseded by #79–#83 with native blocked_by (§9); Appendix B resolution map added; survey re-verified against main `68b21dd`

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

## Appendix B — v0.6 rework resolution (2026-12-24)

| Appendix A finding | Resolution |
|---|---|
| 1. `designs/` untracked — issue references do not resolve on GitHub | Resolved upstream: `designs/theme-plugin/` (doc + 12 mockups) is tracked on main since `b3c8294`. All issue citations re-verified against main `68b21dd` and point at tracked `src/` files |
| 2. Editor syntax is semantic `HighlightTheme`, not syntect | Decision #13 + §5: editor = semantic color table (`HighlightThemeStyle.syntax`, `src/editor_highlight.rs`), preview = syntect base16-ocean pair (`code.rs:144-152`); the schema keeps the two systems separate (`[syntax]` keys are semantic names only) |
| 3. Built-in dark chrome/editor undefined; figure cards fixed white | §4 value pass: chrome dark table (§4.1, derived from `Palette::dark()`, chrome accent kept `#2563eb` for white-text contrast `chrome.rs:173-175`); editor dark = gpui-component default dark (§4.2); figure-card policy documented (§4.4, decision #15); OS-follow stays off (#31 invariant, §6.2) |
| 4. #68 too large; missing #71/#63 integrations; platform gaps | #68 split 3-way → #80/#81/#82; #71 `PreviewView` notify + #63 `config_dir()` integrated in §6.3/§6.4 (both merged before this rework); platform gaps (Windows dialog file-vs-folder, font-unload `text_system.rs:303-310`, OnceLock serif `code.rs:17`) recorded in §7 for phase 2 (#83) |
| 5. UX: optional dark + fallback; lighter switcher; single dark control; duplication; import collisions; delete/reload + pre-apply preview; body_size scaling | §3 + decision #12: optional dark, per-block built-in fallback; §6.1 + decision #16: mode-bar Light\|Dark segment (decided entry point) replaces the settings view; §6.2: single control, no OS-follow; §7 (decision #11/#17, #83): export any card, duplicate built-in, delete, reload (`ThemeRegistry::watch_dir` candidate), import copy with ID-collision suffix, pre-apply preview; body_size must scale heading ladder + `COL_MAX` (`palette.rs:90`) or be rejected |
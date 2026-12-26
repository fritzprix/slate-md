# Themed Diagram Rendering & PDF Export — Design Document

- status: confirmed
- version: 1.1
- feature-slug: render-theming-pdf
- created: 2026-12-26
- updated: 2026-12-26
- verified-against: main `20203fb`
- source-issue: user task text (2026-12-26, no GitHub issue yet):
  1. "render view의 mermaid, plantuml 렌더링 결과물 png이 theme을 따를 수 있도록함"
     (make Mermaid / PlantUML rendered PNGs in the render view follow the active theme)
  2. "pdf 추출 기능" (PDF export feature)

## 1. Requirement Summary

Two cohesive upgrades to slate-md's render view and output pipeline:

1. **Theme-following rendered surfaces (Mermaid, PlantUML, LaTeX math)**:
   Previously all three engines emitted dark-ink, transparent-background PNGs
   displayed on a fixed white card (`#FFFFFF`), keeping the render cache
   theme-independent. With this design, Mermaid, PlantUML, and LaTeX math PNGs
   follow the active theme's full color palette (`accent` / `ink` / `border` /
   `bg`), while respecting explicit theme directives written inside a diagram
   source. Figure cards and the diagram zoom viewer adopt the active theme
   seamlessly so switching Light ↔ Dark produces zero white flash.
2. **PDF export**:
   Export the currently open Markdown document in its rendered form (text,
   headings, lists, tables, code blocks, themed/print-light Mermaid & PlantUML
   diagrams, and LaTeX math) to a `.pdf` file, 100% offline and toolchain-free.
   Triggered via a new `PDF ▾` button in the mode bar (matching the `Themes`
   picker interaction) and mirrored in `File ▸ Export PDF…` (`⇧⌘E` /
   `Ctrl+Shift+E`), defaulting to a print-friendly light theme.

### Codebase Survey (main `20203fb`)

| Surface | Engine / Module | Current Entry | Cache Key | Current State |
|---|---|---|---|---|
| Mermaid | `merman` 0.13.1 | `src/surfaces.rs` → `renderer.render_png(source)` | SHA-256(kind tag + source) | Theme-blind |
| Math (inline/display) | `latex-rust` 3.0.3 | `src/surfaces.rs` → `latex_to_png(source, font, &options)` | SHA-256(kind tag + source) | Theme-blind |
| PlantUML (native) | `plantuml-core` 0.6.1 + `resvg` 0.49 | `src/plantuml/native.rs` → SVG → PNG | SHA-256(source + `RenderConfig{smetana}`) | Theme-blind |
| PlantUML (JVM fallback) | `java -jar plantuml.jar -pipe -tpng` | `src/plantuml/daemon.rs` | same | Theme-blind |
| Figure card | `src/markdown_render/blocks.rs` `figure_card()` | fixed `bg(rgb(0xFFFFFF))` + `pal.border` | — | Fixed white |
| Zoom viewer | `src/app/zoom_viewer.rs` | `ZOOM_BACKDROP = 0x1118278C`, `keycap_bg` bar, `c.surface` body | — | Uses `c.surface` instead of `Palette.bg` |
| Theme model | `src/theme.rs` (`Theme`, `Preview` 12 keys, `VariantKind`) | `Palette::for_variant(kind)` | — | Active source ready |
| Menu & mode bar | `src/app/chrome.rs`, `src/app/file_menu.rs` | 30px menu bar (`File`) + 46px mode bar (`[Themes] [Light\|Dark] [⚙]`) | — | Ready to extend |
| Shared toast | `src/app/chrome.rs` (lines 848–1045), `src/app.rs` (line 1230) | `ToastNotice`, `ToastAction::{Undo}`, `show_toast`, `show_undo_toast`, 16px bottom-right, painted last (above modals) | — | Extend in place (do not duplicate) |
| UI state persistence | `src/ui_state.rs` | `UiState { reading_width }` with `#[serde(deny_unknown_fields)]` | — | New fields require `#[serde(default)]` |
| PDF | — | none (`grep pdf` → 0 hits in `src/`) | — | New feature |

### Verified Engine APIs

- **merman 0.13.1** (vendored):
  - `Renderer::builder().with_native_theme(ThemeSelection)` / `SvgRequest::with_native_theme(...)` + `.with_background(Color)`
  - `ThemeSelection::document(ThemeDocument, Option<Appearance>)` + `.with_precedence(ThemePrecedence::Source)`
  - `PngRequest::with_svg(...)` + `renderer.render_png_with(source, request)`
  - Supports custom compiled themes via `ThemeCompiler` + `ThemeDocument` JSON schema v2
  - Supports `render_pdf` / `PdfRequest` for vector Mermaid PDF if desired (optional optimization; raster PNG embed is the baseline)
- **plantuml-core 0.6.1** (vendored):
  - `render(source)` honors `skinparam` directives (`BackgroundColor`, `FontColor`, `BorderColor`, `ArrowColor`, etc.) and `!theme <name>` (40+ bundled themes via `tim::resolver`)
  - Theme styling can be injected immediately after `@start...` (same pattern as `!pragma layout smetana` in `src/plantuml/smetana.rs`)
- **latex-rust 3.0.3** (vendored):
  - `PngOptions` exposes `color: Color` (default glyph fill) and `background: PngBackground` (`Transparent`), plus `font_size_pt`, `dpi`, `display`

## 2. Goals and Non-Goals

### Goals

- Full active-theme color mapping for Mermaid (`ThemeDocument`) and PlantUML (`skinparam` injection) — custom user themes visibly drive diagram colors (Decision #1).
- Active-theme `ink` coloring on transparent background for inline and display LaTeX math (Decision #3).
- Source-directive precedence: explicit diagram theme directives (`%%{init:...}%%`, `!theme`, `skinparam`) are honored; host theme applies only when absent (Decision #4).
- Seamless figure card (`pal.bg` + 1px `pal.border`) and theme-matching zoom viewer canvas with zero white flash on Dark switch (Decision #6).
- Per-theme bounded LRU render cache so toggling Light ↔ Dark or switching back to a recent theme displays immediately without re-rendering (Decision #7).
- Offline, pure-Rust PDF export of the current rendered document with mode-bar `PDF ▾` popover + `File ▸ Export PDF…` (`⇧⌘E`), print-light default, headers/footers off by default, and bottom-right completion/error toast (Decisions #2, #5, #8).
- Preserve all repo constraints: offline-first, deterministic, toolchain-free build (no C toolchain / no browser / no network), no panics in UI paths.

### Non-Goals

- Changing the Markdown parser or inline editor behavior.
- Batch/multi-file PDF export or folder-to-PDF bundling.
- Formats other than PDF (HTML/DOCX/EPUB).
- Remote/cloud rendering services or headless Chromium/wkhtmltopdf dependencies.
- Making syntax-highlighted code blocks adopt custom user-theme syntect palettes (owned by `theme-plugin` design doc decision #13).
- Adding a full-screen print preview modal (Option A was rejected in favor of Option C's compact popover).

## 3. Users and Flows

### Flow 1 — Reading & switching themes with diagrams and math
1. User opens a Markdown file containing Mermaid, PlantUML, and LaTeX math.
2. App derives a `DiagramTheme` struct from the active `Palette` (colors: `bg`, `ink`, `ink_dim`, `accent`, `pre_bg`, `border`, `dark`).
3. Worker renders each surface with the derived style **unless** the source already declares a theme directive (Decision #4).
4. Results are stored in the bounded LRU cache keyed by `(surface kind, source hash, theme hash)`.
5. User switches Light ↔ Dark (or picks a custom `.slate-theme.toml`).
   - Already-cached variant/theme PNGs appear **immediately**.
   - Uncached entries render on the background worker; while pending, existing card chrome stays themed (no white flash).
6. User clicks a diagram → zoom viewer opens with the same themed PNG on a `pal.bg` canvas.

### Flow 2 — Exporting the current document to PDF
1. User clicks `PDF ▾` in the mode bar (or `File ▸ Export PDF…` / `⇧⌘E`).
2. Anchored popover opens showing filename, Theme (`Light (print)` default / `Active theme`), Paper (`A4` default / `Letter`), Margins (`Narrow` / `Normal` default / `Wide`).
3. User clicks `Save PDF…`.
4. Native OS Save dialog opens with `<stem>.pdf` as the suggested filename (same directory as the open file).
5. On confirm, a background job renders the document layout (using print-light diagram/math PNGs when `Light (print)` is selected, or active-theme PNGs when `Active theme` is selected) and writes the `.pdf` atomically.
6. On success, a bottom-right toast confirms `Exported <name>.pdf (<N> pages)` with a `Show in folder` action (auto-dismisses after ~5 s).
7. On failure, an error toast displays the concise reason and keeps the editor untouched.

## 4. Screen Inventory

| # | Screen / Surface | Purpose | New/Modified | Issues | Mockups |
|---|---|---|---|---|
| 1 | Render engine & LRU cache (`surfaces.rs`, `plantuml/*`) | Theme-derived Mermaid/PlantUML/math rendering + source precedence + per-theme LRU cache | Modified | #131 | `diagram-theming-option-a.html` |
| 2 | Render view — figure card (`markdown_render/blocks.rs`) | Seamless themed figure card (`pal.bg` + `pal.border`) | Modified | #132 | `figure-zoom-states-option-a.html` |
| 3 | Diagram zoom viewer (`app/zoom_viewer.rs`) | Theme-matching modal canvas & bar | Modified | #133 | `figure-zoom-states-option-a.html` |
| 4 | PDF export popover & entry points (`app/chrome.rs`, `app/file_menu.rs`, `ui_state.rs`, new `app/pdf_menu.rs`) | Mode-bar `PDF ▾` button + anchored popover + `File ▸ Export PDF…` (`⇧⌘E`) + `PdfOptions` & `ui-state.toml` persistence | New / Modified | #134 | `pdf-export-option-c.html` |
| 5 | PDF export engine & shared toast extension (`src/pdf_export.rs`, `src/app/chrome.rs`) | Pure-Rust offline PDF layout/writer + background job + extending existing shared `ToastNotice`/`ToastAction` | New / Modified | #135 | `pdf-export-option-c.html`, `pdf-export-option-b.html` |

## 5. Per-Screen Design

### 5.1 Render Engine & Per-Theme LRU Cache (Screen #1)

- **Purpose**: Produce deterministic, offline, theme-following PNGs for Mermaid, PlantUML, and LaTeX math, honoring source directives and caching across theme switches.
- **Data structure**:
  - `DiagramTheme` (pure, `Copy`/`Clone`, `Eq`, `Hash`):
    ```rust
    pub struct DiagramTheme {
        pub dark: bool,
        pub bg: u32,      // Palette.bg
        pub ink: u32,     // Palette.ink
        pub ink_dim: u32, // Palette.ink_dim
        pub accent: u32,  // Palette.accent
        pub surface: u32, // derived node fill (light: soft accent tint on bg; dark: subtle lift toward accent)
        pub border: u32,  // Palette.border
    }
    ```
    - `theme.hash_tag()` produces a deterministic byte tag of all 7 fields (so identical palettes share cache entries across themes).
- **Mermaid (`src/surfaces.rs`)**:
  - Compile a `merman::ThemeDocument` from `DiagramTheme` (canvas = transparent, node fill = `surface`, node stroke = `accent`, label/text = `ink`, edge/arrow = `ink_dim`, cluster/border = `border`), wrapped in `ThemeSelection::document(doc, Some(appearance)).with_precedence(ThemePrecedence::Source)`.
  - `appearance` = `Appearance::Dark` if `dark` else `Appearance::Light`.
  - Render via `renderer.render_png_with(source, PngRequest::new().with_svg(SvgRequest::new().with_native_theme(sel)))`.
  - Fallback: if `ThemeDocument` compilation fails unexpectedly (defensive — no panics), fall back to `ThemeSelection::preset(default_preset_for_variant, Some(appearance)).with_precedence(ThemePrecedence::Source)` and log once to stderr.
- **PlantUML (`src/plantuml/smetana.rs` + `native.rs` + `daemon.rs`)**:
  - Pure helper `has_source_theme(source: &str) -> bool` detects `!theme` directive or any explicit `skinparam` setting colors (`BackgroundColor`, `FontColor`, `BorderColor`, `ArrowColor`, etc., case-insensitive, outside comments).
  - Pure helper `inject_theme(source: &str, theme: &DiagramTheme) -> String`: when `!has_source_theme(source)`, inserts a minimal `skinparam` block immediately after the `@start...` line (same insertion point as `!pragma layout smetana`):
    - `backgroundColor transparent`
    - `defaultFontColor #<ink>`
    - `ArrowColor #<ink_dim>` / `ArrowFontColor #<ink>`
    - `SequenceLifeLineBorderColor #<ink_dim>` / `SequenceLifeLineBackgroundColor #<surface>`
    - `ParticipantBackgroundColor #<surface>` / `ParticipantBorderColor #<accent>` / `ParticipantFontColor #<ink>`
    - `ClassBackgroundColor #<surface>` / `ClassBorderColor #<accent>` / `ClassFontColor #<ink>`
    - `ActivityBackgroundColor #<surface>` / `ActivityBorderColor #<accent>` / `ActivityFontColor #<ink>`
    - `StateBackgroundColor #<surface>` / `StateBorderColor #<accent>` / `StateFontColor #<ink>`
    - `NoteBackgroundColor #<surface>` / `NoteBorderColor #<border>` / `NoteFontColor #<ink>`
  - When `has_source_theme(source)` is true, source is passed verbatim (source wins).
  - Applies to **both** native `plantuml-core` and JVM daemon fallback so switching backends stays visually consistent.
  - `plantuml::RenderConfig` gains `theme: DiagramTheme` (or `theme_hash: [u8; 32]`); `tag()` includes it.
- **LaTeX math (`src/surfaces.rs`)**:
  - `options.color = latex_rust::Color::rgb(r, g, b)` from `theme.ink`.
  - `options.background = latex_rust::PngBackground::Transparent`.
  - Both `MathInline` and `MathDisplay` include `theme.hash_tag()` in their cache key.
- **Per-theme bounded LRU cache**:
  - Key = `SHA-256(kind tag || 0xff || theme.hash_tag() || 0xff || source)`.
  - Maintain insertion/access order (simple `VecDeque` or `indexmap`/custom small LRU — no heavy crate required) capped by **entry count and/or byte budget** (default: max 256 rendered PNG entries or 64 MiB, whichever hits first; evict least-recently-used).
  - Failed-render map is also keyed with `theme.hash_tag()` and bounded similarly so a broken diagram never churns on re-render.
- **States**:
  - `Pending`: previous frame's fallback/source chip shown (themed).
  - `Image(bytes)`: themed PNG bytes rendered.
  - `Failed(msg)`: source preserved + dimmed error chip.
- **Mockup**: `mockups/diagram-theming-option-a.html`.

### 5.2 Render View — Figure Card (Screen #2)

- **Purpose**: Present rendered Mermaid, PlantUML, and display math seamlessly inside the active theme.
- **Layout**: Identical geometry to issue #95/#97 (`max_w` follows `ReadingWidth` preset, `p(12.0)`, `rounded(7.0)` inside 1px border wrapper `rounded(8.0)`, `img.max_w_full()`).
- **Change**: Replace hardcoded `bg(rgb(0xFFFFFF))` in `figure_card()` (`src/markdown_render/blocks.rs`) with `bg(rgb(ctx.pal.bg))`. Border remains `rgb(ctx.pal.border)`.
- **States**:
  - Light theme: white/light card matching page with light hairline border (no visual regression).
  - Dark theme: dark card matching page with dark hairline border — zero white flash.
  - Pending / Failed: `status_block` already uses `ctx.pal.pre_bg` / `pre_border` / `ink_dim`.
- **Interaction notes**: Clicking a ready Mermaid/PlantUML card in Full Rendered mode still opens the zoom viewer (`on_block_click`).
- **Mockup**: `mockups/figure-zoom-states-option-a.html` (left panel).

### 5.3 Diagram Zoom Viewer Modal (Screen #3)

- **Purpose**: Full-size inspection of Mermaid/PlantUML diagrams matching the active theme.
- **Layout**: Keeps issue #98 full-column geometry (32px inset, modal bar with label + `−` / `%` / `+` / `✕ Close`, bi-directionally scrollable body fitted at 100%).
- **Changes**:
  - Modal backdrop: keep semi-transparent scrim, darkened slightly on dark themes (`0x0A0C10B8` / `rgba(10, 12, 16, 0.72)` dark; existing `ZOOM_BACKDROP = 0x1118278C` / `rgba(17, 24, 39, 0.55)` light).
  - Modal body canvas (`zoom-modal-body`): switch from `rgb(c.surface)` (`ThemeColors.surface`, currently set in `src/app/zoom_viewer.rs`) to active `Palette.bg` so transparent themed PNGs match inline `figure_card()` rendering identically (including custom themes where `chrome.surface != preview.bg`).
  - Modal bar: continues reading resolved theme chrome colors (`keycap_bg`, `hairline`, `ink`, `control_border`, `surface`, `hover_wash`).
- **States**: Open (100% fitted), zoomed (25–400% in 25% steps), overflowing (scrollable both axes), closed (`✕`, `Escape`, backdrop click).
- **Mockup**: `mockups/figure-zoom-states-option-a.html` (right panel).

### 5.4 PDF Export Popover & Entry Points (Screen #4)

- **Purpose**: Discoverable, compact trigger & options UI for exporting the active document to PDF.
- **Layout**:
  - Mode bar right group becomes: `[PDF ▾] [Themes] [Light | Dark] [⚙]` (exact order; `PDF ▾` sits immediately left of `Themes`, matching `theme_button` visual style).
  - `PDF ▾` opens an anchored popover (`width: 276px`, `padding: 12px`, `rounded: 8px`, `border: control_border`, `bg: surface`) aligned under the button's right edge.
  - Popover contents (top → bottom):
    1. Header row: `Export PDF` (bold) + current filename (muted, truncated with ellipsis).
    2. `Theme` segmented chips: `Light (print)` **(default)** | `Active theme`.
    3. `Paper` segmented chips: `A4` **(default)** | `Letter`.
    4. `Margins` segmented chips: `Narrow` (12mm) | `Normal` (20mm) **(default)** | `Wide` (28mm).
    5. Hairline separator (`hairline`).
    6. Primary button: `Save PDF…` (accent bg, white/contrasting fg, full width).
    7. Helper caption: `Also in File ▸ Export PDF… (⇧⌘E)` (muted, 11px).
  - `File` dropdown (`src/app/file_menu.rs`): add `Export PDF…` row directly below `Save` (enabled only when `self.document.is_some()`, disabled muted otherwise). Clicking it opens the popover (or runs export directly with last-used options — **design choice**: opens the popover if mode bar is visible, matching keyboard shortcut `⇧⌘E` / `Ctrl+Shift+E` which focuses/toggles the popover).
  - Option selections (`PdfOptions`) live in pure Rust (owned by #134) and persist in `<config>/ui-state.toml` alongside `reading_width`, defaulting to `{ theme: LightPrint, paper: A4, margins: Normal, header_footer: false }`. Because `UiState` uses `#[serde(deny_unknown_fields)]`, new PDF option fields **must** carry `#[serde(default)]` so existing `ui-state.toml` files containing only `reading_width` continue to load without resetting `reading_width`.
  - #134 also owns the `Save PDF…` button's `Exporting…` state and a clean callback/handler seam (`on_export_pdf`) that #135 wires to the real PDF engine.
  - **Note on header/footer**: Default is **OFF** (Decision #8). Filename header & page-number footer are **not** shown in the compact popover unless enabled via config/future option (keeps popover clean as in `pdf-export-option-c.html`).
- **States**:
  - Closed (default).
  - Open (outside click, `Escape`, or clicking `PDF ▾` again dismisses; closes File/Theme/Folder menus on open, matching `open_file_menu` contract).
  - Disabled (no open document): `PDF ▾` button renders muted with no hover/click handler; `File ▸ Export PDF…` renders disabled.
  - Exporting: button label switches briefly to `Exporting…` (disabled) while background worker writes the file.
- **Mockup**: `mockups/pdf-export-option-c.html`.

### 5.5 PDF Export Engine & Toast Feedback (Screen #5)

- **Purpose**: Pure-Rust, offline, toolchain-free conversion of the parsed Markdown AST + embedded rendered images into a paginated `.pdf` file, with non-blocking feedback.
- **Architecture (pure-logic core + thin UI glue)**:
  - New module `src/pdf_export.rs` (no GPUI imports — fully unit-testable).
  - Inputs: `&[Block]` (parsed AST), `PdfOptions { theme: PdfTheme, paper: PaperSize, margins: Margins, header_footer: bool }`, `doc_title: &str`, resolved `DiagramTheme` (built-in light for `LightPrint`, active theme for `ActiveTheme`), and pre-rendered/on-demand PNG buffers for Mermaid/PlantUML/math.
  - Crate selection (implementation detail, verified pure-Rust & toolchain-free): e.g., `printpdf` or `genpdf` or direct minimal PDF 1.4/1.7 writer (`FlateDecode` image XObjects + embedded TrueType font subset via bundled Cousine + system serif/sans fallback probe for CJK/Korean, matching issue #65). **Hard requirement**: zero C toolchain deps, zero external binaries, zero network; must support Korean/CJK glyphs when installed on host (same strategy as issue #65) and never panic on missing glyphs.
  - Page geometry:
    - `A4`: 210 × 297 mm (`595.28 × 841.89 pt`)
    - `Letter`: 215.9 × 279.4 mm (`612.0 × 792.0 pt`)
    - Margins: `Narrow` = 12 mm, `Normal` = 20 mm, `Wide` = 28 mm
    - Page background: `#FFFFFF` for `LightPrint`; `Palette.bg` for `ActiveTheme` (drawn full-bleed on every page)
  - Block mapping:
    - Headings H1–H6 (bold scale matching preview ladder, keep-with-next so headings never orphan at page bottom)
    - Paragraphs with inline bold/italic/strikethrough/code/link/inline-math
    - Lists (bullet, numbered, task checkbox, nested indentation)
    - Blockquotes (3pt vertical bar + indent)
    - Fenced code blocks (tinted `pre_bg` box + 1pt `pre_border`, monospace font, wrapped lines)
    - Tables (header wash `table_head_bg`, 1pt `border` grid, alignment)
    - Horizontal rules
    - Mermaid / PlantUML / display-math PNGs (scaled to fit printable width, aspect ratio preserved, never split across page breaks; if a diagram fails to render, preserve its source code box + muted error line instead of aborting the PDF export!)
    - Inline math PNGs (baseline-aligned to line height)
  - Header/footer (when `header_footer == true`, default `false`): muted filename top-left, `page / total` bottom-center.
  - Runs on a dedicated worker thread spawned per export; writes to a temp sibling file and atomically renames on success so partial/corrupt PDFs are never left behind.
- **Toast feedback** (extends the existing shared toast in `src/app/chrome.rs` lines 848–1045 — **do not** create a second toast overlay):
  - Reuse `SlateApp::toast` (`ToastNotice`), `toast_notice()` (`bottom(px(16.))` / `right(px(16.))`, painted last in `src/app.rs` above modals per the existing shell contract), and `set_toast()` (generalized to accept `dismiss: Option<Duration>` so persistent error toasts stay visible until dismissed).
  - Extend `ToastAction` (currently `Undo` only) with `ShowInFolder(PathBuf)` and `Dismiss` (and optional error styling flag/variant) without breaking existing `ToastNotice` `Deref<Target = str>` or `#114`/`#125` toast behavior/tests.
  - Success (`show_pdf_exported_toast`, 5 s auto-dismiss matching `TOAST_UNDO_DISMISS`): dark high-contrast pill (`TOAST_UNDO_BG` / `TOAST_UNDO_FG` / `TOAST_UNDO_LINK`), green `✓`, `Exported <filename>.pdf (<N> pages)`, clickable `Show in folder` (reveals file in OS file manager and dismisses).
  - Error (`show_error_toast`, `dismiss: None` — persists until clicked or replaced): red `!`, `PDF export failed: <concise reason>`, clickable `Dismiss`.
  - Non-blocking, never steals focus; existing `toast_notice` contract preserved.
- **Mockup**: `mockups/pdf-export-option-b.html` (toast placement & style reference) + `mockups/pdf-export-option-c.html` (popover).

## 6. Visual Guidelines

All colors resolve from the active `Theme` (`src/theme.rs` → `Palette` + `ThemeColors`) — **no new hardcoded theme colors**:

| Role | Token | Light Default | Dark Default |
|---|---|---|---|
| Diagram canvas (PNG) | transparent | transparent | transparent |
| Diagram node stroke | `Palette.accent` | `#2563EB` | `#60A5FA` |
| Diagram node fill | derived soft tint of `accent` over `bg` (~8–12% alpha blend) | `#EFF4FF` | `#232A36` |
| Diagram text / math ink | `Palette.ink` | `#1F2937` | `#E5E7EB` |
| Diagram arrows / muted | `Palette.ink_dim` | `#6B7280` | `#9CA3AF` |
| Diagram cluster / card border | `Palette.border` | `#E5E7EB` | `#2E3340` |
| Figure card bg & zoom body | `Palette.bg` | `#FFFFFF` | `#1A1C22` |
| Popover panel | `ThemeColors.surface` / `control_border` / `ink` / `hairline` | `#FFFFFF` / `#D1D5DB` | resolved dark |
| Active chip / pill | `accent` border + soft accent wash bg | `#2563EB` / `#EFF6FF` | resolved dark |
| Toast (success) | `#111827` bg, `#FFFFFF` fg, `#34D399` check, `#93C5FD` action | fixed high-contrast | fixed + 1px border |

Typography & spacing follow existing app conventions (`chrome.rs` `text_sm` controls, 4px/8px radii, 12px popover padding, 12px figure card padding).

## 7. Decision Log

| # | Decision | Options | Choice | Rationale | Mockups | Date |
|---|----------|---------|--------|-----------|---------|------|
| 1 | Diagram theming approach (Mermaid & PlantUML) | A: Full theme-color mapping / B: Built-in light/dark presets / C: Ink adaptation only | **Option A — Full theme-color mapping** | User selected Option A: active theme's `accent`/`ink`/`border` drive diagram node strokes/fills/edges/labels via merman custom `ThemeDocument` and PlantUML `skinparam` injection; cache keyed per theme. | `diagram-theming-option-a.html`, `-b.html`, `-c.html` | 2026-12-26 |
| 2 | PDF export entry point & options UI | A: File menu + options modal / B: File menu + direct Save dialog / C: Mode-bar `PDF ▾` button + popover (File menu too) | **Option C — Mode-bar `PDF ▾` + popover (File menu + ⇧⌘E)** | User selected Option C: matches the existing `Themes` picker interaction; keeps options compact without obscuring the document. | `pdf-export-option-a.html`, `-b.html`, `-c.html` | 2026-12-26 |
| 3 | LaTeX math PNG theming | Yes (follow theme `ink`, transparent bg) / No (keep dark ink) | **Yes — theme `ink` + transparent bg** | `latex-rust` 3.0.3 `PngOptions` supports `color`/`background` natively; keeps inline/display math readable on dark themes with zero extra deps. | — | 2026-12-26 |
| 4 | Theme precedence (source directives vs host theme) | Source wins / Host wins | **Source wins** | Respect explicit document directives (`%%{init:{"theme":...}}%%` via `ThemePrecedence::Source`, PlantUML `!theme` / `skinparam`); apply active app theme only when source does not declare one. | — | 2026-12-26 |
| 5 | PDF export default theme policy | Always light (print-friendly) / Active theme | **Always light (print-friendly) by default** | Print/share safety first; user can switch to "Active theme" in the `PDF ▾` popover. Confirms PDF scope = export rendered current document (with diagrams & math). | `pdf-export-option-c.html` | 2026-12-26 |
| 6 | Figure card surface & zoom viewer canvas | A: Seamless card (`pal.bg`) + themed zoom canvas / B: Elevated tinted card (`pal.table_head_bg`) + matching zoom canvas | **Option A — Seamless card (`pal.bg`) + theme-matching zoom canvas** | User selected Option A: diagrams and math feel native to the document with zero white flash in Dark mode; zoom canvas matches inline rendering identically. | `figure-zoom-states-option-a.html`, `-b.html` | 2026-12-26 |
| 7 | Render cache behavior on theme switch | Keep per-theme (bounded LRU) / Clear on switch | **Keep per-theme with bounded LRU cap** | Instant Light ↔ Dark and recent-theme round-trips while bounding memory (default cap: 256 entries / 64 MiB). | — | 2026-12-26 |
| 8 | PDF progress/result feedback & header/footer default | Toast + header/footer OFF / Toast + header/footer ON / Inline popover + header/footer OFF | **Bottom-right toast for done/error + header/footer default OFF** | Matches minimal popover aesthetic (Option C) and keeps PDF pages clean by default; non-blocking toast gives clear outcome + `Show in folder`. | `pdf-export-option-b.html`, `-c.html` | 2026-12-26 |

## 8. Open Questions

_(None — all design decisions confirmed by user in Rounds 1–3.)_

## 9. Registered Issues

| # | Issue | Title | URL |
|---|-------|-------|-----|
| 1 | #131 | `feat(render): theme-following Mermaid, PlantUML & math PNGs with per-theme LRU cache` | https://github.com/fritzprix/slate-md/issues/131 |
| 2 | #132 | `feat(preview): seamless themed figure card background` | https://github.com/fritzprix/slate-md/issues/132 |
| 3 | #133 | `feat(zoom): theme-matching diagram zoom viewer canvas and backdrop` | https://github.com/fritzprix/slate-md/issues/133 |
| 4 | #134 | `feat(pdf): mode-bar PDF export popover and File menu entry` | https://github.com/fritzprix/slate-md/issues/134 |
| 5 | #135 | `feat(pdf): offline pure-Rust PDF export engine and toast feedback` | https://github.com/fritzprix/slate-md/issues/135 |

## Change Log

- v0.1 2026-12-26 — initial draft: requirement capture + codebase/engine survey.
- v0.2 2026-12-26 — recorded Decision #1 (Option A: full theme-color mapping); verified `latex-rust` 3.0.3 `PngOptions` color/background fields.
- v0.3 2026-12-26 — recorded Decisions #2–#5 (PDF Option C popover, math ink theming, source precedence, print-light PDF default).
- v0.9 2026-12-26 — recorded Decisions #6–#8; completed full per-screen specs, visual tokens, flows, and screen inventory. Ready for explicit confirmation before Phase 4 issue creation.
- v1.0 2026-12-26 — design confirmed by user; proceeding to Phase 4 GitHub issue registration.
- v1.1 2026-12-26 — reconciled against `origin/main` `20203fb`: aligned §5.5 toast with existing shared `ToastNotice`/`ToastAction` in `src/app/chrome.rs` (16px inset, painted above modals), clarified §5.3 zoom body transition (`c.surface` → `Palette.bg`), documented `UiState` `#[serde(default)]` compatibility requirement and `#134 → #135` ownership seam.

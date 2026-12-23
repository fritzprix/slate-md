# slate-md — Design Document

- status: confirmed
- version: 0.5
- feature-slug: slate-md
- created: 2026-12-19
- updated: 2026-12-19
- source-issues: fritzprix/slate-md #1, #2, #3, #4, #5 (sequential design plan, shell first)

## 1. Requirement Summary

Source: GitHub issues #1–#5 of `fritzprix/slate-md` (fetched 2026-12-19) plus user instruction to design all five sequentially starting from the app shell. Codebase survey: greenfield — repository contains only `README.md`, `LICENSE`, `.gitignore`; no UI code exists yet, so the shell (#1) is the first screen to design.

- **#1 App shell**: native GPUI desktop app; two-column landscape layout, default 1:4 (file explorer 20% : document pane 80%). Explorer: open workspace folder, tree of `.md`/`.markdown` files, open on click, create/save files (Ctrl/Cmd+S). Document pane: top mode bar + keyboard shortcuts switching **Split Edit** (1:1 raw editor + live preview), **Raw Markdown**, **Full Rendered**. Placeholder rendering acceptable at #1.
- **#2 Preview rendering**: CommonMark/GFM parser (e.g. comrak/pulldown-cmark) + syntax highlighting; block AST with source byte ranges; rendered preview in Split Edit right half and Full Rendered; light/dark theme support; debounced live re-parse; editor→preview scroll sync.
- **#3 Inline block editing**: in Full Rendered mode, clicking a block replaces only that block with an in-place focused raw editor (from its byte range); blur / Escape / Ctrl-Cmd+Enter splices back, clean undo boundary, untouched blocks preserved byte-for-byte.
- **#4 PlantUML**: local rendering via `plantuml.jar` pipe daemon for fenced plantuml blocks; out of scope: remote Kroki/web servers, bundled JVM, inline editing.
- **#5 Math + Mermaid offline**: inline `$...$` and display `$$...$$` LaTeX (false-positive safe) and fenced `mermaid` blocks rendered offline in pure Rust on a background worker with SHA-256 content-hash cache; results inline in preview; parse error shown under the block; clicking a diagram opens a zoomed viewer.

## 2. Goals and Non-Goals

### Goals

- Native desktop Markdown editor (GPUI) with folder-based workflow and three view modes.
- Live, theme-aware GFM preview with readable typography and highlighted code.
- Block-level in-place editing in Full Rendered mode without leaving rendered view.
- Offline rendering of PlantUML, LaTeX, Mermaid with caching and non-blocking UI.
- Light and dark theme support from the first rendered release.

### Non-Goals

- Remote rendering services (Kroki, web PlantUML) and bundled JVM in release binaries.
- WYSIWYG rich-text editing (only block-level inline raw editing per #3).
- Markdown AST rendering, Mermaid, PlantUML, LaTeX inside #1 (deferred to #2/#4/#5).
- Mobile/tablet layouts (desktop landscape only).

## 3. Users and Flows

Single local user authoring Markdown documentation with diagrams and math (notes, specs, technical docs).

Primary flow: open workspace folder → browse tree → open `.md` file → edit in preferred view mode (Split Edit for source+preview, Full Rendered for reading/diagrams) → save with Ctrl/Cmd+S → click diagrams to inspect zoomed → edit rendered blocks in place in Full Rendered.

## 4. Screen Inventory

| # | Screen | Purpose | New/Modified | Issues |
|---|--------|---------|--------------|--------|
| 1 | App shell (two-column 1:4 + mode bar) | Workspace + document container, mode switching | New | #1 |
| 2 | File explorer panel | Folder open, file tree, open/create/save | New | #1 |
| 3 | Split Edit pane | 1:1 raw editor + live preview | New | #1, #2 |
| 4 | Raw Markdown pane | Full-width source editing | New | #1 |
| 5 | Full Rendered pane | Full-width rendered document, inline block editing | New | #1, #2, #3 |
| 6 | Diagram/math rendering surfaces | Inline PlantUML/LaTeX/Mermaid output, inline errors | New | #4, #5 |
| 7 | Diagram zoom viewer | Zoomed diagram inspection | New | #5 |

## 5. Per-Screen Design

<!-- Filled per screen as interview decisions are confirmed. -->

### 5.1 App shell

- Purpose: workspace container and view-mode switching.
- Layout: 20% explorer / 80% document pane (fixed by #1). Mode bar: centered segmented buttons, one per mode, each carrying its own keycap (⌘1/⌘2/3); active mode filled with the accent color. No separate shortcut hint label (keycaps live inside the buttons).
- Document pane top bar: minimal — filename + dirty dot only. No save-state text and no save button; saving is Ctrl/Cmd+S.
- Components and behavior: clicking a mode button or pressing its keycap switches the document pane instantly.
- Document tabs: single-pane model (decision #8) — one document per pane; opening another file closes the current one. No tab bar in v1. Closing a dirty document or quitting the app triggers a per-file confirmation dialog with Save / Don't Save / Cancel (decision #12).
- Empty state (document pane): quiet type (decision #9) — a short muted-text hint ("Open a Markdown file from the explorer, or press ⌘N to create one. View modes become active with a document."); no card, illustration, or button.
- States: active-mode highlight; dirty dot mirrors buffer dirty state.
- Interaction notes: modes are switched only via mode buttons/keycaps; no menu duplication in v1.
- Mockups: `mockups/shell-mode-switcher-option-c.html` (chosen), `mockups/doc-top-bar-option-b.html` (chosen), `mockups/tabs-comparison.html` (Option A chosen), `mockups/empty-state-option-b.html` (chosen)

### 5.2 File explorer panel

- Purpose: open workspace folder, list `.md`/`.markdown` files in a tree, open on click, create/save.
- Open file: tinted row background + bold name (loud state). Dirty file: amber dot at the row's right edge.
- Folders: chevron expand/collapse with folder icon; files: document icon.
- Empty state: quiet type (decision #9) — muted one-line hint plus a link-style "Open Folder…" action; no card or illustration.
- Create file: both entry points (decision #11) — a persistent [+ New File] button in the explorer header, and "New File" in the folder right-click context menu (creates into that folder).
- Mockups: `mockups/explorer-state-option-b.html` (chosen), `mockups/empty-state-option-b.html` (chosen)

### 5.3 Split Edit pane

- Purpose: simultaneous raw editing and live preview.
- Layout: 1:1 horizontal split inside the document pane (fixed by #1); raw editor left, rendered preview right.
- Preview typography: serif body at 68ch measure with airy leading (decision #4); light/dark palettes per §6.
- Behavior: debounced live re-parse on edits; editor→preview scroll sync is proportional (decision #10) — scroll position mapped as a 0–100% fraction of document height, symmetric both directions.
- Mockups: `mockups/preview-typography-option-a.html` (chosen preview styling)

### 5.4 Raw Markdown pane

- Purpose: full-width source editing.
- Layout: full-width monospace editor with syntax highlighting; no chrome beyond the minimal document top bar.
- Mockups: chrome visible in all shell mockups; editor body uses monospace type per §6.

### 5.5 Full Rendered pane (with inline editing)

- Purpose: full-width rendered document plus block-level in-place editing (#3).
- Typography: serif 68ch (decision #4).
- Affordance: on block hover a pencil icon appears in the left margin (decision #5); clicking a block replaces only that block with an in-place focused raw editor (dashed accent border, monospace source, hint line "Esc cancel · ⌘↵ apply").
- Behavior: blur / Escape / Ctrl-Cmd+Enter splices source back at the block byte range, clean undo boundary, re-parse, return to rendered view; untouched blocks preserved byte-for-byte.
- Mockups: `mockups/inline-edit-option-b.html` (chosen affordance; active-editor styling shown therein)

### 5.6 Diagram and math rendering surfaces

- Purpose: inline PlantUML / LaTeX / Mermaid output in preview and Full Rendered (#4, #5).
- Behavior: rendered SVG/bitmap inline; invalid syntax shows a readable parse error directly under the block; background worker with SHA-256 cache keeps UI frames unblocked.
- Mockups: diagram block styling visible in `mockups/diagram-zoom-option-*.html`.

### 5.7 Diagram zoom viewer

- Purpose: zoomed inspection of a diagram (#5).
- Form: modal overlay — dimmed backdrop over the document pane, centered panel with zoom controls (−, percentage, +) and ✕/Escape close (decision #6).
- Mockups: `mockups/diagram-zoom-option-a.html` (chosen)

## 6. Visual Guidelines

- Default theme: light, with a manual theme toggle (decision #7); dark palette ships from the first rendered release (#2).
- Rendered document typography: serif body, 68ch measure, airy leading, large heading scale (decision #4) in both themes.
- Editor typography: monospace with syntax highlighting; dark code blocks in dark theme, light warm-tinted blocks in light theme.
- Accent: blue (#2563eb family) for active mode, focus outlines, links. Dirty state: amber dot. Open-file row tint: light `#dbeafe`, dark `#1e3a5f`.
- Theme toggle lives outside the mode bar (menu/keybinding) to keep the bar reserved for view modes.

## 7. Decision Log

| # | Decision | Options | Choice | Rationale | Mockups | Date |
|---|----------|---------|--------|-----------|---------|------|
| 1 | View-mode switcher UI | A text segment left + hint; B icon tabs centered; C centered segment buttons with inline keycaps | C | Shortcut discoverability in-place preferred; busier bar accepted | shell-mode-switcher-option-{a,b,c}.html | 2026-12-19 |
| 2 | Explorer open/dirty state display | A quiet (bold + left accent bar); B loud (row tint + bold) | B | State must be obvious at a glance in long trees; tint noise accepted | explorer-state-option-{a,b}.html | 2026-12-19 |
| 3 | Document pane top bar | A status bar (name + dot + unsaved text + save button); B minimal (name + dot) | B | Maximize document space; dirty dot deemed sufficient signal | doc-top-bar-option-{a,b}.html | 2026-12-19 |
| 4 | Preview typography | A serif 68ch airy; B sans 96ch dense + dark code blocks | A | Long-form and math-heavy reading comfort prioritized | preview-typography-option-{a,b}.html | 2026-12-19 |
| 5 | Inline-edit entry affordance | A hover outline + "Click to edit" chip; B margin pencil icon on hover | B | Explicit pre-hover signal that blocks are editable; margin cost accepted | inline-edit-option-{a,b}.html | 2026-12-19 |
| 6 | Diagram zoom viewer | A modal overlay; B docked side panel | A | Focus isolation and simple dismissal; context loss accepted | diagram-zoom-option-{a,b}.html | 2026-12-19 |
| 7 | Default theme and switching | A follow system; B light default + manual toggle; C dark default + manual toggle | B | Light default with manual toggle; OS-follow deferred | theme-comparison.html | 2026-12-19 |
| 8 | Document tabs | A single pane (switching closes current doc); B multi-tab bar | A | Simpler state model; multi-doc editing not required in v1 | tabs-comparison.html (A) | 2026-12-19 |
| 9 | Empty-state styling | A guided (card CTA + illustration); B quiet (muted text + link) | B | Calm blank canvas consistent with minimal chrome decisions; guidance accepted as lower weight | empty-state-option-{a,b}.html (B) | 2026-12-19 |
| 10 | Scroll sync mechanism | A proportional; B block-anchored | A | Simple, robust, symmetric; block precision deferred | text question | 2026-12-19 |
| 11 | Create-file entry point | A explorer header button; B folder context menu; C both | C | Fast path (header button) plus discoverable path (context menu); tiny surface cost | text question | 2026-12-19 |
| 12 | Unsaved-changes-on-close | A per-file dialog (Save / Don't Save / Cancel); B silent autosave on exit; C single batch dialog | A | Standard, explicit, no surprise writes; per-file granularity accepted | text question | 2026-12-19 |

## 8. Open Questions

None — all interview questions resolved (decisions #1–#12). Document confirmed by the user on 2026-12-19.

## 9. Registered Issues

Parent feature issues: #1–#5 (existing). Implementation issues per screen registered 2026-12-19 after user confirmation of the issue list (labels: `ui`, `enhancement`).

| # | Issue | Title | URL |
|---|-------|-------|-----|
| 6 | App shell | [UI] App shell — two-column layout, mode switcher bar, document bar | https://github.com/fritzprix/slate-md/issues/6 |
| 7 | File explorer panel | [UI] File explorer panel — folder open, file tree, states, create-file | https://github.com/fritzprix/slate-md/issues/7 |
| 8 | Split Edit pane | [UI] Split Edit pane — 1:1 editor+preview, proportional scroll sync | https://github.com/fritzprix/slate-md/issues/8 |
| 9 | Raw Markdown pane | [UI] Raw Markdown pane — full-width source editor | https://github.com/fritzprix/slate-md/issues/9 |
| 10 | Full Rendered pane | [UI] Full Rendered pane — rendering surface + inline block editing | https://github.com/fritzprix/slate-md/issues/10 |
| 11 | Diagram & math surfaces | [UI] Diagram & math surfaces — PlantUML/LaTeX/Mermaid inline output | https://github.com/fritzprix/slate-md/issues/11 |
| 12 | Diagram zoom viewer | [UI] Diagram zoom viewer — modal overlay | https://github.com/fritzprix/slate-md/issues/12 |

## Change Log

- v0.1 2026-12-19 — initial draft from issues #1–#5; screen inventory drafted; interview round 1 mockups authored.
- v0.2 2026-12-19 — round 1 decisions recorded (mode switcher C, explorer loud state B, minimal doc top bar B); §5.1–5.2 filled; round 2 mockups authored.
- v0.3 2026-12-19 — round 2 decisions recorded (typography A, pencil affordance B, modal zoom A, light default + toggle B); §5.3–5.7 and §6 filled; round 3 mockups authored.
- v0.4 2026-12-19 — round 3 decisions recorded (single-pane docs A, quiet empty states B, proportional scroll sync A, dual create-file entries C); §5.1–5.3 updated; only round-4 question remains.
- v0.5 2026-12-19 — round 4 recorded (unsaved-on-close per-file dialog A); all open questions resolved; user confirmed the design; status → confirmed. Proceeding to per-screen issue registration.
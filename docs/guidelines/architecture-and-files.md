# 🏗️ Architecture & Key File Locations (`architecture-and-files.md`)

> **Note for AI Agents**: Read this guide when planning code changes, locating files, understanding module boundaries, or analyzing dependencies.

---

## 🧭 System Architecture Overview

`slate-md` is a single-binary native desktop Markdown editor (GPUI 0.3 + gpui-component 1.0). Data flows one way from source text to rendered pixels; all heavy engines run off the UI thread.

```
Markdown source (editor buffer, GPUI editor state)
  │
  ├─► markdown/  (pulldown-cmark 0.13)      → Block tree; every block carries its source byte range
  │     │
  │     ├─► markdown_render/                → gpui elements (typography chips, syntect code highlight)
  │     │      │
  │     │      ├─► plantuml/                → native plantuml-core+resvg render, JVM daemon fallback (worker thread, SHA-256 cache)
  │     │      └─► surfaces.rs              → merman + latex-rust → PNG (worker thread, SHA-256 cache)
  │     │             └─► PNG bytes → gpui `img` element (figure card / inline slot)
  │     │
  │     └─► rendered.rs                     → byte-range splice for inline block edits (minimal diffs)
  │
  └─► app/ + app.rs  (GPUI shell)           → window: explorer : document = 1:4, mode bar, dialogs
```

- **UI layer**: `src/app.rs` + `src/app/` — GPUI views only, no business logic.
- **Pure core (no GPUI)**: `doc`, `view_mode`, `workspace`, `close_flow`, `scroll_sync`, `rendered`, `keybindings`, `markdown` — fully unit-testable.
- **Render pipelines**: `plantuml/` (native renderer + JVM daemon fallback) and `surfaces.rs` (pure-Rust Mermaid/LaTeX engines); both cache by SHA-256 of (kind, source) and degrade gracefully.
- **Persistence**: plain `.md`/`.markdown` files on disk. `Document` owns the path + text as last written; dirty state = live editor text ≠ on-disk text. No database.

---

## 📁 Key Directory & File Map

```
slate-md/
├── src/
│   ├── main.rs                  # Entry: gpui_component::init, keybindings, window, light theme default
│   ├── app.rs                   # SlateApp shell view (two-column 1:4, mode bar, top bar, dialogs)
│   ├── app/                     # Shell submodules (split, issue #26)
│   │   ├── block_edit.rs        # Inline block-edit UI wiring
│   │   ├── chrome.rs            # Mode bar / document top bar / empty-state chrome
│   │   ├── explorer.rs          # File-explorer panel (tree rows, open-file tint, dirty dot)
│   │   ├── folder_menu.rs       # Folder right-click context menu (Escape dismisses)
│   │   ├── keybinding_table.rs  # Settings binding table UI + capture interceptor (issue #200); dirty badge, Save button, Save/Discard prompt (issue #201)
│   │   ├── panes.rs             # Document pane hosts (editor / rendered surfaces)
│   │   ├── zoom_viewer.rs       # Diagram zoom modal overlay with zoom controls (issue #12)
│   │   ├── vim_mode.rs          # Small modal vim intercept state machine + mode chip (issue #193)
│   │   └── tests.rs             # Shell unit tests
│   ├── doc.rs                   # Document model + dirty-state tracking (pure)
│   ├── view_mode.rs             # Split / Raw / Rendered modes + switch rules (pure)
│   ├── workspace.rs             # Markdown-only directory tree scan (pure)
│   ├── close_flow.rs            # Close/quit decision logic + empty-state copy (pure)
│   ├── scroll_sync.rs           # Proportional split-pane scroll sync (pure, decision #10)
│   ├── rendered.rs              # Byte-range splice for Full Rendered inline edits (pure)
│   ├── keybindings.rs           # Pure keybinding model, presets, portable TOML loader/saver + `save_bindings` explicit-save (pure, issues #191/#201)
│   ├── keybinding_editor.rs     # Pure effective table + capture machine (conflict block, draft ops, issue #200)
│   ├── keybinding_editor/
│   │   └── tests.rs             # Capture/table unit tests (pure logic)
│   ├── keymap_layer.rs          # Runtime keymap application + deterministic live rebuild (issue #192)
│   ├── surfaces.rs              # Mermaid/LaTeX offline render surfaces + SHA-256 cache (issue #5)
│   ├── markdown.rs              # pulldown-cmark → Block tree with byte ranges (facade)
│   ├── markdown/                # Parser submodules (split, issue #27)
│   │   ├── blocks.rs            # Block-level recursive descent
│   │   ├── inlines.rs           # Inline runs (text chips, merge rules)
│   │   ├── math.rs              # `$…$` / `$$…$$` math-span detection (issue #5)
│   │   └── tests.rs
│   ├── markdown_render.rs       # Block tree → gpui elements (facade + typography notes)
│   ├── markdown_render/         # Renderer submodules (split, issue #29)
│   │   ├── blocks.rs            # Block element builders
│   │   ├── code.rs              # Fenced-code syntect highlighting
│   │   ├── inlines.rs           # Inline element builders
│   │   ├── palette.rs           # Light/dark preview palettes
│   │   └── tests.rs
│   ├── plantuml.rs              # PlantUML daemon pipeline orchestrator (facade)
│   └── plantuml/                # Submodules (split, issue #28)
│       ├── cache.rs             # SHA-256-keyed render cache
│       ├── daemon.rs            # `java -jar plantuml.jar -pipe` fallback daemon lifecycle + worker loop
│       ├── native.rs            # plantuml-core + resvg native render path (issue #47)
│       ├── png.rs               # PNG stream framing (signature → IEND)
│       ├── probe.rs             # One-shot Graphviz `dot` probe at engine construction
│       ├── smetana.rs           # `!pragma layout smetana` injection when dot is absent
│       └── tests.rs
├── vendor/gpui-platform-linux/  # Vendored gpui_platform_linux 0.3.0 (issue #202) via [patch.crates-io]; NOT a workspace member
├── .github/workflows/ci.yml     # cargo check + cargo test on ubuntu/windows
├── Cargo.toml                   # Pinned deps with issue-referenced rationale comments
└── docs/guidelines/             # This modular guideline set
```

### Key File Locations

| File / Directory Path | Purpose / Description | Key Exports / Responsibilities |
|---|---|---|
| `src/main.rs` | App entrypoint | `slate_md` actions (`OpenFolder`, `NewFile`, `SaveFile`, `ModeSplit/Raw/Rendered`, `QuitApp`, `CancelMenu`), keybindings (Ctrl/Cmd + O/N/S/1/2/3/Q, Escape), 1280×800 window, light theme default (decision #7), native-close dirty guard |
| `src/app.rs` | Application shell view | `SlateApp`; two-column 1:4 layout, 46px mode bar, 38px document top bar, `request_open_file` dirty-guard routing |
| `src/app/vim_mode.rs` | Vim modal state machine (issue #193) | `App::intercept_keystrokes` guards (vim preset + document-editor focus + no overlay), Normal/Insert/Visual + pending operators, pure UTF-8 motion core, mode-chip state |
| `src/doc.rs` | Open-document model | `Document`, `is_dirty`; dirty gates replacement/quit behind confirmation (decision #12) |
| `src/view_mode.rs` | View-mode rules | Split Edit / Raw Markdown / Full Rendered + labels & keycap hints (decision #1) |
| `src/workspace.rs` | Explorer tree scan | `.md`/`.markdown`-only tree; skips dot-dirs and symlinks; sorted |
| `src/close_flow.rs` | Close/quit decisions | Pure decision logic + quiet empty-state copy (decisions #9, #12) |
| `src/scroll_sync.rs` | Split scroll sync | Fraction-axis mapping; `fraction` / `offset_for_fraction` are exact inverses |
| `src/rendered.rs` | Inline edit splicing | `splice` replaces one block's byte range, leaving all other bytes untouched |
| `src/keybindings.rs` | Pure keybinding core (issue #191) | `Binding`/`PresetId`/`Warning` model, 43-action catalog with a gpui-base inventory guard, Default/eclipse/emacs/vim preset tables, user > preset > built-in resolver (first-wins duplicates), `keybindings.toml` loader + `toml_edit` savers (`save_preset` #191, `save_bindings` explicit-save #201) |
| `src/keymap_layer.rs` | Runtime keymap layer (issue #192) | Built-in keymap snapshot, `KeyBinding::load` dynamic construction, deterministic rebuild (built-ins → app → preset → user), warning merge order |
| `src/surfaces.rs` | Math/Mermaid surfaces | merman + latex-rust on one worker thread; SHA-256 (kind, source) cache; no resubmit of failures |
| `src/markdown.rs` | Parser facade | `parse` → `Block` tree; GFM = tables/strikethrough/task lists; alerts/footnotes/etc. skipped defensively |
| `src/markdown_render.rs` | Renderer facade | Serif body probing, flex-wrap chips, syntect code runs, raw HTML dimmed, `[image: alt]` placeholder |
| `src/plantuml.rs` | PlantUML pipeline | Native plantuml-core+resvg render with JVM daemon fallback, clean restart on crash, PNG caching, smetana fallback |
| `Cargo.toml` | Dependency policy | Pinned versions + rationale comments tied to issues #1/#2/#4/#5/#9; `[patch.crates-io]` vendored XIM fix (issue #202) |
| `vendor/gpui-platform-linux/` | Vendored X11 platform crate (issue #202) | Byte-copy of the `gpui_platform_linux` 0.3.0 registry release + pre-handshake XIM guards and fatal-only teardown; re-exports `is_fatal_xim_error` for app-side tests; patched in via `[patch.crates-io]`, kept out of the workspace members so `--locked` release builds are unaffected |
| `.github/workflows/ci.yml` | CI | `cargo check` + `cargo test` on `ubuntu-latest` + `windows-latest` for push/PR to `main` |

---

## 🔗 Module Dependencies & Layering Rules

1. **Dependency direction**: `main` → `app/` (UI) → pure core + render pipelines. Pure-core modules never import GPUI; render pipelines never import `app/`.
2. **Submodule split convention**: a grown top-level module becomes `foo.rs` (facade + `//!` docs) + `foo/` directory with a colocated `foo/tests.rs` (precedents: issues #26–#29).
3. **Byte-range invariant**: every parsed block keeps its source range; document edits must go through `rendered::splice` so untouched bytes stay untouched (minimal diffs on save).
4. **Worker-thread isolation**: JVM (PlantUML) and pure-Rust engine (merman/latex-rust) work runs on dedicated threads; the UI thread only submits requests and polls completed renders once per frame.
5. **Deterministic caching**: cache keys are SHA-256 of (kind, source); render config is stable per session (the smetana/dot probe runs once at engine construction, so every cache key is session-stable).
6. **Visual contract** (design doc §6): light theme default; blue accent `#2563eb`; dirty amber `#f59e0b`; hairline borders `#e5e7eb`; single document pane — opening a file replaces the current one, no tabs (decision #8, option A).
7. **Provenance comments**: top-level modules carry `//!` doc comments citing issue # and decision #; update them whenever behavior changes (they are the primary design record).

### External references (NOT in this repo)

- **Design doc** (§5.1 shell, §5.2 explorer, §5.3 preview, §6 palette — v0.5) and its **decision log** (`decision #1`–`#12`, option letters).
- **Mockups**: `designs/slate-md/mockups/*.html` (e.g. `shell-mode-switcher-option-c.html`, `doc-top-bar-option-b.html`, `empty-state-option-b.html`, `explorer-state-option-b.html`, `tabs-comparison.html`).

Code comments cite these; when they are unavailable, ask instead of fabricating their content.
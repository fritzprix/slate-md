# slate-md

Lightweight native Markdown editor built with [GPUI](https://www.gpui.rs/), featuring offline Mermaid, PlantUML, and LaTeX math rendering, a Light/Dark + user-theme system, and a live settings panel.

## Features

- **Three view modes**
  - **Split Edit** (`Ctrl/Cmd+1`) — 1:1 side-by-side source editor and live rendered preview with proportional scroll sync.
  - **Raw Markdown** (`Ctrl/Cmd+2`) — full-width Markdown source editor with syntax highlighting.
  - **Full Rendered** (`Ctrl/Cmd+3`) — full-width rendered document with click-to-edit inline block editing (splices only the edited block's byte range to keep file diffs minimal).
- **Workspace file explorer** — 1:4 two-column layout showing `.md` / `.markdown` files, folder open, recently opened folders when nothing is open, inline new-file input (no OS dialog), open-file highlighting, unsaved-changes confirmation before switching files or quitting, and collapse/expand with `Ctrl+B` / `⌘B` plus a splitter hover cue.
- **CommonMark / GFM rendering** — headings, tables, task lists, strikethrough, blockquotes, lists, and syntax-highlighted fenced code blocks (`syntect` with pure-Rust `regex-fancy`).
- **100% offline diagrams & math** — all rendering runs locally on background worker threads with SHA-256 content-hash caching (no network requests):
  - **Mermaid** (` ```mermaid `) — pure-Rust headless rendering via `merman` + `merman-export` with bundled fonts, plus a system-font fallback for Korean and emoji.
  - **LaTeX math** (`$...$` inline and `$$...$$` display) — pure-Rust rendering via `latex-rust` with embedded STIX Two Math font.
  - **PlantUML** (` ```plantuml `) — rendered natively in-process (`plantuml-core` + `resvg`, no JVM or `plantuml.jar` needed for the common diagram families), with a persistent local JVM daemon (`java -jar plantuml.jar -pipe -tpng`) as fallback for diagram types the native renderer lacks, and graceful degradation with a one-line hint when neither is available.
- **Diagram zoom viewer** — click any rendered Mermaid or PlantUML diagram to inspect it in a modal overlay that fits on open and fills the document column, with 25%–400% zoom controls (`Escape`, `✕`, or a backdrop click to close).
- **Links in the preview** — click a rendered link to open it; relative links resolve against the document's folder.
- **Inline image rendering** — `![alt](path)` renders in the preview and in PDF exports (local paths and `data:` URIs; remote URLs behind a setting, default off). Feature docs: [SPEC](docs/features/image-display/SPEC.md) · [DESIGN](docs/features/image-display/DESIGN.md) · [MILESTONES](docs/features/image-display/MILESTONES.md).
- **Themes** — built-in Light & Dark variants, four built-in developer presets (**Nord**, **Catppuccin**, **Gruvbox**, **Solarized** — each covering both variants with bundled SIL OFL 1.1 font typography), and user themes in a validated TOML format (schema checks and WCAG contrast warnings). The mode bar keeps `[Themes ▾]` for quick switching (`Built-in` / `Presets` / `User Themes` with hover preview) and the `Light | Dark` segment; chrome, editor, syntax highlighting, and preview colors follow the active theme and persist across restarts. Authoring and GitHub sharing: [GUIDE](docs/features/theme-customization/GUIDE.md).
- **Settings panel** — a ⚙ button opens a right-side hub for reading width, theme management (`+ New Theme`, `Edit`, `Duplicate & Edit`, `Export…`, `Delete`, `Update`), and the collapsible `Theme Files & Import` actions (`Import…`, `Install from GitHub…`, `Open Themes Folder`, `Open in External Editor`, `Rescan`). Light/Dark stays in the top bar. `Manage & Customize Themes…` in the Themes popover opens this hub.
- **Theme Customizer** — editing a theme replaces Settings in the same right-side slot. Sections are collapsible; typography uses a guided font picker and bounded steppers, colors open a picker popover synced with `#rrggbb`, and syntax keys come from a filterable schema list. `Escape` closes an open picker first and never discards the customizer.
- **Reading-width presets** — the rendered column defaults to Wide (960px) with persisted Narrow / Regular / Wide presets.
- **Smooth typing on long documents** — the preview is a cached child view, syntax highlighting runs in a debounced background pass, and Split Edit re-parses are debounced with a highlight cache.

## Keyboard Shortcuts

| Action | Windows / Linux | macOS |
|---|---|---|
| Open folder | `Ctrl+O` | `⌘O` |
| New file | `Ctrl+N` | `⌘N` |
| Save file | `Ctrl+S` | `⌘S` |
| Split Edit mode | `Ctrl+1` | `⌘1` |
| Raw Markdown mode | `Ctrl+2` | `⌘2` |
| Full Rendered mode | `Ctrl+3` | `⌘3` |
| Toggle explorer | `Ctrl+B` | `⌘B` |
| Quit | `Ctrl+Q` | `⌘Q` |
| Dismiss menu / close zoom viewer | `Escape` | `Escape` |

## Optional: PlantUML Setup

Mermaid, LaTeX math, and the common PlantUML diagram families (sequence,
class, component, activity, and more) work out of the box with no external
dependencies — they render natively in-process. A few diagram types (for
example `timing`, `pie`, `nwdiag`) still use the JVM daemon fallback; to
enable them locally:

1. Install a Java Runtime (`java` available on `PATH`).
2. Download `plantuml.jar` from the [PlantUML Releases](https://github.com/plantuml/plantuml/releases) page.
3. Place `plantuml.jar` in the `slate-md` app-data directory for your OS:

| OS | Expected Path |
|---|---|
| Windows | `%APPDATA%\slate-md\plantuml.jar` |
| macOS | `~/Library/Application Support/slate-md/plantuml.jar` |
| Linux | `$XDG_DATA_HOME/slate-md/plantuml.jar` (default: `~/.local/share/slate-md/plantuml.jar`) |

Graphviz (`dot`) is optional on both paths: the native renderer uses a pure-Rust Graphviz port, and the JVM fallback injects `!pragma layout smetana` when `dot` is absent from `PATH` so PlantUML renders with its built-in pure-Java layout engine. If Java or `plantuml.jar` is missing, diagrams the native renderer cannot handle keep their source visible with a non-blocking hint.

## Installation

### Pre-built Binaries

Download the latest release for your platform from [GitHub Releases](https://github.com/fritzprix/slate-md/releases): Windows `setup.exe` or portable `.zip`, macOS `.dmg` or `.tar.gz`, and Linux `AppImage`, `.deb`, or portable `.tar.gz`.

> **Note:** Release binaries are currently unsigned, so Windows SmartScreen or macOS Gatekeeper may show a warning on first launch.

### Building from Source

#### Prerequisites

- **Rust** (edition 2024): `Cargo.toml` declares MSRV `1.89`, while the committed `Cargo.lock` resolves `latex-rust 3.0.3` which requires **rustc ≥ 1.99** (`rustup update stable`). All Rust dependencies are pure Rust (no C/CMake toolchain required).
- **Linux system libraries** (Ubuntu / Debian):
  ```bash
  sudo apt-get update
  sudo apt-get install -y build-essential pkg-config libfontconfig-dev \
    libwayland-dev libxkbcommon-dev libxcb1-dev libxkbcommon-x11-dev libvulkan1
  ```

#### Build, Run, and Test

```bash
# Run in development mode
cargo run

# Build an optimized release binary
cargo build --release --locked

# Check and run tests — unit tests plus headless structural
# UI tests (no display server required)
cargo check && cargo test
```

## Architecture

- **`src/main.rs` & `src/app/`** — GPUI application shell (two-column layout, mode bar, document top bar, file explorer with collapse toggle, settings panel, theme picker, inline block editing, diagram zoom modal).
- **Pure-logic core** (`src/doc.rs`, `src/view_mode.rs`, `src/workspace.rs`, `src/close_flow.rs`, `src/scroll_sync.rs`, `src/rendered.rs`, `src/markdown/`) — GPUI-free, unit-tested document, parser, and layout logic.
- **Theme system** (`src/theme.rs`, `src/theme_manage.rs`, `src/theme_state.rs`, `src/editor_theme.rs`) — TOML schema, validation with contrast warnings, variant resolution, and editor color mapping.
- **Rendering & background pipelines** (`src/markdown_render/`, `src/surfaces.rs`, `src/plantuml/`) — GPUI element rendering plus dedicated worker threads for Mermaid, LaTeX, and PlantUML with SHA-256 caching.
- **Tests** — colocated unit tests plus a headless structural UI harness (`src/app/headless_tests.rs`) that boots the real app on gpui's test platform, so CI runs UI regressions without a display server.

## License

MIT — see [LICENSE](LICENSE).

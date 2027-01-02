<div align="center">
  <img src="assets/slate-md-icon.png" alt="slate-md icon" width="72" />
  <h1>slate-md</h1>
  <p><strong>Fast, native Markdown editor built with <a href="https://www.gpui.rs/">GPUI</a> — 100% offline Mermaid, PlantUML, LaTeX math, and PDF export.</strong></p>

  <p>
    <a href="https://github.com/fritzprix/slate-md/releases/latest">
      <img src="https://img.shields.io/github/v/release/fritzprix/slate-md?style=flat-square" alt="Latest Release" />
    </a>
    <a href="#download">
      <img src="https://img.shields.io/badge/platform-Windows%20%7C%20macOS%20%7C%20Linux-blue?style=flat-square" alt="Platforms" />
    </a>
    <a href="LICENSE">
      <img src="https://img.shields.io/github/license/fritzprix/slate-md?style=flat-square" alt="License" />
    </a>
    <img src="https://img.shields.io/badge/built%20with-Rust%20%2B%20GPUI-orange?style=flat-square" alt="Built with Rust and GPUI" />
  </p>

  <p>
    <a href="https://github.com/fritzprix/slate-md/releases/latest"><strong>Download Latest Release</strong></a>
    &nbsp;·&nbsp;
    <a href="#features">Features</a>
    &nbsp;·&nbsp;
    <a href="#keyboard-shortcuts">Shortcuts</a>
    &nbsp;·&nbsp;
    <a href="#building-from-source">Build from Source</a>
  </p>

  <br />

  <img src="assets/hero-dark.png" alt="slate-md Split Edit mode rendering Markdown tables, LaTeX math, Mermaid, and PlantUML offline" width="960" />
</div>

---

## Why slate-md?

- **Native GPUI speed** — No Electron, no browser engine. Fast startup, low memory usage, and smooth typing even on long documents.
- **100% offline & zero telemetry** — Mermaid, PlantUML, LaTeX math, and PDF export all run locally in-process with no network requests.
- **Zero-setup diagrams & math** — Render ```` ```mermaid ````, ```` ```plantuml ````, and `$...$` / `$$...$$` out of the box, complete with click-to-zoom inspection.
- **Pure-Rust PDF export** — Export selectable, searchable PDFs with embedded diagrams, inline images, and CJK fallback — no headless browser needed.
- **Themes & live customization** — Built-in Light/Dark, four developer presets (**Nord**, **Catppuccin**, **Gruvbox**, **Solarized**), an in-app Theme Customizer, hot reload, and GitHub theme installation.

## Download

Grab the latest pre-built binary for your OS from **[GitHub Releases](https://github.com/fritzprix/slate-md/releases/latest)**:

| Platform | Installer | Portable |
|---|---|---|
| **Windows** (`x86_64`) | `setup.exe` | `.zip` |
| **macOS** (Apple Silicon & Intel) | `.dmg` | `.tar.gz` |
| **Linux** (`x86_64`, glibc ≥ 2.39) | `.AppImage` · `.deb` | `.tar.gz` |

> **Note:** Release binaries are currently unsigned, so Windows SmartScreen (*More info → Run anyway*) or macOS Gatekeeper (*right-click → Open*) may show a warning on first launch.

## Features

- **Three view modes**
  - **Split Edit** (`Ctrl/Cmd+1`) — 1:1 side-by-side source editor and live rendered preview with proportional scroll sync.
  - **Raw Markdown** (`Ctrl/Cmd+2`) — full-width Markdown source editor with syntax highlighting.
  - **Full Rendered** (`Ctrl/Cmd+3`) — full-width rendered document with click-to-edit inline block editing (splices only the edited block's byte range to keep file diffs minimal).
- **CommonMark / GFM & inline media** — headings, tables, task lists, strikethrough, blockquotes, lists, syntax-highlighted fenced code blocks, clickable relative links, and inline image rendering (`![alt](path)` for local paths and `data:` URIs, plus opt-in remote URLs).
- **100% offline diagrams & math** — all rendering runs locally on background worker threads with SHA-256 content-hash caching:
  - **Mermaid** (` ```mermaid `) — pure-Rust headless rendering with bundled fonts and system-font fallback for CJK and emoji.
  - **LaTeX math** (`$...$` inline and `$$...$$` display) — pure-Rust rendering with embedded STIX Two Math font.
  - **PlantUML** (` ```plantuml `) — native in-process rendering for common diagram families (sequence, class, component, activity, and more) with no JVM required, plus an optional local JVM daemon fallback.
  - **Diagram zoom viewer** — click any rendered Mermaid or PlantUML diagram to inspect it in a theme-matched modal overlay with 25%–400% zoom controls (`Escape`, `✕`, or backdrop click to close).
- **Offline PDF export** — export from the mode bar (`PDF ▾`) or File menu using a pure-Rust engine with selectable text, CJK/symbol fallback, inline images, and light-friendly diagram styling.
- **Workspace file explorer** — collapsible sidebar (`Ctrl/Cmd+B`) with drag-and-drop move/copy, trash-aware delete with undo, inline new file/folder creation, inline content search, recent folders, and unsaved-changes confirmation.
- **Session restore** — automatically restores the last open folder, active file, expanded directories, view mode, and sidebar state on relaunch. See [Session Restore docs](docs/features/session-restore/README.md).
- **Themes, Settings & Customizer** — built-in Light & Dark variants, four bundled developer presets (**Nord**, **Catppuccin**, **Gruvbox**, **Solarized** with SIL OFL 1.1 typography), quick hover-preview switching, reading-width presets (`Narrow` / `Regular` / `Wide`), a live right-side **Theme Customizer** (guided font picker, color picker, WCAG contrast warnings, hot reload), and GitHub theme installation. See the [Theme Authoring Guide](docs/features/theme-customization/GUIDE.md).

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

<details>
<summary><strong>Optional: Extended PlantUML Setup (JVM Fallback)</strong></summary>

<br />

Mermaid, LaTeX math, and the common PlantUML diagram families (sequence, class, component, activity, and more) work out of the box with no external dependencies. A few diagram types (for example `timing`, `pie`, `nwdiag`) use an optional local JVM daemon fallback. To enable them locally:

1. Install a Java Runtime (`java` available on `PATH`).
2. Download `plantuml.jar` from the [PlantUML Releases](https://github.com/plantuml/plantuml/releases) page.
3. Place `plantuml.jar` in the `slate-md` app-data directory for your OS:

| OS | Expected Path |
|---|---|
| Windows | `%APPDATA%\slate-md\plantuml.jar` |
| macOS | `~/Library/Application Support/slate-md/plantuml.jar` |
| Linux | `$XDG_DATA_HOME/slate-md/plantuml.jar` (default: `~/.local/share/slate-md/plantuml.jar`) |

Graphviz (`dot`) is optional on both paths: the native renderer uses a pure-Rust Graphviz port, and the JVM fallback injects `!pragma layout smetana` when `dot` is absent from `PATH`. If Java or `plantuml.jar` is missing, unsupported diagrams keep their source visible with a non-blocking hint.

</details>

## Building from Source

### Prerequisites

- **Rust** (edition 2024): `Cargo.toml` declares MSRV `1.89`, while the committed `Cargo.lock` resolves `latex-rust 3.0.3` which requires **rustc ≥ 1.99** (`rustup update stable`). All Rust dependencies are pure Rust (no C/CMake toolchain required).
- **Linux system libraries** (Ubuntu / Debian):
  ```bash
  sudo apt-get update
  sudo apt-get install -y build-essential pkg-config libfontconfig-dev \
    libwayland-dev libxkbcommon-dev libxcb1-dev libxkbcommon-x11-dev libvulkan1
  ```

### Build, Run, and Test

```bash
# Run in development mode
cargo run

# Build an optimized release binary
cargo build --release --locked

# Check and run tests — unit tests plus headless structural
# UI tests (no display server required)
cargo check && cargo test
```

## Architecture & Docs

- **`src/main.rs` & `src/app/`** — GPUI application shell (two-column layout, mode bar, document top bar, file explorer, settings panel, theme picker & customizer, inline block editing, diagram zoom modal).
- **Pure-logic core** (`src/doc.rs`, `src/view_mode.rs`, `src/workspace.rs`, `src/close_flow.rs`, `src/scroll_sync.rs`, `src/rendered.rs`, `src/markdown/`) — GPUI-free, unit-tested document, parser, and layout logic.
- **Theme system** (`src/theme.rs`, `src/theme_manage.rs`, `src/theme_state.rs`, `src/editor_theme.rs`) — TOML schema, validation with contrast warnings, variant resolution, and editor color mapping.
- **Rendering & export pipelines** (`src/markdown_render/`, `src/surfaces.rs`, `src/plantuml/`, `src/pdf_export/`) — GPUI element rendering, dedicated worker threads for Mermaid/LaTeX/PlantUML with SHA-256 caching, and pure-Rust PDF export.
- **Tests** — colocated unit tests plus a headless structural UI harness (`src/app/headless_tests.rs`) that boots the real app on GPUI's test platform without a display server.
- **Feature Docs** — [Theme Authoring Guide](docs/features/theme-customization/GUIDE.md) · Image Display ([SPEC](docs/features/image-display/SPEC.md) · [DESIGN](docs/features/image-display/DESIGN.md) · [MILESTONES](docs/features/image-display/MILESTONES.md)) · Open Text Files ([SPEC](docs/features/open-text-files/SPEC.md) · [DESIGN](docs/features/open-text-files/DESIGN.md) · [MILESTONES](docs/features/open-text-files/MILESTONES.md)) · Keybindings ([SPEC](docs/features/keybindings/SPEC.md) · [DESIGN](docs/features/keybindings/DESIGN.md) · [MILESTONES](docs/features/keybindings/MILESTONES.md))

## License

MIT — see [LICENSE](LICENSE).

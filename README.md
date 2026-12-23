# slate-md

Lightweight native Markdown editor built with [GPUI](https://www.gpui.rs/), featuring offline Mermaid, PlantUML, and LaTeX math rendering.

## Features

- **Three view modes**
  - **Split Edit** (`Ctrl/Cmd+1`) — 1:1 side-by-side source editor and live rendered preview with proportional scroll sync.
  - **Raw Markdown** (`Ctrl/Cmd+2`) — full-width Markdown source editor with syntax highlighting.
  - **Full Rendered** (`Ctrl/Cmd+3`) — full-width rendered document with click-to-edit inline block editing (splices only the edited block's byte range to keep file diffs minimal).
- **Workspace file explorer** — 1:4 two-column layout showing `.md` / `.markdown` files, folder open, file creation (header button and folder context menu), open-file highlighting, and unsaved-changes confirmation before switching files or quitting.
- **CommonMark / GFM rendering** — headings, tables, task lists, strikethrough, blockquotes, lists, and syntax-highlighted fenced code blocks (`syntect` with pure-Rust `regex-fancy`).
- **100% offline diagrams & math** — all rendering runs locally on background worker threads with SHA-256 content-hash caching (no network requests):
  - **Mermaid** (` ```mermaid `) — pure-Rust headless rendering via `merman` + `merman-export` with bundled fonts.
  - **LaTeX math** (`$...$` inline and `$$...$$` display) — pure-Rust rendering via `latex-rust` with embedded STIX Two Math font.
  - **PlantUML** (` ```plantuml `) — rendered natively in-process (`plantuml-core` + `resvg`, no JVM or `plantuml.jar` needed for the common diagram families), with a persistent local JVM daemon (`java -jar plantuml.jar -pipe -tpng`) as fallback for diagram types the native renderer lacks, and graceful degradation with a one-line hint when neither is available.
- **Diagram zoom viewer** — click any rendered Mermaid or PlantUML diagram to inspect it in a modal overlay with 25%–400% zoom controls (`Escape` or `✕` to close).

## Keyboard Shortcuts

| Action | Windows / Linux | macOS |
|---|---|---|
| Open folder | `Ctrl+O` | `⌘O` |
| New file | `Ctrl+N` | `⌘N` |
| Save file | `Ctrl+S` | `⌘S` |
| Split Edit mode | `Ctrl+1` | `⌘1` |
| Raw Markdown mode | `Ctrl+2` | `⌘2` |
| Full Rendered mode | `Ctrl+3` | `⌘3` |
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

Download the latest archive for Windows (`x86_64`), macOS (`aarch64` / `x86_64`), or Linux (`x86_64`) from [GitHub Releases](https://github.com/fritzprix/slate-md/releases).

> **Note:** Release binaries are currently unsigned, so Windows SmartScreen or macOS Gatekeeper may show a warning on first launch.

### Building from Source

#### Prerequisites

- **Rust** (edition 2024): `Cargo.toml` declares MSRV `1.85`, while the committed `Cargo.lock` resolves `latex-rust 3.0.3` which requires **rustc ≥ 1.99** (`rustup update stable`). All Rust dependencies are pure Rust (no C/CMake toolchain required).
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

# Check and run unit tests
cargo check && cargo test
```

## Architecture

- **`src/main.rs` & `src/app/`** — GPUI application shell (two-column layout, mode bar, document top bar, file explorer, inline block editing, diagram zoom modal).
- **Pure-logic core** (`src/doc.rs`, `src/view_mode.rs`, `src/workspace.rs`, `src/close_flow.rs`, `src/scroll_sync.rs`, `src/rendered.rs`, `src/markdown/`) — GPUI-free, unit-tested document, parser, and layout logic.
- **Rendering & background pipelines** (`src/markdown_render/`, `src/surfaces.rs`, `src/plantuml/`) — GPUI element rendering plus dedicated worker threads for Mermaid, LaTeX, and PlantUML with SHA-256 caching.

## License

MIT — see [LICENSE](LICENSE).

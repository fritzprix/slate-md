<!--
RELEASE_NOTES.md — the user-facing part of every slate-md GitHub Release body.

The release workflow (.github/workflows/release.yml) prepends this file to the
release body via `body_path`; GitHub's auto-generated "What's Changed" notes and
the Full Changelog link are appended below it automatically
(`generate_release_notes: true`). Never hand-edit the changelog into this file.

Per release, the maintainer:
  1. Replaces the `<tag>` / `<version>` tokens and fills in the highlights +
     concrete asset names for the tag being cut (style precedent: the v0.2.0
     release body).
  2. Keeps the Installation section in sync if the pipeline's artifact names
     ever change. Current naming (verified against release.yml): archives,
     setup.exe, .dmg, and AppImage keep the full tag including the leading
     "v" (`slate-md-v0.3.0-...`); the .deb version is the tag minus the
     leading "v" (`slate-md_0.3.0_amd64.deb`).
-->

# slate-md `v0.5.0-rc.1` — release candidate

**Release candidate for v0.5.0: an offline pure-Rust PDF export engine, a full theme system (four built-in presets, a live Theme Customizer, GitHub theme install, hot reload), themed diagram rendering, and a rebuilt file explorer with drag-and-drop, trash-aware delete, and inline search.**

> **This is a pre-release (RC).** It is published for validation of the v0.5.0
> line — installers and portable archives are built by the same pipeline as a
> final release, but the tag is marked as a pre-release on GitHub. Please report
> findings as issues; the final **v0.5.0** follows once the RC soaks.

slate-md is a lightweight native Markdown editor built with [GPUI](https://gpui.rs), with first-class offline **Mermaid**, **PlantUML**, and **LaTeX** rendering — no network required.

## 🚀 What's in this release candidate

- **PDF export (#131–#135, #141)**: export the current document to PDF with a **pure-Rust, fully offline** engine — no headless browser, no external service. A mode-bar popover and a File-menu entry start the export, with toast feedback on success and failure. Output handles CJK and symbol fallback, real advance widths and word wrapping, Type 3 glyph dictionaries, and embeds a `ToUnicode` map so exported text stays selectable and searchable; diagrams print in a light-friendly theme.
- **Inline image rendering (#169–#171)**: `![alt](path)` images render in the preview **and** in PDF exports — local paths and `data:` URIs, plus remote URLs behind a setting (default off, offline-first). PNG / JPEG / SVG / WebP / GIF-first-frame decode on a bounded worker (10 MB body cap, 16.7 Mpixel downscale cap); missing or undecodable images degrade to a labeled chip with the failure reason instead of breaking the document.
- **Theme system v2 (#144–#158)**: theme manifests move to **schema v2** (`meta` / `typography` / `source`) with SemVer and version-bounds validation and atomic persistence. Four **built-in developer presets** — **Nord**, **Catppuccin**, **Gruvbox**, **Solarized** — ship with bundled SIL OFL 1.1 fonts and appear in the Themes picker (`Built-in` / `Presets` / `User Themes`) and the ⚙ Settings panel, with `Duplicate` / `Export` actions. Preset typography and semantic Markdown/code syntax scopes apply to both the editor and the preview.
- **Theme Customizer & GitHub install (#145, #148)**: an in-app **live Theme Customizer** panel edits colors and typography with instant preview, and themes can be **installed from GitHub** (repo → install, manual Update) with a bundled authoring guide (`docs/features/theme-customization/GUIDE.md`).
- **Theme hot reload (#150)**: user theme files reload while the app runs; when the editor has unsaved changes, a conflict banner asks before swapping, and the active slot is swapped before repaint so the new theme never flashes stale.
- **Themed diagram rendering (#131–#133)**: Mermaid, PlantUML, and math PNGs now follow the active theme, figure cards blend seamlessly into the themed background, and the diagram **zoom viewer** canvas and backdrop match the theme. PlantUML block comments are parsed for accurate theme detection.
- **File explorer rebuild (#114–#126)**: a **unified context menu** (five entries on files, folders, and empty space), **drag-and-drop** — internal move within the tree and external copy onto folder rows or the header — **smart delete** that moves to the OS trash with an undo toast, **inline New Folder** creation with sibling dedup, and an **inline search filter** that matches file contents. Non-Markdown files are listed greyed-out instead of hidden, folder scans run off the UI thread, and renames remap the selected folder's descendants.
- **File menu & CLI (#113, #117, #142)**: an in-window **File menu bar** with a Close File action, command-line arguments that open **files and directories** (unreadable paths fail fast with exit code 1 before the UI starts), and opening a new folder now closes the stale document instead of leaving it behind.
- **Preview robustness (#151)**: the cached preview wakes correctly when background renders complete, so diagrams and math can no longer stay stuck unrendered.

> **Caveats**: binaries and installers remain **unsigned** — expect SmartScreen (Windows) / Gatekeeper (macOS) warnings on first run. Building from source requires Rust 1.89+ (effective MSRV via latex-rust). The PlantUML JVM daemon remains an optional fallback for diagram families the native renderer doesn't cover. Linux release binaries require **glibc ≥ 2.39**.

| Platform | Installer | Portable |
|---|---|---|
| Windows x86_64 | `slate-md-v0.5.0-rc.1-windows-x86_64-setup.exe` | `slate-md-v0.5.0-rc.1-windows-x86_64.zip` |
| macOS Apple Silicon | `slate-md-v0.5.0-rc.1-macos-aarch64.dmg` | `slate-md-v0.5.0-rc.1-macos-aarch64.tar.gz` |
| macOS Intel | `slate-md-v0.5.0-rc.1-macos-x86_64.dmg` | `slate-md-v0.5.0-rc.1-macos-x86_64.tar.gz` |
| Linux x86_64 | `slate-md-v0.5.0-rc.1-x86_64.AppImage` · `slate-md_0.5.0-rc.1_amd64.deb` | `slate-md-v0.5.0-rc.1-linux-x86_64.tar.gz` |

## 📦 Installation

### Windows (x86_64)

Run `slate-md-v0.5.0-rc.1-windows-x86_64-setup.exe` (per-user install, no admin
required). Portable: extract `slate-md-v0.5.0-rc.1-windows-x86_64.zip`.

> **Not code-signed yet**: SmartScreen may warn on first run —
> **More info → Run anyway**.

### macOS (Apple Silicon / Intel)

Open `slate-md-v0.5.0-rc.1-macos-aarch64.dmg` (or `-x86_64.dmg`) and drag
**slate-md** to Applications. Portable: the matching `.tar.gz`.

> **Not notarized yet**: Gatekeeper may warn on first run —
> right-click → **Open**, or System Settings → Privacy & Security → **Open Anyway**.

### Linux (x86_64)

`chmod +x slate-md-v0.5.0-rc.1-x86_64.AppImage && ./slate-md-v0.5.0-rc.1-x86_64.AppImage`,
or install the `.deb`: `sudo apt install ./slate-md_0.5.0-rc.1_amd64.deb`
(desktop entry and icon included). Portable:
`slate-md-v0.5.0-rc.1-linux-x86_64.tar.gz`.

## 🔧 Requirements & notes

- **Offline-first**: Mermaid, PlantUML, LaTeX, and PDF export all run locally;
  no network calls. PlantUML's optional JVM daemon is only a fallback. GitHub
  theme installs are the one explicitly user-initiated network action.
- **Unsigned binaries**: see caveats per platform above.
- **Verify downloads** (optional): compare `sha256sum` of each asset against
  the checksums published with the release.
- **Linux glibc floor**: Linux release binaries are built on Ubuntu 24.04 and
  require **glibc ≥ 2.39** (Ubuntu 24.04 or newer; 22.04 and older are not
  supported). Issue #111.
- **From source**: Rust 1.89+ (`cargo build --release`); tests run headless
  (`cargo test`) with no display server required.
- **RC feedback**: file issues against the RC — theme presets/customizer, PDF
  export fidelity (CJK, symbols, page breaks), and explorer drag-and-drop /
  trash behaviour are the areas most in need of real-world testing.
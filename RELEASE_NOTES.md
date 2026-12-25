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

# slate-md `v0.4.0`

**Themes at last — built-in Light & Dark plus user themes with a picker and hover preview — alongside a new Settings panel, reading-width presets, and a faster, more robust rendered preview.**

slate-md is a lightweight native Markdown editor built with [GPUI](https://gpui.rs), with first-class offline **Mermaid**, **PlantUML**, and **LaTeX** rendering — no network required.

## 🚀 What's in this release

- **Theme system (#79–#92)**: a minimal, validated theme format (TOML, schema + WCAG contrast warnings) ships built-in **Light** and **Dark** variants. Switch from the mode bar's Light|Dark segment, browse user themes in a picker with **hover preview**, and manage themes (add/edit/delete) from the new management core. Theme colors drive the chrome, editor, syntax highlighting, and preview palette; your choice persists across restarts.
- **Settings panel (#100)**: a ⚙ button opens a right-side panel with live controls for reading width, theme, and Light/Dark — changes apply instantly and stay in sync with the mode bar.
- **Reading-width presets (#97)**: the rendered column now defaults to **Wide (960px)** with persisted presets (Narrow / Regular / Wide).
- **Explorer quality-of-life (#99, #66, #63)**: collapse/expand the tree with **Ctrl+B / Cmd+B** (with a splitter hover cue), create files inline instead of via OS dialog, and recently opened folders show when nothing is open.
- **Zoom viewer fixes (#98)**: diagrams fill the document column, fit on open, edges stay reachable, and a backdrop click closes.
- **Rendered-preview robustness (#95, #64, #59, #57, #51)**: Full Rendered mode wraps long text and fits wide figures instead of clipping; relative links resolve against the document folder; narrow-width inline code, list bullets, and blockquotes lay out correctly; rendered views scroll properly.
- **Performance (#71, #72, #58)**: the preview is a cached child view (no per-keystroke rebuild), syntax highlighting runs in a debounced background pass, and Split Edit re-parses are debounced with a highlight cache — typing stays smooth on long documents.
- **Mermaid Korean & emoji (#65)**: diagrams render CJK and emoji via system font fallback, offline.
- **Headless UI test harness (#89)**: structural UI tests (boot, typing, debounce, mode/theme switches, file open) now run in CI without a display server — regressions get caught before release.
- **Platform polish (#54, #50, #101, #102)**: embedded Windows app icon in exe + installer, platform-correct shortcut labels, macOS packaged as a proper `.app` bundle with `.icns` icon in the DMG, and Linux window app_id + X11 icon + desktop entry/icon in the `.deb`.

> **Caveats**: binaries and installers remain **unsigned** — expect SmartScreen (Windows) / Gatekeeper (macOS) warnings on first run. Building from source requires Rust 1.89+ (effective MSRV via latex-rust). The PlantUML JVM daemon remains an optional fallback for diagram families the native renderer doesn't cover.

| Platform | Installer | Portable |
|---|---|---|
| Windows x86_64 | `slate-md-v0.4.0-windows-x86_64-setup.exe` | `slate-md-v0.4.0-windows-x86_64.zip` |
| macOS Apple Silicon | `slate-md-v0.4.0-macos-aarch64.dmg` | `slate-md-v0.4.0-macos-aarch64.tar.gz` |
| macOS Intel | `slate-md-v0.4.0-macos-x86_64.dmg` | `slate-md-v0.4.0-macos-x86_64.tar.gz` |
| Linux x86_64 | `slate-md-v0.4.0-x86_64.AppImage` · `slate-md_0.4.0_amd64.deb` | `slate-md-v0.4.0-linux-x86_64.tar.gz` |

## 📦 Installation

### Windows (x86_64)

Run `slate-md-v0.4.0-windows-x86_64-setup.exe` (per-user install, no admin
required). Portable: extract `slate-md-v0.4.0-windows-x86_64.zip`.

> **Not code-signed yet**: SmartScreen may warn on first run —
> **More info → Run anyway**.

### macOS (Apple Silicon / Intel)

Open `slate-md-v0.4.0-macos-aarch64.dmg` (or `-x86_64.dmg`) and drag
**slate-md** to Applications. Portable: the matching `.tar.gz`.

> **Not notarized yet**: Gatekeeper may warn on first run —
> right-click → **Open**, or System Settings → Privacy & Security → **Open Anyway**.

### Linux (x86_64)

`chmod +x slate-md-v0.4.0-x86_64.AppImage && ./slate-md-v0.4.0-x86_64.AppImage`,
or install the `.deb`: `sudo apt install ./slate-md_0.4.0_amd64.deb` (desktop
entry and icon included). Portable: `slate-md-v0.4.0-linux-x86_64.tar.gz`.

## 🔧 Requirements & notes

- **Offline-first**: Mermaid, PlantUML, and LaTeX all render locally; no
  network calls. PlantUML's optional JVM daemon is only a fallback.
- **Unsigned binaries**: see caveats per platform above.
- **Verify downloads** (optional): compare `sha256sum` of each asset against
  the checksums published with the release.
- **Linux glibc floor**: Linux release binaries are built on Ubuntu 24.04 and
  require **glibc ≥ 2.39** (Ubuntu 24.04 or newer; 22.04 and older are not
  supported). Issue #111.
- **From source**: Rust 1.89+ (`cargo build --release`); tests run headless
  (`cargo test`) with no display server required.

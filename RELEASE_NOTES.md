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

# slate-md `<tag>`

**<one-line summary of this release — operator edits per release>**

slate-md is a lightweight native Markdown editor built with [GPUI](https://gpui.rs), with first-class offline **Mermaid**, **PlantUML**, and **LaTeX** rendering — no network required.

## 🚀 What's in this release

<!-- Operator: 2–5 honest bullets about this release (features, fixes, caveats). -->
<!-- Then replace the placeholder tokens in the table below with the concrete
     asset names for this tag (e.g. <tag> → v0.3.0, <version> → 0.3.0). -->

| Platform | Installer | Portable |
|---|---|---|
| Windows x86_64 | `slate-md-<tag>-windows-x86_64-setup.exe` | `slate-md-<tag>-windows-x86_64.zip` |
| macOS Apple Silicon | `slate-md-<tag>-macos-aarch64.dmg` | `slate-md-<tag>-macos-aarch64.tar.gz` |
| macOS Intel | `slate-md-<tag>-macos-x86_64.dmg` | `slate-md-<tag>-macos-x86_64.tar.gz` |
| Linux x86_64 | `slate-md-<tag>-x86_64.AppImage` · `slate-md_<version>_amd64.deb` | `slate-md-<tag>-linux-x86_64.tar.gz` |

## 📦 Installation

In the names below, `<tag>` is the release tag (e.g. `v0.3.0`) and `<version>`
is the tag without the leading `v` (e.g. `0.3.0`, used by the `.deb`).

### Windows (x86_64)

Run the installer `slate-md-<tag>-windows-x86_64-setup.exe` — it installs
per-user (no admin required), adds a Start Menu entry, and offers an optional
desktop icon. Prefer portable? Extract `slate-md-<tag>-windows-x86_64.zip`
and run `slate-md.exe`.

> The installer and binary are **not code-signed yet**: SmartScreen may warn
> on first run — **More info → Run anyway**.

### macOS (Apple Silicon or Intel)

Open the DMG matching your Mac — `slate-md-<tag>-macos-aarch64.dmg`
(Apple Silicon) or `slate-md-<tag>-macos-x86_64.dmg` (Intel) — and drag
**slate-md** to **Applications**. Prefer portable? Use the matching `.tar.gz`.

> Not notarized yet: if Gatekeeper warns on first launch, right-click →
> **Open** (or approve in System Settings → Privacy & Security).

### Linux (x86_64)

- **AppImage** (run anywhere, no install):
  `chmod +x slate-md-<tag>-x86_64.AppImage && ./slate-md-<tag>-x86_64.AppImage`
- **.deb** (system install, dependencies resolved automatically):
  `sudo apt install ./slate-md_<version>_amd64.deb`
- **Portable**: `tar -xzf slate-md-<tag>-linux-x86_64.tar.gz && ./slate-md`

> On systems without FUSE, run the AppImage with `--appimage-extract-and-run`.

## 🔧 Requirements & notes

- x86_64 Windows, macOS (Apple Silicon or Intel), or Linux with Wayland/X11
  and a Vulkan-capable GPU. Portable builds need the GPUI system libraries
  (fontconfig, wayland, xkbcommon, xcb, vulkan) — see the
  [gpui.rs install docs](https://gpui.rs); the `.deb` declares its runtime
  dependencies automatically.
- **PlantUML** rendering uses a local daemon: provide a JRE + `plantuml.jar`
  (see the README) for diagram support; without them the app degrades
  gracefully (the source stays visible with a hint). Mermaid and LaTeX render
  offline with no extra setup.
- **Verify your download**: every asset has a SHA-256 digest recorded by
  GitHub (Releases API `assets[].digest`); compare it against
  `sha256sum <file>` before installing.

<!-- The auto-generated "What's Changed" notes and the Full Changelog link are
     appended below this guide by the release workflow — nothing to add here. -->
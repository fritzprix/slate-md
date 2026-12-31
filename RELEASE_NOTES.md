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

# slate-md `v0.6.0` — minor release

**The keybinding release: three built-in presets (Default / eclipse / emacs), a small modal vim mode, an inline rebinding editor with explicit save, one portable `keybindings.toml`, and a Settings → Keybindings section — plus hardened Korean IME (XIM) input, editor search-panel fixes, and stderr diagnostics — all offline, no new rendering.**

> **Minor release.** The keybinding feature (M1–M4, #194, PRs #195–#198) and
> its follow-ups (#200, #201) land in this release, together with Korean IME
> hardening (#202, #204, #205), editor search-panel fixes (#213, #214), and
> `RUST_LOG` diagnostics (#203).

slate-md is a lightweight native Markdown editor built with [GPUI](https://gpui.rs), with first-class offline **Mermaid**, **PlantUML**, and **LaTeX** rendering — no network required.

## 🚀 What's in this release

- **Keybinding presets (#191–#193)**: **Default** reproduces the current built-in map exactly (zero regression); **eclipse** is the standardized IDE scheme (arrows, shift+arrows selection, ctrl+arrows word motion, home/end, ctrl-c/x/v/z); **emacs** is the readline scheme on single ctrl keys (`ctrl-b/f/p/n` move, `ctrl-a/e` line home/end, `ctrl-d` delete char, `ctrl-k` delete to end of line, `ctrl-w` delete word back, `ctrl-/` undo), with Linux/Windows alternates so `ctrl-a`/`ctrl-f` never orphan SelectAll/Search.
- **Portable `keybindings.toml` (#191)**: one file in the platform config directory holds the preset selection + the user's override bindings — copy it to migrate the whole setup across machines. Best-effort loading (missing/malformed/unknown fields → defaults + warnings, never fatal); hand edits survive saves (`toml_edit` preserves comments and formatting).
- **Settings → Keybindings (#192, #193)**: preset rows apply **live** and patch only the file's `preset` field; a path row, "Open file" (creates a commented starter template), "Reload" (re-reads manual edits live), and a validation warning list with toast surfacing.
- **Inline rebinding editor & explicit save (#200, #201)**: an effective-binding table with inline capture, conflict blocking, and a modifier-only filter; changes are staged as a draft and persisted only via explicit Save (Restore reverts the draft), and the `toml_edit` round-trip keeps hand edits in `keybindings.toml` intact.
- **Small modal vim (#193)**: with the vim preset active and the document editor focused, Normal/Insert/Visual modes with motions (`h j k l w b e 0 $ gg G` + arrows), operators (`d c y` + motions, `dd`, `yy`), entry (`i a o A I`), `x`, `p`, and visual `y`/`d`; a NORMAL/INSERT/VISUAL chip renders in the document top bar. `d`/`x` never clobber the system clipboard; text objects, macros, registers, `/` search, counts, and `.` repeat are deferred.
- **Korean IME (XIM) hardening (#202, #205)**: pre-handshake XIM guards and survival of non-fatal protocol errors via a vendored `gpui_platform_linux` patch, X11 `XIM_SERVERS` fallback with input-context focus management, and a quiet `XMODIFIERS`/`XIM` environment diagnostic in Settings → General for Linux X11 sessions.
- **IME composition bypass (#204)**: vim keystroke interception is bypassed during active IME composition, so jamo/Hangul input reaches the editor instead of being consumed by the vim layer.
- **Editor search-panel fixes (#213, #214)**: the search panel closes on Escape and stays open when Escape dismisses a higher overlay, and gpui-kit `Assets` are registered so component icons render.
- **Diagnostics logging (#203)**: `env_logger` is initialized at startup so `RUST_LOG` diagnostics reach stderr.

> **Caveats**: binaries and installers remain **unsigned** — expect SmartScreen (Windows) / Gatekeeper (macOS) warnings on first run. The modal vim mode is intentionally small (see deferrals above). The PlantUML JVM daemon remains an optional fallback for diagram families the native renderer doesn't cover. Linux release binaries require **glibc ≥ 2.39**.

| Platform | Installer | Portable |
|---|---|---|
| Windows x86_64 | `slate-md-v0.6.0-windows-x86_64-setup.exe` | `slate-md-v0.6.0-windows-x86_64.zip` |
| macOS Apple Silicon | `slate-md-v0.6.0-macos-aarch64.dmg` | `slate-md-v0.6.0-macos-aarch64.tar.gz` |
| macOS Intel | `slate-md-v0.6.0-macos-x86_64.dmg` | `slate-md-v0.6.0-macos-x86_64.tar.gz` |
| Linux x86_64 | `slate-md-v0.6.0-x86_64.AppImage` · `slate-md_0.6.0_amd64.deb` | `slate-md-v0.6.0-linux-x86_64.tar.gz` |

## 📦 Installation

### Windows (x86_64)

Run `slate-md-v0.6.0-windows-x86_64-setup.exe` (per-user install, no admin
required). Portable: extract `slate-md-v0.6.0-windows-x86_64.zip`.

> **Not code-signed yet**: SmartScreen may warn on first run —
> **More info → Run anyway**.

### macOS (Apple Silicon / Intel)

Open `slate-md-v0.6.0-macos-aarch64.dmg` (or `-x86_64.dmg`) and drag
**slate-md** to Applications. Portable: the matching `.tar.gz`.

> **Not notarized yet**: Gatekeeper may warn on first run —
> right-click → **Open**, or System Settings → Privacy & Security → **Open Anyway**.

### Linux (x86_64)

`chmod +x slate-md-v0.6.0-x86_64.AppImage && ./slate-md-v0.6.0-x86_64.AppImage`,
or install the `.deb`: `sudo apt install ./slate-md_0.6.0_amd64.deb`
(desktop entry and icon included). Portable:
`slate-md-v0.6.0-linux-x86_64.tar.gz`.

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
- **From source**: current Rust stable (`cargo build --release`) — the
  committed lockfile resolves `latex-rust 3.0.3`, which requires rustc ≥ 1.99
  (`Cargo.toml` declares MSRV 1.89); tests run headless (`cargo test`) with no
  display server required.
- **Feedback**: file issues — keybinding presets and the modal vim mode,
  Korean IME input on X11, and `keybindings.toml` migration remain the areas
  most in need of real-world testing.
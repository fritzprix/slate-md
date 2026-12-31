# 🔁 Workflows (`workflows.md`)

> **Note for AI Agents**: Read this guide when preparing changes, commits, PRs, or reasoning about how work lands in this repo.

---

## 🧩 Issue-driven development (observed convention)

Git history shows a strict issue → branch → PR → main flow (GitHub issue numbers drive everything):

1. Take a GitHub issue on `fritzprix/slate-md` (e.g. `#26`).
2. Work on a branch named `devloops/issue-NN` (the `devloops/` prefix comes from external issue-orchestration tooling; an untracked local `.devloops.yml` at the repo root makes the loop config explicit — `forge: github`, `test_cmd: bash scripts/verify.sh` (wrapper: warnings-fatal `cargo check` + `cargo test`; issue #251), `stack_prs: false` — and is intentionally not committed).
3. Commit with Conventional Commits, subject carrying the issue ref:
   - `feat(app): diagram zoom viewer — modal overlay with zoom controls (issue #12)`
   - `fix(rendered): PlantUML figure card + inline math error message (issue #24)`
   - `refactor(markdown_render): split src/markdown_render.rs into submodules (issue #29)`
   - `chore: untrack runtime app.log and ignore it`
4. Open a PR into `main`; CI must pass (`cargo check` + `cargo test`, ubuntu + windows).
5. Merge — history shows merge commits like `Merge pull request #NN from fritzprix/devloops/issue-NN`.

---

## 🎨 Design governance

- UI work follows the external **design doc** (§ references, v0.5) and its **decision log** (`decision #N, option X`). Code comments cite the governing decision; keep citations accurate.
- Mockups referenced as `designs/slate-md/mockups/*.html` live **outside** this repo. If a task needs them and they are unavailable, ask rather than invent.

---

## 🧱 Large-file refactor pattern

Recent history standardizes splitting fat modules:

1. Create a `foo/` directory next to `foo.rs`.
2. Move sections into named submodules; keep `foo.rs` as the public facade with its `//!` docs.
3. Add `foo/tests.rs` and wire it with `#[cfg(test)]`.

Precedents: issues #27 (`markdown`), #28 (`plantuml`), #29 (`markdown_render`), #26 (`app`).

---

## 🏷️ Releases

- **Release pipeline** — `.github/workflows/release.yml` (issues #38, #41, #42):
  - Trigger: push a `v*` tag (e.g. `v0.2.0`) → builds + publishes a GitHub Release; `workflow_dispatch` → build-only dry run (artifacts attached to the run, no Release).
  - Artifacts — each platform publishes a portable archive **plus installers** (issue #41):
    - Windows `x86_64` (MSVC): `.zip` + Inno Setup `.exe` (per-user, no admin; Start Menu entry + optional desktop icon).
    - Linux `x86_64` (GNU): `.tar.gz` + `AppImage` (linuxdeploy) + `.deb` (cargo-deb; runtime deps computed by dpkg-shlibdeps; tag-derived version).
    - macOS `aarch64` + `x86_64` (cross-compiled on the arm64 runner): `.tar.gz` + `.dmg` (hdiutil, drag-to-Applications).
    Archives contain the binary + LICENSE + README; installers carry the same payload.
  - Release job (tags only): `softprops/action-gh-release@v2` publishes the curated `RELEASE_NOTES.md` (repo root) via `body_path` — the job checks the repo out for it — and keeps `generate_release_notes: true`, so the final body = user guide **prepended to** the auto-generated "What's Changed" + Full Changelog link (issue #42); tags containing `-` (e.g. `v0.2.0-rc.1`) publish as pre-releases.
- **Release notes policy** (issue #42): `RELEASE_NOTES.md` is the user-facing guide — intro, per-release highlights + concrete asset table, per-platform install commands, requirements & caveats (unsigned-binary warnings, PlantUML JRE, SHA-256 verification). The auto "What's Changed" / Full Changelog are appended by the workflow — never hand-edit them into the file. Per release: update the highlights and the asset names, and keep the install instructions in sync with the pipeline's artifacts (archives, setup `.exe`, `.dmg`, AppImage keep the full tag including the `v`; the `.deb` version drops it).
- **Install (end users)**: Windows → run the setup `.exe`; macOS → open the `.dmg` and drag to Applications; Linux → run the `AppImage` directly or `sudo apt install ./slate-md_*.deb`.
- **To release**: bump the `Cargo.toml` version → update `RELEASE_NOTES.md` (highlights + concrete asset names for the tag) → merge to `main` → `git tag vX.Y.Z && git push origin vX.Y.Z`.
- **Caveats**: binaries and installers are unsigned (no certificates yet) — expect SmartScreen (Windows) / Gatekeeper (macOS) warnings; PlantUML rendering needs a local JRE + `plantuml.jar` at runtime (graceful degradation without them). First cold tag build takes ~15–40 min per platform; rust-cache speeds up later runs.
- Tag history: `v0.1.0`, `v0.2.0`, `v0.3.0`.

---

## 🧹 Housekeeping

- `app.log` is runtime output — keep it gitignored; never commit build artifacts (`target/`, `debug/`, `*.pdb`, `rustc-ice-*.txt`, `mutants.out*`).
- Keep `.libragent/` (agent workspace state) out of commits unless deliberately adding workspace skills.
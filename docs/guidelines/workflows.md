# 🔁 Workflows (`workflows.md`)

> **Note for AI Agents**: Read this guide when preparing changes, commits, PRs, or reasoning about how work lands in this repo.

---

## 🧩 Issue-driven development (observed convention)

Git history shows a strict issue → branch → PR → main flow (GitHub issue numbers drive everything):

1. Take a GitHub issue on `fritzprix/slate-md` (e.g. `#26`).
2. Work on a branch named `devloops/issue-NN` (the `devloops/` prefix comes from external issue-orchestration tooling; a `.devloops.yml` is referenced by CI comments but is not tracked in this repo).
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

- Single tag so far: `v0.1.0` (matches `Cargo.toml` version `0.1.0`).
- No release automation in the repo; bump `Cargo.toml` version + create the tag manually when releasing.

---

## 🧹 Housekeeping

- `app.log` is runtime output — keep it gitignored; never commit build artifacts (`target/`, `debug/`, `*.pdb`, `rustc-ice-*.txt`, `mutants.out*`).
- Keep `.libragent/` (agent workspace state) out of commits unless deliberately adding workspace skills.
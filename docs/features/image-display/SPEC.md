# Image Display — SPEC

Feature slug: `image-display` · Status: specified, not implemented · Interview date: 2026-12-27

## Problem & Goal

`![alt](path)` currently renders as an `[image: alt]` chip in the preview
(`src/markdown_render.rs:34` — "no image pipeline is in #2's scope"); the
markdown parser already produces `Inline::Image` (`src/markdown.rs:81`,
`src/markdown/inlines.rs:111-117`), so only rendering is missing. Users must
leave the app to see a document's images, and PDF exports omit them.

**Goal**: render inline images in the live preview and in PDF exports,
offline-first, on background worker threads, degrading to the existing chip
plus a one-line reason whenever an image cannot be produced — never blocking
the editor and never panicking a UI path.

## Requirements

### REQ-001 — Preview renders local PNG/JPEG images
Inline `![alt](rel/or/abs.png|jpg)` renders as an image scaled to the preview
column in **both** Full Rendered and the Split Edit preview pane.
*Acceptance criteria*: headless test asserts an image surface exists with
non-empty pixels and plausible dimensions for a real file; the `[image: alt]`
chip is no longer emitted for a resolvable source; manual smoke in both view
modes.

### REQ-002 — `data:` URI images render
`data:image/png;base64,…` (and JPEG) render like local files, subject to the
REQ-005 size cap.
*Acceptance criteria*: headless test renders a small embedded PNG; a
`data:` URI above the cap degrades with the `TooLarge` reason.

### REQ-003 — Path resolution rules
Relative paths resolve against the **document's directory** when the document
is saved; against the **current working directory** for an unsaved buffer;
`..` traversal is allowed (local trust, no confinement). A path that does not
resolve degrades per REQ-006.
*Acceptance criteria*: unit tests cover saved-doc, unsaved-buffer, absolute,
`..`, and missing-path cases; the missing case shows the documented reason.

### REQ-004 — Remote images behind a setting (default off)
`https://…` images render only when the `remote_images` setting is on
(**default off**, offline-first), exposed as a toggle in the Settings panel
(`src/app/settings_panel.rs`) and persisted in `src/ui_state.rs`. Guardrails
while on: 10 s timeout, 10 MB body cap, at most 3 redirects, no auth/cookies.
Every failure degrades per REQ-006.
*Acceptance criteria*: setting off → chip + reason; setting on with a local
test server (or injected transport) → renders; timeout/size/redirect breach →
the documented reason; the Settings panel toggle updates the value and
persists across restarts.

### REQ-005 — Decode pipeline: worker thread, cache, scaling, caps
Decoding runs off the UI thread on the existing surface worker. Decoded
images are cached in a bounded LRU keyed by source identity plus local
`(mtime, size)` (remote: URL). Images are downscaled to the preview column
width and **never upscaled** past source size; a maximum pixel cap applies
(oversized images are downscaled to the cap; a cap breach on bytes degrades
with a reason).
*Acceptance criteria*: unit tests for cache key, invalidation on mtime change,
and scale factor `min(1, preview_width / src_width)`; headless test shows the
UI path consumes worker output (no decode on the UI thread).

### REQ-006 — Degradation is a chip plus one reason
Any failure keeps the `[image: alt]` chip and adds a one-line reason drawn
from a closed user-facing set: `file not found`, `unsupported format`,
`too large`, `remote images disabled`, `fetch failed` (internal `ImageReason`
variants in `DESIGN.md` map 1-to-1 or N-to-1 onto these five messages). The
source line is never lost — the same policy as the PlantUML/Mermaid degraded
view.
*Acceptance criteria*: headless test enumerates every `ImageReason` variant
for a crafted failure and asserts its mapped user-facing message; no panic,
no empty surface, source preserved.

### REQ-007 — PDF export embeds the same images
PDF export embeds decoded images through the existing image machinery
(`src/pdf_export.rs` `EmittedImage` / `/Im{n}` resources) at export fidelity.
*Acceptance criteria*: export test asserts an `/Im` resource exists and page
content streams reference it; embedded pixels match the decoder output.

### REQ-008 — Transparency is composited as-is
Transparent regions stay transparent; the preview background shows through.
No checkerboard, no white matte.
*Acceptance criteria*: headless test asserts alpha survives into the surface
pixels for a transparent PNG.

### REQ-009 — (M2) SVG, WebP, GIF-first-frame
SVG renders through `usvg` (already in the tree via `resvg`); WebP through the
`image` crate; animated GIF shows its **first frame** (no playback).
*Acceptance criteria*: one headless render test per format; GIF test asserts
frame 0 dimensions.

### REQ-010 — Observability and rollout
No telemetry and no new logging surface: the degradation hint is the only
observability. Rollout follows the normal release train; no migration; the
only default-off knob is `remote_images`.
*Acceptance criteria*: review confirms no telemetry hooks added; settings
persistence test.

### REQ-011 — Showcase proves success and degradation
A committed script generates repo-root `assets/showcase.png` (gradient + text
placeholder), and `docs/showcase.md:519` is updated to
`![쇼케이스 이미지](../assets/showcase.png)` so it resolves to
`assets/showcase.png` from `docs/` under REQ-003; the showcase keeps one
intentionally dangling reference to demonstrate the REQ-006 reason.
*Acceptance criteria*: the showcase image renders in the guard test; a
dangling reference produces the `file not found` chip + reason.

### REQ-012 — Documentation index
Root `README.md` links this feature's SPEC/DESIGN/MILESTONES; all relative
links resolve.
*Acceptance criteria*: link check passes.

## Non-goals

- Animated playback (GIF/WebP animation).
- Click-to-open in an OS viewer; image editing or insertion UI.
- Remote authentication, cookies, or per-origin caching beyond the session LRU.
- `<img>` inside raw HTML (raw HTML stays dimmed source in v1).
- Cross-session persistent image cache.

## Constraints & Edge Cases

- Offline-first: no network I/O unless `remote_images` is on.
- No C toolchain: decoders stay pure Rust (`image` crate features, `usvg`).
- No panics in UI paths; probe before assuming a format.
- Memory: bounded LRU (entry count + pixel budget) and a per-image byte cap.
- Editing a referenced file while open invalidates the cache via the mtime key.
- Images inside table cells, quotes, and lists resolve like other inline
  surfaces (the surface collector already walks those containers).
- Windows path separators and UNC paths normalize before cache keying.
- `data:` URIs and remote bodies are size-checked before full decode.

## Decision Log

| ID | Decision | Rationale | Date |
|---|---|---|---|
| D-01 | Local + `data:` always; remote https behind `remote_images`, default off | Offline-first principle; avoids surprise network I/O | 2026-12-27 |
| D-02 | M1 PNG+JPEG; M2 SVG (usvg) + WebP + GIF first frame | `image` crate currently enables only `png`; usvg already in tree | 2026-12-27 |
| D-03 | Degrade = existing chip + one-line reason | Mirrors the PlantUML/Mermaid degraded-view policy | 2026-12-27 |
| D-04 | Worker-thread decode + LRU `(identity, mtime, size)` + downscale + pixel cap | Matches the mermaid/math worker pattern; keeps typing smooth | 2026-12-27 |
| D-05 | Non-goals: animation, click-to-open, edit/insert UI, remote auth | Keeps M1/M2 bounded | 2026-12-27 |
| D-06 | Preview **and** PDF export in M1 | The `/Im` embed machinery already exists; doing both at once avoids a second contract change | 2026-12-27 |
| D-07 | Remote guardrails 10 s / 10 MB / ≤3 redirects / no auth | Bounds worst-case worker occupancy | 2026-12-27 |
| D-08 | Doc-dir anchoring; unsaved → CWD + reason; `..` allowed | Matches link resolution already shipped for preview links | 2026-12-27 |
| D-09 | Transparency as-is, no matte | Preview background is theme-owned; a matte would fight themes | 2026-12-27 |
| D-10 | Colocated unit + headless render + PDF `/Im` tests + manual smoke | Repo test convention (`tests.rs` siblings, headless UI tests) | 2026-12-27 |
| D-11 | Milestones M1 core → M2 extensions → M3 production | Smallest verifiable slices | 2026-12-27 |
| D-12 | No telemetry; hint is the only observability | Offline-first, no network reporting | 2026-12-27 |
| D-13 | Generate `assets/showcase.png` by committed script | Proves REQ-001/011 without shipping a binary blob by hand | 2026-12-27 |

## Open Questions

- OQ-01 GIF/WebP animation playback — **deferred** past M3; non-goal D-05,
  playback needs an animation loop in the preview that M1–M3 do not require.
- OQ-02 Cross-session cache persistence — **deferred**; mtime-keyed
  invalidation makes an in-session LRU safe, and persistence adds a
  stale-bytes risk for little gain at current document sizes.
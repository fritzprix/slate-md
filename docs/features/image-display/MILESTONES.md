# Image Display — MILESTONES

Companion to [SPEC.md](SPEC.md) and [DESIGN.md](DESIGN.md). Ordered; each
milestone's exit criteria are objective and verifiable.

## M1: Core image rendering

**Goal**: inline PNG/JPEG images render in the preview (both view modes) and
in PDF exports, offline-first, with worker decode, bounded cache, scaling,
caps, and the closed-reason degradation.
**Scope**: REQ-001, REQ-002, REQ-003, REQ-005, REQ-006, REQ-007, REQ-008.
**Depends on**: —.
**Exit criteria**:
- `cargo check && cargo test` green, including new headless tests: image
  surface non-empty with plausible dims; `data:` URI render; transparency
  alpha preserved; every `ImageReason` enumerable.
- PDF export test asserts an `/Im` resource and a content-stream reference.
- Unit tests pass for saved-doc / unsaved / absolute / `..` / missing paths.
- Manual smoke: a document referencing a real PNG shows the image in Full
  Rendered and Split Edit, and the same image appears in a PDF export.
**Deferred decisions / risks**: none new; ADR-04 (single worker queue) means
a pathological image stalls other surfaces — accepted for M1.

## M2: Format and source extensions

**Goal**: SVG / WebP / GIF-first-frame render; remote https images behind the
`remote_images` setting (`src/ui_state.rs` + `src/app/settings_panel.rs`
toggle) with the agreed guardrails.
**Scope**: REQ-004, REQ-009.
**Depends on**: M1.
**Exit criteria**:
- Headless render tests pass for SVG, WebP, and GIF (frame 0 dims).
- Setting off → chip + `RemoteDisabled`; on → render via injected transport;
  timeout / 10 MB / >3-redirect breaches produce their reasons.
- Settings panel exposes the `remote_images` toggle and persists it across
  restarts (settings test).
**Deferred decisions / risks**: animation playback stays deferred (OQ-01).

## M3: Production

**Goal**: harden limits, prove the feature in the showcase, index the docs.
**Scope**: REQ-010, REQ-011, REQ-012.
**Depends on**: M2.
**Exit criteria**:
- Oversize/over-cap tests pass (pixel cap downscale, byte-cap reason).
- `scripts/gen-showcase-image.py` committed and generates repo-root
  `assets/showcase.png`, with `docs/showcase.md:519` updated to
  `../assets/showcase.png`; the showcase guard test asserts the image surface
  renders and a dangling reference yields the `file not found` chip.
- README links resolve to SPEC/DESIGN/MILESTONES; release notes mention the
  feature; normal release-train rollout (no migration).
**Deferred decisions / risks**: cross-session cache persistence (OQ-02).
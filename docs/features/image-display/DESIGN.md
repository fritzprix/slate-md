# Image Display — DESIGN

Companion to [SPEC.md](SPEC.md). Status: specified, not implemented.

## Architecture & Components

| Component | Change | REQs |
|---|---|---|
| `src/markdown/inlines.rs` | none — `Inline::Image { dest, alt }` (`src/markdown.rs:81-86`) already exists | — |
| `src/image_surface.rs` (**new**, pure logic) | classifies a source (`Local` / `Data` / `Remote`), resolves paths (doc-dir / CWD), enforces caps, builds cache keys, owns `ImageReason` + REQ-006 message mapping | REQ-002, 003, 004, 005, 006 |
| `src/surfaces.rs` | `SurfaceKind::Image` + decoded-image payload/cache alongside existing PNG-byte surfaces; threads `base_dir: Option<&Path>` (and M2 `remote_images: bool`) into `ensure_requests`/`snapshot`; worker decodes (`image` crate / `usvg`), applies scale/pixel caps, and caches decoded `RgbaImage` in a bounded LRU | REQ-001, 005, 006 |
| `src/markdown_render/inlines.rs` | replaces the `[image: alt]` branch (`inlines.rs:137-146`) to render the decoded image via GPUI `ImageSource::Render(Arc<RenderImage>)` (with RGBA→BGRA swap) at scaled size, or chip + reason on `Failed` | REQ-001, 006, 008 |
| `src/app/preview_view.rs` | passes active document `base_dir` (and M2 `remote_images`) into `SurfaceEngine::ensure_requests` / `snapshot` | REQ-001, 003, 004 |
| `src/pdf_export.rs` & `src/pdf_export/layout.rs` | adds `base_dir: Option<&Path>` to `ExportRequest`, resolves `Inline::Image` (`layout.rs:349`), converts decoded `RgbaImage` → `DecodedPng` (RGB + optional alpha plane) for existing `png::embed` / `/Im{n}` path | REQ-007 |
| `src/ui_state.rs` & `src/app/settings_panel.rs` | persists `remote_images: bool` (default `false`) in `ui_state.rs` and exposes a toggle in `settings_panel.rs` | REQ-004 |
| remote transport | `ureq` 2 (existing dep, rustls) on the worker thread with timeout / body cap / redirect cap | REQ-004 |
| `scripts/gen-showcase-image.py` (**new**, M3) | generates repo-root `assets/showcase.png` (gradient + text placeholder); `docs/showcase.md:519` updated to `../assets/showcase.png` | REQ-011 |

Layering rule honoured: `image_surface.rs` is pure logic (no GPUI, no network
in the classify/resolve step); all I/O and decoding stay on the worker.

## Data / Interface Contracts

```rust
enum ImageSource {
    Local { path: PathBuf },          // resolved per REQ-003
    Data { mime: String, bytes: Vec<u8> },
    Remote { url: String },           // only when remote_images is on
}

enum ImageReason {
    NotFound,                          // → "file not found"
    UnsupportedFormat,                 // → "unsupported format"
    TooLarge { bytes: usize, pixels: u64 }, // → "too large"
    RemoteDisabled,                    // → "remote images disabled"
    FetchTimeout,                      // → "fetch failed"
    FetchHttp { code: u16 },           // → "fetch failed"
    RedirectLimit,                     // → "fetch failed"
    Io { msg: String },                // → "file not found" (NotFound) or "fetch failed" / I/O reason
}

struct ImageCacheKey {
    identity: ImageIdentity,          // canonical path + (mtime, size) | URL
}

// Display scale (REQ-005): never upscale past source size.
scale = min(1.0, preview_width_px / source_width_px)
```

Error behavior: the worker never panics; every failure becomes
`Outcome::Failed { reason }`, which the preview turns into chip + reason and
the PDF export skips with the same reason recorded in the export log line.

## Key Trade-offs

- **ADR-01 remote default off** (rejected: default on) — offline-first is a
  repo principle; a surprising network fetch on first open is worse than a
  chip. The setting is one boolean.
- **ADR-02 SVG via `usvg`** (rejected: `image` crate `svgz`) — usvg is already
  in the tree via `resvg`; a second SVG rasterizer would duplicate deps.
- **ADR-03 GIF first frame** (rejected: animation playback) — playback needs
  a preview animation loop; first frame covers static screenshots (OQ-01).
- **ADR-04 reuse the surface worker** (rejected: dedicated image thread pool)
  — mermaid/math already prove the pattern; one queue keeps ordering and
  backpressure simple.
- **ADR-05 mtime+size cache key** (rejected: content hash) — hashing large
  files on every keystroke-reparse is wasted work; mtime invalidation is
  sufficient and matches the render cache's spirit.
- **ADR-06 worker decodes to pixels instead of re-encoding PNG** (rejected:
  re-encoded PNG bytes) — GPUI 0.3.0's `ImageSource::Render(Arc<RenderImage>)`
  takes BGRA `Frame` buffers (RGBA→BGRA channel swap from `RgbaImage`), and
  `src/pdf_export/png.rs::embed` takes `DecodedPng` (RGB + optional alpha
  plane). Converting directly from decoded `RgbaImage` avoids PNG re-encoding
  overhead on every decode.

## Production Readiness

- No telemetry, no new log sinks; the degradation hint is the only surface
  (REQ-010).
- Memory bounds: LRU entry cap + pixel budget + per-image byte cap;
  `data:`/remote bodies size-checked before decode.
- Security: no remote auth/cookies; images only (no script execution);
  `..` traversal accepted by design (local trust, D-08).
- Migration: none; the only new persisted key is `remote_images`.

## Verification & Test Strategy

| REQ | Verification |
|---|---|
| 001, 002, 008, 009 | headless render tests asserting non-empty pixels + dims (+ alpha for 008) |
| 003 | colocated unit tests for every resolution base |
| 004 | injected-transport test: off → reason; on → render; timeout/size/redirect → reason |
| 005 | unit tests: cache key, mtime invalidation, scale factor; headless: decode off UI thread |
| 006 | headless test enumerating every `ImageReason` |
| 007 | PDF export test asserting `/Im` + content-stream reference |
| 010, 011, 012 | settings persistence test; showcase guard test; README link check |
| all | manual visual smoke (both view modes + PDF) listed in MILESTONES exit criteria |
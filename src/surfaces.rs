//! Offline math and Mermaid rendering surfaces (issue #5).
//!
//! Fenced ```mermaid blocks and `$ … $` / `$$ … $$` math spans are
//! rendered 100% locally by pure-Rust engines — `merman` for Mermaid,
//! `latex-rust` (with its embedded STIX Two Math font) for LaTeX math —
//! on one dedicated worker thread. Results are cached by the SHA-256
//! of (kind, source) exactly like the PlantUML pipeline (issue #4), and
//! the renderer shows cached PNGs through gpui's `img` element. No
//! browser, no network, no system toolchain: diagram and math source
//! never leaves the machine, and the build stays toolchain-free.
//!
//! Degradation mirrors issue #4: a construct the engine rejects fails
//! that one surface with the engine's own message shown under the
//! preserved source; nothing blocks the editor. A failed surface is
//! not resubmitted within the session (no render churn), matching the
//! deterministic-cache philosophy of issue #4.
//!
//! Theme note (issue #131): every surface renders with the active
//! [`crate::diagram_theme::DiagramTheme`] derived from the resolved preview palette —
//! Mermaid through a compiled merman theme document (transparent
//! canvas, `surface` node fills, `accent` strokes, `ink` labels,
//! `ink_dim` edges, `border` clusters; a source that declares its own
//! Mermaid theme wins via `ThemePrecedence::Source`), math through the
//! palette's ink on a transparent PNG. The theme hash is part of every
//! cache key, so a variant flip re-keys the bounded LRU caches instead
//! of invalidating them: a flip back serves cached bytes.
//!
//! Degradation mirrors issue #4: a construct the engine rejects fails
//! that one surface with the engine's own message shown under the
//! preserved source; nothing blocks the editor. A failed surface is
//! not resubmitted within the session (no render churn), matching the
//! deterministic-cache philosophy of issue #4 — failed entries are
//! keyed per theme, so a failure under one theme never blocks the
//! other.

mod engine;
#[cfg(test)]
mod tests;
mod worker;

pub use engine::{SurfaceEngine, is_mermaid};
pub(crate) use worker::{build_engines, render_surface};

use crate::image_surface;
use gpui::RenderImage;
use image::RgbaImage;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

// ----- views & snapshots -----

/// Which engine renders one surface. The variant is part of the cache
/// key: the same source text renders differently per kind (and math
/// display style differs from inline style), so the bytes must never
/// be shared across kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SurfaceKind {
    /// A ```mermaid fence.
    Mermaid,
    /// An inline `$ … $` span (text style).
    MathInline,
    /// A `$$ … $$` block (display style).
    MathDisplay,
    /// An inline `![alt](dest)` image (issue #169).
    Image,
}

impl SurfaceKind {
    /// The cache-key tag (stable; changing it invalidates caches).
    fn tag(self) -> &'static str {
        match self {
            SurfaceKind::Mermaid => "mermaid",
            SurfaceKind::MathInline => "math-inline",
            SurfaceKind::MathDisplay => "math-display",
            SurfaceKind::Image => "image",
        }
    }
}

/// Decoded image payload for one inline image (issue #169): the GPUI
/// `RenderImage` built once on the worker (issue #187 — the channel
/// swap and `RenderImage::new` happen there, so repaints reuse the
/// same texture handle instead of re-uploading pixels per frame).
#[derive(Clone, Debug)]
pub struct DecodedSurfaceImage {
    pub width: u32,
    pub height: u32,
    /// Issue #187: the GPUI render surface built once on the worker
    /// (RGBA→BGRA swap + `RenderImage::new`), so every repaint reuses
    /// the same texture handle instead of reallocating pixels and
    /// re-uploading to the sprite atlas per frame. Pixels read back
    /// BGRA via [`RenderImage::as_bytes`].
    pub render_image: Arc<RenderImage>,
}

/// Issue #187: GPUI `RenderImage` stores BGRA; decoded surfaces are
/// RGBA. Built once on the worker thread, never on the UI thread.
fn bgra_render_image(rgba: RgbaImage) -> Arc<RenderImage> {
    let mut bgra = rgba;
    for pixel in bgra.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Arc::new(RenderImage::new([image::Frame::new(bgra)]))
}

/// What the renderer should show for one inline image this frame.
#[derive(Clone)]
pub enum ImageView {
    Ready(DecodedSurfaceImage),
    Pending,
    Failed(String),
}

/// SHA-256 cache key for one surface (issue #5, mirroring issue #4's
/// change 1, extended by issue #131): the kind tag, the theme hash,
/// and the source bytes. The same source renders differently per kind
/// *and* per theme (math display style differs from inline; Mermaid
/// and math colors follow the palette), so the bytes must never be
/// shared across kinds or themes. Mixing the theme in — instead of
/// clearing the cache on a variant flip — is what makes a flip back
/// serve cached bytes.
fn cache_key(kind: SurfaceKind, theme_hash: &[u8; 32], source: &str) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(kind.tag().as_bytes());
    h.update([0xffu8]);
    h.update(theme_hash);
    h.update([0xffu8]);
    h.update(source.as_bytes());
    h.finalize().into()
}

/// What the renderer should show for one surface this frame.
#[derive(Debug, Clone, PartialEq)]
pub enum RenderView {
    /// Cached PNG bytes — render with `img`.
    Image(Arc<[u8]>),
    /// Request in flight (or not yet submitted): show a placeholder.
    Pending,
    /// The engine rejected the source: show its message.
    Failed(String),
}

/// Immutable per-frame snapshot handed to the (pure) renderer.
#[derive(Debug, Clone, Default)]
pub struct Surfaces {
    /// Issue #131: the theme hash the engine keyed its cache with —
    /// [`Self::view`] recomputes keys under the same theme so the
    /// renderer and the worker can never disagree about identity.
    theme_hash: [u8; 32],
    entries: HashMap<[u8; 32], Arc<[u8]>>,
    failed: HashMap<[u8; 32], String>,
    /// Issue #169: document directory used to resolve relative image
    /// paths; `None` means an unsaved buffer (resolve against CWD).
    base_dir: Option<PathBuf>,
    /// Issue #170: the `remote_images` setting this snapshot was
    /// taken under. [`Self::image_view`] fails remote destinations
    /// immediately while it is off (REQ-004: no fetch, chip +
    /// reason) — and because no failure entry is recorded for the
    /// gated case, flipping the setting on retries without a cache
    /// clear (the no-resubmit rule only masks recorded failures).
    remote_images: bool,
    images: HashMap<[u8; 32], DecodedSurfaceImage>,
    image_failed: HashMap<[u8; 32], String>,
    /// Issue #187: known `(width, height)` per destination from an
    /// earlier successful decode, for the open document only — the
    /// renderer reserves the same box while a re-decode is in flight
    /// instead of collapsing to the chip.
    image_dims: HashMap<String, (u32, u32)>,
}

impl Surfaces {
    /// Resolve one surface source to what to show this frame. Unknown
    /// sources read as [`RenderView::Pending`]: the app submits
    /// requests before every snapshot, so "unknown" only means "the
    /// next frame will show it".
    pub fn view(&self, kind: SurfaceKind, source: &str) -> RenderView {
        let key = cache_key(kind, &self.theme_hash, source);
        if let Some(bytes) = self.entries.get(&key) {
            return RenderView::Image(bytes.clone());
        }
        if let Some(msg) = self.failed.get(&key) {
            return RenderView::Failed(msg.clone());
        }
        RenderView::Pending
    }

    /// Resolve one inline image destination for this frame. Unknown
    /// sources read as [`ImageView::Pending`].
    pub fn image_view(&self, dest: &str) -> ImageView {
        // Issue #170 (REQ-004): with the setting off, remote
        // destinations degrade immediately — the worker never
        // submits a fetch, so nothing is in flight or recorded. The
        // gate precedes the cache lookups: the setting governs
        // rendering, not just fetching, so a decode cached under an
        // earlier "on" frame does not leak through a flip to "off".
        if !self.remote_images && image_surface::is_remote(dest) {
            return ImageView::Failed(
                image_surface::ImageReason::RemoteDisabled
                    .user_message()
                    .to_string(),
            );
        }
        match image_surface::cache_key(dest, self.base_dir.as_deref()) {
            Err(reason) => ImageView::Failed(reason.user_message().to_string()),
            Ok(key) => {
                if let Some(image) = self.images.get(&key) {
                    return ImageView::Ready(image.clone());
                }
                if let Some(msg) = self.image_failed.get(&key) {
                    return ImageView::Failed(msg.clone());
                }
                ImageView::Pending
            }
        }
    }

    /// Issue #187: dimensions recorded from an earlier successful
    /// decode of this destination — `None` until the first decode
    /// lands (or once the document leaves and the engine retires the
    /// entry).
    pub fn image_dimensions(&self, dest: &str) -> Option<(u32, u32)> {
        self.image_dims.get(dest).copied()
    }
}

//! App-facing engine: `SurfaceEngine` (worker-thread ownership, the
//! SHA-256 render caches, snapshots), plus block scanning (`is_mermaid`
//! and the `collect_*` traversals).

use super::cache_key;
use super::worker::{Job, Outcome, worker_loop};
use super::{DecodedSurfaceImage, SurfaceKind, Surfaces};
use crate::diagram_theme::DiagramTheme;
use crate::image_surface;
use crate::markdown::{Block, Inline, TableCell};
use crate::render_cache::LruCache;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};

// ----- the engine (app-facing) -----

/// The app-facing math/Mermaid pipeline (issue #5). Owns the worker
/// thread and the SHA-256 render cache. The UI thread only calls
/// [`SurfaceEngine::ensure_requests`], [`SurfaceEngine::poll`], and
/// [`SurfaceEngine::snapshot`] — all non-blocking. Issue #131: the
/// caches are bounded LRUs keyed per theme, and every call carries
/// the active [`DiagramTheme`].
pub struct SurfaceEngine {
    tx: Option<Sender<Job>>,
    rx: Option<Receiver<Outcome>>,
    worker: Option<std::thread::JoinHandle<()>>,
    cache: Arc<Mutex<LruCache<Arc<[u8]>>>>,
    failed: Arc<Mutex<LruCache<String>>>,
    /// Issue #169: decoded inline images, keyed by source identity.
    image_cache: Arc<Mutex<LruCache<DecodedSurfaceImage>>>,
    image_failed: Arc<Mutex<LruCache<String>>>,
    /// Issue #187: dimensions of the open document's decoded images,
    /// keyed by destination — backs the layout-stable pending box and
    /// is retired per document on every `ensure_requests`.
    image_dims: Arc<Mutex<HashMap<String, (u32, u32)>>>,
    /// Keys with a render in flight (dedupe; main-thread only).
    pending: HashSet<[u8; 32]>,
    /// Set when completions landed since the last [`Self::take_done`].
    done: bool,
}

impl SurfaceEngine {
    pub fn new() -> Self {
        Self {
            tx: None,
            rx: None,
            worker: None,
            // Issue #131: bounded LRU caches — the theme hash is part
            // of every key, so both themes' renders coexist under the
            // entry/byte budgets instead of growing unbounded.
            cache: Arc::new(Mutex::new(LruCache::new_default())),
            failed: Arc::new(Mutex::new(LruCache::new_default())),
            image_cache: Arc::new(Mutex::new(LruCache::new(
                crate::render_cache::CACHE_MAX_ENTRIES,
                crate::render_cache::IMAGE_CACHE_MAX_BYTES,
            ))),
            image_failed: Arc::new(Mutex::new(LruCache::new_default())),
            image_dims: Arc::new(Mutex::new(HashMap::new())),
            pending: HashSet::new(),
            done: false,
        }
    }

    /// Submit render jobs for every Mermaid fence and math span (at any
    /// nesting) that is neither cached, failed, nor already in flight.
    /// Idempotent; the app calls this before each frame's snapshot.
    /// Issue #131: `theme` keys the cache and rides the jobs; a cache
    /// hit refreshes the entry's LRU position. Issue #170:
    /// `remote_images` gates remote image destinations — with the
    /// setting off they are never submitted (the snapshot degrades
    /// them immediately instead, and the absence of a recorded
    /// failure keeps a later flip-on from being masked by the
    /// no-resubmit rule).
    pub fn ensure_requests(
        &mut self,
        blocks: &[Block],
        theme: &DiagramTheme,
        base_dir: Option<&Path>,
        remote_images: bool,
    ) {
        let mut requests = Vec::new();
        collect_surfaces(blocks, &mut requests);
        let theme_hash = theme.hash_tag();
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        let failed = self.failed.lock().unwrap_or_else(|e| e.into_inner());
        let jobs: Vec<([u8; 32], SurfaceKind, String)> = requests
            .into_iter()
            .filter_map(|(kind, source)| {
                if kind == SurfaceKind::Image {
                    return None;
                }
                let key = cache_key(kind, &theme_hash, &source);
                if self.pending.contains(&key) || failed.peek(&key).is_some() {
                    return None;
                }
                if cache.get(&key).is_some() {
                    // Cached render for this theme — `get` refreshed
                    // its LRU position, so hot diagrams survive
                    // eviction pressure.
                    return None;
                }
                Some((key, kind, source.to_string()))
            })
            .collect();
        drop(cache);
        drop(failed);

        let mut image_dests = Vec::new();
        collect_images(blocks, &mut image_dests);
        let mut image_cache = self.image_cache.lock().unwrap_or_else(|e| e.into_inner());
        let image_failed = self.image_failed.lock().unwrap_or_else(|e| e.into_inner());
        // Issue #187: pin every live destination of the open document
        // so eviction cannot cycle the document's own images
        // (evict→re-decode→evict oscillation under the byte budget),
        // and retire dimension entries for documents that left.
        let mut pin_keys: HashSet<[u8; 32]> = HashSet::new();
        let mut image_jobs: Vec<([u8; 32], String)> = Vec::new();
        for dest in &image_dests {
            // Issue #170 (REQ-004): a remote destination with
            // the setting off is never submitted — no socket,
            // no worker job, no recorded failure.
            if !remote_images && image_surface::is_remote(dest) {
                continue;
            }
            let key = match image_surface::cache_key(dest, base_dir) {
                Ok(key) => key,
                Err(_) => continue,
            };
            pin_keys.insert(key);
            if self.pending.contains(&key) || image_failed.peek(&key).is_some() {
                continue;
            }
            if image_cache.get(&key).is_some() {
                continue;
            }
            image_jobs.push((key, dest.clone()));
        }
        image_cache.set_pinned(&pin_keys);
        drop(image_cache);
        drop(image_failed);
        self.image_dims
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|dest, _| image_dests.iter().any(|keep| keep == dest));

        if jobs.is_empty() && image_jobs.is_empty() {
            return;
        }
        self.spawn_worker();
        let tx = self.tx.as_ref().expect("worker just spawned");
        for (key, kind, source) in jobs {
            self.pending.insert(key);
            let _ = tx.send(Job::Render {
                key,
                kind,
                source,
                theme: *theme,
            });
        }
        let base_dir_owned = base_dir.map(Path::to_path_buf);
        for (key, dest) in image_jobs {
            self.pending.insert(key);
            let _ = tx.send(Job::DecodeImage {
                key,
                dest,
                base_dir: base_dir_owned.clone(),
                remote_images,
            });
        }
    }

    fn spawn_worker(&mut self) {
        if self.worker.is_some() {
            return;
        }
        let (jtx, jrx) = mpsc::channel();
        let (otx, orx) = mpsc::channel();
        let worker = std::thread::spawn(move || worker_loop(jrx, otx));
        self.tx = Some(jtx);
        self.rx = Some(orx);
        self.worker = Some(worker);
    }

    /// Move finished renders into the cache (call once per frame).
    pub fn poll(&mut self) {
        let Some(rx) = self.rx.as_ref() else {
            return;
        };
        loop {
            match rx.try_recv() {
                Ok(Outcome::Rendered { key, bytes }) => {
                    let len = bytes.len();
                    self.cache.lock().unwrap_or_else(|e| e.into_inner()).insert(
                        key,
                        Arc::from(bytes.into_boxed_slice()),
                        len,
                    );
                    self.pending.remove(&key);
                    self.done = true;
                }
                Ok(Outcome::Failed { key, error }) => {
                    let len = error.len();
                    self.failed
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .insert(key, error, len);
                    self.pending.remove(&key);
                    self.done = true;
                }
                Ok(Outcome::ImageReady { key, dest, image }) => {
                    let len = (image.width as usize)
                        .saturating_mul(image.height as usize)
                        .saturating_mul(4);
                    self.image_dims
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .insert(dest, (image.width, image.height));
                    self.image_cache
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .insert(key, image, len);
                    self.pending.remove(&key);
                    self.done = true;
                }
                Ok(Outcome::ImageFailed { key, error }) => {
                    let len = error.len();
                    self.image_failed
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .insert(key, error, len);
                    self.pending.remove(&key);
                    self.done = true;
                }
                Err(mpsc::TryRecvError::Empty) | Err(mpsc::TryRecvError::Disconnected) => break,
            }
        }
    }

    /// `true` once after a batch of completions landed: the app
    /// notifies so the next frame picks the new images up.
    pub fn take_done(&mut self) -> bool {
        std::mem::take(&mut self.done)
    }

    /// Whether any submission is still in flight — submitted by
    /// `ensure_requests` but not finished by the render worker (or not
    /// drained by `poll`) yet. Issue #151: the preview's render-wake
    /// task uses this to decide whether to keep polling; when it goes
    /// false the wake disarms itself.
    pub fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }

    /// Immutable renderer snapshot for this frame, keyed under the
    /// given theme (issue #131): [`Surfaces::view`] recomputes the
    /// same keys the engine's caches hold. Issue #170: `remote_images`
    /// rides the snapshot so [`Surfaces::image_view`] can gate remote
    /// destinations without an engine round-trip.
    pub fn snapshot(
        &self,
        theme: &DiagramTheme,
        base_dir: Option<&Path>,
        remote_images: bool,
    ) -> Surfaces {
        Surfaces {
            theme_hash: theme.hash_tag(),
            entries: self
                .cache
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .iter()
                .map(|(key, bytes)| (*key, bytes.clone()))
                .collect(),
            failed: self
                .failed
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .iter()
                .map(|(key, message)| (*key, message.clone()))
                .collect(),
            base_dir: base_dir.map(Path::to_path_buf),
            remote_images,
            images: self
                .image_cache
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .iter()
                .map(|(key, image)| (*key, image.clone()))
                .collect(),
            image_failed: self
                .image_failed
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .iter()
                .map(|(key, message)| (*key, message.clone()))
                .collect(),
            image_dims: self
                .image_dims
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone(),
        }
    }
}

impl Default for SurfaceEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for SurfaceEngine {
    fn drop(&mut self) {
        // Ask the worker to exit; deliberately no join (same policy as
        // the PlantUML engine). The pure-Rust worker never outlives the
        // process anyway.
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(Job::Shutdown);
        }
        self.worker = None;
    }
}

// ----- block scanning -----

/// `true` when a fence's info string selects Mermaid: the first
/// whitespace-separated token must be exactly `mermaid` (the same
/// first-token rule [`crate::plantuml::is_plantuml`] applies).
pub fn is_mermaid(info: Option<&str>) -> bool {
    info.and_then(|i| i.split_whitespace().next())
        .is_some_and(|token| token == "mermaid")
}

/// Collect every renderable surface (Mermaid fence or math span), with
/// its kind, at any nesting — including blockquotes, list items, and
/// table cells.
pub(super) fn collect_surfaces(blocks: &[Block], out: &mut Vec<(SurfaceKind, String)>) {
    for block in blocks {
        match block {
            Block::CodeBlock { info, text, .. } if is_mermaid(info.as_deref()) => {
                out.push((SurfaceKind::Mermaid, text.clone()));
            }
            Block::MathBlock { text, .. } => {
                out.push((SurfaceKind::MathDisplay, text.clone()));
            }
            Block::Paragraph { children, .. } | Block::Heading { children, .. } => {
                collect_inline_math(children, out);
                collect_inline_image_kinds(children, out);
            }
            Block::BlockQuote { children, .. } => collect_surfaces(children, out),
            Block::List { items, .. } => {
                for item in items {
                    collect_surfaces(&item.blocks, out);
                }
            }
            Block::Table { rows, .. } => {
                for row in rows {
                    for cell in &row.cells {
                        collect_cell(cell, out);
                    }
                }
            }
            Block::Rule { .. }
            | Block::HtmlBlock { .. }
            // Non-Mermaid fences keep their highlighted source.
            | Block::CodeBlock { .. } => {}
        }
    }
}

fn collect_cell(cell: &TableCell, out: &mut Vec<(SurfaceKind, String)>) {
    collect_inline_math(&cell.inlines, out);
    collect_inline_image_kinds(&cell.inlines, out);
    collect_surfaces(&cell.blocks, out);
}

fn collect_inline_image_kinds(inlines: &[Inline], out: &mut Vec<(SurfaceKind, String)>) {
    for inline in inlines {
        match inline {
            Inline::Image { dest, .. } => out.push((SurfaceKind::Image, dest.clone())),
            Inline::Emphasis(children)
            | Inline::Strong(children)
            | Inline::Strikethrough(children)
            | Inline::Link { children, .. } => collect_inline_image_kinds(children, out),
            _ => {}
        }
    }
}

fn collect_inline_math(inlines: &[Inline], out: &mut Vec<(SurfaceKind, String)>) {
    for inline in inlines {
        match inline {
            Inline::Math(text) => out.push((SurfaceKind::MathInline, text.clone())),
            Inline::Emphasis(children)
            | Inline::Strong(children)
            | Inline::Strikethrough(children)
            | Inline::Link { children, .. } => collect_inline_math(children, out),
            _ => {}
        }
    }
}

/// Collect every inline image destination at any nesting, including
/// blockquotes, list items, and table cells (issue #169).
pub(super) fn collect_images(blocks: &[Block], out: &mut Vec<String>) {
    for block in blocks {
        match block {
            Block::Paragraph { children, .. } | Block::Heading { children, .. } => {
                collect_inline_images(children, out);
            }
            Block::BlockQuote { children, .. } => collect_images(children, out),
            Block::List { items, .. } => {
                for item in items {
                    collect_images(&item.blocks, out);
                }
            }
            Block::Table { rows, .. } => {
                for row in rows {
                    for cell in &row.cells {
                        collect_inline_images(&cell.inlines, out);
                        collect_images(&cell.blocks, out);
                    }
                }
            }
            Block::Rule { .. }
            | Block::HtmlBlock { .. }
            | Block::CodeBlock { .. }
            | Block::MathBlock { .. } => {}
        }
    }
}

fn collect_inline_images(inlines: &[Inline], out: &mut Vec<String>) {
    for inline in inlines {
        match inline {
            Inline::Image { dest, .. } => out.push(dest.clone()),
            Inline::Emphasis(children)
            | Inline::Strong(children)
            | Inline::Strikethrough(children)
            | Inline::Link { children, .. } => collect_inline_images(children, out),
            _ => {}
        }
    }
}

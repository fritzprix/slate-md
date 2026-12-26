use sha2::{Digest, Sha256};

use super::*;
use crate::diagram_theme::DiagramTheme;

/// SHA-256 cache key for one diagram (issue #4 change 1, extended by
/// issue #131): the render config tag, the theme hash, and the source
/// bytes. The same source rendered with and without Smetana — or under
/// two themes — produces different bytes, hence different keys: the
/// config *and* the theme are part of the key, not just the source.
/// Mixing the theme in (instead of clearing the cache on a variant
/// flip) is what makes a flip back serve cached bytes.
pub(crate) fn cache_key(source: &str, config: &RenderConfig, theme_hash: &[u8; 32]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(config.tag().as_bytes());
    h.update([0xffu8]);
    h.update(theme_hash);
    h.update([0xffu8]);
    h.update(source.as_bytes());
    h.finalize().into()
}

// ----- Smetana fallback (issue #4 change 3) -----

impl PlantumlEngine {
    /// Immutable renderer snapshot for this frame, keyed under the
    /// given theme (issue #131): [`Diagrams::view`] recomputes the
    /// same keys the engine's cache holds.
    pub fn snapshot(&self, theme: &DiagramTheme) -> Diagrams {
        let mut diagrams = Diagrams::new(self.config, theme.hash_tag());
        let cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        for (key, bytes) in cache.iter() {
            diagrams.entries.insert(*key, bytes.clone());
        }
        drop(cache);
        let failed = self.failed.lock().unwrap_or_else(|e| e.into_inner());
        for (key, failure) in failed.iter() {
            diagrams.failed.insert(*key, failure.clone());
        }
        diagrams
    }
}

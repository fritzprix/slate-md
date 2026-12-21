use sha2::{Digest, Sha256};

use super::*;

/// SHA-256 cache key for one diagram (issue #4 change 1): the render
/// config tag and the source bytes. The same source rendered with and
/// without Smetana produces different bytes, hence different keys — the
/// config is part of the key, not just the source.
pub(crate) fn cache_key(source: &str, config: &RenderConfig) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(config.tag().as_bytes());
    h.update([0xffu8]);
    h.update(source.as_bytes());
    h.finalize().into()
}

// ----- Smetana fallback (issue #4 change 3) -----

impl PlantumlEngine {
    /// Immutable renderer snapshot for this frame.
    pub fn snapshot(&self) -> Diagrams {
        let mut diagrams = Diagrams::new(self.config);
        diagrams.entries = self
            .cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        diagrams.failed = self
            .failed
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        diagrams.blocked = self.blocked.clone();
        diagrams
    }

}

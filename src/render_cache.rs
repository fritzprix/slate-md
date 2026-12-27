//! Issue #131: the bounded LRU render cache shared by the PlantUML,
//! Mermaid, and math pipelines.
//!
//! Rendered PNGs (and failure messages) are keyed by the 32-byte
//! SHA-256 cache keys the engines already compute — keys that now
//! carry the theme hash (issue #131), so one cache safely holds every
//! theme's renders. The cache keeps at most [`CACHE_MAX_ENTRIES`]
//! entries and [`CACHE_MAX_BYTES`] of value bytes; when either budget
//! is exceeded the least recently used entry leaves first. With
//! theme-keyed entries the budgets bound *both* directions of a
//! variant flip: a long session that switches themes many times
//! cannot grow the cache without limit, while a theme rendered earlier
//! still hits its entries when the user flips back — until eviction
//! retires them (design `render-theming-pdf` §5.1).

use std::collections::{HashMap, HashSet, VecDeque};

/// Hard entry cap (design §5.1: 256 entries).
pub(crate) const CACHE_MAX_ENTRIES: usize = 256;
/// Hard value-bytes cap (design §5.1: 64 MiB).
pub(crate) const CACHE_MAX_BYTES: usize = 64 * 1024 * 1024;
/// Issue #187: the image cache stores *uncompressed* RGBA8 pixels —
/// a single 4096×4096 image is already 64 MiB — so it carries its own,
/// larger value-bytes budget instead of the compressed-PNG budget
/// above, and pins the open document's keys against eviction.
pub(crate) const IMAGE_CACHE_MAX_BYTES: usize = 256 * 1024 * 1024;

/// A bounded least-recently-used cache keyed by render cache keys.
/// Values are cloned on access — `Arc<[u8]>` and `String` are the only
/// value types in the app — so pulling a render out is cheap.
#[derive(Debug)]
pub(crate) struct LruCache<V> {
    map: HashMap<[u8; 32], (V, usize)>,
    /// Access order, front = least recently used. Every live key
    /// appears exactly once; [`Self::touch`] maintains the invariant.
    order: VecDeque<[u8; 32]>,
    total_bytes: usize,
    max_entries: usize,
    max_bytes: usize,
    /// Issue #187: keys the engine considers live for the open
    /// document; eviction picks unpinned victims first.
    pinned: HashSet<[u8; 32]>,
}

impl<V: Clone> LruCache<V> {
    /// A cache capped at `max_entries` entries / `max_bytes` bytes.
    pub(crate) fn new(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            map: HashMap::new(),
            order: VecDeque::new(),
            total_bytes: 0,
            max_entries,
            max_bytes,
            pinned: HashSet::new(),
        }
    }

    /// The production cache: [`CACHE_MAX_ENTRIES`] entries and
    /// [`CACHE_MAX_BYTES`] bytes (design §5.1).
    pub(crate) fn new_default() -> Self {
        Self::new(CACHE_MAX_ENTRIES, CACHE_MAX_BYTES)
    }

    /// Issue #187: replace the pinned-key set (the engine refreshes
    /// it from the open document on every `ensure_requests`). Eviction
    /// still honours both budgets; pinned entries only leave when
    /// nothing unpinned remains, which is what keeps an over-budget
    /// document's layout stable via the dimensions map instead of
    /// thrashing the whole document.
    pub(crate) fn set_pinned(&mut self, keys: &HashSet<[u8; 32]>) {
        self.pinned = keys.clone();
    }

    /// Look a value up without touching its recency.
    pub(crate) fn peek(&self, key: &[u8; 32]) -> Option<&V> {
        self.map.get(key).map(|(value, _)| value)
    }

    /// Look a value up and mark it most recently used.
    pub(crate) fn get(&mut self, key: &[u8; 32]) -> Option<V> {
        let value = self.map.get(key).map(|(value, _)| value.clone())?;
        self.touch(key);
        Some(value)
    }

    /// Store `value` under `key` (`bytes` = the value's share of the
    /// byte budget) and evict until both budgets hold.
    pub(crate) fn insert(&mut self, key: [u8; 32], value: V, bytes: usize) {
        if let Some((_, old_bytes)) = self.map.insert(key, (value, bytes)) {
            self.total_bytes = self.total_bytes.saturating_sub(old_bytes);
        }
        self.total_bytes += bytes;
        self.touch(&key);
        self.evict_to_budget();
    }

    fn touch(&mut self, key: &[u8; 32]) {
        if let Some(position) = self.order.iter().position(|k| k == key) {
            self.order.remove(position);
        }
        self.order.push_back(*key);
    }

    fn evict_to_budget(&mut self) {
        while self.map.len() > self.max_entries || self.total_bytes > self.max_bytes {
            // Unpinned victims first (LRU order); a pinned entry
            // leaves only when nothing unpinned remains (issue #187).
            let position = self
                .order
                .iter()
                .position(|k| !self.pinned.contains(k))
                .unwrap_or(0);
            let Some(key) = self.order.remove(position) else {
                break;
            };
            if let Some((_, bytes)) = self.map.remove(&key) {
                self.total_bytes = self.total_bytes.saturating_sub(bytes);
            }
        }
    }

    /// The number of live entries (test-only: the engines snapshot
    /// through [`Self::iter`]).
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.map.len()
    }

    /// Iterate the live entries (unordered) — the snapshot clones use
    /// this to rebuild the per-frame `HashMap`s.
    pub(crate) fn iter(&self) -> impl Iterator<Item = (&[u8; 32], &V)> {
        self.map.iter().map(|(key, (value, _))| (key, value))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evicts_least_recently_used_beyond_the_entry_cap() {
        let mut cache: LruCache<u8> = LruCache::new(2, usize::MAX);
        cache.insert([0u8; 32], 1, 1);
        cache.insert([1u8; 32], 2, 1);
        cache.insert([2u8; 32], 3, 1);
        assert_eq!(cache.len(), 2);
        assert!(cache.peek(&[0u8; 32]).is_none(), "oldest must be evicted");
        assert_eq!(cache.peek(&[1u8; 32]), Some(&2));
        assert_eq!(cache.peek(&[2u8; 32]), Some(&3));
    }

    #[test]
    fn get_refreshes_recency_and_peek_does_not() {
        let mut cache: LruCache<u8> = LruCache::new(2, usize::MAX);
        cache.insert([0u8; 32], 1, 1);
        cache.insert([1u8; 32], 2, 1);
        assert_eq!(cache.get(&[0u8; 32]), Some(1)); // [0] is now the MRU
        cache.insert([2u8; 32], 3, 1); // evicts [1], the LRU
        assert!(cache.peek(&[1u8; 32]).is_none());
        assert_eq!(cache.peek(&[0u8; 32]), Some(&1));

        let mut peeked: LruCache<u8> = LruCache::new(2, usize::MAX);
        peeked.insert([0u8; 32], 1, 1);
        peeked.insert([1u8; 32], 2, 1);
        assert!(peeked.peek(&[0u8; 32]).is_some());
        peeked.insert([2u8; 32], 3, 1);
        assert!(
            peeked.peek(&[0u8; 32]).is_none(),
            "peek alone must not refresh recency"
        );
    }

    #[test]
    fn evicts_to_reach_the_byte_budget() {
        let mut cache: LruCache<Vec<u8>> = LruCache::new(usize::MAX, 10);
        cache.insert([0u8; 32], vec![0; 6], 6);
        cache.insert([1u8; 32], vec![1; 6], 6); // 12 > 10 → evict [0]
        assert_eq!(cache.len(), 1);
        assert!(cache.peek(&[0u8; 32]).is_none());
        assert_eq!(cache.peek(&[1u8; 32]).map(|v| v.len()), Some(6));
    }

    #[test]
    fn replacing_a_key_frees_its_old_bytes() {
        let mut cache: LruCache<Vec<u8>> = LruCache::new(usize::MAX, 10);
        cache.insert([0u8; 32], vec![0; 8], 8);
        cache.insert([0u8; 32], vec![1; 2], 2); // replace: 8 → 2 bytes
        cache.insert([1u8; 32], vec![1; 3], 3); // 2 + 3 ≤ 10 → no eviction
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.get(&[0u8; 32]).map(|v| v.len()), Some(2));
    }

    #[test]
    fn defaults_match_the_design_budgets() {
        let cache: LruCache<u8> = LruCache::new_default();
        assert_eq!(cache.max_entries, 256);
        assert_eq!(cache.max_bytes, 64 * 1024 * 1024);
        assert_eq!(cache.len(), 0);
    }
}

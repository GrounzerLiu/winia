use super::*;

// ═══════════════════════════════════════════════════════
// IntervalList — interval content (Compose's `LazyListIntervalContent`)
// ═══════════════════════════════════════════════════════

/// One interval: `count` consecutive items sharing a key factory and a content closure.
pub(crate) struct Interval {
    pub count: usize,
    pub key: Option<Arc<dyn Fn(usize) -> u64 + Send + Sync>>,
    pub content: Arc<dyn Fn(&mut ComposeCtx, usize) + Send + Sync>,
    /// A sticky-header interval (Compose's `stickyHeader` — pinned to the viewport top while scrolling).
    pub is_sticky_header: bool,
}

impl Interval {
    /// The key for a global index inside this interval (the index itself when there is no factory —
    /// the position IS the key).
    /// The key of one item.
    ///
    /// A key FACTORY receives the index inside its own section — Compose's `items(count, key = { index
    /// -> … })` hands out a section index, and every factory here (a data lookup, an arithmetic key)
    /// assumes that. The section-LESS case keeps the global index, because "the position is the key"
    /// has to stay unique across sections.
    pub fn key_of(&self, global_index: usize, local_index: usize) -> u64 {
        match &self.key {
            Some(f) => f(local_index),
            None => global_index as u64,
        }
    }
}

/// The interval list: a global index resolves to `(interval, local_index)`.
pub(crate) struct IntervalList {
    pub intervals: Vec<Interval>,
    /// The global index each interval starts at (a cache built lazily).
    pub(crate) starts: Vec<usize>,
    pub(crate) total: usize,
    /// key → global index map, built during `rebuild` (a section without a key factory uses its
    /// index as the key).
    pub(crate) key_index: std::sync::Arc<std::collections::HashMap<u64, usize>>,
    /// Whether any sticky-header interval exists (built during `rebuild`; `build` skips the
    /// walk-back when there is none).
    pub(crate) has_sticky: bool,
}

impl IntervalList {
    /// The empty list: no intervals, no keys, no sticky headers.
    pub fn new() -> Self {
        Self {
            intervals: Vec::new(),
            starts: Vec::new(),
            total: 0,
            key_index: std::sync::Arc::new(std::collections::HashMap::new()),
            has_sticky: false,
        }
    }

    /// Append an interval — `count` items, an optional key factory, the content closure, and whether it
    /// is a sticky header. Call [`IntervalList::rebuild`] before the list is measured.
    pub fn add(
        &mut self,
        count: usize,
        key: Option<Arc<dyn Fn(usize) -> u64 + Send + Sync>>,
        content: Arc<dyn Fn(&mut ComposeCtx, usize) + Send + Sync>,
        sticky: bool,
    ) {
        self.intervals.push(Interval {
            count,
            key,
            content,
            is_sticky_header: sticky,
        });
    }

    /// Whether a global index is a sticky header (an interval flag — O(intervals)).
    pub fn is_sticky(&self, global: usize) -> bool {
        self.locate(global)
            .map(|(iv, _)| self.intervals[iv].is_sticky_header)
            .unwrap_or(false)
    }

    /// Whether the list has any sticky header (cached by `rebuild`).
    pub fn has_sticky_headers(&self) -> bool {
        self.has_sticky
    }

    /// Rebuild only the interval metadata (`starts`, `total`, `has_sticky`) in O(intervals).
    pub fn rebuild_metadata(&mut self) {
        self.starts.clear();
        self.starts.reserve(self.intervals.len());
        self.total = 0;
        self.has_sticky = false;
        for iv in &self.intervals {
            self.starts.push(self.total);
            self.total = self.total.saturating_add(iv.count);
            self.has_sticky |= iv.is_sticky_header;
        }
    }

    /// Validate key uniqueness and build the `key -> global index` map.
    pub fn rebuild_key_index(&mut self) -> std::sync::Arc<std::collections::HashMap<u64, usize>> {
        let (_, _, arc) = self.build_keys_and_index();
        arc
    }

    /// Compute the data key-sequence signature by walking intervals directly (no per-item binary
    /// search). Unkeyed intervals (`key: None`) fold in O(1) instead of hashing every index.
    pub(crate) fn data_sig(&self) -> u64 {
        let mut sig = 0xcbf29ce484222325u64;
        let mut start = 0usize;
        for iv in &self.intervals {
            match &iv.key {
                None => {
                    sig ^= 0u64;
                    sig = sig.wrapping_mul(0x100000001b3);
                    sig ^= start as u64;
                    sig = sig.wrapping_mul(0x100000001b3);
                    sig ^= iv.count as u64;
                    sig = sig.wrapping_mul(0x100000001b3);
                }
                Some(f) => {
                    sig ^= 1u64;
                    sig = sig.wrapping_mul(0x100000001b3);
                    sig ^= iv.count as u64;
                    sig = sig.wrapping_mul(0x100000001b3);
                    for local in 0..iv.count {
                        sig ^= f(local);
                        sig = sig.wrapping_mul(0x100000001b3);
                    }
                }
            }
            start = start.saturating_add(iv.count);
        }
        sig
    }

    /// Build the key vector, key set, and validated `key -> global index` map in one pass over
    /// `self.intervals` (no per-item `locate` binary search and no triple walk).
    pub(crate) fn build_keys_and_index(
        &mut self,
    ) -> (
        Vec<u64>,
        std::collections::HashSet<u64>,
        std::sync::Arc<std::collections::HashMap<u64, usize>>,
    ) {
        #[cfg(feature = "fps")]
        crate::fps::note_key_index_rebuild();
        let mut keys = Vec::with_capacity(self.total);
        let mut key_set = std::collections::HashSet::with_capacity(self.total);
        // The key map. Keys must be unique across the whole list (Compose throws on a duplicate: a
        // conflict corrupts `LazyLayout`'s saved state, which is why the API requires uniqueness).
        let mut key_index = std::collections::HashMap::with_capacity(self.total);
        let mut g = 0usize;
        for iv in &self.intervals {
            for local in 0..iv.count {
                let k = iv.key_of(g, local);
                if let Some(prev) = key_index.insert(k, g) {
                    panic!(
                        "LazyColumn/LazyRow: duplicate key {k} — global index {g} collides with {prev}.                      Keys must be unique across the whole list (Compose throws IllegalStateException)"
                    );
                }
                keys.push(k);
                key_set.insert(k);
                g += 1;
            }
        }
        let arc = std::sync::Arc::new(key_index);
        self.key_index = arc.clone();
        (keys, key_set, arc)
    }

    /// Reuse a previously built key index when the caller already verified `data_sig` is unchanged.
    pub(crate) fn set_key_index(
        &mut self,
        key_index: std::sync::Arc<std::collections::HashMap<u64, usize>>,
    ) {
        self.key_index = key_index;
    }

    /// Rebuild the per-interval start indices and the total, and build the key → index map.
    pub fn rebuild(&mut self) {
        self.rebuild_metadata();
        let _ = self.rebuild_key_index();
    }

    pub fn total(&self) -> usize {
        self.total
    }

    /// Global index → `(interval index, local index inside it)` in O(log intervals).
    pub fn locate(&self, global: usize) -> Option<(usize, usize)> {
        if global >= self.total {
            return None;
        }
        let pos = self.starts.partition_point(|&start| start <= global);
        let i = pos.checked_sub(1)?;
        let start = self.starts[i];
        if global < start + self.intervals[i].count {
            Some((i, global - start))
        } else {
            None
        }
    }

    /// Global index → key (a section without a factory uses the index itself). An out-of-range index
    /// answers with itself — callers have to check `total` first.
    pub(crate) fn key_of_unchecked(&self, global: usize) -> u64 {
        if let Some((i, local)) = self.locate(global) {
            return self.intervals[i].key_of(global, local);
        }
        global as u64
    }

    /// Global index → key.
    pub fn key_of(&self, global: usize) -> Option<u64> {
        if global >= self.total {
            return None;
        }
        Some(self.key_of_unchecked(global))
    }

    /// Key → global index (the HashMap built by `rebuild` — O(1), which is what Compose's
    /// `NearestRangeKeyIndexMap` is for: no linear scan on a large data set).
    /// The key -> index map itself, cheap to clone: what the IndexForKey action captures.
    pub(crate) fn key_index_arc(&self) -> std::sync::Arc<std::collections::HashMap<u64, usize>> {
        self.key_index.clone()
    }

    pub fn index_of_key(&self, key: u64) -> Option<usize> {
        self.key_index.get(&key).copied()
    }
}

// ═══════════════════════════════════════════════════════
// LazyColumn — the public component

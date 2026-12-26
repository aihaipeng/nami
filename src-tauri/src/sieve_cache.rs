use std::{
    borrow::Borrow,
    collections::VecDeque,
    time::{Duration, Instant},
};

struct Entry<K, V> {
    key: K,
    value: V,
    bytes: usize,
    visited: bool,
    expires_at: Option<Instant>,
}

/// Bounded scan-resistant SIEVE cache (NSDI'24) with optional byte budget and per-entry TTL.
///
/// Designed for compact desktop caches (tens to low hundreds of entries): stores entries in a
/// contiguous `VecDeque` with a 1-bit `visited` flag and single eviction hand, avoiding per-node
/// heap allocations and pointer chasing while resisting sequential scroll/scan pollution.
pub struct SieveCache<K, V> {
    entries: VecDeque<Entry<K, V>>,
    hand: Option<usize>,
    max_entries: usize,
    max_bytes: Option<usize>,
    total_bytes: usize,
}

impl<K, V> SieveCache<K, V>
where
    K: Eq,
{
    pub const fn new(max_entries: usize, max_bytes: Option<usize>) -> Self {
        Self {
            entries: VecDeque::new(),
            hand: None,
            max_entries,
            max_bytes,
            total_bytes: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn total_bytes(&self) -> usize {
        self.total_bytes
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.hand = None;
        self.total_bytes = 0;
    }

    pub fn remove<Q>(&mut self, key: &Q) -> bool
    where
        K: Borrow<Q>,
        Q: Eq + ?Sized,
    {
        let Some(idx) = self
            .entries
            .iter()
            .position(|entry| entry.key.borrow() == key)
        else {
            return false;
        };
        self.remove_at(idx);
        true
    }

    pub fn get<Q>(&mut self, key: &Q) -> Option<&V>
    where
        K: Borrow<Q>,
        Q: Eq + ?Sized,
    {
        self.get_at(key, Instant::now())
    }

    pub fn get_cloned<Q>(&mut self, key: &Q) -> Option<V>
    where
        K: Borrow<Q>,
        Q: Eq + ?Sized,
        V: Clone,
    {
        self.get(key).cloned()
    }

    pub fn get_at<Q>(&mut self, key: &Q, now: Instant) -> Option<&V>
    where
        K: Borrow<Q>,
        Q: Eq + ?Sized,
    {
        let idx = self
            .entries
            .iter()
            .position(|entry| entry.key.borrow() == key)?;
        if self.entries[idx]
            .expires_at
            .is_some_and(|deadline| now >= deadline)
        {
            self.remove_at(idx);
            return None;
        }
        let entry = &mut self.entries[idx];
        entry.visited = true;
        Some(&entry.value)
    }

    pub fn insert(&mut self, key: K, value: V, bytes: usize, ttl: Option<Duration>) -> bool {
        self.insert_at(key, value, bytes, ttl, Instant::now())
    }

    pub fn insert_at(
        &mut self,
        key: K,
        value: V,
        bytes: usize,
        ttl: Option<Duration>,
        now: Instant,
    ) -> bool {
        if self.max_entries == 0 {
            return false;
        }
        if self.max_bytes.is_some_and(|limit| bytes > limit) {
            return false;
        }
        if let Some(existing) = self.entries.iter().position(|entry| entry.key == key) {
            self.remove_at(existing);
        }
        self.prune_expired_at(now);
        while self.entries.len() >= self.max_entries
            || self
                .max_bytes
                .is_some_and(|limit| self.total_bytes.saturating_add(bytes) > limit)
        {
            if !self.evict_one_at(now) {
                break;
            }
        }
        let expires_at = ttl.map(|duration| now + duration);
        self.entries.push_front(Entry {
            key,
            value,
            bytes,
            visited: false,
            expires_at,
        });
        if let Some(hand) = self.hand.as_mut() {
            *hand += 1;
        }
        self.total_bytes = self.total_bytes.saturating_add(bytes);
        true
    }

    pub fn prune_expired(&mut self) -> usize {
        self.prune_expired_at(Instant::now())
    }

    pub fn prune_expired_at(&mut self, now: Instant) -> usize {
        let mut removed = 0usize;
        let mut idx = 0usize;
        while idx < self.entries.len() {
            if self.entries[idx]
                .expires_at
                .is_some_and(|deadline| now >= deadline)
            {
                self.remove_at(idx);
                removed += 1;
            } else {
                idx += 1;
            }
        }
        removed
    }

    pub fn retain(&mut self, mut keep: impl FnMut(&K, &V) -> bool) -> usize {
        let mut removed = 0usize;
        let mut idx = 0usize;
        while idx < self.entries.len() {
            if !keep(&self.entries[idx].key, &self.entries[idx].value) {
                self.remove_at(idx);
                removed += 1;
            } else {
                idx += 1;
            }
        }
        removed
    }

    fn remove_at(&mut self, idx: usize) {
        if let Some(removed) = self.entries.remove(idx) {
            self.total_bytes = self.total_bytes.saturating_sub(removed.bytes);
            if self.entries.is_empty() {
                self.hand = None;
            } else if let Some(hand) = self.hand {
                if idx < hand {
                    self.hand = Some(hand - 1);
                } else if idx == hand {
                    self.hand = idx.checked_sub(1);
                }
            }
        }
    }

    fn evict_one_at(&mut self, now: Instant) -> bool {
        if self.entries.is_empty() {
            self.hand = None;
            return false;
        }
        let mut cursor = self
            .hand
            .filter(|&h| h < self.entries.len())
            .unwrap_or(self.entries.len() - 1);
        loop {
            let expired = self.entries[cursor]
                .expires_at
                .is_some_and(|deadline| now >= deadline);
            if expired || !self.entries[cursor].visited {
                let next_hand = cursor.checked_sub(1);
                if let Some(removed) = self.entries.remove(cursor) {
                    self.total_bytes = self.total_bytes.saturating_sub(removed.bytes);
                }
                self.hand = if self.entries.is_empty() {
                    None
                } else {
                    next_hand.filter(|&h| h < self.entries.len())
                };
                return true;
            }
            self.entries[cursor].visited = false;
            cursor = cursor.checked_sub(1).unwrap_or(self.entries.len() - 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::SieveCache;
    use std::time::{Duration, Instant};

    #[test]
    fn sieve_resists_sequential_scan_pollution() {
        let mut cache = SieveCache::new(4, None);
        let now = Instant::now();
        cache.insert_at("hot-a", 1, 1, None, now);
        cache.insert_at("hot-b", 2, 1, None, now);
        cache.insert_at("cold-1", 3, 1, None, now);
        cache.insert_at("cold-2", 4, 1, None, now);

        // Access hot-a and hot-b so SIEVE marks them visited.
        assert_eq!(cache.get_at(&"hot-a", now), Some(&1));
        assert_eq!(cache.get_at(&"hot-b", now), Some(&2));

        // Sequential one-hit scan should evict unvisited cold items before hot-a/hot-b.
        cache.insert_at("scan-1", 5, 1, None, now);
        cache.insert_at("scan-2", 6, 1, None, now);

        assert_eq!(cache.get_at(&"hot-a", now), Some(&1));
        assert_eq!(cache.get_at(&"hot-b", now), Some(&2));
        assert_eq!(cache.get_at(&"cold-1", now), None);
        assert_eq!(cache.get_at(&"cold-2", now), None);
    }

    #[test]
    fn sieve_enforces_byte_budget_and_rejects_oversized_single_entry() {
        let mut cache = SieveCache::new(8, Some(100));
        let now = Instant::now();
        assert!(cache.insert_at("a", "x".repeat(60), 60, None, now));
        assert!(cache.insert_at("b", "y".repeat(60), 60, None, now));
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.total_bytes(), 60);
        assert_eq!(cache.get_at(&"a", now), None);
        assert!(cache.get_at(&"b", now).is_some());

        assert!(!cache.insert_at("too-big", "z".repeat(101), 101, None, now));
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.total_bytes(), 60);
    }

    #[test]
    fn sieve_expires_entries_lazily_and_on_prune() {
        let mut cache = SieveCache::new(4, None);
        let t0 = Instant::now();
        cache.insert_at("short", 10, 4, Some(Duration::from_secs(60)), t0);
        cache.insert_at("long", 20, 4, Some(Duration::from_secs(300)), t0);

        let t1 = t0 + Duration::from_secs(61);
        assert_eq!(cache.get_at(&"short", t1), None);
        assert_eq!(cache.get_at(&"long", t1), Some(&20));
        assert_eq!(cache.len(), 1);

        let t2 = t0 + Duration::from_secs(301);
        assert_eq!(cache.prune_expired_at(t2), 1);
        assert!(cache.is_empty());
        assert_eq!(cache.total_bytes(), 0);
    }

    #[test]
    fn sieve_remove_deletes_only_target_and_updates_len_bytes_and_hand() {
        let mut cache = SieveCache::new(3, Some(30));
        let now = Instant::now();
        assert!(cache.insert_at("a".to_string(), 1, 10, None, now));
        assert!(cache.insert_at("b".to_string(), 2, 10, None, now));
        assert!(cache.insert_at("c".to_string(), 3, 10, None, now));
        // Advance hand via eviction so `hand` is `Some(...)`.
        assert_eq!(cache.get_at("b", now), Some(&2));
        assert!(cache.insert_at("d".to_string(), 4, 10, None, now));
        assert_eq!(cache.len(), 3);
        assert_eq!(cache.total_bytes(), 30);
        assert!(cache.hand.is_some());

        // Removing a missing key is a no-op.
        assert!(!cache.remove("missing"));
        assert_eq!(cache.len(), 3);
        assert_eq!(cache.total_bytes(), 30);

        // Removing an existing key removes only that key and adjusts len/bytes/hand safely.
        assert!(cache.remove("b"));
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.total_bytes(), 20);
        assert_eq!(cache.get_at("b", now), None);
        assert_eq!(cache.get_at("c", now), Some(&3));
        assert_eq!(cache.get_at("d", now), Some(&4));
        if let Some(hand) = cache.hand {
            assert!(hand < cache.len());
        }

        // Subsequent insertions and evictions remain valid after targeted removal.
        assert!(cache.insert_at("e".to_string(), 5, 10, None, now));
        assert!(cache.insert_at("f".to_string(), 6, 10, None, now));
        assert_eq!(cache.len(), 3);
        assert_eq!(cache.total_bytes(), 30);
    }

    #[test]
    fn sieve_retain_removes_matching_entries_and_preserves_accounting() {
        let mut cache = SieveCache::new(4, Some(40));
        let now = Instant::now();
        assert!(cache.insert_at("dir-a/1".to_string(), 1, 10, None, now));
        assert!(cache.insert_at("dir-b/1".to_string(), 2, 10, None, now));
        assert!(cache.insert_at("dir-a/2".to_string(), 3, 10, None, now));
        assert!(cache.insert_at("dir-b/2".to_string(), 4, 10, None, now));
        assert_eq!(cache.get_at("dir-b/1", now), Some(&2));
        assert!(cache.insert_at("dir-a/3".to_string(), 5, 10, None, now));

        let removed = cache.retain(|key, _| !key.starts_with("dir-a/"));
        assert!(removed >= 2);
        assert_eq!(cache.total_bytes(), cache.len() * 10);
        assert_eq!(cache.get_at("dir-a/1", now), None);
        assert_eq!(cache.get_at("dir-a/2", now), None);
        assert_eq!(cache.get_at("dir-a/3", now), None);
        assert_eq!(cache.get_at("dir-b/1", now), Some(&2));
        assert_eq!(cache.get_at("dir-b/2", now), Some(&4));
        if let Some(hand) = cache.hand {
            assert!(hand < cache.len());
        }
    }
}

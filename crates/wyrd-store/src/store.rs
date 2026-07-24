//! An append-only, content-addressed store (§6.2, §15.1).
//!
//! Objects are keyed by the hash of their bytes, so identity *is* content: putting
//! the same bytes twice yields the same key and stores nothing new, and an entry is
//! never mutated or removed. This is the in-memory core of the artifact store; the
//! persistent, namespaced, sync-capable backends (§15.1) build on the same contract
//! in a later phase.
//!
//! Iteration is ordered by hash (a `BTreeMap`), so listings are deterministic — the
//! reproducibility the design treats as load-bearing (§16.1).

use std::collections::BTreeMap;

use crate::ContentHash;

/// An append-only map from [`ContentHash`] to the canonical bytes it addresses.
#[derive(Clone, Debug, Default)]
pub struct Store {
    entries: BTreeMap<ContentHash, Vec<u8>>,
}

impl Store {
    /// Create an empty store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Insert `bytes`, returning its content address. Idempotent: storing content
    /// already present changes nothing and returns the same hash.
    pub fn put(&mut self, bytes: &[u8]) -> ContentHash {
        let hash = ContentHash::of(bytes);
        self.entries.entry(hash).or_insert_with(|| bytes.to_vec());
        hash
    }

    /// The bytes stored under `hash`, if any.
    #[must_use]
    pub fn get(&self, hash: &ContentHash) -> Option<&[u8]> {
        self.entries.get(hash).map(Vec::as_slice)
    }

    /// Whether `hash` is present.
    #[must_use]
    pub fn contains(&self, hash: &ContentHash) -> bool {
        self.entries.contains_key(hash)
    }

    /// The number of distinct objects stored.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the store holds no objects.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The stored hashes, in deterministic (ascending) order.
    pub fn hashes(&self) -> impl Iterator<Item = &ContentHash> {
        self.entries.keys()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn put_is_idempotent_and_content_addressed() {
        let mut store = Store::new();
        let a = store.put(b"fn _def() { 1 }");
        let b = store.put(b"fn _def() { 1 }");
        assert_eq!(a, b, "identical content shares a hash");
        assert_eq!(
            store.len(),
            1,
            "storing the same content twice adds nothing"
        );
    }

    #[test]
    fn distinct_content_makes_distinct_entries() {
        let mut store = Store::new();
        store.put(b"fn _def() { 1 }");
        store.put(b"fn _def() { 2 }");
        assert_eq!(store.len(), 2);
    }

    #[test]
    fn get_round_trips_stored_bytes() {
        let mut store = Store::new();
        let hash = store.put(b"struct _ { a: T }");
        assert_eq!(store.get(&hash), Some(&b"struct _ { a: T }"[..]));
        assert!(store.contains(&hash));
        assert!(!store.is_empty());
    }
}

//! Content-addressed store primitive.
//!
//! A Wyrd definition — function, type, trait, constant — is stored by the hash of
//! its canonical, name-erased form (foundational design §6.2). Identity *is*
//! content: two definitions are the same definition iff their hashes are equal.
//! Everything downstream — exact dependency identity, free incremental caching,
//! in-flight version pinning, per-definition authorship provenance — falls out of
//! this one decision.
//!
//! This crate provides the hashing primitive and the [`ContentHash`] value. The
//! full artifact store (namespaces, append-only history, payload storage, Weft's
//! sync-capable backends — §15.1) is built on top in a later phase.
//!
//! The hash function is [BLAKE3](https://github.com/BLAKE3-team/BLAKE3): fast,
//! keyed-hashing capable (needed for the journal's keyed payload references,
//! §13.4), and 256-bit.

use std::fmt;

use serde::{Deserialize, Serialize};

pub mod authorship;
pub mod principal;
pub mod store;

pub use principal::{Kind, Link, Principal, PrincipalError, PrincipalRecord};
pub use store::Store;

/// The number of hex characters shown in the abbreviated form (`7f3a91…`).
///
/// Matches the presentation used throughout the design's transcripts. Long enough
/// to be unambiguous in practice, short enough to read.
pub const SHORT_LEN: usize = 6;

/// A content address: the BLAKE3 hash of some canonical bytes.
///
/// Rendered as lowercase hex. Clone/Copy-cheap (32 bytes), ordered, hashable — so
/// it works as a map key for the caching and dependency-identity uses in §6.2.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ContentHash([u8; 32]);

impl ContentHash {
    /// Hash raw bytes into a content address.
    ///
    /// The caller is responsible for supplying *canonical* bytes — the store hashes
    /// what it is given. Canonicalization (via `wyrd fmt`, §6.1) is a front-end
    /// concern, kept separate so this primitive stays trivially correct.
    #[must_use]
    pub fn of(bytes: &[u8]) -> Self {
        Self(*blake3::hash(bytes).as_bytes())
    }

    /// The raw 32-byte digest.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// The full 64-character lowercase hex rendering.
    #[must_use]
    pub fn to_hex(&self) -> String {
        let mut s = String::with_capacity(64);
        for byte in self.0 {
            use fmt::Write as _;
            let _ = write!(s, "{byte:02x}");
        }
        s
    }

    /// The abbreviated form used in human-facing output: `7f3a91…`.
    ///
    /// Never use the short form as a key or for equality — it is display only.
    #[must_use]
    pub fn short(&self) -> String {
        let hex = self.to_hex();
        let mut s: String = hex.chars().take(SHORT_LEN).collect();
        s.push('…');
        s
    }
}

impl fmt::Display for ContentHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

impl fmt::Debug for ContentHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ContentHash({})", self.short())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashing_is_deterministic() {
        let a = ContentHash::of(b"module forecast.core");
        let b = ContentHash::of(b"module forecast.core");
        assert_eq!(a, b, "identical bytes must produce identical hashes");
    }

    #[test]
    fn distinct_input_distinct_hash() {
        let a = ContentHash::of(b"fn assess(self, obs: Observation) -> Risk");
        let b = ContentHash::of(b"fn assess(self, obs: Observation) -> Reward");
        assert_ne!(a, b, "a one-token change must change the content address");
    }

    #[test]
    fn hex_is_64_chars_lowercase() {
        let h = ContentHash::of(b"");
        let hex = h.to_hex();
        assert_eq!(hex.len(), 64);
        assert!(hex
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
    }

    #[test]
    fn short_form_is_prefix_plus_ellipsis() {
        let h = ContentHash::of(b"anything");
        let short = h.short();
        let hex = h.to_hex();
        assert!(short.ends_with('…'));
        assert_eq!(short.trim_end_matches('…'), &hex[..SHORT_LEN]);
    }

    #[test]
    fn known_empty_vector() {
        // BLAKE3 of the empty input is a fixed, published constant. Pinning it here
        // guards against ever silently swapping the hash function.
        let h = ContentHash::of(b"");
        assert_eq!(
            h.to_hex(),
            "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262"
        );
    }
}

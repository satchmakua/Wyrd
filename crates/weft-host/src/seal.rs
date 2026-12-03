//! The cipher a journal's labeled payloads are sealed with, and where a recording's key
//! comes from (M35, §13.4): ChaCha20-Poly1305 (RFC 8439) and the operating system's
//! random bytes, both from `ring`, which the HTTP client's TLS already links.
//!
//! The journal crate links no cipher, so that it builds wherever the pure crates do. It
//! is lent these two functions by whoever records or reads, and decides for itself what
//! is sealed, under which key, and with which nonce.
//!
//! Neither function is something a program can reach: a run's randomness is its seed's,
//! and its record's key is the operator's.

use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, CHACHA20_POLY1305};
use ring::rand::{SecureRandom, SystemRandom};

/// How many bytes a sealed payload's tag takes, after its ciphertext.
pub const TAG_LEN: usize = 16;

/// Encrypts `text` under `key` and `nonce`, with no associated data: the ciphertext,
/// which is as long as the text, and then its 16-byte tag.
///
/// A nonce must never seal two different texts under one key. The journal derives each
/// from the text it seals, so it does not.
///
/// # Panics
///
/// Never for a text that fits in memory: the key and the nonce are of the cipher's own
/// lengths, and it seals up to 256 GiB under one nonce.
#[must_use]
pub fn seal(key: &[u8; 32], nonce: &[u8; 12], text: &[u8]) -> Vec<u8> {
    let key =
        UnboundKey::new(&CHACHA20_POLY1305, key).expect("a ChaCha20-Poly1305 key is 32 bytes");
    let mut sealed = Vec::with_capacity(text.len() + TAG_LEN);
    sealed.extend_from_slice(text);
    LessSafeKey::new(key)
        .seal_in_place_append_tag(
            Nonce::assume_unique_for_key(*nonce),
            Aad::empty(),
            &mut sealed,
        )
        .expect("a text that fits in memory is under the cipher's limit");
    sealed
}

/// Decrypts what [`seal`] gave under the same key and nonce, or `None` where the tag
/// does not hold: another key, another nonce, or bytes that were changed.
#[must_use]
pub fn open(key: &[u8; 32], nonce: &[u8; 12], sealed: &[u8]) -> Option<Vec<u8>> {
    let key = UnboundKey::new(&CHACHA20_POLY1305, key).ok()?;
    let mut buffer = sealed.to_vec();
    let text = LessSafeKey::new(key)
        .open_in_place(
            Nonce::assume_unique_for_key(*nonce),
            Aad::empty(),
            &mut buffer,
        )
        .ok()?
        .len();
    buffer.truncate(text);
    Some(buffer)
}

/// 32 bytes from the operating system's random source: a recording's key.
///
/// # Errors
///
/// Returns a message if the operating system gives none.
pub fn random_key() -> Result<[u8; 32], String> {
    let mut key = [0_u8; 32];
    SystemRandom::new()
        .fill(&mut key)
        .map_err(|_| "the operating system gave no random bytes for a key".to_string())?;
    Ok(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: [u8; 32] = [7; 32];
    const NONCE: [u8; 12] = [9; 12];

    #[test]
    fn what_is_sealed_opens_under_its_key_and_nonce_and_no_other() {
        let text = b"alice@example.com";
        let sealed = seal(&KEY, &NONCE, text);
        assert_eq!(sealed.len(), text.len() + TAG_LEN);
        assert_ne!(
            &sealed[..text.len()],
            text,
            "the text is not in what is sealed"
        );
        assert_eq!(open(&KEY, &NONCE, &sealed).as_deref(), Some(&text[..]));
        // Sealed again it is the same bytes: the cipher takes no randomness of its own.
        assert_eq!(seal(&KEY, &NONCE, text), sealed);
        // Another key, another nonce: nothing.
        assert_eq!(open(&[8; 32], &NONCE, &sealed), None);
        assert_eq!(open(&KEY, &[8; 12], &sealed), None);
        // One bit changed anywhere, in the ciphertext or the tag: nothing.
        for at in 0..sealed.len() {
            let mut changed = sealed.clone();
            changed[at] ^= 1;
            assert_eq!(open(&KEY, &NONCE, &changed), None, "byte {at}");
        }
        // Cut short, or too short to hold a tag: nothing.
        assert_eq!(open(&KEY, &NONCE, &sealed[..sealed.len() - 1]), None);
        assert_eq!(open(&KEY, &NONCE, &sealed[..TAG_LEN - 1]), None);
        assert_eq!(open(&KEY, &NONCE, &[]), None);
    }

    #[test]
    fn an_empty_text_seals_to_its_tag_alone() {
        let sealed = seal(&KEY, &NONCE, b"");
        assert_eq!(sealed.len(), TAG_LEN);
        assert_eq!(open(&KEY, &NONCE, &sealed).as_deref(), Some(&b""[..]));
    }

    /// The ciphertext is held to RFC 8439's own test vector. The RFC's vector for the
    /// whole cipher (§2.8.2) has associated data, and a journal seals with none, which
    /// changes the tag and nothing else: the ciphertext is the text under `ChaCha20` from
    /// block counter 1 (§2.8), and that has a vector of its own (§2.4.2), with this key,
    /// this nonce, and this text.
    #[test]
    fn the_ciphertext_is_rfc_8439_s() {
        use std::fmt::Write as _;

        let key: [u8; 32] = std::array::from_fn(|at| u8::try_from(at).unwrap());
        let nonce = [0, 0, 0, 0, 0, 0, 0, 0x4a, 0, 0, 0, 0];
        let text = b"Ladies and Gentlemen of the class of '99: If I could offer you only one \
                     tip for the future, sunscreen would be it.";
        let ciphertext = "6e2e359a2568f98041ba0728dd0d6981e97e7aec1d4360c20a27afccfd9fae0b\
                          f91b65c5524733ab8f593dabcd62b3571639d624e65152ab8f530c359f0861d8\
                          07ca0dbf500d6a6156a38e088a22b65e52bc514d16ccf806818ce91ab7793736\
                          5af90bbf74a35be6b40b8eedf2785e42874d";
        let sealed = seal(&key, &nonce, text);
        let mut hex = String::new();
        for byte in &sealed[..text.len()] {
            write!(hex, "{byte:02x}").unwrap();
        }
        assert_eq!(hex, ciphertext);
        assert_eq!(open(&key, &nonce, &sealed).as_deref(), Some(&text[..]));
    }

    #[test]
    fn a_key_is_random_bytes_and_no_two_are_the_same() {
        let (one, other) = (random_key().unwrap(), random_key().unwrap());
        assert_ne!(one, other);
        assert_ne!(one, [0; 32]);
    }
}

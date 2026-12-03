//! Sealing: the key a recording's labeled payloads are kept under (M35, §13.4, ADR-0044).
//!
//! A payload that carries a label is not written in the clear. A journal keeps it
//! encrypted, and a journal and a ledger alike refer to it by a *keyed* hash: the hash of
//! a short value cannot then be found by trying values, and once the key is destroyed
//! nothing ties a payload to its name (§13.4: erasure is crypto-shredding). The key is
//! never in the file. A `key` record names it by an id that says nothing of it.
//!
//! This crate links no cipher and reads no file, so it builds wherever the pure crates do.
//! The names are BLAKE3 in its keyed mode, which every build has. The cipher is lent by
//! whoever records or reads ([`Cipher`]), and the key by a [`Keyring`], which is where a
//! key is made and kept.

use std::fmt;

use base64::{engine::general_purpose::STANDARD, Engine as _};
use zeroize::{Zeroize, Zeroizing};

/// What a keyed name begins with. The rest is 64 hexadecimal digits.
pub const KEYED: &str = "keyed:";

/// The first word of a key file: its format and version.
pub const KEY_MAGIC: &str = "wyrd.key.v0";

/// How many bytes a sealed payload's tag takes, after its ciphertext.
const TAG_LEN: usize = 16;

/// What a key's id is derived under.
const ID_CONTEXT: &str = "wyrd.journal.v0 key id";
/// What the key that names payloads is derived under.
const NAME_CONTEXT: &str = "wyrd.journal.v0 payload name";
/// What the key that seals payloads is derived under.
const SEAL_CONTEXT: &str = "wyrd.journal.v0 payload seal";

/// Whether a reference is a keyed name: that of a payload kept sealed.
#[must_use]
pub fn is_keyed(reference: &str) -> bool {
    reference.starts_with(KEYED)
}

/// Whether `text` is `digits` lowercase hexadecimal digits.
fn is_hex(text: &str, digits: usize) -> bool {
    text.len() == digits
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Whether `id` is a key's id as a `key` record writes one: 32 lowercase hexadecimal
/// digits.
#[must_use]
pub fn is_key_id(id: &str) -> bool {
    is_hex(id, 32)
}

/// Whether `name` is a keyed name as a record writes one: `keyed:` and 64 lowercase
/// hexadecimal digits.
#[must_use]
pub fn is_keyed_name(name: &str) -> bool {
    name.strip_prefix(KEYED)
        .is_some_and(|digits| is_hex(digits, 64))
}

/// How many bytes of text a sealed payload holds, if its `text` is what a sealed record
/// writes: canonical base64 of a ciphertext and its 16-byte tag. A payload's length is
/// not hidden by sealing it.
#[must_use]
pub fn sealed_len(text: &str) -> Option<usize> {
    STANDARD.decode(text).ok()?.len().checked_sub(TAG_LEN)
}

/// Bytes as lowercase hexadecimal.
fn hex(bytes: &[u8]) -> String {
    use fmt::Write as _;
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// The bytes that 64 lowercase hexadecimal digits write.
fn unhex(text: &str) -> Option<[u8; 32]> {
    if !is_hex(text, 64) {
        return None;
    }
    let mut bytes = [0_u8; 32];
    for (byte, pair) in bytes.iter_mut().zip(text.as_bytes().chunks(2)) {
        *byte = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(bytes)
}

/// A recording's key: 32 random bytes, made for one run and kept outside its record.
/// Everything sealing uses is derived from it, each under a context of its own, so the
/// id, a payload's name, and the cipher's key say nothing of one another. Its bytes are
/// wiped when it is dropped, and no message ever shows them.
#[derive(Clone, PartialEq, Eq)]
pub struct Key {
    bytes: [u8; 32],
}

impl Drop for Key {
    fn drop(&mut self) {
        self.bytes.zeroize();
    }
}

impl fmt::Debug for Key {
    /// A key by its id, never by its bytes.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Key({})", self.id())
    }
}

impl Key {
    /// The key these bytes are.
    #[must_use]
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Key { bytes }
    }

    /// The id a `key` record names this key by: 32 hexadecimal digits derived from it,
    /// so a key file can be held to the id it is kept under, and the id gives nothing of
    /// the key away.
    #[must_use]
    pub fn id(&self) -> String {
        hex(&blake3::derive_key(ID_CONTEXT, &self.bytes)[..16])
    }

    /// The keyed hash a payload is named by. The key it is made under is derived from
    /// this one, and wiped once the hash is made: whoever holds it can name any text.
    fn name_hash(&self, text: &str) -> blake3::Hash {
        let mut naming = blake3::derive_key(NAME_CONTEXT, &self.bytes);
        let named = blake3::keyed_hash(&naming, text.as_bytes());
        naming.zeroize();
        named
    }

    /// The name a payload is referred to by under this key: `keyed:` and the keyed
    /// BLAKE3 hash of its text. The same in a journal and in a ledger.
    #[must_use]
    pub fn name(&self, text: &str) -> String {
        format!("{KEYED}{}", self.name_hash(text).to_hex())
    }

    /// The key as its file holds it: one line, the format and then 64 hexadecimal
    /// digits. This is the one place a key's bytes are written out, and the text is
    /// wiped when it is dropped.
    #[must_use]
    pub fn to_text(&self) -> Zeroizing<String> {
        let digits = Zeroizing::new(hex(&self.bytes));
        Zeroizing::new(format!("{KEY_MAGIC} {}\n", digits.as_str()))
    }

    /// The key a key file's text holds, if it is one.
    #[must_use]
    pub fn from_text(text: &str) -> Option<Self> {
        let line = text.strip_suffix('\n').unwrap_or(text);
        let line = line.strip_suffix('\r').unwrap_or(line);
        let digits = line.strip_prefix(KEY_MAGIC)?.strip_prefix(' ')?;
        unhex(digits).map(Key::from_bytes)
    }
}

/// Encrypts a text under a 32-byte key and a 12-byte nonce: the ciphertext, then its
/// 16-byte tag.
pub type Seal = fn(key: &[u8; 32], nonce: &[u8; 12], text: &[u8]) -> Vec<u8>;

/// Decrypts what a [`Seal`] gave under the same key and nonce, or `None` where the tag
/// does not hold.
pub type Open = fn(key: &[u8; 32], nonce: &[u8; 12], sealed: &[u8]) -> Option<Vec<u8>>;

/// The cipher a journal's payloads are sealed with: ChaCha20-Poly1305 (RFC 8439), with
/// no associated data. This crate links none, so whoever records or reads lends one: the
/// host's, which the pure crates cannot link.
#[derive(Clone, Copy)]
pub struct Cipher {
    /// Encrypts `text` under `key` and `nonce`: the ciphertext, then its 16-byte tag.
    pub seal: Seal,
    /// Decrypts what `seal` gave, or `None` where the tag does not hold.
    pub open: Open,
}

impl fmt::Debug for Cipher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Cipher(chacha20-poly1305)")
    }
}

/// A key, and the cipher to seal under it: what a recording seals with, and what a
/// reader that holds the key opens with.
#[derive(Clone, Debug)]
pub struct Sealer {
    key: Key,
    cipher: Cipher,
}

impl Sealer {
    /// Seals under `key` with `cipher`.
    #[must_use]
    pub fn new(key: Key, cipher: Cipher) -> Self {
        Sealer { key, cipher }
    }

    /// The key it seals under.
    #[must_use]
    pub fn key(&self) -> &Key {
        &self.key
    }

    /// The name a payload is referred to by under the key.
    #[must_use]
    pub fn name(&self, text: &str) -> String {
        self.key.name(text)
    }

    /// The nonce a payload is sealed with: the first 12 bytes of the hash that names it.
    /// A payload's text decides its name, so the same payload sealed again is the same
    /// bytes, and two different payloads under one key share a nonce only where 96 bits
    /// of their keyed hashes collide.
    fn nonce(named: &[u8; 32]) -> [u8; 12] {
        let mut nonce = [0_u8; 12];
        nonce.copy_from_slice(&named[..12]);
        nonce
    }

    /// A payload sealed: its name, and what a `sealed` record holds of it, the
    /// ciphertext and tag in base64.
    #[must_use]
    pub fn seal(&self, text: &str) -> (String, String) {
        let named = self.key.name_hash(text);
        let mut sealing = blake3::derive_key(SEAL_CONTEXT, &self.key.bytes);
        let sealed = (self.cipher.seal)(&sealing, &Self::nonce(named.as_bytes()), text.as_bytes());
        sealing.zeroize();
        (
            format!("{KEYED}{}", named.to_hex()),
            STANDARD.encode(sealed),
        )
    }

    /// The text of a sealed payload: what `sealed` holds under `name`, opened with the
    /// key and held to its name.
    ///
    /// # Errors
    ///
    /// Returns why it cannot be read: `name` or `sealed` is not what a record writes, the
    /// payload does not open under this key, or what it opens to is not the text its
    /// name was made from.
    pub fn open(&self, name: &str, sealed: &str) -> Result<String, String> {
        let named = name
            .strip_prefix(KEYED)
            .and_then(unhex)
            .ok_or("its name is not a keyed name")?;
        let bytes = STANDARD
            .decode(sealed)
            .map_err(|_| "what it holds is not base64")?;
        let mut sealing = blake3::derive_key(SEAL_CONTEXT, &self.key.bytes);
        let opened = (self.cipher.open)(&sealing, &Self::nonce(&named), &bytes);
        sealing.zeroize();
        let text = opened
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .ok_or("it does not open under the key")?;
        if self.key.name(&text) != name {
            return Err("what it opens to is not what its name was made from".to_string());
        }
        Ok(text)
    }
}

/// Where a recording's key comes from. A recorder asks the first time it meets a payload
/// that carries a label, and not before: a run that records nothing labeled makes no key.
/// The key is to be kept, wherever keys are kept, before it is given: a payload must
/// never be sealed under a key that a crash could lose.
pub trait Keyring: Send + fmt::Debug {
    /// The run's key, with the cipher to seal under it: made and kept the first time it
    /// is asked for, and the same one every time after.
    ///
    /// # Errors
    ///
    /// Returns why no key could be made or kept. A recording that cannot seal a labeled
    /// payload does not write it down, and stops its run.
    fn sealer(&mut self) -> Result<Sealer, String>;
}

/// A keyring that already holds its key: a run going on with a journal that names one,
/// or a reader that was given one.
impl Keyring for Sealer {
    fn sealer(&mut self) -> Result<Sealer, String> {
        Ok(self.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stand-in cipher for this crate's own tests, which link none: it is not a
    /// cipher, only something `open` can undo and hold to its key and nonce.
    fn toy() -> Cipher {
        fn mask(key: &[u8; 32], nonce: &[u8; 12], at: usize) -> u8 {
            key[at % 32] ^ nonce[at % 12]
        }
        fn seal(key: &[u8; 32], nonce: &[u8; 12], text: &[u8]) -> Vec<u8> {
            let mut out: Vec<u8> = text
                .iter()
                .enumerate()
                .map(|(at, byte)| byte ^ mask(key, nonce, at))
                .collect();
            out.extend((0..TAG_LEN).map(|at| mask(key, nonce, at)));
            out
        }
        fn open(key: &[u8; 32], nonce: &[u8; 12], sealed: &[u8]) -> Option<Vec<u8>> {
            let (body, tag) = sealed.split_at(sealed.len().checked_sub(TAG_LEN)?);
            let held = tag
                .iter()
                .enumerate()
                .all(|(at, byte)| *byte == mask(key, nonce, at));
            held.then(|| {
                body.iter()
                    .enumerate()
                    .map(|(at, byte)| byte ^ mask(key, nonce, at))
                    .collect()
            })
        }
        Cipher { seal, open }
    }

    #[test]
    fn a_name_is_keyed_and_says_nothing_without_the_key() {
        let (one, other) = (Key::from_bytes([7; 32]), Key::from_bytes([8; 32]));
        let name = one.name("alice@example.com");
        assert!(is_keyed(&name) && is_keyed_name(&name), "{name}");
        // The same text under the same key is the same name; under another key, another.
        assert_eq!(name, one.name("alice@example.com"));
        assert_ne!(name, other.name("alice@example.com"));
        assert_ne!(name, one.name("bob@example.com"));
        // And it is not the hash anyone can compute.
        let plain = blake3::hash(b"alice@example.com").to_hex().to_string();
        assert!(!name.ends_with(&plain));
        assert!(!is_keyed(&plain));
    }

    #[test]
    fn an_id_is_derived_and_a_key_file_reads_back() {
        let key = Key::from_bytes([7; 32]);
        assert!(is_key_id(&key.id()), "{}", key.id());
        assert_ne!(key.id(), Key::from_bytes([8; 32]).id());
        let text = key.to_text();
        assert!(text.starts_with("wyrd.key.v0 ") && text.ends_with('\n'));
        assert_eq!(Key::from_text(&text), Some(key.clone()));
        assert_eq!(Key::from_text(text.trim_end()), Some(key.clone()));
        for not_a_key in [
            "",
            "wyrd.key.v0",
            "wyrd.key.v1 07",
            "wyrd.key.v0 zz",
            &text[..40],
        ] {
            assert_eq!(Key::from_text(not_a_key), None, "{not_a_key:?}");
        }
        // No message shows a key's bytes.
        assert_eq!(format!("{key:?}"), format!("Key({})", key.id()));
        assert!(!format!("{key:?}").contains("0707"));
    }

    #[test]
    fn a_payload_sealed_opens_under_its_key_and_no_other() {
        let sealer = Sealer::new(Key::from_bytes([7; 32]), toy());
        let (name, of_alice) = sealer.seal("alice@example.com");
        assert_eq!(name, sealer.name("alice@example.com"));
        assert_eq!(sealed_len(&of_alice), Some("alice@example.com".len()));
        assert_eq!(
            sealer.open(&name, &of_alice).as_deref(),
            Ok("alice@example.com")
        );
        // Sealed again, it is the same bytes: a payload is written once.
        assert_eq!(
            sealer.seal("alice@example.com"),
            (name.clone(), of_alice.clone())
        );
        // Another key opens nothing.
        let other = Sealer::new(Key::from_bytes([8; 32]), toy());
        assert!(other.open(&name, &of_alice).is_err());
        // Under the right key, a payload kept under another payload's name is caught: it
        // was sealed with its own nonce, and does not open with the name's.
        let (_, of_bob) = sealer.seal("bob@example.com");
        assert_eq!(
            sealer.open(&name, &of_bob),
            Err("it does not open under the key".to_string())
        );
        // A holder of the key can seal another text with the name's own nonce. That
        // opens, to a text the name was not made from, and is refused for it.
        let named = sealer.key().name_hash("alice@example.com");
        let sealing = blake3::derive_key(SEAL_CONTEXT, &sealer.key().bytes);
        let moved = (toy().seal)(
            &sealing,
            &Sealer::nonce(named.as_bytes()),
            b"bob@example.com",
        );
        assert_eq!(
            sealer.open(&name, &STANDARD.encode(moved)),
            Err("what it opens to is not what its name was made from".to_string())
        );
        // And so is what is not a sealed payload at all.
        assert!(sealer.open("keyed:zz", &of_alice).is_err());
        assert!(sealer.open(&name, "not base64!").is_err());
    }

    #[test]
    fn what_a_record_writes_is_told_from_what_it_does_not() {
        assert!(is_key_id("0123456789abcdef0123456789abcdef"));
        assert!(!is_key_id("0123456789ABCDEF0123456789ABCDEF"));
        assert!(!is_key_id("0123456789abcdef"));
        let digits = "0".repeat(64);
        assert!(is_keyed_name(&format!("keyed:{digits}")));
        assert!(!is_keyed_name(&digits));
        assert!(!is_keyed_name(&format!("keyed:{}", "0".repeat(63))));
        assert!(!is_keyed_name(&format!("keyed:{}", "G".repeat(64))));
        // Sixteen bytes of tag is the least a sealed payload holds.
        assert_eq!(sealed_len(&STANDARD.encode([0_u8; 16])), Some(0));
        assert_eq!(sealed_len(&STANDARD.encode([0_u8; 15])), None);
        assert_eq!(sealed_len("AAAA===="), None);
    }
}

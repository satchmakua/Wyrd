//! Principals: who an execution runs as, and the lineage it was derived through
//! (foundational design §9.5).
//!
//! A principal is a human, a service, an agent, or a model, written `kind:name` —
//! `human:satchel`, `agent:patchbot`, `model:claude-x@2026-05` — and, unless it is a
//! root, it was derived from another principal. A chain is written root first, joined
//! by `/`: `human:satchel/agent:patchbot` is the agent `patchbot`, acting for the
//! human `satchel`.
//!
//! **The lineage is bound into the identity.** A principal's [`id`](Principal::id) is
//! a BLAKE3 hash over its parent's id and its own kind, name, and version, so it
//! commits to its whole ancestry: the same agent derived from a different human is a
//! different principal, and a derived principal cannot be reparented or spliced into
//! another chain without its id changing (§9.5, point 1). What the binding does not
//! give is *authenticity*: nothing signs a chain yet, so a chain proves how a principal
//! was derived, not that its root agreed. Inside a run that gap does not arise — a
//! program cannot make a principal from text, only derive one from a principal it was
//! handed — and across a boundary it is the signing work of a later phase.

use std::fmt;
use std::sync::Arc;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::ContentHash;

/// The longest name a principal may have, in bytes.
pub const MAX_NAME: usize = 128;

/// The longest chain a principal may have: deep enough for any real delegation, and
/// a bound on what a serialized chain can make a reader do.
pub const MAX_DEPTH: usize = 32;

/// The domain the identity hash is taken in, so a principal's id can never collide with
/// a definition's or a journal's hash by construction.
const DOMAIN: &[u8] = b"wyrd.principal.v0";

/// What kind of party a principal is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    /// A person: `human:<identity>`.
    Human,
    /// A program acting in its own name: `service:<name>`.
    Service,
    /// A program acting for someone: `agent:<name>`.
    Agent,
    /// A model, which names its version: `model:<name>@<version>`.
    Model,
}

impl Kind {
    /// Every kind, in the order they are listed to someone who wrote another.
    pub const ALL: [Kind; 4] = [Kind::Human, Kind::Service, Kind::Agent, Kind::Model];

    /// The kind as written before the `:`.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Kind::Human => "human",
            Kind::Service => "service",
            Kind::Agent => "agent",
            Kind::Model => "model",
        }
    }

    /// The kind a label names, if it names one.
    #[must_use]
    pub fn from_label(label: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|kind| kind.label() == label)
    }
}

/// Why a principal could not be read or made.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct PrincipalError {
    /// What is wrong, and what would be right.
    pub message: String,
}

fn invalid(message: impl Into<String>) -> PrincipalError {
    PrincipalError {
        message: message.into(),
    }
}

/// One principal as written, without its ancestry: `agent:patchbot`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Link {
    kind: Kind,
    name: String,
    version: Option<String>,
}

/// Whether `text` is a name or version a principal may have: letters, digits, and
/// `.`, `_`, `-`, `+`, plus `@` where the kind allows it. No `/` or `:`, which
/// delimit a chain, and no spaces or control characters, which would let one chain
/// print like another.
fn valid_part(text: &str, at_allowed: bool) -> bool {
    !text.is_empty()
        && text.len() <= MAX_NAME
        && text.chars().all(|c| {
            c.is_ascii_alphanumeric()
                || matches!(c, '.' | '_' | '-' | '+')
                || (at_allowed && c == '@')
        })
}

impl Link {
    /// Read one principal as written: `kind:name`, or `model:name@version`.
    ///
    /// # Errors
    ///
    /// Returns what is wrong with it: an unknown kind, an empty or malformed name, or a
    /// model with no version.
    pub fn parse(spec: &str) -> Result<Link, PrincipalError> {
        let Some((label, rest)) = spec.split_once(':') else {
            return Err(invalid(format!(
                "`{spec}` is not a principal: write it as kind:name, where the kind is human, service, agent, or model"
            )));
        };
        let Some(kind) = Kind::from_label(label) else {
            return Err(invalid(format!(
                "`{label}` is not a kind of principal: it is human, service, agent, or model"
            )));
        };
        if kind == Kind::Model {
            let Some((name, version)) = rest.split_once('@') else {
                return Err(invalid(format!(
                    "a model principal names its version: model:{rest}@<version>"
                )));
            };
            if !valid_part(name, false) || !valid_part(version, false) {
                return Err(invalid(format!(
                    "`{spec}` is not a model principal: its name and version are letters, digits, and . _ - +"
                )));
            }
            return Ok(Link {
                kind,
                name: name.to_string(),
                version: Some(version.to_string()),
            });
        }
        if !valid_part(rest, true) {
            return Err(invalid(format!(
                "`{spec}` is not a principal: its name is letters, digits, and . _ - + @, at most {MAX_NAME} of them"
            )));
        }
        Ok(Link {
            kind,
            name: rest.to_string(),
            version: None,
        })
    }

    /// What kind of principal this is.
    #[must_use]
    pub fn kind(&self) -> Kind {
        self.kind
    }

    /// Its name, without the kind before it.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// A model's version; `None` for every other kind.
    #[must_use]
    pub fn version(&self) -> Option<&str> {
        self.version.as_deref()
    }

    /// Whether this link is the one `pattern` names. A pattern is a link as written; a
    /// model pattern without a version (`model:claude-x`) names every version of it.
    #[must_use]
    pub fn matches(&self, pattern: &str) -> bool {
        if let Ok(link) = Link::parse(pattern) {
            return link == *self;
        }
        match pattern.split_once(':') {
            Some(("model", name)) if !name.contains('@') => {
                self.kind == Kind::Model && self.name == name
            }
            _ => false,
        }
    }
}

impl fmt::Display for Link {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.kind.label(), self.name)?;
        if let Some(version) = &self.version {
            write!(f, "@{version}")?;
        }
        Ok(())
    }
}

#[derive(Debug)]
struct Node {
    link: Link,
    parent: Option<Principal>,
    id: ContentHash,
    depth: usize,
}

/// A principal, with the lineage it was derived through. Cheap to clone; equal when
/// their ids are equal, which — the id committing to the whole lineage — is when
/// their chains are.
#[derive(Clone, Debug)]
pub struct Principal(Arc<Node>);

impl PartialEq for Principal {
    fn eq(&self, other: &Self) -> bool {
        self.0.id == other.0.id
    }
}

impl Eq for Principal {}

impl std::hash::Hash for Principal {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.0.id.hash(state);
    }
}

/// The id of `link` derived from `parent`: every field length-prefixed, so no two
/// different lineages encode to the same bytes.
fn identity(parent: Option<&Principal>, link: &Link) -> ContentHash {
    let mut bytes = Vec::with_capacity(DOMAIN.len() + 33 + 3 * 8 + link.name.len() + 16);
    bytes.extend_from_slice(DOMAIN);
    match parent {
        Some(parent) => {
            bytes.push(1);
            bytes.extend_from_slice(parent.0.id.as_bytes());
        }
        None => bytes.push(0),
    }
    for field in [
        link.kind.label(),
        link.name.as_str(),
        link.version.as_deref().unwrap_or(""),
    ] {
        bytes.extend_from_slice(&(field.len() as u64).to_le_bytes());
        bytes.extend_from_slice(field.as_bytes());
    }
    ContentHash::of(&bytes)
}

impl Principal {
    /// A principal derived from nothing: the root of a chain.
    #[must_use]
    pub fn root(link: Link) -> Principal {
        let id = identity(None, &link);
        Principal(Arc::new(Node {
            link,
            parent: None,
            id,
            depth: 1,
        }))
    }

    /// Read a chain as written, root first: `human:satchel/agent:patchbot`.
    ///
    /// # Errors
    ///
    /// Returns what is wrong with the first link that is malformed, or that the chain
    /// is empty or deeper than [`MAX_DEPTH`].
    pub fn parse(chain: &str) -> Result<Principal, PrincipalError> {
        let mut links = chain.split('/');
        let first = links.next().unwrap_or("");
        if first.is_empty() {
            return Err(invalid(
                "a principal is written kind:name, such as human:satchel or agent:patchbot",
            ));
        }
        let mut principal = Principal::root(Link::parse(first)?);
        for link in links {
            principal = principal.derive(link)?;
        }
        Ok(principal)
    }

    /// Read a chain together with the id it was recorded with, and check that they
    /// agree: a chain edited after it was written no longer derives that id.
    ///
    /// # Errors
    ///
    /// Returns why the chain cannot be read, or that it does not derive `id`.
    pub fn verify(chain: &str, id: &str) -> Result<Principal, PrincipalError> {
        let principal = Principal::parse(chain)?;
        if principal.id().to_hex() != id {
            return Err(invalid(format!(
                "the chain `{chain}` does not derive the id it was recorded with: one of them was changed"
            )));
        }
        Ok(principal)
    }

    /// The principal `spec` names, derived from this one.
    ///
    /// # Errors
    ///
    /// Returns what is wrong with `spec`, or that the chain would be deeper than
    /// [`MAX_DEPTH`].
    pub fn derive(&self, spec: &str) -> Result<Principal, PrincipalError> {
        if self.0.depth >= MAX_DEPTH {
            return Err(invalid(format!(
                "a chain of principals is at most {MAX_DEPTH} long"
            )));
        }
        let link = Link::parse(spec)?;
        let id = identity(Some(self), &link);
        Ok(Principal(Arc::new(Node {
            link,
            parent: Some(self.clone()),
            id,
            depth: self.0.depth + 1,
        })))
    }

    /// This principal as written, without its ancestry.
    #[must_use]
    pub fn link(&self) -> &Link {
        &self.0.link
    }

    /// The principal this one was derived from, if any.
    #[must_use]
    pub fn parent(&self) -> Option<&Principal> {
        self.0.parent.as_ref()
    }

    /// The identity: a hash committing to this principal and its whole ancestry.
    #[must_use]
    pub fn id(&self) -> ContentHash {
        self.0.id
    }

    /// The chain from the root down to this principal.
    #[must_use]
    pub fn lineage(&self) -> Vec<Principal> {
        let mut chain = Vec::with_capacity(self.0.depth);
        let mut at = Some(self);
        while let Some(principal) = at {
            chain.push(principal.clone());
            at = principal.parent();
        }
        chain.reverse();
        chain
    }

    /// Whether this principal is `other`, or was derived from it however indirectly.
    #[must_use]
    pub fn is_or_descends_from(&self, other: &Principal) -> bool {
        let mut at = Some(self);
        while let Some(principal) = at {
            if principal == other {
                return true;
            }
            at = principal.parent();
        }
        false
    }

    /// Whether this principal was derived from `other`, however indirectly.
    #[must_use]
    pub fn descends_from(&self, other: &Principal) -> bool {
        self != other && self.is_or_descends_from(other)
    }

    /// Whether `pattern` (a link as written, see [`Link::matches`]) names this
    /// principal or any it was derived from.
    #[must_use]
    pub fn involves(&self, pattern: &str) -> bool {
        self.lineage().iter().any(|p| p.link().matches(pattern))
    }
}

impl fmt::Display for Principal {
    /// The chain, root first: `human:satchel/agent:patchbot`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(parent) = self.parent() {
            write!(f, "{parent}/")?;
        }
        write!(f, "{}", self.0.link)
    }
}

/// A principal as a record keeps it — a journal, the store — so that a chain edited
/// after it was written is caught: its chain, and the id that chain derives.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrincipalRecord {
    /// The principal's chain, as written: the last author, after those it acted for.
    pub chain: String,
    /// The id the chain derives, which [`Principal::verify`] holds it to.
    pub id: String,
}

impl PrincipalRecord {
    /// The record of `principal`.
    #[must_use]
    pub fn of(principal: &Principal) -> Self {
        PrincipalRecord {
            chain: principal.to_string(),
            id: principal.id().to_hex(),
        }
    }

    /// The principal recorded, if the chain still derives the id it was recorded with.
    ///
    /// # Errors
    ///
    /// Returns why not: a malformed chain, or one that no longer derives its id.
    pub fn principal(&self) -> Result<Principal, PrincipalError> {
        Principal::verify(&self.chain, &self.id)
    }
}

impl Serialize for Principal {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Principal {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let chain = String::deserialize(deserializer)?;
        Principal::parse(&chain).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(chain: &str) -> Principal {
        Principal::parse(chain).expect("a valid chain")
    }

    #[test]
    fn a_chain_reads_and_prints_root_first() {
        let author = p("human:satchel/agent:patchbot/model:claude-x@2026-05");
        assert_eq!(
            author.to_string(),
            "human:satchel/agent:patchbot/model:claude-x@2026-05"
        );
        assert_eq!(author.link().kind(), Kind::Model);
        assert_eq!(author.link().name(), "claude-x");
        assert_eq!(author.link().version(), Some("2026-05"));
        let names: Vec<String> = author
            .lineage()
            .iter()
            .map(|p| p.link().to_string())
            .collect();
        assert_eq!(
            names,
            ["human:satchel", "agent:patchbot", "model:claude-x@2026-05"]
        );
    }

    #[test]
    fn deriving_is_reading_the_longer_chain() {
        let derived = p("human:satchel").derive("agent:patchbot").unwrap();
        assert_eq!(derived, p("human:satchel/agent:patchbot"));
        assert_eq!(derived.id(), p("human:satchel/agent:patchbot").id());
    }

    #[test]
    fn the_id_commits_to_the_whole_lineage() {
        let mine = p("human:satchel/agent:patchbot");
        let theirs = p("human:mallory/agent:patchbot");
        let alone = p("agent:patchbot");
        assert_ne!(mine.id(), theirs.id(), "the same agent under another human");
        assert_ne!(mine.id(), alone.id(), "the same agent with no parent");
        assert_eq!(mine.link(), theirs.link(), "the links themselves are equal");
        // A deeper lineage that prints the same parts in another grouping is still
        // a different identity: fields are length-prefixed.
        assert_ne!(p("human:a.b").id(), p("human:a/human:b").id());
    }

    #[test]
    fn a_recorded_id_detects_an_edited_chain() {
        let original = p("human:satchel/agent:patchbot");
        let id = original.id().to_hex();
        assert_eq!(
            Principal::verify("human:satchel/agent:patchbot", &id).unwrap(),
            original
        );
        let spliced = Principal::verify("human:mallory/agent:patchbot", &id).unwrap_err();
        assert!(spliced.message.contains("does not derive"), "{spliced}");
    }

    #[test]
    fn descent_runs_one_way() {
        let root = p("human:satchel");
        let bot = p("human:satchel/agent:patchbot");
        let sibling = p("human:satchel/agent:other");
        assert!(bot.descends_from(&root));
        assert!(bot.is_or_descends_from(&bot));
        assert!(!bot.descends_from(&bot));
        assert!(!root.descends_from(&bot));
        assert!(!sibling.is_or_descends_from(&bot));
    }

    #[test]
    fn malformed_principals_are_named() {
        for (spec, says) in [
            ("", "kind:name"),
            ("satchel", "kind:name"),
            ("bot:x", "not a kind"),
            ("human:", "letters, digits"),
            ("human:sat chel", "letters, digits"),
            ("model:claude-x", "names its version"),
            ("model:claude@", "letters, digits"),
            ("human:a//agent:b", "kind:name"),
        ] {
            let error = Principal::parse(spec).unwrap_err();
            assert!(error.message.contains(says), "{spec}: {error}");
        }
        // A person's identity may be an address.
        assert_eq!(
            p("human:satchel@example.com").link().name(),
            "satchel@example.com"
        );
    }

    #[test]
    fn a_chain_has_a_depth_limit() {
        let deep = vec!["agent:a"; MAX_DEPTH].join("/");
        assert!(Principal::parse(&deep).is_ok());
        let deeper = vec!["agent:a"; MAX_DEPTH + 1].join("/");
        assert!(Principal::parse(&deeper)
            .unwrap_err()
            .message
            .contains("at most"));
    }

    #[test]
    fn a_pattern_names_a_link_or_every_version_of_a_model() {
        let author = p("human:satchel/agent:patchbot/model:claude-x@2026-05");
        assert!(author.involves("model:claude-x@2026-05"));
        assert!(author.involves("model:claude-x"));
        assert!(author.involves("human:satchel"));
        assert!(!author.involves("model:claude-x@2025-01"));
        assert!(!author.involves("human:mallory"));
    }

    #[test]
    fn serde_carries_the_chain() {
        let bot = p("human:satchel/agent:patchbot");
        let json = serde_json::to_string(&bot).unwrap();
        assert_eq!(json, "\"human:satchel/agent:patchbot\"");
        let back: Principal = serde_json::from_str(&json).unwrap();
        assert_eq!(back, bot);
        assert!(serde_json::from_str::<Principal>("\"bot:x\"").is_err());
    }
}

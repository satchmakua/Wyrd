//! Authorship provenance (foundational design §6.5): for every definition admitted to
//! a codebase, who wrote it, against what instruction, and how far it was checked.
//!
//! The record is an append-only log — `wyrd.store.v0` — written the way a run's journal
//! is: one JSON record per line, each line beginning with a BLAKE3 link over the
//! previous link and the record's bytes, so that changing, dropping, or reordering an
//! entry breaks the chain from there on. Every admission appends; nothing is rewritten,
//! so history is the log.
//!
//! Two kinds of entry:
//!
//! - **`text`** — content kept by its BLAKE3 hash: a definition's canonical text, the
//!   instruction a definition was written against. Kept once, before anything refers
//!   to it.
//! - **`admitted`** — a definition entering the codebase: its content hash (§6.2), its
//!   name, its author as a principal chain (`human:satchel/agent:patchbot/model:x@v`,
//!   §9.5), the instruction's hash, what was checked and what was not, what it
//!   replaced, and when.
//!
//! This module reads and extends the log as text; where it lives on disk is the
//! caller's business.

use std::collections::HashMap;
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

use crate::principal::PrincipalRecord;

/// The first line of every store log: the format, and its version.
pub const MAGIC: &str = "wyrd.store.v0";

/// One entry of the log, tagged `entry`: `{"entry": "admitted", …}`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "entry", rename_all = "snake_case")]
pub enum Entry {
    /// Text kept by its hash.
    Text {
        /// The text's content hash.
        hash: String,
        /// The text.
        text: String,
    },
    /// A definition admitted to the codebase.
    Admitted(Box<Admission>),
}

/// A definition's admission (§6.5).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Admission {
    /// The definition's content hash: its name-erased canonical form (§6.2).
    pub definition: String,
    /// What the definition is called where it was admitted, and what it is.
    pub name: String,
    /// What kind of definition it is: a function, a type, a constant.
    pub kind: String,
    /// The module it was admitted to.
    pub module: String,
    /// The hash of its canonical text, kept in a `text` entry.
    pub text: String,
    /// Who wrote it: the author last in the chain, those it acted for before it.
    pub author: PrincipalRecord,
    /// The hash of the instruction it was written against, kept in a `text` entry, if
    /// one was given.
    pub instruction: Option<String>,
    /// How far it was checked when it was admitted.
    pub verification: Verification,
    /// Its obligations when it was admitted, in a line, as `wyrd verify` states them
    /// (M25): each class at its grade, and nothing called proved. Absent from a record
    /// made before obligations were recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub obligations: Option<String>,
    /// How it came in: `patch`, a change submitted and checked; or `adopted`, code
    /// already in the module, recorded as it stood.
    pub how: String,
    /// The definition of the same name it replaced, if any.
    pub replaces: Option<String>,
    /// When, in milliseconds since the Unix epoch.
    pub at_ms: i64,
}

/// What admission checked, by class, and what it did not (§11.1): stated rather than
/// summed into one verdict, so nothing reads as proved that was not.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Verification {
    /// The classes admission checked.
    pub checked: Vec<String>,
    /// The classes it did not check.
    pub not_checked: Vec<String>,
}

/// Where a log stops being a valid log.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("broken at entry {entry} (line {line}): {reason}")]
pub struct Broken {
    /// The first entry that does not fit, counting from 1; 0 for the first line.
    pub entry: usize,
    /// The line the entry is on, counting from 1.
    pub line: usize,
    /// Why it does not fit.
    pub reason: String,
}

/// A store log, read and checked.
#[derive(Clone, Debug)]
pub struct Log {
    entries: Vec<Entry>,
    texts: HashMap<String, usize>,
    head: blake3::Hash,
}

fn genesis() -> blake3::Hash {
    blake3::hash(MAGIC.as_bytes())
}

fn link(prev: &blake3::Hash, payload: &str) -> blake3::Hash {
    let mut hasher = blake3::Hasher::new();
    hasher.update(prev.as_bytes());
    hasher.update(payload.as_bytes());
    hasher.finalize()
}

/// The hash a `text` entry is kept by.
#[must_use]
pub fn text_hash(text: &str) -> String {
    blake3::hash(text.as_bytes()).to_hex().to_string()
}

impl Default for Log {
    fn default() -> Self {
        Log::empty()
    }
}

impl Log {
    /// A log with nothing in it yet.
    #[must_use]
    pub fn empty() -> Log {
        Log {
            entries: Vec::new(),
            texts: HashMap::new(),
            head: genesis(),
        }
    }

    /// Read a log, checking every link, every kept text against its hash, and that
    /// everything an admission refers to was kept before it.
    ///
    /// # Errors
    ///
    /// Returns the first entry that does not fit, and why.
    pub fn read(text: &str) -> Result<Log, Broken> {
        let mut lines = text.lines();
        if lines.next() != Some(MAGIC) {
            return Err(Broken {
                entry: 0,
                line: 1,
                reason: format!("this is not a store log: its first line is not `{MAGIC}`"),
            });
        }
        let mut log = Log::empty();
        for (i, line) in lines.enumerate() {
            let broken = |reason: String| Broken {
                entry: i + 1,
                line: i + 2,
                reason,
            };
            let (claimed, payload) = line
                .split_once(' ')
                .ok_or_else(|| broken("it is not a link and a record".to_string()))?;
            let expected = link(&log.head, payload);
            if claimed != expected.to_hex().as_str() {
                return Err(broken(
                    "it does not match its link: the entry, or the link it begins with, was \
                     changed"
                        .to_string(),
                ));
            }
            let entry: Entry = serde_json::from_str(payload)
                .map_err(|e| broken(format!("its record cannot be read: {e}")))?;
            log.admit_checked(entry).map_err(broken)?;
            log.head = expected;
        }
        Ok(log)
    }

    /// Take an entry into the log's memory, checking what it claims.
    fn admit_checked(&mut self, entry: Entry) -> Result<(), String> {
        match &entry {
            Entry::Text { hash, text } => {
                if text_hash(text) != *hash {
                    return Err("its text does not have the hash it is kept by".to_string());
                }
                self.texts.insert(hash.clone(), self.entries.len());
            }
            Entry::Admitted(admission) => {
                for (what, hash) in [
                    ("text", Some(&admission.text)),
                    ("instruction", admission.instruction.as_ref()),
                ] {
                    if let Some(hash) = hash {
                        if !self.texts.contains_key(hash) {
                            return Err(format!(
                                "it refers to a {what} the log does not hold before it"
                            ));
                        }
                    }
                }
                admission
                    .author
                    .principal()
                    .map_err(|why| format!("its author: {why}"))?;
            }
        }
        self.entries.push(entry);
        Ok(())
    }

    /// Every entry, in order.
    #[must_use]
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// Every admission, in order.
    pub fn admissions(&self) -> impl Iterator<Item = &Admission> {
        self.entries.iter().filter_map(|entry| match entry {
            Entry::Admitted(admission) => Some(admission.as_ref()),
            Entry::Text { .. } => None,
        })
    }

    /// The most recent admission of the definition with this content hash.
    #[must_use]
    pub fn latest(&self, definition: &str) -> Option<&Admission> {
        self.admissions()
            .filter(|admission| admission.definition == definition)
            .last()
    }

    /// The text kept by this hash.
    #[must_use]
    pub fn text(&self, hash: &str) -> Option<&str> {
        let index = *self.texts.get(hash)?;
        match &self.entries[index] {
            Entry::Text { text, .. } => Some(text),
            Entry::Admitted(_) => None,
        }
    }

    /// The last link: what names the whole log.
    #[must_use]
    pub fn head(&self) -> String {
        self.head.to_hex().to_string()
    }

    /// How many entries the log holds.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the log holds no entries.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// What to add to a log: entries, chained on from its head, written as the lines to
/// append to it.
#[derive(Debug)]
pub struct Appending<'l> {
    log: &'l mut Log,
    lines: String,
}

impl<'l> Appending<'l> {
    /// Begin adding to `log`.
    #[must_use]
    pub fn to(log: &'l mut Log) -> Self {
        Appending {
            log,
            lines: String::new(),
        }
    }

    /// Keep `text`, once however often it is kept, and return its hash.
    pub fn keep(&mut self, text: &str) -> String {
        let hash = text_hash(text);
        if !self.log.texts.contains_key(&hash) {
            self.push(Entry::Text {
                hash: hash.clone(),
                text: text.to_string(),
            });
        }
        hash
    }

    /// Record an admission. The texts it refers to have to have been kept first.
    ///
    /// # Panics
    ///
    /// If they were not: that is a bug in the caller, not a condition of the world.
    pub fn admit(&mut self, admission: Admission) {
        assert!(
            self.log.texts.contains_key(&admission.text)
                && admission
                    .instruction
                    .as_ref()
                    .is_none_or(|hash| self.log.texts.contains_key(hash)),
            "an admission's texts are kept before it"
        );
        self.push(Entry::Admitted(Box::new(admission)));
    }

    fn push(&mut self, entry: Entry) {
        let payload = serde_json::to_string(&entry).expect("a store entry serializes");
        let next = link(&self.log.head, &payload);
        let _ = writeln!(self.lines, "{} {payload}", next.to_hex());
        if let Entry::Text { hash, .. } = &entry {
            self.log.texts.insert(hash.clone(), self.log.entries.len());
        }
        self.log.entries.push(entry);
        self.log.head = next;
    }

    /// The lines to append to the log's file, in order, each ending in a newline.
    #[must_use]
    pub fn lines(self) -> String {
        self.lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Principal;

    fn admission(log_text: &str, instruction: Option<&str>, author: &str) -> Admission {
        Admission {
            definition: "d".repeat(64),
            name: "fetch".to_string(),
            kind: "fn".to_string(),
            module: "forecast.core".to_string(),
            text: text_hash(log_text),
            author: PrincipalRecord::of(&Principal::parse(author).unwrap()),
            instruction: instruction.map(text_hash),
            obligations: None,
            verification: Verification {
                checked: vec!["names".to_string()],
                not_checked: vec!["types".to_string()],
            },
            how: "patch".to_string(),
            replaces: None,
            at_ms: 0,
        }
    }

    fn written() -> (String, Log) {
        let mut log = Log::empty();
        let mut adding = Appending::to(&mut log);
        let text = "fn fetch() { 1 }";
        adding.keep(text);
        adding.keep("fix the retry");
        adding.keep(text); // once is enough
        adding.admit(admission(
            text,
            Some("fix the retry"),
            "human:satchel/agent:patchbot/model:claude-x@2026-05",
        ));
        let lines = adding.lines();
        (format!("{MAGIC}\n{lines}"), log)
    }

    #[test]
    fn a_written_log_reads_back_whole() {
        let (text, written) = written();
        let read = Log::read(&text).expect("intact");
        assert_eq!(
            read.len(),
            3,
            "two texts, kept once each, and the admission"
        );
        assert_eq!(read.head(), written.head());
        let admission = read.latest(&"d".repeat(64)).expect("admitted");
        assert_eq!(
            admission.author.chain,
            "human:satchel/agent:patchbot/model:claude-x@2026-05"
        );
        let instruction = admission.instruction.as_deref().unwrap();
        assert_eq!(read.text(instruction), Some("fix the retry"));
    }

    #[test]
    fn appending_continues_the_chain() {
        let (text, mut log) = written();
        let mut adding = Appending::to(&mut log);
        let later = "fn fetch() { 2 }";
        adding.keep(later);
        adding.admit(admission(later, None, "human:satchel"));
        let all = format!("{text}{}", adding.lines());
        let read = Log::read(&all).expect("intact");
        assert_eq!(read.admissions().count(), 2);
        assert_eq!(read.head(), log.head());
    }

    #[test]
    fn any_change_breaks_the_chain_where_it_is() {
        let (text, _) = written();
        let tampered = text.replace("fix the retry", "fix the retries");
        let broken = Log::read(&tampered).unwrap_err();
        assert_eq!(broken.entry, 2, "{broken}");
        assert!(
            broken.reason.contains("does not match its link"),
            "{broken}"
        );

        let mut lines: Vec<&str> = text.lines().collect();
        lines.swap(1, 2);
        let reordered = Log::read(&lines.join("\n")).unwrap_err();
        assert_eq!(reordered.entry, 1, "{reordered}");

        assert_eq!(Log::read("not a log\n").unwrap_err().entry, 0);
    }

    #[test]
    fn an_edited_author_is_caught_even_with_its_link_recomputed() {
        // Rewrite the author's chain and rebuild every link after it: the chain is
        // whole again, but the author no longer derives the id it was recorded with.
        let (text, _) = written();
        let mut out = format!("{MAGIC}\n");
        let mut head = genesis();
        for line in text.lines().skip(1) {
            let (_, payload) = line.split_once(' ').unwrap();
            let payload = payload.replace("human:satchel", "human:mallory");
            head = link(&head, &payload);
            let _ = writeln!(out, "{} {payload}", head.to_hex());
        }
        let broken = Log::read(&out).unwrap_err();
        assert!(broken.reason.contains("its author"), "{broken}");
    }
}

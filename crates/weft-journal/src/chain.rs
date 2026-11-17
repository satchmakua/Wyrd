//! Writing a journal record by record, and reading one back with every link checked.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::io::{self, Write};

use crate::encode::event_blobs;
use crate::{Blob, End, Event, Header, Record};

/// The first line of every journal: the format and its version (§19.1).
pub const MAGIC: &str = "wyrd.journal.v0";

/// The link before the first record.
fn genesis() -> blake3::Hash {
    blake3::hash(MAGIC.as_bytes())
}

/// A record's link: the link before it, and the record's own bytes.
fn link(prev: &blake3::Hash, payload: &str) -> blake3::Hash {
    let mut hasher = blake3::Hasher::new();
    hasher.update(prev.as_bytes());
    hasher.update(payload.as_bytes());
    hasher.finalize()
}

/// The name a blob is referred to by: the BLAKE3 hash of its text, in hex.
pub(crate) fn blob_hash(text: &str) -> String {
    blake3::hash(text.as_bytes()).to_hex().to_string()
}

/// The first eight characters of a hash, for messages.
pub(crate) fn short(hash: &str) -> &str {
    hash.get(..8).unwrap_or(hash)
}

/// Writes a journal, one record at a time.
#[derive(Debug)]
pub struct Writer<W: Write> {
    out: W,
    prev: blake3::Hash,
    records: usize,
    blobs: HashSet<String>,
}

impl<W: Write> Writer<W> {
    /// Begin a journal on `out`.
    ///
    /// # Errors
    ///
    /// Returns the error from writing the first line.
    pub fn new(mut out: W) -> io::Result<Self> {
        writeln!(out, "{MAGIC}")?;
        Ok(Writer {
            out,
            prev: genesis(),
            records: 0,
            blobs: HashSet::new(),
        })
    }

    /// Append a record. It reaches `out` by [`Writer::flush`], which the recorder
    /// calls once per interaction rather than once per record: writing a payload
    /// and the event that refers to it costs one flush, not two.
    ///
    /// # Errors
    ///
    /// Returns the error from writing it.
    pub fn write(&mut self, record: &Record) -> io::Result<()> {
        let payload = serde_json::to_string(record).map_err(io::Error::other)?;
        let link = link(&self.prev, &payload);
        writeln!(self.out, "{} {payload}", link.to_hex())?;
        self.prev = link;
        self.records += 1;
        Ok(())
    }

    /// Hand everything written so far to the operating system, so that a run that
    /// dies part-way leaves a verifiable record of everything it did until then.
    ///
    /// # Errors
    ///
    /// Returns the error from flushing `out`.
    pub fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }

    /// Store a payload, once however often it recurs, and return the hash records
    /// refer to it by.
    ///
    /// # Errors
    ///
    /// Returns the error from writing it.
    pub fn blob(&mut self, text: &str, secret: bool) -> io::Result<String> {
        let hash = blob_hash(text);
        if !self.blobs.contains(&hash) {
            self.write(&Record::Blob(Blob {
                hash: hash.clone(),
                secret,
                text: text.to_string(),
            }))?;
            self.blobs.insert(hash.clone());
        }
        Ok(hash)
    }

    /// How many records have been written.
    #[must_use]
    pub fn records(&self) -> usize {
        self.records
    }

    /// The link of the last record written: the journal's head.
    #[must_use]
    pub fn head(&self) -> String {
        self.prev.to_hex().to_string()
    }
}

/// A journal, read back with every link checked.
#[derive(Clone, Debug)]
pub struct Journal {
    pub header: Header,
    pub events: Vec<Event>,
    /// How the run finished; `None` if it stopped before recording that.
    pub end: Option<End>,
    pub blobs: HashMap<String, Blob>,
    pub records: usize,
    /// The last record's link.
    pub head: String,
}

impl Journal {
    /// A blob's text.
    #[must_use]
    pub fn text(&self, hash: &str) -> Option<&str> {
        self.blobs.get(hash).map(|blob| blob.text.as_str())
    }

    /// Whether a blob is one `show` must never print.
    #[must_use]
    pub fn is_secret(&self, hash: &str) -> bool {
        self.blobs.get(hash).is_some_and(|blob| blob.secret)
    }

    /// The program's source.
    #[must_use]
    pub fn source(&self) -> Option<&str> {
        self.text(&self.header.program.source)
    }

    /// The lines the run printed, if it finished.
    #[must_use]
    pub fn output(&self) -> Option<Vec<String>> {
        let end = self.end.as_ref()?;
        serde_json::from_str(self.text(&end.output)?).ok()
    }
}

/// Where a journal is broken, and how.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Broken {
    /// The record, counted from 1; 0 means the first line, which is not a record.
    pub record: usize,
    pub reason: String,
}

impl Broken {
    /// The line the record is on.
    #[must_use]
    pub fn line(&self) -> usize {
        self.record + 1
    }
}

impl fmt::Display for Broken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.record == 0 {
            write!(f, "line 1: {}", self.reason)
        } else {
            write!(
                f,
                "record {} (line {}): {}",
                self.record,
                self.line(),
                self.reason
            )
        }
    }
}

/// Read a journal, checking every link, every blob against its hash, and that every
/// reference to a blob is to one already recorded.
///
/// # Errors
///
/// Returns the first place the journal is broken.
pub fn read(text: &str) -> Result<Journal, Broken> {
    let mut lines = text.split('\n');
    let first = lines.next().unwrap_or_default();
    let first = first.strip_suffix('\r').unwrap_or(first);
    if first != MAGIC {
        let reason = if first.starts_with("wyrd.journal.") {
            format!("`{first}` is a journal format this toolchain does not read; it reads {MAGIC}")
        } else {
            format!("this is not a wyrd journal: the first line should be `{MAGIC}`")
        };
        return Err(Broken { record: 0, reason });
    }
    let lines: Vec<&str> = lines.collect();
    let mut prev = genesis();
    let mut journal = Builder::default();
    for (i, raw) in lines.iter().enumerate() {
        let record = i + 1;
        // A line ending converted to CRLF on the way does not change a record.
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if line.is_empty() && i + 1 == lines.len() {
            break; // the newline that ends the last record
        }
        let broken = |reason: &str| Broken {
            record,
            reason: reason.to_string(),
        };
        let Some((stored, payload)) = line.split_once(' ') else {
            return Err(broken("is not a link followed by a record"));
        };
        if stored.len() != 64 || !stored.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(broken("does not begin with a 64-character link"));
        }
        let computed = link(&prev, payload);
        if computed.to_hex().as_str() != stored {
            return Err(broken(
                "does not match its link: the record, or the link it begins with, was changed",
            ));
        }
        prev = computed;
        let parsed: Record = serde_json::from_str(payload).map_err(|e| Broken {
            record,
            reason: format!("is not a record this toolchain reads: {e}"),
        })?;
        journal.add(record, parsed)?;
    }
    journal.finish(prev.to_hex().to_string())
}

/// A journal as it is read, record by record.
#[derive(Default)]
struct Builder {
    header: Option<Header>,
    events: Vec<Event>,
    end: Option<End>,
    blobs: HashMap<String, Blob>,
    records: usize,
}

impl Builder {
    fn add(&mut self, record: usize, parsed: Record) -> Result<(), Broken> {
        let broken = |reason: String| Broken { record, reason };
        if self.end.is_some() {
            return Err(broken("comes after the end of the run".to_string()));
        }
        match parsed {
            Record::Blob(blob) => {
                if blob_hash(&blob.text) != blob.hash {
                    let hash = short(&blob.hash);
                    return Err(broken(format!("blob {hash} does not match its text")));
                }
                self.blobs.insert(blob.hash.clone(), blob);
            }
            Record::Run(header) => {
                if self.header.is_some() {
                    return Err(broken("is a second header".to_string()));
                }
                let mut refers = vec![header.program.source.clone()];
                refers.extend(header.env.iter().filter_map(|var| var.value.clone()));
                self.refers(record, &refers)?;
                self.header = Some(*header);
            }
            Record::Event(event) => {
                if self.header.is_none() {
                    return Err(broken("is an event before the header".to_string()));
                }
                if event.index != self.events.len() {
                    return Err(broken(format!(
                        "is event {}, where event {} belongs",
                        event.index,
                        self.events.len()
                    )));
                }
                self.refers(record, &event_blobs(&event))?;
                self.events.push(event);
            }
            Record::End(end) => {
                if self.header.is_none() {
                    return Err(broken("is the end of a run with no header".to_string()));
                }
                if end.events != self.events.len() {
                    return Err(broken(format!(
                        "counts {} events, and the journal holds {}",
                        end.events,
                        self.events.len()
                    )));
                }
                self.refers(record, std::slice::from_ref(&end.output))?;
                self.end = Some(end);
            }
        }
        self.records = record;
        Ok(())
    }

    fn refers(&self, record: usize, hashes: &[String]) -> Result<(), Broken> {
        match hashes.iter().find(|hash| !self.blobs.contains_key(*hash)) {
            Some(missing) => Err(Broken {
                record,
                reason: format!(
                    "refers to blob {}, which no record before it holds",
                    short(missing)
                ),
            }),
            None => Ok(()),
        }
    }

    fn finish(self, head: String) -> Result<Journal, Broken> {
        let Some(header) = self.header else {
            return Err(Broken {
                record: self.records + 1,
                reason: "the journal ends before its header".to_string(),
            });
        };
        Ok(Journal {
            header,
            events: self.events,
            end: self.end,
            blobs: self.blobs,
            records: self.records,
            head,
        })
    }
}

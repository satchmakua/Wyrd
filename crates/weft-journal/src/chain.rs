//! Writing a journal record by record, and reading one back with every link checked.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::io::{self, Write};

use serde_json::Value;

use crate::encode::{event_blobs, in_the_clear, is_act, sealed_labels, sent_refs};
use crate::seal::{is_key_id, is_keyed, is_keyed_name, sealed_len, Sealer, KEYED};
use crate::{Blob, End, Event, Header, Intent, KeyNote, Record, Resumed, Sealed, Tombstone};

/// The first line of every journal: the format and its version (§19.1).
pub const MAGIC: &str = "wyrd.journal.v0";

/// Why a journal with no header is broken: its run stopped before it began (M22: a
/// durable run killed this early did nothing, and has nothing to resume).
pub const NO_HEADER: &str = "the journal ends before its header";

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

/// The name a payload is known by, in a journal and in a ledger: the BLAKE3 hash of
/// its text, in hex. A journal keeps the payload under this name; a ledger keeps only
/// the name, so what a file holds now can be held to what a run wrote (M28).
#[must_use]
pub fn blob_hash(text: &str) -> String {
    blake3::hash(text.as_bytes()).to_hex().to_string()
}

/// The first eight characters of a hash, for messages: of a keyed name, `keyed:` and
/// its first eight digits.
pub(crate) fn short(hash: &str) -> &str {
    let shown = if is_keyed(hash) { KEYED.len() + 8 } else { 8 };
    hash.get(..shown).unwrap_or(hash)
}

/// Writes a journal, one record at a time.
#[derive(Debug)]
pub struct Writer<W: Write> {
    out: W,
    prev: blake3::Hash,
    records: usize,
    /// The payloads written so far, plain and sealed, by the names they are kept under.
    blobs: HashSet<String>,
    /// Whether the file names its key yet: the record that does is written once.
    keyed: bool,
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
            keyed: false,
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

    /// Name the key the payloads after this are sealed under, by its id (M35): once,
    /// before the first sealed payload and the first reference by a keyed hash. Naming it
    /// again writes nothing.
    ///
    /// # Errors
    ///
    /// Returns the error from writing it.
    pub fn key(&mut self, id: &str) -> io::Result<()> {
        if !self.keyed {
            self.write(&Record::Key(KeyNote { id: id.to_string() }))?;
            self.keyed = true;
        }
        Ok(())
    }

    /// Whether the file names a key: whether anything in it is sealed.
    #[must_use]
    pub fn keyed(&self) -> bool {
        self.keyed
    }

    /// Store a payload sealed (M35), once however often it recurs, and return the keyed
    /// name records refer to it by. The key is named first, if it has not been.
    ///
    /// # Errors
    ///
    /// Returns the error from writing it.
    pub fn sealed(&mut self, text: &str, secret: bool, sealer: &Sealer) -> io::Result<String> {
        self.key(&sealer.key().id())?;
        let name = sealer.name(text);
        if !self.blobs.contains(&name) {
            let (hash, text) = sealer.seal(text);
            self.copy_sealed(&Sealed { hash, secret, text })?;
        }
        Ok(name)
    }

    /// Write a sealed payload as it was read, once: a copy of a journal keeps what is
    /// sealed sealed, and needs no key to.
    pub(crate) fn copy_sealed(&mut self, sealed: &Sealed) -> io::Result<()> {
        if !self.blobs.contains(&sealed.hash) {
            self.write(&Record::Sealed(sealed.clone()))?;
            self.blobs.insert(sealed.hash.clone());
        }
        Ok(())
    }

    /// Go on writing `journal` after its last record (M22): the next record links to
    /// its head, is counted after its records, and no payload it holds, plain or sealed,
    /// is written again, nor its key named again. `out` is where it was read from,
    /// positioned after the last record kept.
    ///
    /// # Errors
    ///
    /// Returns an error if the journal's head is not a link.
    pub fn continuing(out: W, journal: &Journal) -> io::Result<Self> {
        let prev = blake3::Hash::from_hex(&journal.head).map_err(io::Error::other)?;
        let held = journal.blobs.keys().chain(journal.sealed.keys());
        Ok(Writer {
            out,
            prev,
            records: journal.records,
            blobs: held.cloned().collect(),
            keyed: journal.key.is_some(),
        })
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
    /// What the run was: the program, and everything it ran under.
    pub header: Header,
    /// Every external interaction, in order.
    pub events: Vec<Event>,
    /// How the run finished; `None` if it stopped before recording that.
    pub end: Option<End>,
    /// Every payload, by its hash.
    pub blobs: HashMap<String, Blob>,
    /// How many records the journal holds.
    pub records: usize,
    /// The last record's link.
    pub head: String,
    /// In a durable journal that stops while an act was in flight: the act, intended and
    /// never recorded as made. Whether it reached the world is not known.
    pub in_doubt: Option<Intent>,
    /// In a durable journal: each place the run was resumed, in order.
    pub resumptions: Vec<Resumed>,
    /// The id of the key the file's labeled payloads are under (M35), if it names one.
    /// The key itself is never in the file.
    pub key: Option<String>,
    /// Every sealed payload, as the file holds it, by its keyed name. A ledger has none.
    pub sealed: HashMap<String, Sealed>,
    /// Where the key was destroyed, if it was: what is sealed can no longer be read.
    pub tombstone: Option<Tombstone>,
    /// How many payloads the events and the end refer to by a keyed name.
    pub keyed: usize,
    /// The key, once the file has been opened with it.
    sealer: Option<Sealer>,
    /// The text of each sealed payload, by its keyed name, once opened. It is kept apart
    /// from `blobs`, so a copy of the journal never writes it out in the clear.
    opened: HashMap<String, String>,
}

impl Journal {
    /// A payload's text: a blob's, or a sealed payload's once the journal is open.
    #[must_use]
    pub fn text(&self, hash: &str) -> Option<&str> {
        let blob = self.blobs.get(hash).map(|blob| blob.text.as_str());
        blob.or_else(|| self.opened.get(hash).map(String::as_str))
    }

    /// Whether a payload is one `show` must never print.
    #[must_use]
    pub fn is_secret(&self, hash: &str) -> bool {
        self.blobs.get(hash).is_some_and(|blob| blob.secret)
            || self.sealed.get(hash).is_some_and(|sealed| sealed.secret)
    }

    /// How many bytes of text a payload holds: a blob's, or a sealed payload's, which
    /// sealing does not hide and no key is needed to tell.
    #[must_use]
    pub fn size(&self, hash: &str) -> Option<usize> {
        match self.blobs.get(hash) {
            Some(blob) => Some(blob.text.len()),
            None => sealed_len(&self.sealed.get(hash)?.text),
        }
    }

    /// The program's source.
    #[must_use]
    pub fn source(&self) -> Option<&str> {
        self.text(&self.header.program.source)
    }

    /// The lines the run printed, if it finished. Where the file names a key they are
    /// sealed, and are read only once the journal is open.
    #[must_use]
    pub fn output(&self) -> Option<Vec<String>> {
        let end = self.end.as_ref()?;
        serde_json::from_str(self.text(&end.output)?).ok()
    }

    /// What the run returned, if it finished and returned something. A journal that
    /// names a key keeps it sealed, by reference, and it is read only once the journal is
    /// open. A ledger keeps its hash, plain or keyed, and that is what this gives.
    #[must_use]
    pub fn value(&self) -> Option<Value> {
        let value = self.end.as_ref()?.value.as_ref()?;
        match value.as_str() {
            Some(name) if self.key.is_some() && !self.header.ledger => {
                serde_json::from_str(self.text(name)?).ok()
            }
            _ => Some(value.clone()),
        }
    }

    /// Open the journal's sealed payloads with its key (M35): each is decrypted and held
    /// to its name, and can then be read like a blob. A ledger holds no payload, and
    /// opening one only says the key is its own.
    ///
    /// # Errors
    ///
    /// Returns why it cannot be opened: the file names no key, the key given is not the
    /// one it names, or a payload does not open under it, which a record changed after
    /// it was written would not.
    pub fn open(&mut self, sealer: &Sealer) -> Result<usize, String> {
        let Some(id) = &self.key else {
            return Err("the file names no key: nothing in it is sealed".to_string());
        };
        let given = sealer.key().id();
        if given != *id {
            return Err(format!(
                "the key given is `{given}`, and the file is sealed under `{id}`"
            ));
        }
        // In name order, so the payload a broken file is reported by is always the same.
        let mut names: Vec<&String> = self.sealed.keys().collect();
        names.sort();
        let mut opened = HashMap::with_capacity(names.len());
        for name in names {
            let text = sealer
                .open(name, &self.sealed[name].text)
                .map_err(|why| format!("sealed payload {}: {why}", short(name)))?;
            opened.insert(name.clone(), text);
        }
        self.opened = opened;
        self.sealer = Some(sealer.clone());
        Ok(self.opened.len())
    }

    /// The key, once the journal has been opened with it.
    #[must_use]
    pub fn sealer(&self) -> Option<&Sealer> {
        self.sealer.as_ref()
    }

    /// Whether the file names a key that it has not been opened with: what it seals
    /// cannot be read, so a run cannot be replayed, resumed, or executed from it past the
    /// first sealed payload.
    #[must_use]
    pub fn locked(&self) -> bool {
        self.key.is_some() && self.sealer.is_none()
    }

    /// The labels the file's sealed payloads carried, in name order: what a tombstone
    /// says was redacted.
    #[must_use]
    pub fn sealed_labels(&self) -> Vec<String> {
        let mut labels: Vec<String> = self.events.iter().flat_map(sealed_labels).collect();
        labels.sort();
        labels.dedup();
        labels
    }

    /// The first event that keeps in the clear a payload that carries a label: by a hash
    /// anyone can compute, as a file recorded before payloads were sealed does (M35). A
    /// file that names a key has none.
    #[must_use]
    pub fn in_the_clear(&self) -> Option<usize> {
        let ledger = self.header.ledger;
        let clear = self.events.iter().find(|event| in_the_clear(event, ledger));
        clear.map(|event| event.index)
    }
}

/// A rule of the format that a broken journal breaks (`docs/spec/journal.md`, M31.8).
/// A reader reports the first rule broken, and the record that breaks it, so two readers
/// can be held to the same verdict. The names are a compatibility surface, as diagnostic
/// codes are: a rule is never removed, renamed, or given another meaning.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Rule {
    /// The file is not UTF-8 text.
    Utf8,
    /// The first line is not `wyrd.journal.v0`.
    Format,
    /// A line is not a link, one space, and a record.
    Line,
    /// A link is not 64 hexadecimal digits.
    LinkForm,
    /// A link is not the hash of the link before it and the record's bytes.
    Link,
    /// A record is not a JSON object of a kind the format names, with the fields that
    /// kind requires, each of its type.
    Record,
    /// A record comes after the end of the run.
    AfterEnd,
    /// A record other than a blob comes before the header.
    BeforeHeader,
    /// A second header.
    SecondHeader,
    /// A ledger holds a blob.
    LedgerBlob,
    /// A blob's text does not hash to the name it is kept under.
    BlobHash,
    /// A record refers to a blob that no record before it holds.
    MissingBlob,
    /// An event is not numbered next.
    EventIndex,
    /// The event after an intent is not the act intended.
    IntentMismatch,
    /// A durable run made an act with no intent written before it.
    NoIntent,
    /// An intent or a resumption in a journal whose header does not say it is durable.
    NotDurable,
    /// An intent while an act intended before it was never made.
    IntentPending,
    /// An intent is not for the next event.
    IntentIndex,
    /// A resumption is not at the next event.
    ResumedIndex,
    /// The end counts a different number of events than the journal holds.
    EndCount,
    /// The end comes while an act intended was never made.
    EndInDoubt,
    /// The journal ends before its header.
    NoHeader,
    /// A sealed payload, a reference by a keyed hash, or a tombstone, with no key named
    /// before it (M35).
    NoKey,
    /// A second key.
    SecondKey,
    /// A key's id, a sealed payload's name, or what a sealed payload holds is not of the
    /// form the format gives it.
    SealForm,
    /// A payload that carries a label is kept in the clear in a file that names a key.
    Unsealed,
    /// A tombstone is for a key other than the file's.
    TombstoneKey,
    /// A record comes after the tombstone.
    AfterTombstone,
}

impl Rule {
    /// Every rule, in the order the specification lists them.
    pub const ALL: [Rule; 28] = [
        Rule::Utf8,
        Rule::Format,
        Rule::Line,
        Rule::LinkForm,
        Rule::Link,
        Rule::Record,
        Rule::AfterEnd,
        Rule::BeforeHeader,
        Rule::SecondHeader,
        Rule::LedgerBlob,
        Rule::BlobHash,
        Rule::MissingBlob,
        Rule::EventIndex,
        Rule::IntentMismatch,
        Rule::NoIntent,
        Rule::NotDurable,
        Rule::IntentPending,
        Rule::IntentIndex,
        Rule::ResumedIndex,
        Rule::EndCount,
        Rule::EndInDoubt,
        Rule::NoHeader,
        Rule::NoKey,
        Rule::SecondKey,
        Rule::SealForm,
        Rule::Unsealed,
        Rule::TombstoneKey,
        Rule::AfterTombstone,
    ];

    /// The rule's name, as a verdict reports it.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Rule::Utf8 => "utf8",
            Rule::Format => "format",
            Rule::Line => "line",
            Rule::LinkForm => "link-form",
            Rule::Link => "link",
            Rule::Record => "record",
            Rule::AfterEnd => "after-end",
            Rule::BeforeHeader => "before-header",
            Rule::SecondHeader => "second-header",
            Rule::LedgerBlob => "ledger-blob",
            Rule::BlobHash => "blob-hash",
            Rule::MissingBlob => "missing-blob",
            Rule::EventIndex => "event-index",
            Rule::IntentMismatch => "intent-mismatch",
            Rule::NoIntent => "no-intent",
            Rule::NotDurable => "not-durable",
            Rule::IntentPending => "intent-pending",
            Rule::IntentIndex => "intent-index",
            Rule::ResumedIndex => "resumed-index",
            Rule::EndCount => "end-count",
            Rule::EndInDoubt => "end-in-doubt",
            Rule::NoHeader => "no-header",
            Rule::NoKey => "no-key",
            Rule::SecondKey => "second-key",
            Rule::SealForm => "seal-form",
            Rule::Unsealed => "unsealed",
            Rule::TombstoneKey => "tombstone-key",
            Rule::AfterTombstone => "after-tombstone",
        }
    }
}

impl fmt::Display for Rule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Where a journal is broken, and how.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Broken {
    /// The record, counted from 1; 0 means the first line, which is not a record.
    pub record: usize,
    /// The rule it breaks: the first one a reader meets, checking in the specification's
    /// order.
    pub rule: Rule,
    /// Why the record does not fit.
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

/// Read what a stopped run left of its journal (M22): every record up to the last whole
/// one. A line the run was writing when it stopped, cut off before its end, is not a
/// record and is left out. The length given back is that of the text kept, where a
/// resumed run goes on writing.
///
/// # Errors
///
/// As [`read`], for the text kept.
pub fn read_tail(text: &str) -> Result<(Journal, usize), Broken> {
    let kept = match text.rfind('\n') {
        Some(end) if end + 1 < text.len() => &text[..=end],
        _ => text,
    };
    read(kept).map(|journal| (journal, kept.len()))
}

/// Read a journal from the bytes of its file: [`read`], once they are known to be UTF-8.
///
/// # Errors
///
/// Returns the first place the journal is broken: where the bytes stop being UTF-8, if
/// they do.
pub fn read_bytes(bytes: &[u8]) -> Result<Journal, Broken> {
    let text = std::str::from_utf8(bytes).map_err(|error| {
        // Everything before the first bad byte is text; the lines it ends are the records
        // before the broken one.
        let ended = std::str::from_utf8(&bytes[..error.valid_up_to()])
            .map_or(0, |text| text.matches('\n').count());
        Broken {
            record: ended,
            rule: Rule::Utf8,
            reason: "is not UTF-8 text".to_string(),
        }
    })?;
    read(text)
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
        return Err(Broken {
            record: 0,
            rule: Rule::Format,
            reason,
        });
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
        let broken = |rule: Rule, reason: &str| Broken {
            record,
            rule,
            reason: reason.to_string(),
        };
        let Some((stored, payload)) = line.split_once(' ') else {
            return Err(broken(Rule::Line, "is not a link followed by a record"));
        };
        if stored.len() != 64 || !stored.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(broken(
                Rule::LinkForm,
                "does not begin with a 64-character link",
            ));
        }
        let computed = link(&prev, payload);
        if computed.to_hex().as_str() != stored {
            return Err(broken(
                Rule::Link,
                "does not match its link: the record, or the link it begins with, was changed",
            ));
        }
        prev = computed;
        let parsed: Record = serde_json::from_str(payload).map_err(|e| Broken {
            record,
            rule: Rule::Record,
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
    /// An act intended and not yet recorded as made.
    pending: Option<Intent>,
    resumptions: Vec<Resumed>,
    /// The id of the key the file names (M35).
    key: Option<String>,
    sealed: HashMap<String, Sealed>,
    tombstone: Option<Tombstone>,
    /// The keyed names the events and the end refer to.
    keyed: HashSet<String>,
    /// The first event, in a file that names no key yet, that keeps in the clear a
    /// payload a key would seal. A key named after it would not be the file's whole
    /// story: its tombstone would call erased what the file still holds.
    clear: Option<usize>,
}

impl Builder {
    fn add(&mut self, record: usize, parsed: Record) -> Result<(), Broken> {
        let broken = |rule: Rule, reason: String| Broken {
            record,
            rule,
            reason,
        };
        if self.tombstone.is_some() {
            return Err(broken(
                Rule::AfterTombstone,
                "comes after the tombstone: nothing is written once a key is destroyed".to_string(),
            ));
        }
        // The one record that may follow the end is the tombstone of a run that ended.
        if self.end.is_some() && !matches!(parsed, Record::Tombstone(_)) {
            return Err(broken(
                Rule::AfterEnd,
                "comes after the end of the run".to_string(),
            ));
        }
        match parsed {
            Record::Blob(blob) => {
                if self.ledger() {
                    return Err(broken(
                        Rule::LedgerBlob,
                        "is a blob, and a ledger keeps no payload, only its hash".to_string(),
                    ));
                }
                if blob_hash(&blob.text) != blob.hash {
                    let hash = short(&blob.hash);
                    return Err(broken(
                        Rule::BlobHash,
                        format!("blob {hash} does not match its text"),
                    ));
                }
                self.blobs.insert(blob.hash.clone(), blob);
            }
            Record::Run(header) => {
                if self.header.is_some() {
                    return Err(broken(Rule::SecondHeader, "is a second header".to_string()));
                }
                if header.ledger && !self.blobs.is_empty() {
                    return Err(broken(
                        Rule::LedgerBlob,
                        "begins a ledger after blobs, and a ledger keeps no payload".to_string(),
                    ));
                }
                let mut refers = vec![header.program.source.clone()];
                refers.extend(header.env.iter().filter_map(|var| var.value.clone()));
                self.header = Some(*header);
                self.refers(record, &refers)?;
            }
            Record::Event(event) => self.event(record, event)?,
            Record::Intent(intent) => self.intent(record, intent)?,
            Record::Resumed(resumed) => self.resumed(record, resumed)?,
            Record::End(end) => self.end(record, end)?,
            Record::Key(key) => self.key(record, key)?,
            Record::Sealed(sealed) => self.sealed(record, sealed)?,
            Record::Tombstone(tombstone) => self.tombstone(record, tombstone)?,
        }
        self.records = record;
        Ok(())
    }

    /// How the run finished.
    fn end(&mut self, record: usize, end: End) -> Result<(), Broken> {
        let broken = |rule: Rule, reason: String| Broken {
            record,
            rule,
            reason,
        };
        if self.header.is_none() {
            return Err(broken(
                Rule::BeforeHeader,
                "is the end of a run with no header".to_string(),
            ));
        }
        if end.events != self.events.len() {
            return Err(broken(
                Rule::EndCount,
                format!(
                    "counts {} events, and the journal holds {}",
                    end.events,
                    self.events.len()
                ),
            ));
        }
        if self.pending.is_some() {
            return Err(broken(
                Rule::EndInDoubt,
                "ends the run while an act it intended was never made".to_string(),
            ));
        }
        // Where the file names a key, what the run returned is a payload too, sealed
        // like what it printed (M35): a run that handled what carries a label may give
        // it back.
        let keyed = self.key.is_some();
        let value = (end.value.as_ref().and_then(Value::as_str))
            .filter(|name| keyed && is_keyed(name))
            .map(str::to_string);
        let mut refers = vec![end.output.clone()];
        refers.extend(value.clone());
        self.refers(record, &refers)?;
        if keyed && !is_keyed(&end.output) {
            return Err(broken(
                Rule::Unsealed,
                "keeps what the run printed in the clear, in a file that names a key to seal \
                 it under"
                    .to_string(),
            ));
        }
        if keyed && end.value.is_some() && value.is_none() {
            return Err(broken(
                Rule::Unsealed,
                "keeps what the run returned in the clear, in a file that names a key to seal \
                 it under"
                    .to_string(),
            ));
        }
        self.end = Some(end);
        Ok(())
    }

    /// The key the file's labeled payloads are under, by its id (M35).
    fn key(&mut self, record: usize, key: KeyNote) -> Result<(), Broken> {
        let broken = |rule: Rule, reason: String| Broken {
            record,
            rule,
            reason,
        };
        if self.header.is_none() {
            return Err(broken(
                Rule::BeforeHeader,
                "is a key before the header".to_string(),
            ));
        }
        if self.key.is_some() {
            return Err(broken(
                Rule::SecondKey,
                "names a second key: a file is sealed under one".to_string(),
            ));
        }
        if !is_key_id(&key.id) {
            return Err(broken(
                Rule::SealForm,
                "names a key by an id that is not 32 hexadecimal digits".to_string(),
            ));
        }
        if let Some(event) = self.clear {
            return Err(broken(
                Rule::Unsealed,
                format!(
                    "names a key after event {event}, which keeps in the clear a payload that \
                     carries a label"
                ),
            ));
        }
        self.key = Some(key.id);
        Ok(())
    }

    /// A payload kept sealed under the file's key (M35). What it holds is not checked
    /// here: that takes the key, and a verdict takes none.
    fn sealed(&mut self, record: usize, sealed: Sealed) -> Result<(), Broken> {
        let broken = |rule: Rule, reason: String| Broken {
            record,
            rule,
            reason,
        };
        if self.ledger() {
            return Err(broken(
                Rule::LedgerBlob,
                "is a sealed payload, and a ledger keeps no payload, only its hash".to_string(),
            ));
        }
        if self.key.is_none() {
            return Err(broken(
                Rule::NoKey,
                "is a sealed payload, and no key is named before it".to_string(),
            ));
        }
        if !is_keyed_name(&sealed.hash) {
            return Err(broken(
                Rule::SealForm,
                "is a sealed payload whose name is not `keyed:` and 64 hexadecimal digits"
                    .to_string(),
            ));
        }
        if sealed_len(&sealed.text).is_none() {
            return Err(broken(
                Rule::SealForm,
                format!(
                    "sealed payload {} does not hold a ciphertext and its tag, in base64",
                    short(&sealed.hash)
                ),
            ));
        }
        self.sealed.insert(sealed.hash.clone(), sealed);
        Ok(())
    }

    /// Where the file's key was destroyed (M35).
    fn tombstone(&mut self, record: usize, tombstone: Tombstone) -> Result<(), Broken> {
        let broken = |rule: Rule, reason: String| Broken {
            record,
            rule,
            reason,
        };
        if self.header.is_none() {
            return Err(broken(
                Rule::BeforeHeader,
                "is a tombstone before the header".to_string(),
            ));
        }
        let Some(key) = &self.key else {
            return Err(broken(
                Rule::NoKey,
                "is a tombstone, and the file names no key to have been destroyed".to_string(),
            ));
        };
        if tombstone.key != *key {
            return Err(broken(
                Rule::TombstoneKey,
                format!(
                    "is a tombstone for the key `{}`, and the file is sealed under `{key}`",
                    tombstone.key
                ),
            ));
        }
        self.tombstone = Some(tombstone);
        Ok(())
    }

    /// Whether the journal is a durable run's, as its header says.
    fn durable(&self) -> bool {
        self.header.as_ref().is_some_and(|header| header.durable)
    }

    /// Whether the journal is a T0 ledger, as its header says (M28): its references are
    /// hashes of payloads it never kept.
    fn ledger(&self) -> bool {
        self.header.as_ref().is_some_and(|header| header.ledger)
    }

    fn event(&mut self, record: usize, event: Event) -> Result<(), Broken> {
        let broken = |rule: Rule, reason: String| Broken {
            record,
            rule,
            reason,
        };
        if self.header.is_none() {
            return Err(broken(
                Rule::BeforeHeader,
                "is an event before the header".to_string(),
            ));
        }
        if event.index != self.events.len() {
            return Err(broken(
                Rule::EventIndex,
                format!(
                    "is event {}, where event {} belongs",
                    event.index,
                    self.events.len()
                ),
            ));
        }
        self.refers(record, &event_blobs(&event))?;
        // A payload that carries a label, by a hash anyone can compute (M35): a file
        // that names a key holds none, and one that names none is not given a key later.
        if in_the_clear(&event, self.ledger()) {
            if self.key.is_some() {
                return Err(broken(
                    Rule::Unsealed,
                    "keeps in the clear a payload that carries a label, in a file that names \
                     a key to seal it under"
                        .to_string(),
                ));
            }
            self.clear.get_or_insert(event.index);
        }
        let durable = self.durable();
        match self.pending.take() {
            Some(intent) if intent.op != event.op || intent.args != event.args => {
                return Err(broken(
                    Rule::IntentMismatch,
                    format!(
                        "is not the act intended before it: `{}` was intended",
                        intent.op
                    ),
                ));
            }
            None if durable && is_act(&event) => {
                return Err(broken(
                    Rule::NoIntent,
                    "is an act a durable run made with no intent written before it".to_string(),
                ));
            }
            _ => {}
        }
        self.events.push(event);
        Ok(())
    }

    /// An act a durable run is about to make (M22).
    fn intent(&mut self, record: usize, intent: Intent) -> Result<(), Broken> {
        let broken = |rule: Rule, reason: String| Broken {
            record,
            rule,
            reason,
        };
        if self.header.is_none() {
            return Err(broken(
                Rule::BeforeHeader,
                "is an intent before the header".to_string(),
            ));
        }
        if !self.durable() {
            return Err(broken(
                Rule::NotDurable,
                "is an intent, which only a durable run's journal holds".to_string(),
            ));
        }
        if self.pending.is_some() {
            return Err(broken(
                Rule::IntentPending,
                "intends an act before the one intended before it was made".to_string(),
            ));
        }
        if intent.index != self.events.len() {
            return Err(broken(
                Rule::IntentIndex,
                format!(
                    "intends event {}, where event {} is next",
                    intent.index,
                    self.events.len()
                ),
            ));
        }
        // What it will send is not written yet, only named: by a keyed hash, only under
        // a key the file has named.
        let named = sent_refs(&intent.op, &intent.args);
        if self.key.is_none() && named.iter().any(|name| is_keyed(name)) {
            return Err(broken(
                Rule::NoKey,
                "intends an act by a keyed hash, and no key is named before it".to_string(),
            ));
        }
        self.pending = Some(intent);
        Ok(())
    }

    /// Where a durable run was resumed (M22).
    fn resumed(&mut self, record: usize, resumed: Resumed) -> Result<(), Broken> {
        let broken = |rule: Rule, reason: String| Broken {
            record,
            rule,
            reason,
        };
        if self.header.is_none() {
            return Err(broken(
                Rule::BeforeHeader,
                "is a resumption before the header".to_string(),
            ));
        }
        if !self.durable() {
            return Err(broken(
                Rule::NotDurable,
                "resumes a run whose journal is not a durable run's".to_string(),
            ));
        }
        if resumed.at_event != self.events.len() {
            return Err(broken(
                Rule::ResumedIndex,
                format!(
                    "resumes at event {}, where event {} is next",
                    resumed.at_event,
                    self.events.len()
                ),
            ));
        }
        // What was in doubt is settled by what the resumed run went on to do.
        self.pending = None;
        self.resumptions.push(resumed);
        Ok(())
    }

    /// Hold a record's references: one by a keyed hash needs the key named before it,
    /// in a journal and a ledger alike, and in a journal each is to a payload already
    /// held, a blob or a sealed one. A ledger's are to payloads it never kept.
    fn refers(&mut self, record: usize, hashes: &[String]) -> Result<(), Broken> {
        if self.key.is_none() && hashes.iter().any(|hash| is_keyed(hash)) {
            return Err(Broken {
                record,
                rule: Rule::NoKey,
                reason: "refers to a payload by a keyed hash, and no key is named before it"
                    .to_string(),
            });
        }
        if !self.ledger() {
            let held = |hash: &String| {
                if is_keyed(hash) {
                    self.sealed.contains_key(hash)
                } else {
                    self.blobs.contains_key(hash)
                }
            };
            if let Some(missing) = hashes.iter().find(|hash| !held(hash)) {
                let what = if is_keyed(missing) {
                    "sealed payload"
                } else {
                    "blob"
                };
                return Err(Broken {
                    record,
                    rule: Rule::MissingBlob,
                    reason: format!(
                        "refers to {what} {}, which no record before it holds",
                        short(missing)
                    ),
                });
            }
        }
        let keyed = hashes.iter().filter(|hash| is_keyed(hash));
        self.keyed.extend(keyed.cloned());
        Ok(())
    }

    fn finish(self, head: String) -> Result<Journal, Broken> {
        let Some(header) = self.header else {
            return Err(Broken {
                record: self.records + 1,
                rule: Rule::NoHeader,
                reason: NO_HEADER.to_string(),
            });
        };
        Ok(Journal {
            header,
            events: self.events,
            end: self.end,
            blobs: self.blobs,
            records: self.records,
            head,
            in_doubt: self.pending,
            resumptions: self.resumptions,
            key: self.key,
            sealed: self.sealed,
            tombstone: self.tombstone,
            keyed: self.keyed.len(),
            sealer: None,
            opened: HashMap::new(),
        })
    }
}

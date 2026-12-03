//! Weft's journal: the record of a run (§13).
//!
//! > Journal only what cannot be re-derived. (§13.2)
//!
//! A run's journal holds what it would take to run it again, offline, exactly: the
//! program, the configuration it ran under, and every *external* interaction — each
//! path resolved, file read or written, HTTP request made, real-clock reading, and
//! environment variable passed through — with what the world answered. Everything else
//! is re-derived: pure computation is re-executed, random draws come again from the
//! recorded seed, the virtual clock from its recorded start. One record then serves
//! three purposes (§13.1): **audit** (`journal show`: what this run touched, under what
//! authority), **verification** (`journal verify`: has the record been changed), and
//! **replay** (`wyrd replay`: run it again from the record, and say where it parts from
//! it).
//!
//! # The format, `wyrd.journal.v0`
//!
//! The format is specified in `docs/spec/journal.md` (M31.8, ADR-0040): every record and
//! field, and the rules a reader checks, each named by a [`Rule`]. This crate's reader is
//! the specification's reference, and `conformance/journal/` holds the verdict each of its
//! journals must get. In brief:
//!
//! A text file. The first line is `wyrd.journal.v0`. Every line after it is one
//! *record*: 64 hexadecimal characters, a space, and a JSON object on one line.
//!
//! ```text
//! wyrd.journal.v0
//! 5d41…02 {"kind":"blob","hash":"9a0c…","text":"…"}
//! c3f9…7e {"kind":"run","program":{…},"grants":["fs.read=data"],…}
//! 0b8e…11 {"kind":"event","index":0,"op":"fs.resolve",…}
//! 7f02…aa {"kind":"end","status":"ok",…}
//! ```
//!
//! The 64 characters are the record's *link*: `BLAKE3(link of the record before ‖ the
//! JSON's bytes)`, where the link before the first record is `BLAKE3("wyrd.journal.v0")`.
//! So each record commits to its own bytes and to every record before it, and changing
//! any byte breaks the record that holds it — the record `journal verify` names. The
//! last record's link is the journal's *head*: a run's whole record in 64 characters.
//!
//! Records come in four kinds:
//!
//! - `blob` — a payload, stored once and referred to by the BLAKE3 hash of its text:
//!   the program's source, a file's contents, an HTTP body, a set of headers, an
//!   environment variable's value (§13.4: large payloads by hash, not inline). Each
//!   blob appears before the first record that refers to it. A blob marked `secret`
//!   (an environment value, the headers a program sent) is kept because a replay needs
//!   it to answer with, and `show` never prints it — nor its hash, which for a
//!   low-entropy value would give it away.
//! - `run` — the header, once, before any event: the program (its source and the hash
//!   of every definition, §6.2), the entry point, the grants, the environment by name,
//!   the seed, the step budget, the clock, and the directory relative paths start from.
//! - `event` — one external interaction, numbered from 0: the operation, its
//!   arguments, the world's answer, and its *provenance* — the program operation it
//!   served, what the program named, and the capability that authorized it, from the
//!   operator's grant down (§13.4).
//! - `end` — how the run finished: its value or its error, its output, and its count of
//!   effect performances. A journal without one is the record of a run that stopped
//!   before it could finish recording, and is verifiable as far as it goes.
//!
//! A *durable* run's journal (M22, §13.5: `wyrd run --durable`) has two more, and its
//! header says it is durable:
//!
//! - `intent` — before each act (a write, a request other than GET): the act about to
//!   be made, by the event it will be, written and synced before the act is made. The
//!   event that follows is that act, made. So a run that stops while an act is in
//!   flight leaves an intent with no event after it, and says which act is in doubt.
//! - `resumed` — where a run that had stopped was resumed (`wyrd durable resume`):
//!   the events before it were answered from this journal, and those after it were made
//!   live, by the toolchain it names, at the time it names.
//!
//! The journal of a run that recorded a payload carrying a label (M35, §13.4, ADR-0044)
//! has three more, and its ledger the first and the last of them:
//!
//! - `key` — the key those payloads are under, by its id, before the first of them. The
//!   key itself is never in the file: a [`Keyring`] gives it to the recorder, and keeps
//!   it somewhere else.
//! - `sealed` — a payload that carried a label, kept encrypted under that key and
//!   referred to by a *keyed* hash of its text ([`KEYED`]). Without the key the text
//!   cannot be read, and the name cannot be computed or held against a guess. A ledger
//!   refers to such a payload by the same name, and holds none.
//! - `tombstone` — last of all, where the key was destroyed: what was sealed under it,
//!   when it was destroyed, by whom, and under what authority.
//!
//! # What this does and does not promise
//!
//! A hash chain gives tamper *evidence*, not tamper *resistance* (§13.4): anyone who can
//! rewrite the file can rewrite it consistently, from any record onward. `verify` finds
//! every change made without recomputing the links, and a consistent rewrite is caught
//! only by comparing the head with one kept elsewhere. Journals are not signed (M36). A
//! journal *derived* from a recording — by [`redact`], to publish it
//! without the account identifiers a server put in its responses — is a different
//! journal with a different head, and its header names the recording's head and what
//! was left out. The journal holds what replay needs, so it holds what the run read —
//! including secrets passed in the environment — and has to be kept as carefully as
//! they are.
//!
//! A payload that carried a label is sealed, so the file holds it only for someone who
//! has the key as well, and destroying the key is how it is erased: the chain and every
//! record's form still verify, and a replay stops at the first payload it cannot read.
//! Sealing does not hide everything. Paths, URLs, sizes, times, label names, and error
//! messages stay in the clear, a journal recorded before M35 keeps its labeled payloads
//! in the clear for good, and destroying a key file does not show that no copy of the
//! key is left (`docs/spec/journal.md`, section 18, lists all of it).

mod chain;
mod encode;
mod execute;
mod preview;
mod record;
mod redact;
mod replay;
mod resume;
mod seal;

pub use seal::{
    is_key_id, is_keyed, is_keyed_name, sealed_len, Cipher, Key, Keyring, Open, Seal, Sealer,
    KEYED, KEY_MAGIC,
};

pub use chain::{
    blob_hash, read, read_bytes, read_tail, Broken, Journal, Rule, Writer, MAGIC, NO_HEADER,
};
pub use encode::{describe, describe_provenance, evidence_of, is_act, shown};
pub use execute::{Execute, Executed};
pub use preview::{Preview, ASSUMED_STATUS};
pub use record::{Monotonic, RecordSummary, Recorder, Recording, Stopwatch, SECRET};
pub use redact::{redact, Redacted};
pub use replay::{run_config, Divergence, Replay};
pub use resume::{Resume, Resumption};

use serde::{Deserialize, Serialize};
use wyrd_eval::Provenance;

/// One record of a journal.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Record {
    /// A payload, kept once by its hash.
    Blob(Blob),
    /// Boxed: the header is far larger than the records that follow it.
    Run(Box<Header>),
    /// One external interaction.
    Event(Event),
    /// In a durable journal: an act about to be made.
    Intent(Intent),
    /// In a durable journal: where a run that had stopped was resumed.
    Resumed(Resumed),
    /// How the run finished.
    End(End),
    /// The key the payloads after it are sealed under, by its id (M35).
    Key(KeyNote),
    /// A payload that carries a label, kept sealed under the key.
    Sealed(Sealed),
    /// Where the key was destroyed: what was sealed can no longer be read.
    Tombstone(Tombstone),
}

/// The key a file's labeled payloads are under (M35, §13.4, ADR-0044): its id, which is
/// derived from the key and says nothing of it. The key itself is never in the file. It
/// is written once, after the header and before the first payload sealed under it, or in
/// a ledger before the first record that names a payload by a keyed hash.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyNote {
    /// The key's id: 32 hexadecimal digits.
    pub id: String,
}

/// A payload that carries a label, as a journal keeps it: encrypted under the file's
/// key, by the keyed hash of its text. Whoever holds the key reads it; once the key is
/// destroyed, nobody does, and nothing ties what it held to its name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sealed {
    /// Its name: `keyed:` and the keyed BLAKE3 hash of its text.
    pub hash: String,
    /// Kept for replay, never shown, as a blob's is.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub secret: bool,
    /// The payload, sealed: its ciphertext and tag, in base64.
    pub text: String,
}

/// Where a file's key was destroyed (`wyrd journal shred`, §13.4): what was redacted,
/// when, by whom, and under what authority. Who and why are the operator's word,
/// written down and not verified. It is the last record, after the end if the run had
/// one, so the chain covers it as it covers everything before it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tombstone {
    /// The id of the key destroyed: the file's.
    pub key: String,
    /// When, in milliseconds since the Unix epoch.
    pub at_ms: i64,
    /// Who destroyed it, as stated: a principal's chain.
    pub by: String,
    /// Under what authority, as stated.
    pub authority: String,
    /// How many payloads the file named under the key when it was destroyed.
    pub payloads: usize,
    /// The labels those payloads carried, in name order.
    pub labels: Vec<String>,
    /// The toolchain that destroyed the key and wrote this.
    pub wyrd: String,
}

/// In a durable journal, an act about to be made: written down, and synced, before the
/// act is made, so a run that stops while it is in flight says which act that was
/// (M22). The event that follows it is the act, made.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Intent {
    /// The event it will be.
    pub index: usize,
    /// The operation it will be, as an event names it.
    pub op: String,
    /// Its arguments, payloads by hash: what the event's arguments will be.
    pub args: serde_json::Value,
}

/// In a durable journal, where a run that had stopped was resumed: the events before it
/// were answered from the journal, and those after it made live (M22).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Resumed {
    /// The first event made after it.
    pub at_event: usize,
    /// When, in milliseconds since the Unix epoch.
    pub at_ms: i64,
    /// The toolchain that resumed it.
    pub wyrd: String,
    /// The act that was in flight when the run stopped, if one was, which the resumed
    /// run made again: a write, which is the same made twice, or a request the
    /// operator said to send again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub again: Option<String>,
}

/// A payload, by the BLAKE3 hash of its text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Blob {
    /// The BLAKE3 hash of `text`.
    pub hash: String,
    /// Kept for replay, never shown (see the crate docs).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub secret: bool,
    /// The payload.
    pub text: String,
}

/// What a run was: the program, and everything it ran under.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Header {
    /// The toolchain version that recorded it.
    pub wyrd: String,
    /// When, in milliseconds since the Unix epoch.
    pub recorded_at_ms: i64,
    /// The program the run ran.
    pub program: Program,
    /// The function the run started at.
    pub entry: String,
    /// The grants, as the operator wrote them.
    pub grants: Vec<String>,
    /// The environment the program could see, by name.
    pub env: Vec<EnvVar>,
    /// The seed the run's randomness was drawn from.
    pub seed: u64,
    /// The most steps the run could take.
    pub max_steps: u64,
    /// The clock the run saw.
    pub clock: Clock,
    /// The directory relative paths started from.
    pub cwd: String,
    /// Who the run acted as (§9.5). Absent from a journal recorded before principals
    /// were, which replays as the operator.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub principal: Option<PrincipalRecord>,
    /// The credentials the host attached to requests, by name only. Their values are
    /// never in the journal: the program never had them, and replay does not need them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub credentials: Vec<CredentialNote>,
    /// Set on a journal derived from a recording by `wyrd journal redact`, and absent on
    /// a recording: it says which recording this came from and what was left out of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub redacted: Option<Redaction>,
    /// Set on the journal of a process recorded through a session (`libweft`), and
    /// absent on a Wyrd run's: which SDK recorded it, and the ceiling of what it
    /// guarantees, which is coarser than a run's (§5.2, §15.4).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process: Option<ProcessNote>,
    /// Set on the journal of a preview, and absent on a recording: the run's acts —
    /// its writes, and its requests other than GET — were written down as asked for
    /// and not performed (see [`Preview`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub preview: bool,
    /// Set on the journal of a durable run, and absent elsewhere: each act was written
    /// down as intended before it was made, every record was synced as it was written,
    /// and the run can be resumed from its journal after it stops (M22, §13.5).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub durable: bool,
    /// Set on a T0 ledger (M28, §13.3), and absent on a journal: what ran, as whom, under
    /// which grants, and each interaction with the world by what it touched and the hash
    /// of each payload, never the payload, and of a secret one not even the hash. It
    /// holds no blob. Enough for `wyrd why`; not enough to replay.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ledger: bool,
    /// The policies the run was held to (M29, ADR-0034), each by name and hash with its
    /// canonical text, and absent when there were none. Every entry chains to this
    /// header, and a run cannot change its policies, so each says what rules were in
    /// force when it was made.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub policies: Vec<wyrd_check::policy::Note>,
    /// The operator's labels (M31, ADR-0036), each as its `--label` wrote it
    /// (`private=net:api.github.com`), and absent when there were none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<String>,
    /// The operator's clearances, each as its `--clear` wrote it (`private=fs:out`), and
    /// absent when there were none. A run cannot change either, so every event says what
    /// held what it sent.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clearances: Vec<String>,
}

/// A process recorded through an SDK, and what its journal can and cannot vouch for.
/// The session writes the ceiling, not the SDK: a client cannot claim more than the
/// session can see (§15.4).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessNote {
    /// The SDK that recorded it, with its version: `weft-python 0.1.0`.
    pub sdk: String,
    /// What the journal guarantees, row by row of the published ladder (§5.2), each at
    /// the granularity a session reaches.
    pub ceiling: Vec<Ceiling>,
    /// The request budget the session's network had, if it was metered — so a replay is
    /// held to the same, and refused where the recording was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub net_requests: Option<u64>,
}

/// One row of a ceiling: a guarantee, and the granularity it holds at.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ceiling {
    /// What is guaranteed.
    pub guarantee: String,
    /// The granularity it holds at.
    pub granularity: String,
}

/// Where a derived journal came from: the head of the recording, and the response
/// headers left out of every recorded response. Anyone holding the recording can check
/// the head; the derived journal verifies and replays on its own.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Redaction {
    /// The head of the recording this journal was derived from.
    pub from_head: String,
    /// The response headers left out, lower-cased and sorted.
    pub dropped_response_headers: Vec<String>,
}

/// A credential, as a journal or a report names it: which header the host attached, to
/// requests to which authority, read from which environment variable. Never its value.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CredentialNote {
    /// The authority the header is attached for: requests to it, and to no other.
    pub authority: String,
    /// The header's name.
    pub header: String,
    /// The environment variable its value is read from.
    pub env: String,
}

/// A principal as a journal keeps it: its chain, and the id that chain derives (§9.5).
pub use wyrd_eval::PrincipalRecord;

/// The program a run ran.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Program {
    /// The path it was run from, as given.
    pub path: String,
    /// The blob holding its source.
    pub source: String,
    /// Each definition and its content hash (§6.2), in source order.
    pub definitions: Vec<Definition>,
}

/// A definition and the hash of its name-erased canonical form.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Definition {
    /// What kind of definition it is.
    pub kind: String,
    /// Its name.
    pub name: String,
    /// The hash of its name-erased canonical form.
    pub hash: String,
}

/// An environment variable the operator let the program see.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvVar {
    /// The variable's name.
    pub name: String,
    /// The blob holding the value the operator gave it, or `None` if it was passed
    /// through from the real environment — in which case each reading of it is an
    /// event.
    pub value: Option<String>,
}

/// The clock a run saw.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Clock {
    /// Whether it was the real clock, each reading of which is an event.
    pub real: bool,
    /// The virtual clock's time, when it was not.
    pub start_ms: i64,
}

/// One external interaction.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Event {
    /// Its position in the run, from 0.
    pub index: usize,
    /// When it happened, in microseconds after the run started.
    pub at_us: u64,
    /// `fs.resolve`, `fs.read`, `fs.write`, `fs.list`, `fs.exists`, `http`, `model`,
    /// `env`, `clock`, `sleep`, `tool` (a process's own tool), or `cite` (a file cited as
    /// evidence, by hash, M31.6).
    pub op: String,
    /// The program operation it served, and the authority behind it.
    pub provenance: Provenance,
    /// What it was asked, payloads by hash.
    pub args: serde_json::Value,
    /// `{"ok": …}` or `{"err": "…"}`.
    pub result: serde_json::Value,
    /// In a preview: this interaction was not made, and its answer is what the preview
    /// assumed — an act taken to have succeeded, a wait not waited, or a read of a
    /// file the preview itself "wrote". Absent everywhere else.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub previewed: bool,
}

/// How a run finished.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct End {
    /// How many events the run had.
    pub events: usize,
    /// `ok` or `error`.
    pub status: String,
    /// The entry point's value, as `wyrd run --json` reports it, if it returned one.
    pub value: Option<serde_json::Value>,
    /// The runtime error, if it stopped with one.
    pub error: Option<String>,
    /// The blob holding its output: a JSON array of the lines it printed.
    pub output: String,
    /// Its count of effect performances, for a run that returned a value; a run that
    /// stopped with an error does not report one.
    pub performances: Option<u64>,
    /// How long it took, in microseconds.
    pub duration_us: u64,
    /// The definitions that ran after the last interaction, in name order: with the
    /// `ran` of every event, everything that ran (§13.4). Empty for a process, and in a
    /// record made before definitions were recorded.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ran: Vec<String>,
}

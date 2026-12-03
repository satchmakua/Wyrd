//! Recording a run: a host that hands every call to the host it wraps and writes down
//! what passed between them.

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use wyrd_eval::{
    Citation, Declassification, Evidence, Host, HttpRequest, HttpResponse, ModelAnswer, ModelCall,
    Provenance, Run, RuntimeError,
};

use crate::chain::{blob_hash, Journal, Writer};
use crate::encode::{Answer, Call, Named, Payloads};
use crate::seal::{Keyring, Sealer};
use crate::{
    Clock, CredentialNote, Definition, End, EnvVar, Event, Header, Intent, PrincipalRecord,
    ProcessNote, Program, Record, Resumed,
};

/// What a ledger writes in place of a secret payload (M28): nothing of it, not even its
/// hash, since a hash of a short secret can be undone by trying every value (§13.4).
pub const SECRET: &str = "secret";

/// Where a recording's key comes from, and the key once it has one (M35).
#[derive(Debug, Default)]
struct Keys {
    /// Where the key is made and kept. A recording given none cannot write down a
    /// payload that carries a label, and stops its run at the first.
    ring: Option<Box<dyn Keyring>>,
    /// The key, from the first payload sealed: the record names it then, and not before.
    sealer: Option<Sealer>,
}

impl Keys {
    /// The key to seal under, named in the record before anything is sealed under it.
    /// The first call asks the keyring for it, which keeps it before giving it.
    fn sealer<W: Write>(&mut self, writer: &mut Writer<W>, kind: &str) -> Result<&Sealer, String> {
        if let Some(sealer) = self.sealer.take() {
            return Ok(self.sealer.insert(sealer));
        }
        let Some(ring) = &mut self.ring else {
            return Err(
                "a payload that carries a label has to be recorded sealed, and this \
                 recording was given nowhere to keep a key"
                    .to_string(),
            );
        };
        let sealer = ring.sealer().map_err(|why| {
            format!(
                "a payload that carries a label has to be recorded sealed, and no key could \
                 be kept: {why}"
            )
        })?;
        writer
            .key(&sealer.key().id())
            .map_err(|error| format!("its {kind} could not be written: {error}"))?;
        Ok(self.sealer.insert(sealer))
    }
}

/// What a recording's header says: the program and what it runs under. The caller
/// knows these; the recorder writes them down.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recording {
    /// The toolchain version.
    pub wyrd: String,
    /// When, in milliseconds since the Unix epoch.
    pub recorded_at_ms: i64,
    /// The path the program was run from, as given.
    pub program_path: String,
    /// The program's source text.
    pub source: String,
    /// Each definition and its content hash (§6.2), in source order.
    pub definitions: Vec<Definition>,
    /// The function the run starts at.
    pub entry: String,
    /// The grants, as the operator wrote them.
    pub grants: Vec<String>,
    /// Each environment variable the program may see, with the value the operator gave
    /// it, or `None` if it passes through from the real environment.
    pub env: Vec<(String, Option<String>)>,
    /// The seed the run's randomness is drawn from.
    pub seed: u64,
    /// The most steps the run may take.
    pub max_steps: u64,
    /// The clock the run sees.
    pub clock: Clock,
    /// The directory relative paths start from.
    pub cwd: String,
    /// Who the run acts as (§9.5).
    pub principal: wyrd_eval::Principal,
    /// The credentials the host attaches, by name only.
    pub credentials: Vec<CredentialNote>,
    /// For a process recorded through a session: which SDK, and its ceiling.
    pub process: Option<ProcessNote>,
    /// A durable run (M22): each act is written down as intended before it is made.
    pub durable: bool,
    /// The policies the run is held to (M29), as the header names them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub policies: Vec<wyrd_check::policy::Note>,
    /// The operator's labels and clearances (M31), as their flags wrote them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<String>,
    /// The clearances, as their flags wrote them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clearances: Vec<String>,
}

/// What a finished recording holds.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordSummary {
    /// How many records it holds.
    pub records: usize,
    /// How many of those are events.
    pub events: usize,
    /// The last record's link.
    pub head: String,
    /// How long the run took, from its header to its end, in microseconds.
    pub run_us: u64,
    /// How much of that the journal itself took — encoding and writing every record and
    /// blob, after each answer came back — in microseconds (M18: what a journal costs a
    /// run, measured on the run, not a benchmark).
    pub journal_us: u64,
}

/// What a recorder times its run by: a monotonic clock, read in microseconds from an
/// origin of its own. A recorder in this process reads [`Instant`]; one inside a
/// WebAssembly component, which has no clock of its own, reads the one its host lends
/// it (M23). The program never sees either: the times are the journal's.
pub trait Stopwatch: Send + std::fmt::Debug {
    /// Microseconds since this stopwatch's origin.
    fn now_us(&mut self) -> u64;
}

/// This process's monotonic clock, from when the stopwatch was made.
#[derive(Debug)]
pub struct Monotonic(Instant);

impl Monotonic {
    /// Starts a stopwatch at this moment.
    #[must_use]
    pub fn new() -> Self {
        Monotonic(Instant::now())
    }
}

impl Default for Monotonic {
    fn default() -> Self {
        Self::new()
    }
}

impl Stopwatch for Monotonic {
    fn now_us(&mut self) -> u64 {
        u64::try_from(self.0.elapsed().as_micros()).unwrap_or(u64::MAX)
    }
}

/// A host that records: every call goes to `inner`, and every call and answer is
/// written to the journal as it happens.
#[derive(Debug)]
pub struct Recorder<H: Host, W: Write> {
    inner: H,
    writer: Writer<W>,
    provenance: Provenance,
    /// What the run is timed by, and its reading when the run began.
    watch: Box<dyn Stopwatch>,
    started: u64,
    /// For a resumed run: how long before `started` the run began, so its events' times
    /// go on from the stopped run's.
    offset_us: u64,
    events: usize,
    /// The time spent writing the journal so far: its own cost, not the calls'.
    writing: Duration,
    /// Why the journal can no longer be written, once it cannot.
    failure: Option<String>,
    /// A durable run's: each act is written down as intended before it is made.
    durable: bool,
    /// A T0 ledger's (M28): every payload by hash, none written.
    ledger: bool,
    /// Whether an interaction was written down since the interpreter last said what it
    /// was doing. A ledger beneath a preview never sees what the preview answers itself,
    /// so what ran before it is carried to the next interaction that does reach it.
    noted: bool,
    /// Where the key comes from, and the key once a payload has been sealed (M35).
    keys: Keys,
}

/// Payloads written down as they are met: a journal stores each, a ledger keeps its
/// name alone, and a secret one not at all. One that carries a label is sealed (M35):
/// stored encrypted in a journal, and named by a keyed hash in both. What fails is
/// kept, to stop the run with: a payload that could not be sealed is never written.
struct Stored<'r, W: Write> {
    writer: &'r mut Writer<W>,
    keys: &'r mut Keys,
    ledger: bool,
    /// Whether the payloads put now carry a label: one side of an interaction at a time.
    seal: bool,
    error: Option<String>,
}

impl<W: Write> Stored<'_, W> {
    /// What this record is called in a message.
    fn kind(&self) -> &'static str {
        if self.ledger {
            "ledger"
        } else {
            "journal"
        }
    }

    /// The name of a payload that carries a label, sealed under the key.
    fn sealed(&mut self, text: &str, secret: bool) -> Result<String, String> {
        let kind = self.kind();
        let sealer = self.keys.sealer(self.writer, kind)?;
        if self.ledger {
            return Ok(sealer.name(text));
        }
        self.writer
            .sealed(text, secret, sealer)
            .map_err(|error| format!("its {kind} could not be written: {error}"))
    }

    /// The name of a payload that carries none, as records always kept one.
    fn plain(&mut self, text: &str, secret: bool) -> Result<String, String> {
        if self.ledger {
            return Ok(blob_hash(text));
        }
        self.writer
            .blob(text, secret)
            .map_err(|error| format!("its journal could not be written: {error}"))
    }
}

impl<W: Write> Payloads for Stored<'_, W> {
    fn put(&mut self, text: &str, secret: bool) -> String {
        // A ledger keeps nothing of a secret payload, sealed or not.
        if self.ledger && secret {
            return SECRET.to_string();
        }
        let named = if self.seal {
            self.sealed(text, secret)
        } else {
            self.plain(text, secret)
        };
        match named {
            Ok(name) => name,
            Err(failure) => {
                self.error.get_or_insert(failure);
                // The event this would have named is not written.
                String::new()
            }
        }
    }

    fn listed_by_name(&self) -> bool {
        self.ledger || self.seal
    }
}

impl<H: Host, W: Write> Recorder<H, W> {
    /// Begin a journal on `out`: its header, and the blobs the header refers to.
    ///
    /// # Errors
    ///
    /// Returns the error from writing them.
    pub fn start(inner: H, out: W, recording: Recording) -> io::Result<Self> {
        Self::begin(inner, out, recording, false, Box::new(Monotonic::new()))
    }

    /// Begin a T0 ledger on `out` (M28, §13.3): the same header and events a journal
    /// holds, each payload by its hash and none of them written, a secret one not even
    /// by its hash. It is enough for `wyrd why`, not for replay, and is never a durable
    /// run's. What it holds reaches `out` before and after whatever reaches past the
    /// run, an act or a model call, and at the end: an act is not made unless what led
    /// to it is written, and the program goes on only once the act is. A
    /// declassification is written out as it is made (M32). Observations wait between
    /// them, so a run that stops on its own loses at most the ones after its last act,
    /// which led to nothing in the world.
    ///
    /// # Errors
    ///
    /// Returns the error from writing the header.
    pub fn ledger(inner: H, out: W, mut recording: Recording) -> io::Result<Self> {
        recording.durable = false;
        Self::begin_as(
            inner,
            out,
            recording,
            false,
            true,
            Box::new(Monotonic::new()),
        )
    }

    /// Begin the ledger of a preview, beneath it: what the preview observed of the
    /// world. Its header says it is a preview's, since the acts the preview answered
    /// itself never reach it, and a reader is not to take their absence for a run that
    /// made none.
    ///
    /// # Errors
    ///
    /// Returns the error from writing its header.
    pub fn ledger_of_preview(inner: H, out: W, mut recording: Recording) -> io::Result<Self> {
        recording.durable = false;
        Self::begin_as(
            inner,
            out,
            recording,
            true,
            true,
            Box::new(Monotonic::new()),
        )
    }

    /// Begin a journal on `out`, timing the run by `watch` (M23).
    ///
    /// # Errors
    ///
    /// Returns the error from writing the header and the blobs it refers to.
    pub fn start_with(
        inner: H,
        out: W,
        recording: Recording,
        watch: Box<dyn Stopwatch>,
    ) -> io::Result<Self> {
        Self::begin(inner, out, recording, false, watch)
    }

    /// Begin a journal that says whether it is a preview's.
    pub(crate) fn begin(
        inner: H,
        out: W,
        recording: Recording,
        preview: bool,
        watch: Box<dyn Stopwatch>,
    ) -> io::Result<Self> {
        Self::begin_as(inner, out, recording, preview, false, watch)
    }

    /// Begin a journal, or a ledger: a ledger writes no blob, only hashes.
    fn begin_as(
        inner: H,
        out: W,
        recording: Recording,
        preview: bool,
        ledger: bool,
        mut watch: Box<dyn Stopwatch>,
    ) -> io::Result<Self> {
        let began = watch.now_us();
        let mut writer = Writer::new(out)?;
        let source = if ledger {
            blob_hash(&recording.source)
        } else {
            writer.blob(&recording.source, false)?
        };
        let mut env = Vec::with_capacity(recording.env.len());
        for (name, value) in recording.env {
            let value = match value {
                Some(_) if ledger => Some(SECRET.to_string()),
                Some(value) => Some(writer.blob(&value, true)?),
                None => None,
            };
            env.push(EnvVar { name, value });
        }
        writer.write(&Record::Run(Box::new(Header {
            wyrd: recording.wyrd,
            recorded_at_ms: recording.recorded_at_ms,
            program: Program {
                path: recording.program_path,
                source,
                definitions: recording.definitions,
            },
            entry: recording.entry,
            grants: recording.grants,
            env,
            seed: recording.seed,
            max_steps: recording.max_steps,
            clock: recording.clock,
            cwd: recording.cwd,
            principal: Some(PrincipalRecord::of(&recording.principal)),
            credentials: recording.credentials,
            redacted: None,
            process: recording.process,
            preview,
            durable: recording.durable,
            ledger,
            policies: recording.policies,
            labels: recording.labels,
            clearances: recording.clearances,
        })))?;
        // A ledger's header waits with what follows it, until something reaches past
        // the run or the run ends.
        if !ledger {
            writer.flush()?;
        }
        let started = watch.now_us();
        Ok(Recorder {
            inner,
            writer,
            provenance: Provenance::default(),
            watch,
            started,
            offset_us: 0,
            events: 0,
            writing: Duration::from_micros(started.saturating_sub(began)),
            failure: None,
            durable: recording.durable,
            ledger,
            noted: true,
            keys: Keys::default(),
        })
    }

    /// Give the recording where its key comes from (M35, ADR-0044). It asks the first
    /// time it meets a payload that carries a label, and not before, so a run that
    /// records nothing labeled makes no key and its record is what it always was. A
    /// recording given no keyring writes no labeled payload down: it stops its run at
    /// the first. A run going on with a journal that names a key seals under that one.
    #[must_use]
    pub fn with_keys(mut self, keyring: Box<dyn Keyring>) -> Self {
        self.keys.ring = Some(keyring);
        self
    }

    /// Go on with the journal of a durable run that stopped (M22): what comes next is
    /// written after its last record, and numbered on from its events. Nothing is
    /// written until there is something to write; where the run was resumed is written
    /// by `Recorder::resumed`.
    ///
    /// # Errors
    ///
    /// Returns an error if the journal's head is not a link, or if what the run goes on
    /// to record could not be sealed as the format requires (M35): the journal names a
    /// key it was not opened with, its key was destroyed, or it was recorded before
    /// payloads were sealed and keeps one that carries a label in the clear.
    pub fn resume(inner: H, out: W, journal: &Journal, at_ms: i64) -> io::Result<Self> {
        if journal.tombstone.is_some() {
            return Err(io::Error::other(
                "the journal's key was destroyed: what it sealed cannot be read, so the run \
                 cannot go on from it",
            ));
        }
        if journal.locked() {
            return Err(io::Error::other(
                "the journal is sealed under a key it was not opened with, so the run cannot \
                 go on from it",
            ));
        }
        if let (None, Some(event)) = (&journal.key, journal.in_the_clear()) {
            return Err(io::Error::other(format!(
                "the journal was recorded before payloads that carry a label were sealed: \
                 event {event} keeps one in the clear, and a journal seals all of them or \
                 none"
            )));
        }
        let mut watch: Box<dyn Stopwatch> = Box::new(Monotonic::new());
        let began = watch.now_us();
        let writer = Writer::continuing(out, journal)?;
        let since_ms = at_ms.saturating_sub(journal.header.recorded_at_ms);
        Ok(Recorder {
            inner,
            writer,
            provenance: Provenance::default(),
            started: watch.now_us(),
            offset_us: u64::try_from(since_ms).unwrap_or(0).saturating_mul(1000),
            events: journal.events.len(),
            writing: Duration::from_micros(watch.now_us().saturating_sub(began)),
            watch,
            failure: None,
            durable: true,
            ledger: false,
            noted: true,
            // The key the journal names, which it was opened with: what comes next is
            // sealed under the same one.
            keys: Keys {
                ring: None,
                sealer: journal.sealer().cloned(),
            },
        })
    }

    /// Write down where a resumed run went on from, when, and by which toolchain.
    pub(crate) fn resumed(&mut self, resumed: Resumed) {
        if self.failure.is_some() {
            return;
        }
        let began = self.watch.now_us();
        let written = self
            .writer
            .write(&Record::Resumed(resumed))
            .and_then(|()| self.writer.flush());
        let spent = self.since(began);
        self.writing += spent;
        if let Err(error) = written {
            self.failure = Some(format!("its {} could not be written: {error}", self.kind()));
        }
    }

    /// Give back the host this wraps, writing no end: the run is left to be resumed again.
    pub(crate) fn abandon(self) -> H {
        self.inner
    }

    /// How long it has been since `began`, a reading of the run's stopwatch.
    fn since(&mut self, began: u64) -> Duration {
        Duration::from_micros(self.watch.now_us().saturating_sub(began))
    }

    /// How long the run has taken, from its start, in microseconds.
    fn elapsed_us(&mut self) -> u64 {
        let now = self.watch.now_us().saturating_sub(self.started);
        self.offset_us.saturating_add(now)
    }

    /// In a durable run, before an act: write the act down as intended, and see it
    /// reach the disk, so a run that stops while it is in flight says so (M22). A run
    /// whose journal cannot take the intent does not make the act.
    fn intend(&mut self, call: &Call) -> Result<(), String> {
        self.reaching()?;
        self.keyed_for(call)?;
        if !self.durable {
            return Ok(());
        }
        let began = self.watch.now_us();
        // What the act will send is named as its event will name it: by a keyed hash
        // where it carries a label (M35). Nothing of it is written yet.
        let sealed = call.seals(&self.provenance).sent;
        let key = self.keys.sealer.as_ref().map(Sealer::key);
        let args = call.args(&mut Named(key.filter(|_| sealed)));
        let written = self
            .writer
            .write(&Record::Intent(Intent {
                index: self.events,
                op: call.op().to_string(),
                args,
            }))
            .and_then(|()| self.writer.flush());
        let spent = self.since(began);
        self.writing += spent;
        written.map_err(|error| {
            let failure = format!("its journal could not be written: {error}");
            self.failure = Some(failure.clone());
            failure
        })
    }

    /// Before a call that sends what carries a label past the run: its key is kept, and
    /// named in the record, before anything is sent (M35). A run whose record cannot
    /// seal what it sends does not send it.
    fn keyed_for(&mut self, call: &Call) -> Result<(), String> {
        if let Some(failure) = &self.failure {
            return Err(failure.clone());
        }
        if !call.seals(&self.provenance).sent {
            return Ok(());
        }
        let began = self.watch.now_us();
        let kind = self.kind();
        let keyed = self.keys.sealer(&mut self.writer, kind).map(|_| ());
        let spent = self.since(began);
        self.writing += spent;
        keyed.inspect_err(|failure| self.failure = Some(failure.clone()))
    }

    /// Before an act or a model call: a ledger holds the observations before it in
    /// memory, and writes them out now, so nothing reaches past the run that its ledger
    /// could not take what led to (M28).
    fn reaching(&mut self) -> Result<(), String> {
        if let Some(failure) = &self.failure {
            return Err(failure.clone());
        }
        if !self.ledger {
            return Ok(());
        }
        let began = self.watch.now_us();
        let flushed = self.writer.flush();
        let spent = self.since(began);
        self.writing += spent;
        flushed.map_err(|error| {
            let failure = format!("its ledger could not be written: {error}");
            self.failure = Some(failure.clone());
            failure
        })
    }

    /// Write one interaction down.
    fn note(&mut self, call: &Call, answer: &Answer) {
        self.note_as(call, answer, false);
    }

    /// Write one interaction down, saying whether it was made or only previewed.
    pub(crate) fn note_as(&mut self, call: &Call, answer: &Answer, previewed: bool) {
        if self.failure.is_some() {
            return;
        }
        let began = self.watch.now_us();
        let at_us = self.elapsed_us();
        // What the interaction sent and what it was answered are sealed apart: each
        // where it carries a label (M35). A ledger keeps a listing's names by their
        // hash, as it keeps every answer.
        let seals = call.seals(&self.provenance);
        let mut stored = Stored {
            writer: &mut self.writer,
            keys: &mut self.keys,
            ledger: self.ledger,
            seal: seals.sent,
            error: None,
        };
        let args = call.args(&mut stored);
        stored.seal = seals.answered;
        let result = answer.to_json(&mut stored);
        let error = stored.error;
        // The interaction reaches the operating system before the program is handed
        // its answer, so the record never trails what the program acted on. A ledger
        // holds an observation until something reaches past the run, or a label comes
        // off: a declassification is written out before the program has what it
        // released, whatever that is then sent with (M32).
        let passes = crate::encode::act(call.op(), &args)
            || call.op() == "model"
            || call.op() == "declassify";
        let waits = self.ledger && !passes;
        let written = match error {
            Some(failure) => Err(failure),
            None => self
                .writer
                .write(&Record::Event(Event {
                    index: self.events,
                    at_us,
                    op: call.op().to_string(),
                    provenance: self.provenance.clone(),
                    args,
                    result,
                    previewed,
                }))
                .and_then(|()| if waits { Ok(()) } else { self.writer.flush() })
                .map_err(|error| format!("its {} could not be written: {error}", self.kind())),
        };
        match written {
            Ok(()) => {
                self.events += 1;
                self.noted = true;
            }
            Err(failure) => self.failure = Some(failure),
        }
        let spent = self.since(began);
        self.writing += spent;
    }

    /// What this record is called in a message: a ledger, or a journal.
    fn kind(&self) -> &'static str {
        if self.ledger {
            "ledger"
        } else {
            "journal"
        }
    }

    /// Write how the run finished, and give back the host it wrapped.
    ///
    /// # Errors
    ///
    /// Returns the error from writing the end, or the one that stopped the recording
    /// earlier.
    pub fn finish(mut self, outcome: &Result<Run, RuntimeError>) -> io::Result<(H, RecordSummary)> {
        if let Some(failure) = self.failure.take() {
            return Err(io::Error::other(failure));
        }
        let began = self.watch.now_us();
        // Once the record names a key, what the run printed and what it gave back are
        // sealed too (M35): a run that handled what carries a label may print it, or
        // return it. A record that names none keeps both as it always did.
        let keyed = self.writer.keyed();
        let mut stored = Stored {
            writer: &mut self.writer,
            keys: &mut self.keys,
            ledger: self.ledger,
            seal: keyed,
            error: None,
        };
        let (status, value, error, output, performances) = match outcome {
            Ok(run) => {
                let value = serde_json::to_value(&run.value).map_err(io::Error::other)?;
                // What the run gave back is a payload too: a ledger keeps its hash, and
                // a journal that seals keeps it sealed, by reference.
                let value = if stored.ledger || keyed {
                    serde_json::Value::String(stored.put(&value.to_string(), false))
                } else {
                    value
                };
                ("ok", Some(value), None, &run.output, Some(run.performances))
            }
            Err(failure) => (
                "error",
                None,
                Some(failure.error.to_string()),
                &failure.output,
                None,
            ),
        };
        let lines = serde_json::to_string(output).map_err(io::Error::other)?;
        let output = stored.put(&lines, false);
        if let Some(failure) = stored.error {
            return Err(io::Error::other(failure));
        }
        let duration_us = self.elapsed_us();
        self.writer.write(&Record::End(End {
            events: self.events,
            status: status.to_string(),
            value,
            error,
            output,
            performances,
            duration_us,
            // What the interpreter said ran after its last operation, if it said.
            ran: if self.provenance.operation == "end" {
                self.provenance.ran.clone()
            } else {
                Vec::new()
            },
        }))?;
        self.writer.flush()?;
        let spent = self.since(began);
        self.writing += spent;
        let summary = RecordSummary {
            records: self.writer.records(),
            events: self.events,
            head: self.writer.head(),
            run_us: duration_us,
            journal_us: u64::try_from(self.writing.as_micros()).unwrap_or(u64::MAX),
        };
        Ok((self.inner, summary))
    }
}

impl<H: Host, W: Write> Host for Recorder<H, W> {
    fn fs_locate(&mut self, path: &str) -> PathBuf {
        // Not an interaction: where a path points as written is re-derived on replay
        // from the recorded directory.
        self.inner.fs_locate(path)
    }

    fn fs_resolve(&mut self, path: &str) -> Result<PathBuf, String> {
        let answer = self.inner.fs_resolve(path);
        self.note(&Call::Resolve(path), &Answer::Path(&answer));
        answer
    }

    fn fs_read(&mut self, real: &Path) -> Result<String, String> {
        let answer = self.inner.fs_read(real);
        self.note(&Call::Read(real), &Answer::Text(&answer));
        answer
    }

    fn fs_write(&mut self, real: &Path, text: &str) -> Result<(), String> {
        let call = Call::Write(real, text);
        self.intend(&call)?;
        let answer = self.inner.fs_write(real, text);
        self.note(&call, &Answer::Done(&answer));
        answer
    }

    fn fs_list(&mut self, real: &Path) -> Result<Vec<String>, String> {
        let answer = self.inner.fs_list(real);
        self.note(&Call::List(real), &Answer::Names(&answer));
        answer
    }

    fn fs_exists(&mut self, real: &Path) -> bool {
        let answer = self.inner.fs_exists(real);
        self.note(&Call::Exists(real), &Answer::Bool(answer));
        answer
    }

    fn http(&mut self, request: &HttpRequest) -> Result<HttpResponse, String> {
        let call = Call::Http(request);
        // A GET observes; every other kind of request acts, and is intended first.
        // Either way, what it sends that carries a label has its key kept first.
        if request.method == "GET" {
            self.keyed_for(&call)?;
        } else {
            self.intend(&call)?;
        }
        let answer = self.inner.http(request);
        self.note(&call, &Answer::Response(&answer));
        answer
    }

    fn model(&mut self, call: &ModelCall) -> Result<ModelAnswer, String> {
        self.reaching()?;
        self.keyed_for(&Call::Model(call))?;
        let answer = self.inner.model(call);
        // What it cost, at the price the operator gave for the model, if they gave one.
        let cost = match (&answer, call.price) {
            (Ok(answer), Some(price)) => Some(price.of(answer.input_tokens, answer.output_tokens)),
            _ => None,
        };
        self.note(&Call::Model(call), &Answer::Model(&answer, cost));
        answer
    }

    fn env(&mut self, name: &str) -> Option<String> {
        let answer = self.inner.env(name);
        self.note(&Call::Env(name), &Answer::Env(&answer));
        answer
    }

    fn now_ms(&mut self) -> i64 {
        let answer = self.inner.now_ms();
        self.note(&Call::Clock, &Answer::Clock(answer));
        answer
    }

    fn sleep_ms(&mut self, ms: u64) {
        self.inner.sleep_ms(ms);
        self.note(&Call::Sleep(ms), &Answer::Slept);
    }

    fn tool(
        &mut self,
        name: &str,
        args: &str,
        run: &mut dyn FnMut() -> Result<String, String>,
    ) -> Result<String, String> {
        let answer = self.inner.tool(name, args, run);
        self.note(&Call::Tool { name, args }, &Answer::Tool(&answer));
        answer
    }

    /// A citation is written down by what was cited and what it held, by hash: a journal
    /// and a ledger hold the same, and neither holds the file's bytes.
    fn cite(&mut self, citation: &Citation) -> Result<Evidence, String> {
        let answer = self.inner.cite(citation);
        self.note(&Call::Cite(citation), &Answer::Evidence(&answer));
        answer
    }

    /// A declassification is written down as the run makes it (M32): which labels came
    /// off, which the result carries, the reason, and what was declassified. It changes
    /// nothing in the world, so a durable run intends nothing first. A journal and a
    /// ledger alike write it out at once, with everything that led to it, before the
    /// program has what it released.
    fn declassify(&mut self, act: &Declassification) {
        self.note(&Call::Declassify(act), &Answer::Declassified);
        self.inner.declassify(act);
    }

    fn provenance(&mut self, provenance: &Provenance) {
        if self.ledger && !self.noted {
            // The last operation never reached this ledger: a preview above it answered
            // it. What ran before it ran before this one too, so it is carried on, and
            // `wyrd why` still has everything that ran (M28).
            let ran: std::collections::BTreeSet<&String> =
                self.provenance.ran.iter().chain(&provenance.ran).collect();
            let mut carried = provenance.clone();
            carried.ran = ran.into_iter().cloned().collect();
            self.provenance = carried;
        } else {
            self.provenance = provenance.clone();
        }
        self.noted = false;
        self.inner.provenance(provenance);
    }

    fn halted(&mut self) -> Option<String> {
        // A run the operator asked to have recorded does not go on unrecorded, and a run
        // does not go on past what its ledger could not write down.
        self.failure.clone().or_else(|| self.inner.halted())
    }
}

//! Recording a run: a host that hands every call to the host it wraps and writes down
//! what passed between them.

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use wyrd_eval::{
    Host, HttpRequest, HttpResponse, ModelAnswer, ModelCall, Provenance, Run, RuntimeError,
};

use crate::chain::{blob_hash, Writer};
use crate::encode::{Answer, Call, Payloads};
use crate::{
    Clock, CredentialNote, Definition, End, EnvVar, Event, Header, PrincipalRecord, ProcessNote,
    Program, Record,
};

/// What a recording's header says: the program and what it runs under. The caller
/// knows these; the recorder writes them down.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recording {
    /// The toolchain version.
    pub wyrd: String,
    /// When, in milliseconds since the Unix epoch.
    pub recorded_at_ms: i64,
    /// The path the program was run from, as given.
    pub program_path: String,
    pub source: String,
    pub definitions: Vec<Definition>,
    pub entry: String,
    pub grants: Vec<String>,
    /// Each environment variable the program may see, with the value the operator gave
    /// it, or `None` if it passes through from the real environment.
    pub env: Vec<(String, Option<String>)>,
    pub seed: u64,
    pub max_steps: u64,
    pub clock: Clock,
    /// The directory relative paths start from.
    pub cwd: String,
    /// Who the run acts as (§9.5).
    pub principal: wyrd_eval::Principal,
    /// The credentials the host attaches, by name only.
    pub credentials: Vec<CredentialNote>,
    /// For a process recorded through a session: which SDK, and its ceiling.
    pub process: Option<ProcessNote>,
}

/// What a finished recording holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordSummary {
    pub records: usize,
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

/// A host that records: every call goes to `inner`, and every call and answer is
/// written to the journal as it happens.
#[derive(Debug)]
pub struct Recorder<H: Host, W: Write> {
    inner: H,
    writer: Writer<W>,
    provenance: Provenance,
    started: Instant,
    events: usize,
    /// The time spent writing the journal so far: its own cost, not the calls'.
    writing: Duration,
    /// Why the journal can no longer be written, once it cannot.
    failure: Option<String>,
}

/// Payloads written to the journal as they are met. A write that fails is kept, to
/// stop the run with.
struct Stored<'w, W: Write> {
    writer: &'w mut Writer<W>,
    error: Option<io::Error>,
}

impl<W: Write> Payloads for Stored<'_, W> {
    fn put(&mut self, text: &str, secret: bool) -> String {
        match self.writer.blob(text, secret) {
            Ok(hash) => hash,
            Err(error) => {
                self.error.get_or_insert(error);
                blob_hash(text)
            }
        }
    }
}

impl<H: Host, W: Write> Recorder<H, W> {
    /// Begin a journal on `out`: its header, and the blobs the header refers to.
    ///
    /// # Errors
    ///
    /// Returns the error from writing them.
    pub fn start(inner: H, out: W, recording: Recording) -> io::Result<Self> {
        Self::begin(inner, out, recording, false)
    }

    /// Begin a journal that says whether it is a preview's.
    pub(crate) fn begin(inner: H, out: W, recording: Recording, preview: bool) -> io::Result<Self> {
        let began = Instant::now();
        let mut writer = Writer::new(out)?;
        let source = writer.blob(&recording.source, false)?;
        let mut env = Vec::with_capacity(recording.env.len());
        for (name, value) in recording.env {
            let value = match value {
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
        })))?;
        writer.flush()?;
        Ok(Recorder {
            inner,
            writer,
            provenance: Provenance::default(),
            started: Instant::now(),
            events: 0,
            writing: began.elapsed(),
            failure: None,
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
        let began = Instant::now();
        let at_us = u64::try_from(self.started.elapsed().as_micros()).unwrap_or(u64::MAX);
        let mut stored = Stored {
            writer: &mut self.writer,
            error: None,
        };
        let args = call.args(&mut stored);
        let result = answer.to_json(&mut stored);
        // The interaction reaches the operating system before the program is handed
        // its answer, so the record never trails what the program acted on.
        let written = match stored.error {
            Some(error) => Err(error),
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
                .and_then(|()| self.writer.flush()),
        };
        match written {
            Ok(()) => self.events += 1,
            Err(error) => {
                self.failure = Some(format!("its journal could not be written: {error}"));
            }
        }
        self.writing += began.elapsed();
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
        let (status, value, error, output, performances) = match outcome {
            Ok(run) => (
                "ok",
                Some(serde_json::to_value(&run.value).map_err(io::Error::other)?),
                None,
                &run.output,
                Some(run.performances),
            ),
            Err(failure) => (
                "error",
                None,
                Some(failure.error.to_string()),
                &failure.output,
                None,
            ),
        };
        let began = Instant::now();
        let lines = serde_json::to_string(output).map_err(io::Error::other)?;
        let output = self.writer.blob(&lines, false)?;
        let duration_us = u64::try_from(self.started.elapsed().as_micros()).unwrap_or(u64::MAX);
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
        self.writing += began.elapsed();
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
        let answer = self.inner.fs_write(real, text);
        self.note(&Call::Write(real, text), &Answer::Done(&answer));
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
        let answer = self.inner.http(request);
        self.note(&Call::Http(request), &Answer::Response(&answer));
        answer
    }

    fn model(&mut self, call: &ModelCall) -> Result<ModelAnswer, String> {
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

    fn provenance(&mut self, provenance: &Provenance) {
        self.provenance = provenance.clone();
        self.inner.provenance(provenance);
    }

    fn halted(&mut self) -> Option<String> {
        // A run the operator asked to have recorded does not go on unrecorded.
        self.failure.clone().or_else(|| self.inner.halted())
    }
}

//! Previewing a run: its observations made for real, its acts written down and not
//! performed.
//!
//! An *observation* reads the world: where a path leads, a file, a directory, a GET,
//! a model's answer, an environment variable, the clock. An *act* changes it: a file
//! written, a request that is not a GET. A preview makes every observation, as a
//! recording does, and performs no act: it records the act the program asked for and
//! answers as though it had succeeded, so the program goes on to whatever it would do
//! next. The journal that results says so in its header, and is what
//! [`crate::Execute`] holds a later run to.
//!
//! What a preview cannot know is what an act will really answer. Each act is assumed
//! to succeed — a write as done, a request as `200` with no body — and a program that
//! goes on to read an act's answer is previewed as though that were the answer. A file
//! the preview "wrote" reads back as what was written, and exists, for the rest of the
//! preview, so a program that reads its own output sees what it would see.

use std::collections::BTreeMap;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use wyrd_eval::{
    Citation, Declassification, Evidence, Host, HttpRequest, HttpResponse, ModelAnswer, ModelCall,
    Provenance, Run, RuntimeError,
};

use crate::encode::{Answer, Call};
use crate::record::{RecordSummary, Recorder, Recording};

/// The status a previewed request is assumed to answer with.
pub const ASSUMED_STATUS: u16 = 200;

/// A host that previews: observations go to `inner` and are recorded; acts are
/// recorded and not performed.
#[derive(Debug)]
pub struct Preview<H: Host, W: Write> {
    recorder: Recorder<H, W>,
    /// What the preview "wrote", by real location: read back for the rest of it.
    written: BTreeMap<PathBuf, String>,
    acts: usize,
}

impl<H: Host, W: Write> Preview<H, W> {
    /// Begin a preview's journal on `out`.
    ///
    /// # Errors
    ///
    /// Returns the error from writing its header.
    pub fn start(inner: H, out: W, recording: Recording) -> io::Result<Self> {
        Ok(Preview {
            recorder: Recorder::begin(
                inner,
                out,
                recording,
                true,
                Box::new(crate::record::Monotonic::new()),
            )?,
            written: BTreeMap::new(),
            acts: 0,
        })
    }

    /// Give the preview where its key comes from (M35): what it records that carries a
    /// label is sealed, as a recording's is, and the run that executes it needs the key.
    #[must_use]
    pub fn with_keys(mut self, keyring: Box<dyn crate::Keyring>) -> Self {
        self.recorder = self.recorder.with_keys(keyring);
        self
    }

    /// How many acts the program has asked for so far, none of them performed.
    #[must_use]
    pub fn acts(&self) -> usize {
        self.acts
    }

    /// Write how the previewed run finished, and give back the host it wrapped.
    ///
    /// # Errors
    ///
    /// Returns the error from writing the end, or the one that stopped the preview
    /// earlier.
    pub fn finish(self, outcome: &Result<Run, RuntimeError>) -> io::Result<(H, RecordSummary)> {
        self.recorder.finish(outcome)
    }
}

impl<H: Host, W: Write> Host for Preview<H, W> {
    fn fs_locate(&mut self, path: &str) -> PathBuf {
        self.recorder.fs_locate(path)
    }

    fn fs_resolve(&mut self, path: &str) -> Result<PathBuf, String> {
        self.recorder.fs_resolve(path)
    }

    fn fs_read(&mut self, real: &Path) -> Result<String, String> {
        // A file this preview "wrote" reads back as what was written.
        if let Some(text) = self.written.get(real) {
            let answer = Ok(text.clone());
            self.recorder
                .note_as(&Call::Read(real), &Answer::Text(&answer), true);
            return answer;
        }
        self.recorder.fs_read(real)
    }

    fn fs_write(&mut self, real: &Path, text: &str) -> Result<(), String> {
        // An act: recorded as asked for, answered as done, and not performed.
        self.acts += 1;
        self.written.insert(real.to_path_buf(), text.to_string());
        let answer = Ok(());
        self.recorder
            .note_as(&Call::Write(real, text), &Answer::Done(&answer), true);
        answer
    }

    fn fs_list(&mut self, real: &Path) -> Result<Vec<String>, String> {
        self.recorder.fs_list(real)
    }

    fn fs_exists(&mut self, real: &Path) -> bool {
        if self.written.contains_key(real) {
            self.recorder
                .note_as(&Call::Exists(real), &Answer::Bool(true), true);
            return true;
        }
        self.recorder.fs_exists(real)
    }

    fn http(&mut self, request: &HttpRequest) -> Result<HttpResponse, String> {
        // A GET is taken to observe. Anything else is an act: recorded as asked for,
        // answered as though it had succeeded, and not sent.
        if request.method == "GET" {
            return self.recorder.http(request);
        }
        self.acts += 1;
        let answer = Ok(HttpResponse {
            status: ASSUMED_STATUS,
            headers: Vec::new(),
            body: String::new(),
        });
        self.recorder
            .note_as(&Call::Http(request), &Answer::Response(&answer), true);
        answer
    }

    fn model(&mut self, call: &ModelCall) -> Result<ModelAnswer, String> {
        // A model call is an observation: it is made, and what it answers is recorded,
        // so the run that is executed has the answer the preview had.
        self.recorder.model(call)
    }

    fn env(&mut self, name: &str) -> Option<String> {
        self.recorder.env(name)
    }

    fn now_ms(&mut self) -> i64 {
        self.recorder.now_ms()
    }

    fn sleep_ms(&mut self, ms: u64) {
        // Nothing is waited for: there is nothing a preview does that a wait paces.
        self.recorder
            .note_as(&Call::Sleep(ms), &Answer::Slept, true);
    }

    fn tool(
        &mut self,
        name: &str,
        args: &str,
        run: &mut dyn FnMut() -> Result<String, String>,
    ) -> Result<String, String> {
        self.recorder.tool(name, args, run)
    }

    fn cite(&mut self, citation: &Citation) -> Result<Evidence, String> {
        // A citation observes, and is made. A file this preview "wrote" was never
        // written, so there is no file to cite: its text is not what is on disk.
        if self.written.contains_key(&citation.real) {
            let answer = Err("the preview wrote this file, and wrote nothing to disk: \
                              there is no file to cite"
                .to_string());
            self.recorder
                .note_as(&Call::Cite(citation), &Answer::Evidence(&answer), true);
            return answer;
        }
        self.recorder.cite(citation)
    }

    fn declassify(&mut self, act: &Declassification) {
        // The previewed run made it: nothing in the world waits on it, and the acts
        // previewed after it are of what it released.
        self.recorder.declassify(act);
    }

    fn provenance(&mut self, provenance: &Provenance) {
        self.recorder.provenance(provenance);
    }

    fn halted(&mut self) -> Option<String> {
        self.recorder.halted()
    }
}

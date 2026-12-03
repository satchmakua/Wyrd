//! Executing a preview: a run held to what its preview recorded.
//!
//! The program runs again. Every observation is answered from the preview's record,
//! so the run sees exactly what the preview saw, however the world has changed since.
//! Every act is compared with the next act the preview recorded — the same operation,
//! on the same path or URL, with payloads of the same hashes, under the same authority
//! — and performed only if it is that act. At the first interaction that differs the
//! run stops, before the act: nothing happens that was not previewed.
//!
//! What an act really answers is handed to the program, and may not be what the
//! preview assumed. A program that takes another path because of it parts from the
//! record at its next interaction, and stops there. So what is performed is always a
//! prefix of the acts that were previewed, in their order.

use std::path::{Path, PathBuf};

use wyrd_eval::{
    Citation, Declassification, Evidence, Host, HttpRequest, HttpResponse, ModelAnswer, ModelCall,
    Provenance, Run, RuntimeError,
};

use crate::chain::Journal;
use crate::encode::{is_act, Call};
use crate::replay::{Divergence, Replay, DIVERGED};

/// How an execution went.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Executed {
    /// The acts performed.
    pub performed: usize,
    /// The acts the preview recorded.
    pub previewed: usize,
    /// Where the run parted from the preview, if it did: the first interaction that
    /// was not the one recorded, or the recorded one this run never reached.
    pub stopped: Option<Divergence>,
}

impl Executed {
    /// Whether every previewed act was performed and nothing else was asked for.
    #[must_use]
    pub fn complete(&self) -> bool {
        self.stopped.is_none() && self.performed == self.previewed
    }
}

/// A host that executes a preview: observations from the record, acts through `inner`
/// when they are the acts recorded.
#[derive(Debug)]
pub struct Execute<'j, H: Host> {
    replay: Replay<'j>,
    journal: &'j Journal,
    inner: H,
    performed: usize,
}

impl<'j, H: Host> Execute<'j, H> {
    /// Execute `preview` through `inner`.
    ///
    /// # Errors
    ///
    /// Returns why the journal is not something to execute: it is the record of a run
    /// that happened, whose acts were already made; or the previewed run did not
    /// finish, so what it would go on to do was never seen.
    pub fn new(preview: &'j Journal, inner: H) -> Result<Self, String> {
        if preview.header.ledger {
            return Err(
                "it is a ledger: it holds the hash of what was observed, not what was, so \
                 there is nothing to answer an execution from; execute the preview's journal"
                    .to_string(),
            );
        }
        if !preview.header.preview {
            return Err(
                "it is the record of a run that happened, not a preview: its acts were made \
                 then, and executing it would make them again"
                    .to_string(),
            );
        }
        // An execution answers from what the preview saw and makes the acts it
        // recorded, so it has to read them: a preview that sealed any of it is executed
        // with its key, or not at all (M35).
        if let (true, Some(key)) = (preview.locked(), &preview.key) {
            let why = if preview.tombstone.is_some() {
                "and the key was destroyed"
            } else {
                "which was not given"
            };
            return Err(format!(
                "it is sealed under the key `{key}`, {why}: what it previewed cannot be read"
            ));
        }
        match &preview.end {
            Some(end) if end.status == "ok" => {}
            Some(end) => {
                return Err(format!(
                    "the previewed run did not finish ({}), so what it would go on to do was \
                     never previewed",
                    end.error.as_deref().unwrap_or("it stopped")
                ))
            }
            None => {
                return Err(
                    "the preview stops before the run finished, so what it would go on to do \
                     was never previewed"
                        .to_string(),
                )
            }
        }
        Ok(Execute {
            replay: Replay::new(preview),
            journal: preview,
            inner,
            performed: 0,
        })
    }

    /// After the run: what was performed, and where the run parted from the preview if
    /// it did. A run that ends differently from its preview — another value, another
    /// line printed — has not parted from it: an act's real answer may be why.
    #[must_use]
    pub fn finish(self, _outcome: &Result<Run, RuntimeError>) -> (H, Executed) {
        let previewed = self.journal.events.iter().filter(|e| is_act(e)).count();
        let stopped = self.replay.parted();
        (
            self.inner,
            Executed {
                performed: self.performed,
                previewed,
                stopped,
            },
        )
    }
}

impl<H: Host> Host for Execute<'_, H> {
    fn fs_locate(&mut self, path: &str) -> PathBuf {
        self.replay.fs_locate(path)
    }

    fn fs_resolve(&mut self, path: &str) -> Result<PathBuf, String> {
        self.replay.fs_resolve(path)
    }

    fn fs_read(&mut self, real: &Path) -> Result<String, String> {
        self.replay.fs_read(real)
    }

    fn fs_write(&mut self, real: &Path, text: &str) -> Result<(), String> {
        // The act the preview recorded next, or nothing is written.
        if self.replay.expect(&Call::Write(real, text)).is_none() {
            return Err(DIVERGED.to_string());
        }
        self.performed += 1;
        self.inner.fs_write(real, text)
    }

    fn fs_list(&mut self, real: &Path) -> Result<Vec<String>, String> {
        self.replay.fs_list(real)
    }

    fn fs_exists(&mut self, real: &Path) -> bool {
        self.replay.fs_exists(real)
    }

    fn http(&mut self, request: &HttpRequest) -> Result<HttpResponse, String> {
        // A GET was an observation: what it saw is what this run sees.
        if request.method == "GET" {
            return self.replay.http(request);
        }
        // The act the preview recorded next, or nothing is sent.
        if self.replay.expect(&Call::Http(request)).is_none() {
            return Err(DIVERGED.to_string());
        }
        self.performed += 1;
        self.inner.http(request)
    }

    fn model(&mut self, call: &ModelCall) -> Result<ModelAnswer, String> {
        // The model answered when the run was previewed: this run has that answer.
        self.replay.model(call)
    }

    fn env(&mut self, name: &str) -> Option<String> {
        self.replay.env(name)
    }

    fn now_ms(&mut self) -> i64 {
        self.replay.now_ms()
    }

    fn sleep_ms(&mut self, ms: u64) {
        // A wait the preview recorded is waited for now, when there are acts to pace.
        if self.replay.expect(&Call::Sleep(ms)).is_some() {
            self.inner.sleep_ms(ms);
        }
    }

    fn tool(
        &mut self,
        name: &str,
        args: &str,
        run: &mut dyn FnMut() -> Result<String, String>,
    ) -> Result<String, String> {
        self.replay.tool(name, args, run)
    }

    fn cite(&mut self, citation: &Citation) -> Result<Evidence, String> {
        // An observation: what the preview cited is what this run cited.
        self.replay.cite(citation)
    }

    fn declassify(&mut self, act: &Declassification) {
        // The declassification the preview recorded next, or the run stops. This run
        // makes it too, so a record of the execution holds it beside the acts it led to.
        if self.replay.expect(&Call::Declassify(act)).is_some() {
            self.inner.declassify(act);
        }
    }

    fn provenance(&mut self, provenance: &Provenance) {
        self.replay.provenance(provenance);
        self.inner.provenance(provenance);
    }

    fn halted(&mut self) -> Option<String> {
        self.replay
            .halted()
            .map(|_| {
                let at = self.replay.parted().map_or_else(String::new, |d| d.at);
                format!(
                    "this run parted from its preview at {at}, and was stopped before doing \
                     anything the preview did not record"
                )
            })
            .or_else(|| self.inner.halted())
    }
}

//! Resuming a durable run (M22, §13.5): a host that answers every interaction the
//! stopped run's journal holds, as a replay does, and then goes on live, recording each
//! new interaction after the old ones, in the same journal, its acts intended first.
//!
//! The program runs again from its start, on the code its journal pins. Its pure work
//! is done again. Every effect the journal holds is answered from it, so nothing that
//! reached the world reaches it twice. At the first interaction past the record, the run
//! is live. If the stopped run had an act in flight — intended, and never recorded as
//! made — that first live interaction has to be the act. Anything else is the program
//! parting from its record, and the run stops there with the journal as it was, to be
//! resumed again.

use std::io::{self, Write};
use std::path::{Path, PathBuf};

use wyrd_eval::{
    Citation, Declassification, Evidence, Host, HttpRequest, HttpResponse, ModelAnswer, ModelCall,
    Provenance, Run, RuntimeError,
};

use crate::chain::Journal;
use crate::encode::Call;
use crate::record::{RecordSummary, Recorder};
use crate::replay::{Divergence, Replay, DIVERGED};
use crate::{Intent, Resumed};

/// How a resumption went.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resumption {
    /// The interactions answered from the journal.
    pub answered: usize,
    /// Where the resumed run parted from its journal, if it did. It stopped there, and
    /// the journal was left as it was.
    pub parted: Option<Divergence>,
    /// The journal as the finished run left it, if it finished.
    pub recorded: Option<RecordSummary>,
}

/// A host that resumes a durable run: the journal's interactions answered from it, then
/// `inner`, recorded.
#[derive(Debug)]
pub struct Resume<'j, H: Host, W: Write> {
    replay: Replay<'j>,
    recorder: Recorder<H, W>,
    /// How many interactions the journal holds.
    recorded: usize,
    /// The act that was in flight when the run stopped, until the run reaches it.
    in_doubt: Option<&'j Intent>,
    /// Where the resumption is written down, once the run goes past the record.
    resumed: Option<Resumed>,
    parted: Option<Divergence>,
}

impl<'j, H: Host, W: Write> Resume<'j, H, W> {
    /// Resume the run `journal` holds, recording through `recorder` — made by
    /// [`Recorder::resume`] on the same journal — and writing `resumed` down where the
    /// run goes past what was recorded.
    #[must_use]
    pub fn new(journal: &'j Journal, recorder: Recorder<H, W>, resumed: Resumed) -> Self {
        Resume {
            replay: Replay::new(journal),
            recorder,
            recorded: journal.events.len(),
            in_doubt: journal.in_doubt.as_ref(),
            resumed: Some(resumed),
            parted: None,
        }
    }

    /// Whether the run has gone past what its journal holds.
    fn live(&self) -> bool {
        self.replay.answered() >= self.recorded
    }

    /// Before a live interaction: the first has to be the act that was in doubt, if
    /// one was; and the first is where the resumption is written down.
    fn going(&mut self, call: &Call) -> bool {
        if let Some(intent) = self.in_doubt.take() {
            // The act is named as the intent named it: by a keyed hash where what it
            // sends carries a label, under the key the journal was opened with (M35).
            let mut named = self.replay.named(call);
            if intent.op != call.op() || intent.args != call.args(&mut named) {
                self.parted = Some(Divergence {
                    at: format!("event {}", intent.index),
                    recorded: format!("`{}`, which was in flight when the run stopped", intent.op),
                    replayed: call.describe(&mut named),
                });
                return false;
            }
        }
        if let Some(resumed) = self.resumed.take() {
            self.recorder.resumed(resumed);
        }
        true
    }

    /// After the run: how the resumption went. A run that parted from its journal
    /// leaves it as it was; one that finished has its end written.
    ///
    /// # Errors
    ///
    /// Returns the error from writing the journal's end.
    pub fn finish(mut self, outcome: &Result<Run, RuntimeError>) -> io::Result<(H, Resumption)> {
        let answered = self.replay.answered();
        let parted = match self.parted.take() {
            Some(parted) => Some(parted),
            None if self.replay.halted().is_some() || !self.live() => self.replay.parted(),
            None => None,
        };
        if parted.is_some() {
            let resumption = Resumption {
                answered,
                parted,
                recorded: None,
            };
            return Ok((self.recorder.abandon(), resumption));
        }
        // A run that finished without another interaction was resumed all the same.
        if let Some(resumed) = self.resumed.take() {
            self.recorder.resumed(resumed);
        }
        let (inner, summary) = self.recorder.finish(outcome)?;
        let resumption = Resumption {
            answered,
            parted: None,
            recorded: Some(summary),
        };
        Ok((inner, resumption))
    }
}

impl<H: Host, W: Write> Host for Resume<'_, H, W> {
    fn fs_locate(&mut self, path: &str) -> PathBuf {
        // Paths are located against the run's own directory, before and after the
        // record runs out.
        self.replay.fs_locate(path)
    }

    fn fs_resolve(&mut self, path: &str) -> Result<PathBuf, String> {
        if !self.live() {
            return self.replay.fs_resolve(path);
        }
        if !self.going(&Call::Resolve(path)) {
            return Err(DIVERGED.to_string());
        }
        self.recorder.fs_resolve(path)
    }

    fn fs_read(&mut self, real: &Path) -> Result<String, String> {
        if !self.live() {
            return self.replay.fs_read(real);
        }
        if !self.going(&Call::Read(real)) {
            return Err(DIVERGED.to_string());
        }
        self.recorder.fs_read(real)
    }

    fn fs_write(&mut self, real: &Path, text: &str) -> Result<(), String> {
        if !self.live() {
            return self.replay.fs_write(real, text);
        }
        if !self.going(&Call::Write(real, text)) {
            return Err(DIVERGED.to_string());
        }
        self.recorder.fs_write(real, text)
    }

    fn fs_list(&mut self, real: &Path) -> Result<Vec<String>, String> {
        if !self.live() {
            return self.replay.fs_list(real);
        }
        if !self.going(&Call::List(real)) {
            return Err(DIVERGED.to_string());
        }
        self.recorder.fs_list(real)
    }

    fn fs_exists(&mut self, real: &Path) -> bool {
        if !self.live() {
            return self.replay.fs_exists(real);
        }
        self.going(&Call::Exists(real)) && self.recorder.fs_exists(real)
    }

    fn http(&mut self, request: &HttpRequest) -> Result<HttpResponse, String> {
        if !self.live() {
            return self.replay.http(request);
        }
        if !self.going(&Call::Http(request)) {
            return Err(DIVERGED.to_string());
        }
        self.recorder.http(request)
    }

    fn model(&mut self, call: &ModelCall) -> Result<ModelAnswer, String> {
        if !self.live() {
            return self.replay.model(call);
        }
        if !self.going(&Call::Model(call)) {
            return Err(DIVERGED.to_string());
        }
        self.recorder.model(call)
    }

    fn env(&mut self, name: &str) -> Option<String> {
        if !self.live() {
            return self.replay.env(name);
        }
        if !self.going(&Call::Env(name)) {
            return None;
        }
        self.recorder.env(name)
    }

    fn now_ms(&mut self) -> i64 {
        if !self.live() {
            return self.replay.now_ms();
        }
        if !self.going(&Call::Clock) {
            return 0;
        }
        self.recorder.now_ms()
    }

    fn sleep_ms(&mut self, ms: u64) {
        if !self.live() {
            // The stopped run waited already.
            self.replay.sleep_ms(ms);
        } else if self.going(&Call::Sleep(ms)) {
            self.recorder.sleep_ms(ms);
        }
    }

    fn tool(
        &mut self,
        name: &str,
        args: &str,
        run: &mut dyn FnMut() -> Result<String, String>,
    ) -> Result<String, String> {
        if !self.live() {
            return self.replay.tool(name, args, run);
        }
        if !self.going(&Call::Tool { name, args }) {
            return Err(DIVERGED.to_string());
        }
        self.recorder.tool(name, args, run)
    }

    fn cite(&mut self, citation: &Citation) -> Result<Evidence, String> {
        if !self.live() {
            return self.replay.cite(citation);
        }
        if !self.going(&Call::Cite(citation)) {
            return Err(DIVERGED.to_string());
        }
        self.recorder.cite(citation)
    }

    fn declassify(&mut self, act: &Declassification) {
        if !self.live() {
            // The stopped run made it already, and wrote it down.
            self.replay.declassify(act);
        } else if self.going(&Call::Declassify(act)) {
            self.recorder.declassify(act);
        }
    }

    fn provenance(&mut self, provenance: &Provenance) {
        self.replay.provenance(provenance);
        self.recorder.provenance(provenance);
    }

    fn halted(&mut self) -> Option<String> {
        if let Some(parted) = &self.parted {
            return Some(format!(
                "the resumed run parted from its journal at {}",
                parted.at
            ));
        }
        self.replay
            .halted()
            .map(|why| format!("the resumed run parted from its journal: {why}"))
            .or_else(|| self.recorder.halted())
    }
}

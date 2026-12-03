//! Replaying a run: a host with no world behind it, which answers every call from a
//! journal and notices the first call that is not the one recorded (§13.7: replay of a
//! recorded run).
//!
//! Replay re-executes the program and compares, interaction by interaction: the same
//! operation, on the same paths and URLs, with payloads of the same hashes, for the
//! same program operation under the same authority. The first difference is a
//! *divergence*, and the replay stops there, since nothing after it was recorded for
//! the run that is now happening. A run that makes every recorded interaction and no
//! other is then compared with how the recorded run ended: its value or error, and
//! every line it printed.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::Value;
use wyrd_eval::{
    Citation, Declassification, Evidence, Grants, Host, HttpRequest, HttpResponse, ModelAnswer,
    ModelCall, Provenance, Run, RunConfig, RuntimeError,
};

use crate::chain::Journal;
use crate::encode::{self, describe, describe_provenance, event_blobs, Call, Named};
use crate::seal::is_keyed;
use crate::Event;

/// Where a replay parted from its record.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Divergence {
    /// Where: `event 3`, `output line 2`, `the result`.
    pub at: String,
    /// What the recorded run did there.
    pub recorded: String,
    /// What this run did instead.
    pub replayed: String,
}

/// A host that answers from a journal.
#[derive(Debug)]
pub struct Replay<'j> {
    journal: &'j Journal,
    /// The recorded run's directory, which paths as written are located against.
    cwd: PathBuf,
    next: usize,
    provenance: Provenance,
    divergence: Option<Divergence>,
    /// The event the replay stopped at for want of the journal's key (M35): the first
    /// that holds a sealed payload, which can be neither compared nor answered from.
    sealed: Option<usize>,
}

/// What a diverged replay answers while the interpreter stops.
pub(crate) const DIVERGED: &str = "the replay has diverged from its record";

/// The configuration the recorded run ran under: its grants, its environment, its
/// seed, its step budget, its clock. The entry point's effect bound depends on the
/// program being replayed, so the caller sets it.
///
/// # Errors
///
/// Returns a message if the header's grants do not parse, or a value it refers to is
/// missing.
pub fn run_config(journal: &Journal) -> Result<RunConfig, String> {
    let header = &journal.header;
    let grants = Grants::parse(&header.grants)?;
    let mut env = BTreeMap::new();
    for var in &header.env {
        let value = match &var.value {
            Some(hash) => Some(
                journal
                    .text(hash)
                    .ok_or_else(|| format!("the value of `{}` is missing", var.name))?
                    .to_string(),
            ),
            None => None,
        };
        env.insert(var.name.clone(), value);
    }
    let principal = match &header.principal {
        Some(record) => record
            .principal()
            .map_err(|why| format!("the principal the run acted as: {why}"))?,
        None => wyrd_eval::operator(),
    };
    // The run is held to the policies it was recorded under, read again from their
    // text, which must still hash to what was recorded.
    let policies = if header.policies.is_empty() {
        None
    } else {
        Some(std::sync::Arc::new(
            wyrd_check::policy::Policies::from_notes(&header.policies)?,
        ))
    };
    // And to the labels and clearances it was recorded under (M31).
    let labels = if header.labels.is_empty() && header.clearances.is_empty() {
        None
    } else {
        Some(std::sync::Arc::new(wyrd_eval::labels::Rules::parse(
            &header.labels,
            &header.clearances,
        )?))
    };
    Ok(RunConfig {
        seed: header.seed,
        clock_start_ms: header.clock.start_ms,
        step_limit: header.max_steps,
        grants,
        env,
        real_clock: header.clock.real,
        principal,
        policies,
        labels,
        ..RunConfig::default()
    })
}

/// Whether a call was made with the provenance it was recorded with: the same
/// operation, target, authority, and actor, the same principal where the record names
/// one (a journal recorded before principals were has none to compare), and the same
/// labels sent and answered with (M31; none, in a record made before labels).
fn same_provenance(recorded: &Provenance, now: &Provenance) -> bool {
    recorded.operation == now.operation
        && recorded.target == now.target
        && recorded.authority == now.authority
        && recorded.actor == now.actor
        && (recorded.principal.is_empty() || recorded.principal == now.principal)
        && recorded.labels_in == now.labels_in
        && recorded.labels_out == now.labels_out
}

impl<'j> Replay<'j> {
    /// Makes a host that answers every call from `journal`, in order.
    #[must_use]
    pub fn new(journal: &'j Journal) -> Self {
        Replay {
            journal,
            cwd: PathBuf::from(&journal.header.cwd),
            next: 0,
            provenance: Provenance::default(),
            divergence: None,
            sealed: None,
        }
    }

    /// How many recorded interactions the replay has answered.
    #[must_use]
    pub fn answered(&self) -> usize {
        self.next
    }

    /// Where the replay stopped because the journal is sealed under a key it was not
    /// opened with (M35), if it did: at the first event that holds a sealed payload, or
    /// at the end of a run whose result is sealed. Everything before it was replayed
    /// and compared, and nothing after it can be. This is not a divergence: the run did
    /// not part from its record, the record could not be read. Ask before
    /// [`Replay::finish`], which has nothing to say of a replay that stopped here.
    #[must_use]
    pub fn sealed(&self) -> Option<String> {
        if let Some(event) = self.sealed {
            return Some(format!("event {event}"));
        }
        let over = self.divergence.is_none() && self.next == self.journal.events.len();
        (self.journal.locked() && over && self.journal.end.is_some()).then(|| "the end".to_string())
    }

    /// How a call's payloads are named, as its record names them: by a keyed hash where
    /// the record seals what a call like it sends, under the key the journal was opened
    /// with (M35), and otherwise by the hash anyone can compute. A journal that names no
    /// key seals nothing, whatever labels its run carried.
    pub(crate) fn named(&self, call: &Call) -> Named<'j> {
        match self.journal.sealer() {
            Some(sealer) if call.seals(&self.provenance).sent => Named(Some(sealer.key())),
            _ => Named(None),
        }
    }

    fn diverge(&mut self, at: String, recorded: String, replayed: String) {
        self.divergence.get_or_insert(Divergence {
            at,
            recorded,
            replayed,
        });
    }

    /// Where this run has parted from the record: the first interaction that was not
    /// the one recorded, or — asked once the run is over — the recorded one it never
    /// made.
    pub(crate) fn parted(&self) -> Option<Divergence> {
        if let Some(divergence) = &self.divergence {
            return Some(divergence.clone());
        }
        self.journal.events.get(self.next).map(|event| Divergence {
            at: format!("event {}", self.next),
            recorded: format!(
                "{}, for {}",
                describe(event, self.journal),
                describe_provenance(&event.provenance)
            ),
            replayed: "nothing: this run made no more interactions".to_string(),
        })
    }

    /// The recorded event this call should be, if it is.
    pub(crate) fn expect(&mut self, call: &Call) -> Option<&'j Event> {
        if self.divergence.is_some() || self.sealed.is_some() {
            return None;
        }
        let at = format!("event {}", self.next);
        let Some(event) = self.journal.events.get(self.next) else {
            let recorded = format!(
                "nothing more: the recorded run made {} interactions",
                self.journal.events.len()
            );
            let replayed = format!(
                "{}, for {}",
                call.describe(&mut self.named(call)),
                describe_provenance(&self.provenance)
            );
            self.diverge(at, recorded, replayed);
            return None;
        };
        // A payload sealed under a key that is not here can be neither compared with
        // what this run sends nor answered from: the replay stops, and says so (M35).
        if self.journal.locked() && event_blobs(event).iter().any(|name| is_keyed(name)) {
            self.sealed = Some(self.next);
            return None;
        }
        if event.op != call.op() || event.args != call.args(&mut self.named(call)) {
            let recorded = format!(
                "{}, for {}",
                describe(event, self.journal),
                describe_provenance(&event.provenance)
            );
            let replayed = format!(
                "{}, for {}",
                call.describe(&mut self.named(call)),
                describe_provenance(&self.provenance)
            );
            self.diverge(at, recorded, replayed);
            return None;
        }
        if !same_provenance(&event.provenance, &self.provenance) {
            let recorded = format!(
                "{}, for {}",
                describe(event, self.journal),
                describe_provenance(&event.provenance)
            );
            let replayed = format!("the same, for {}", describe_provenance(&self.provenance));
            self.diverge(at, recorded, replayed);
            return None;
        }
        self.next += 1;
        Some(event)
    }

    /// The recorded answer to `call`, read by `decode`.
    fn answer<T>(
        &mut self,
        call: &Call,
        decode: impl FnOnce(&Value, &Journal) -> Option<T>,
    ) -> Option<T> {
        let event = self.expect(call)?;
        let decoded = decode(&event.result, self.journal);
        if decoded.is_none() {
            self.diverge(
                format!("event {}", event.index),
                "an answer this toolchain cannot read".to_string(),
                call.describe(&mut self.named(call)),
            );
        }
        decoded
    }

    /// After the run: the first place it parted from its record, if it did. A replay
    /// that stopped for want of the journal's key parted nowhere, and what it left
    /// uncompared is what [`Replay::sealed`] names.
    #[must_use]
    pub fn finish(&self, outcome: &Result<Run, RuntimeError>) -> Option<Divergence> {
        if let Some(divergence) = &self.divergence {
            return Some(divergence.clone());
        }
        if self.sealed.is_some() {
            return None;
        }
        if let Some(event) = self.journal.events.get(self.next) {
            return Some(Divergence {
                at: format!("event {}", self.next),
                recorded: format!(
                    "{}, for {}",
                    describe(event, self.journal),
                    describe_provenance(&event.provenance)
                ),
                replayed: "nothing: this run made no more interactions".to_string(),
            });
        }
        let end = self.journal.end.as_ref()?;
        // What the run printed and returned is sealed too, in a journal that names a
        // key: without the key there is nothing here to compare them with.
        if self.journal.locked() {
            return None;
        }
        let recorded_output = self.journal.output().unwrap_or_default();
        let (status, value, error, output) = match outcome {
            Ok(run) => (
                "ok",
                serde_json::to_value(&run.value).ok(),
                None,
                &run.output,
            ),
            Err(failure) => (
                "error",
                None,
                Some(failure.error.to_string()),
                &failure.output,
            ),
        };
        let line_count = recorded_output.len().max(output.len());
        for line in 0..line_count {
            let (before, now) = (recorded_output.get(line), output.get(line));
            if before != now {
                let show = |text: Option<&String>| {
                    text.map_or_else(|| "nothing".to_string(), |text| format!("`{text}`"))
                };
                return Some(Divergence {
                    at: format!("output line {}", line + 1),
                    recorded: show(before),
                    replayed: show(now),
                });
            }
        }
        let ending = |status: &str, value: Option<&Value>, error: Option<&String>| match status {
            "ok" => format!(
                "returned {}",
                value.map_or_else(|| "nothing".to_string(), Value::to_string)
            ),
            _ => format!("stopped: {}", error.map_or("", String::as_str)),
        };
        let returned = self.journal.value();
        let recorded = ending(&end.status, returned.as_ref(), end.error.as_ref());
        let replayed = ending(status, value.as_ref(), error.as_ref());
        (recorded != replayed).then(|| Divergence {
            at: "the result".to_string(),
            recorded,
            replayed,
        })
    }
}

impl Host for Replay<'_> {
    fn fs_locate(&mut self, path: &str) -> PathBuf {
        wyrd_eval::host::locate(&self.cwd, path)
    }

    fn fs_resolve(&mut self, path: &str) -> Result<PathBuf, String> {
        self.answer(&Call::Resolve(path), encode::path)
            .unwrap_or_else(|| Err(DIVERGED.to_string()))
    }

    fn fs_read(&mut self, real: &Path) -> Result<String, String> {
        self.answer(&Call::Read(real), encode::text)
            .unwrap_or_else(|| Err(DIVERGED.to_string()))
    }

    fn fs_write(&mut self, real: &Path, text: &str) -> Result<(), String> {
        // Nothing is written: the recorded run already did, and a replay is offline.
        self.answer(&Call::Write(real, text), encode::done)
            .unwrap_or_else(|| Err(DIVERGED.to_string()))
    }

    fn fs_list(&mut self, real: &Path) -> Result<Vec<String>, String> {
        self.answer(&Call::List(real), encode::names)
            .unwrap_or_else(|| Err(DIVERGED.to_string()))
    }

    fn fs_exists(&mut self, real: &Path) -> bool {
        self.answer(&Call::Exists(real), encode::boolean)
            .unwrap_or(false)
    }

    fn http(&mut self, request: &HttpRequest) -> Result<HttpResponse, String> {
        self.answer(&Call::Http(request), encode::response)
            .unwrap_or_else(|| Err(DIVERGED.to_string()))
    }

    fn model(&mut self, call: &ModelCall) -> Result<ModelAnswer, String> {
        // The model answered when the run was recorded: a replay gives that answer
        // again and asks no one. It is replay, not the inference done over (§13.7).
        self.answer(&Call::Model(call), encode::model)
            .unwrap_or_else(|| Err(DIVERGED.to_string()))
    }

    fn env(&mut self, name: &str) -> Option<String> {
        self.answer(&Call::Env(name), encode::env).flatten()
    }

    fn now_ms(&mut self) -> i64 {
        self.answer(&Call::Clock, encode::clock).unwrap_or(0)
    }

    fn sleep_ms(&mut self, ms: u64) {
        // The wait happened when the run was recorded; a replay does not wait again.
        let _ = self.answer(&Call::Sleep(ms), encode::slept);
    }

    fn tool(
        &mut self,
        name: &str,
        args: &str,
        _run: &mut dyn FnMut() -> Result<String, String>,
    ) -> Result<String, String> {
        // The tool ran when the session was recorded: a replay answers with what it
        // answered then, and runs nothing.
        self.answer(&Call::Tool { name, args }, encode::tool)
            .unwrap_or_else(|| Err("the replay has parted from its record".to_string()))
    }

    fn cite(&mut self, citation: &Citation) -> Result<Evidence, String> {
        // The file was hashed when the run was recorded: a replay answers with what it
        // held then and reads nothing, so a run replays where its evidence is gone.
        self.answer(&Call::Cite(citation), encode::evidence)
            .unwrap_or_else(|| Err(DIVERGED.to_string()))
    }

    fn declassify(&mut self, act: &Declassification) {
        // The run is held to the declassification it recorded: the same labels off the
        // same value, for the same reason, under the same authority.
        let _ = self.answer(&Call::Declassify(act), encode::declassified);
    }

    fn provenance(&mut self, provenance: &Provenance) {
        self.provenance = provenance.clone();
    }

    fn halted(&mut self) -> Option<String> {
        if let Some(event) = self.sealed {
            return Some(format!(
                "the replay stopped at event {event}, which holds a payload sealed under a key \
                 that was not given"
            ));
        }
        self.divergence
            .as_ref()
            .map(|divergence| format!("the replay diverged from its record at {}", divergence.at))
    }
}

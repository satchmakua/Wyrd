//! `wyrd run --preview` and `wyrd run --execute`: see what a run would do to the world,
//! and then have it do exactly that.
//!
//! A preview makes the run's observations for real and performs none of its acts — its
//! writes, and its requests other than GET — recording each act as the program asked
//! for it. Its journal is what an execution is held to: every observation answered
//! from it, every act performed only if it is the next act it recorded, and the run
//! stopped before the first interaction that is not.
//!
//! What a preview cannot know is said in every report of one: each act is taken to
//! succeed, so what the program makes of an act's real answer is not known until the
//! act is performed. An execution is safe whatever that turns out to be: what it
//! performs is always a prefix of what was previewed.

use std::fmt::Write as _;
use std::path::Path;

use serde_json::{json, Value};
use weft_journal::{is_act, run_config, Divergence, Execute, Executed, Journal, RecordSummary};
use wyrd_eval::{Host, Run, RuntimeError};
use wyrd_syntax::parse;

use crate::durable::JournalFile;
use crate::journal::{open, plural, record_run};
use crate::keys::Keys;
use crate::ledger::{self, LedgerAt};
use crate::{credentials, outcome_report, run_facts, RunOptions};

/// What a preview assumes of every act, said in every report of one.
const ASSUMED: &str = "each act was taken to succeed — a write as done, a request as 200 with \
                       no body — so what the program makes of an act's real answer is not \
                       known until the act is performed";

/// How much of an act's payload a report prints before saying how much more there is.
const SHOWN_LINES: usize = 6;
const SHOWN_CHARS: usize = 400;

/// One act a preview recorded, as a report shows it.
struct Act<'j> {
    index: usize,
    /// `POST`, `PUT`, `PATCH`, `DELETE`, or `write`.
    kind: String,
    /// The URL, or the path as the program wrote it.
    target: String,
    /// What it would send or write, where it has a payload.
    payload: Option<(&'j str, &'j str)>,
    event: &'j weft_journal::Event,
}

/// The acts in a preview's journal, in order.
fn acts(journal: &Journal) -> Vec<Act<'_>> {
    journal
        .events
        .iter()
        .filter(|event| is_act(event))
        .map(|event| {
            let arg = |key: &str| event.args.get(key).and_then(Value::as_str);
            let (kind, target, blob) = if event.op == "fs.write" {
                (
                    "write".to_string(),
                    event.provenance.target.clone(),
                    arg("text"),
                )
            } else {
                (
                    arg("method").unwrap_or("?").to_string(),
                    arg("url").unwrap_or("?").to_string(),
                    arg("body"),
                )
            };
            Act {
                index: event.index,
                kind,
                target,
                payload: blob.and_then(|hash| journal.text(hash).map(|text| (hash, text))),
                event,
            }
        })
        .collect()
}

/// The start of a payload, indented beneath its act, with how much was left out.
fn excerpt(text: &str) -> String {
    let mut out = String::new();
    let mut shown = 0;
    for (number, line) in text.lines().enumerate() {
        if number == SHOWN_LINES || shown + line.len() > SHOWN_CHARS {
            break;
        }
        let _ = writeln!(out, "       {line}");
        shown += line.len() + 1;
    }
    let left = text.len().saturating_sub(shown);
    if left > 0 {
        if shown == 0 {
            // One long line: its start.
            let cut: String = text.chars().take(SHOWN_CHARS).collect();
            let rest = text.len() - cut.len();
            let _ = writeln!(out, "       {cut}");
            let _ = writeln!(out, "       … {rest} more bytes");
        } else {
            let _ = writeln!(out, "       … {left} more bytes");
        }
    }
    out
}

/// Add to a previewed run's report what the run would do: its acts, each with what it
/// would send or write, none of them performed.
pub(crate) fn with_preview(
    report: String,
    json: bool,
    path: &Path,
    summary: &RecordSummary,
) -> String {
    let shown = path.display().to_string();
    let journal = std::fs::read(path).ok().and_then(|bytes| open(&bytes).ok());
    let Some(journal) = journal else {
        return format!("{report}the preview's journal `{shown}` could not be read back\n");
    };
    let acts = acts(&journal);
    if json {
        let listed: Vec<Value> = acts
            .iter()
            .map(|act| {
                json!({
                    "index": act.index,
                    "act": act.kind,
                    "target": act.target,
                    "bytes": act.payload.map(|(_, text)| text.len()),
                    "blob": act.payload.map(|(hash, _)| hash),
                    "text": act.payload.map(|(_, text)| text),
                    "operation": act.event.provenance.operation,
                    "authority": act.event.provenance.authority,
                    "principal": act.event.provenance.principal,
                })
            })
            .collect();
        if let Ok(Value::Object(mut facts)) = serde_json::from_str(&report) {
            // A previewed run is not a run that happened.
            if facts.get("status") == Some(&json!("ok")) {
                facts.insert("status".into(), "previewed".into());
            }
            facts.insert(
                "preview".into(),
                json!({
                    "journal": shown,
                    "head": summary.head,
                    "interactions": summary.events,
                    "acts": listed,
                    "assumed": ASSUMED,
                    "run_us": summary.run_us,
                    "journal_us": summary.journal_us,
                }),
            );
            return Value::Object(facts).to_string();
        }
        return report;
    }
    let mut out = report;
    if acts.is_empty() {
        let _ = writeln!(
            out,
            "preview — this run would change nothing: it made {} and no act",
            plural(summary.events, "observation")
        );
    } else {
        let _ = writeln!(
            out,
            "preview — nothing was written or sent. This run would make {}:",
            plural(acts.len(), "act")
        );
        for (number, act) in acts.iter().enumerate() {
            let size = act
                .payload
                .map_or_else(String::new, |(_, text)| format!("  ({} bytes)", text.len()));
            let _ = writeln!(out, "  {}. {} {}{size}", number + 1, act.kind, act.target);
            if let Some((_, text)) = act.payload {
                out.push_str(&excerpt(text));
            }
        }
        let _ = writeln!(out, "{ASSUMED}");
    }
    let _ = writeln!(
        out,
        "previewed to {shown}: {}, head {}",
        plural(summary.events, "interaction"),
        summary.head
    );
    if !acts.is_empty() {
        let _ = writeln!(
            out,
            "to do exactly this, and stop before anything else: wyrd run --execute {shown}"
        );
    }
    out
}

/// The `--credential` flags a preview ran with, by name, so an execution attaches the
/// same ones: `HEADER@HOST=ENV`. Their values are read again from the environment; a
/// journal never held them.
///
/// # Errors
///
/// Returns why the journal cannot be read.
pub fn credentials_of(bytes: &[u8]) -> Result<Vec<String>, String> {
    let journal = open(bytes).map_err(|broken| format!("the journal is broken at {broken}"))?;
    Ok(journal
        .header
        .credentials
        .iter()
        .map(|note| format!("{}@{}={}", note.header, note.authority, note.env))
        .collect())
}

/// A preview that was not executed, and why.
fn not_executed(path: &str, reason: &str, json: bool) -> (String, bool) {
    if json {
        let value = json!({
            "schema": "wyrd.run.v0",
            "status": "not-executed",
            "preview": path,
            "reason": reason,
        });
        return (value.to_string(), true);
    }
    (format!("not executed — {reason}\nnothing was done\n"), true)
}

/// The same, with the flag that would let it be executed, as data, where there is one.
fn not_executed_for(path: &str, reason: &str, repair: &Value, json: bool) -> (String, bool) {
    let (report, failed) = not_executed(path, reason, json);
    if json && !repair.is_null() {
        if let Ok(Value::Object(mut facts)) = serde_json::from_str(&report) {
            facts.insert("repair".into(), repair.clone());
            return (Value::Object(facts).to_string(), failed);
        }
    }
    (report, failed)
}

/// Where an execution is written down, and where keys are kept: the journal `--record`
/// names, if it names one; the ledger, if it writes one; and the key directory, where
/// the preview's key is looked for and the execution's own is made (M35).
#[derive(Clone, Debug)]
pub struct Keeping<'a> {
    /// The journal to record the execution to, if it is recorded.
    pub record: Option<&'a Path>,
    /// Where the execution's ledger goes, if it writes one.
    pub ledger: Option<LedgerAt>,
    /// The key directory.
    pub keys: Keys,
}

/// Execute a preview: run the program again — the previewed one, or `program` in its
/// place — under what the preview ran under, with every observation answered from the
/// preview's journal and every act performed through `host` only if it is the act the
/// preview recorded next. Returns the report and whether the execution fell short.
///
/// A preview that sealed payloads (M35) is executed only with its key, found in
/// `keeping.keys`. The execution is a run of its own: what it records that carries a label
/// is sealed under a key of its own, kept in the same directory.
#[must_use]
pub fn execute_report(
    path: &str,
    bytes: &[u8],
    program: Option<(&str, &str)>,
    host: &mut (dyn Host + Send),
    keeping: &Keeping,
    json: bool,
) -> (String, bool) {
    let (record, ledger) = (keeping.record, keeping.ledger.as_ref());
    let mut journal = match open(bytes) {
        Ok(journal) => journal,
        Err(broken) => {
            let reason = format!("`{path}` is broken at {broken}");
            return not_executed(path, &reason, json);
        }
    };
    let sealing = crate::journal::Sealing::of(&mut journal, &keeping.keys);
    if let Some((why, repair)) = sealing.locked(&journal, &keeping.keys) {
        let reason = format!("`{path}`: {why}");
        return not_executed_for(path, &reason, &repair, json);
    }
    if journal.header.process.is_some() {
        let reason = format!("`{path}` is the journal of a process, not of a Wyrd run");
        return not_executed(path, &reason, json);
    }
    if journal.header.ledger {
        let reason = format!(
            "`{path}`: it is a ledger: it holds the hash of what was observed, not what was, \
             so there is nothing to answer an execution from; execute the preview's journal"
        );
        return not_executed(path, &reason, json);
    }
    let (program_path, source) = match program {
        Some((program_path, source)) => (program_path.to_string(), source.to_string()),
        None => (
            journal.header.program.path.clone(),
            journal.source().unwrap_or_default().to_string(),
        ),
    };
    let parsed = parse(&source);
    let checked = wyrd_check::check_module(&parsed.module);
    if parsed.has_errors() || checked.has_errors() {
        let reason = format!("`{program_path}` is rejected by the checker; run `wyrd check` on it");
        return not_executed(path, &reason, json);
    }
    let header = &journal.header;
    let mut config = match run_config(&journal) {
        Ok(config) => config,
        Err(why) => {
            let reason = format!("the previewed configuration cannot be used: {why}");
            return not_executed(path, &reason, json);
        }
    };
    config.effect_bound = checked
        .effects_of(&header.entry)
        .map(|row| row.to_vec().into_iter().collect());
    // An execution runs under what its preview ran under, and says so.
    let mut options = RunOptions::new(&header.entry);
    options.seed = header.seed;
    options.max_steps = header.max_steps;
    options.grants = config.grants.clone();
    options.env = config.env.clone();
    options.real_clock = header.clock.real;
    options.principal = config.principal.clone();
    options.credentials.clone_from(&header.credentials);
    options.policies.clone_from(&config.policies);
    options.labels.clone_from(&config.labels);
    // An execution is a run of its own, with a key of its own (M35).
    options.keys = Some(keeping.keys.fresh());
    if let Some(first) = wyrd_eval::ungranted(&parsed.module, &header.entry, &config.grants).first()
    {
        let reason = format!(
            "`{program_path}` asks for `{}: {}`, which the preview was not granted",
            first.parameter, first.capability
        );
        return not_executed(path, &reason, json);
    }

    let held = (program_path.as_str(), source.as_str(), &parsed.module);
    let (ledger_path, file) = match ledger.map(ledger::open).transpose() {
        Ok(opened) => opened.unzip(),
        Err(problem) => return not_executed(path, &problem, json),
    };
    let kept = Kept {
        record,
        ledger: file,
    };
    let mut done = match execute_on(path, &journal, held, &options, config, host, kept) {
        Ok(done) => done,
        Err(reason) => return not_executed(path, &reason, json),
    };
    let ledgered = done.ledgered.take();
    let (report, failed) = done.report(path, held, &options, &journal, json);
    let report = crate::keys::with_key(report, json, options.keys.as_ref());
    match (ledger_path, ledgered) {
        (Some(at), Some(Ok(summary))) => (ledger::with_ledger(report, json, &at, &summary), failed),
        (Some(at), Some(Err(problem))) => (ledger::unfinished(report, json, &at, &problem), true),
        _ => (report, failed),
    }
}

/// Where an execution is written down: the journal `--record` names, if it names one,
/// and the ledger.
struct Kept<'r> {
    record: Option<&'r Path>,
    ledger: Option<std::fs::File>,
}

/// An execution that was made: how the run went, what was performed, the journal it was
/// recorded to, if it was, and how its ledger went.
struct Done<'r> {
    outcome: Result<Run, RuntimeError>,
    executed: Executed,
    recorded: Option<(&'r Path, RecordSummary)>,
    ledgered: Option<Result<RecordSummary, String>>,
}

impl Done<'_> {
    fn report(
        self,
        path: &str,
        (program_path, source, _): (&str, &str, &wyrd_syntax::ast::Module),
        options: &RunOptions,
        journal: &Journal,
        json: bool,
    ) -> (String, bool) {
        Execution {
            path,
            program_path,
            source,
            options,
            journal,
            outcome: &self.outcome,
            executed: &self.executed,
            recorded: self.recorded,
        }
        .report(json)
    }
}

/// Run the program held to its preview, reaching the world through `host`, and write it
/// down where it is to be kept. Gives what was done, or why it was not.
///
/// The ledger is above the execution, where a journal of it is: it holds the run's
/// interactions as the run met them, the observations its preview answered and the acts
/// it performed (M28).
fn execute_on<'r>(
    path: &str,
    journal: &Journal,
    held: (&str, &str, &wyrd_syntax::ast::Module),
    options: &RunOptions,
    config: wyrd_eval::RunConfig,
    host: &mut (dyn Host + Send),
    kept: Kept<'r>,
) -> Result<Done<'r>, String> {
    let mut execute = Execute::new(journal, host).map_err(|why| format!("`{path}`: {why}"))?;
    let (outcome, recorded, ledgered) = match kept.ledger {
        None => {
            let (outcome, recorded) = run_held(held, options, config, &mut execute, kept.record)?;
            (outcome, recorded, None)
        }
        Some(file) => {
            let (program_path, source, module) = held;
            let recording = crate::journal::recording(
                program_path,
                source,
                module,
                options,
                config.clock_start_ms,
            );
            let written = weft_journal::Recorder::ledger(
                &mut execute,
                JournalFile::new(file, false),
                recording,
            )
            .map_err(|e| format!("its ledger could not be written: {e}"))?;
            let mut written = crate::keys::lend(written, options.keys.as_ref());
            let (outcome, recorded) = run_held(held, options, config, &mut written, kept.record)?;
            let summary = written
                .finish(&outcome)
                .map(|(_, summary)| summary)
                .map_err(|e| e.to_string());
            (outcome, recorded, Some(summary))
        }
    };
    let (_, executed) = execute.finish(&outcome);
    Ok(Done {
        outcome,
        executed,
        recorded,
        ledgered,
    })
}

/// Run the held program on `host`, recording it if `record` names a journal.
#[allow(clippy::type_complexity)]
fn run_held<'r>(
    (program_path, source, module): (&str, &str, &wyrd_syntax::ast::Module),
    options: &RunOptions,
    config: wyrd_eval::RunConfig,
    host: &mut (dyn Host + Send),
    record: Option<&'r Path>,
) -> Result<(Result<Run, RuntimeError>, Option<(&'r Path, RecordSummary)>), String> {
    match record {
        None => Ok((
            wyrd_eval::run_in_world(module, options.entry, config, host),
            None,
        )),
        Some(to) => match record_run(program_path, source, module, options, config, host, to) {
            Ok((outcome, summary)) => Ok((outcome, Some((to, summary)))),
            Err(problem) => Err(format!("not recorded: {problem}")),
        },
    }
}

/// An execution, as its report needs it: the preview, the program that was held to it,
/// how the run went, and what was performed.
struct Execution<'a> {
    path: &'a str,
    program_path: &'a str,
    source: &'a str,
    options: &'a RunOptions<'a>,
    journal: &'a Journal,
    outcome: &'a Result<Run, RuntimeError>,
    executed: &'a Executed,
    recorded: Option<(&'a Path, RecordSummary)>,
}

impl Execution<'_> {
    /// The run's own report, or — for a run stopped for parting from its preview —
    /// what it printed before it was stopped: that is not a runtime error of the
    /// program's.
    fn run_facts(&self, parted: bool) -> serde_json::Map<String, Value> {
        if let (Err(failure), true) = (self.outcome, parted) {
            let mut facts = run_facts(self.program_path, self.options, "stopped");
            facts.insert("output".into(), json!(failure.output));
            return facts;
        }
        let report = outcome_report(
            self.program_path,
            self.source,
            self.options,
            self.outcome,
            true,
        )
        .0;
        match serde_json::from_str(&report) {
            Ok(Value::Object(facts)) => facts,
            _ => run_facts(self.program_path, self.options, "error"),
        }
    }

    /// How the run went, how many of the previewed acts were performed, and where it
    /// parted from its preview if it did. The flag says whether it fell short.
    fn report(&self, json: bool) -> (String, bool) {
        let executed = self.executed;
        let failed = !executed.complete() || self.outcome.is_err();
        let halted = matches!(
            self.outcome,
            Err(error) if matches!(error.error, wyrd_eval::EvalError::Halted(_))
        );
        let parted = executed.stopped.is_some() && halted;
        if json {
            let mut facts = self.run_facts(parted);
            facts.insert(
                "execution".into(),
                json!({
                    "preview": self.path,
                    "head": self.journal.head,
                    "performed": executed.performed,
                    "previewed": executed.previewed,
                    "complete": executed.complete(),
                    "stopped": executed.stopped,
                }),
            );
            if let Some((to, summary)) = &self.recorded {
                facts.insert("journal".into(), crate::journal::recorded_json(to, summary));
            }
            return (Value::Object(facts).to_string(), failed);
        }
        let mut out = match (self.outcome, parted) {
            (Err(failure), true) => {
                let mut out = String::new();
                for line in &failure.output {
                    let _ = writeln!(out, "{line}");
                }
                out.push('\n');
                out
            }
            _ => {
                outcome_report(
                    self.program_path,
                    self.source,
                    self.options,
                    self.outcome,
                    false,
                )
                .0
            }
        };
        let acts = format!(
            "{} of {}",
            executed.performed,
            plural(executed.previewed, "previewed act")
        );
        match &executed.stopped {
            None => {
                let _ = writeln!(out, "executed {}: {acts} performed", self.path);
            }
            Some(stopped) => write_stopped(&mut out, stopped, parted, &acts),
        }
        if let Some((to, summary)) = &self.recorded {
            let _ = writeln!(out, "{}", crate::journal::recorded_line(to, summary));
        }
        (out, failed)
    }
}

/// Where an execution parted from its preview, for a person.
fn write_stopped(out: &mut String, stopped: &Divergence, halted: bool, acts: &str) {
    if halted {
        let _ = writeln!(
            out,
            "stopped at {}, before anything the preview did not record:",
            stopped.at
        );
        let _ = writeln!(out, "  the preview recorded: {}", stopped.recorded);
        let _ = writeln!(out, "  this run asked for:   {}", stopped.replayed);
    } else {
        let _ = writeln!(out, "ended before its preview did, at {}:", stopped.at);
        let _ = writeln!(out, "  the preview went on to: {}", stopped.recorded);
    }
    let _ = writeln!(out, "{acts} performed, and nothing that was not previewed");
}

/// What `wyrd journal show` says of a journal that is a preview.
#[must_use]
pub(crate) fn preview_note(journal: &Journal) -> Option<String> {
    if journal.header.preview && journal.header.ledger {
        return Some(
            "a preview's ledger: what the preview observed of the world; its acts were not \
             made, and are not in it"
                .to_string(),
        );
    }
    journal.header.preview.then(|| {
        let acts = journal.events.iter().filter(|e| is_act(e)).count();
        format!(
            "a preview: {} recorded and not performed (`would …`); it is what `wyrd run \
             --execute` holds a run to",
            plural(acts, "act")
        )
    })
}

/// The `--credential` values an execution needs, read as a run's are.
///
/// # Errors
///
/// Returns the first credential whose variable is not set.
pub fn execution_credentials(
    bytes: &[u8],
) -> Result<
    (
        Vec<weft_host::Credential>,
        Vec<weft_journal::CredentialNote>,
    ),
    String,
> {
    let specs = credentials_of(bytes)?;
    credentials(&specs, &std::collections::BTreeMap::new())
}

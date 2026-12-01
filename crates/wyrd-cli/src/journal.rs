//! The journal's faces (§13): `wyrd run --record`, `wyrd replay`, `wyrd journal
//! verify`, and `wyrd journal show`.

use std::fmt::Write as _;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};
use weft_journal::{
    describe, describe_provenance, run_config, shown, Broken, Clock, Definition, Divergence,
    Journal, Preview, RecordSummary, Recorder, Recording, Replay,
};
use wyrd_eval::{Host, Run, RunConfig, RuntimeError};
use wyrd_syntax::ast::Module;
use wyrd_syntax::{definition_hash, parse};

use crate::durable::JournalFile;
use crate::{RunOptions, VERSION};

/// Every definition in a module and its content hash (§6.2), as a journal records it.
pub(crate) fn definitions(module: &Module) -> Vec<Definition> {
    module
        .items
        .iter()
        .filter(|item| item.is_definition())
        .map(|item| Definition {
            kind: item.kind().to_string(),
            name: item.name().unwrap_or("_").to_string(),
            hash: definition_hash(item).to_hex(),
        })
        .collect()
}

/// Run `module` while recording every interaction to the journal at `journal`.
pub(crate) fn record_run(
    path: &str,
    source: &str,
    module: &Module,
    options: &RunOptions,
    config: RunConfig,
    host: &mut (dyn Host + Send),
    journal: &Path,
) -> Result<(Result<Run, RuntimeError>, RecordSummary), String> {
    let shown = journal.display();
    let file = std::fs::File::create(journal)
        .map_err(|e| format!("could not create the journal `{shown}`: {e}"))?;
    let recording = recording(path, source, module, options, config.clock_start_ms);
    record_into(module, options, config, host, journal, file, recording)
}

/// The header a run's journal begins with: the program, and what it runs under, as the
/// operator gave it — the same for a run made here and one made inside the component.
pub(crate) fn recording(
    path: &str,
    source: &str,
    module: &Module,
    options: &RunOptions,
    clock_start_ms: i64,
) -> Recording {
    let recorded_at_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
        });
    let cwd =
        std::env::current_dir().map_or_else(|_| ".".to_string(), |dir| dir.display().to_string());
    Recording {
        durable: options.durable,
        wyrd: VERSION.to_string(),
        recorded_at_ms,
        program_path: path.to_string(),
        source: source.to_string(),
        definitions: definitions(module),
        entry: options.entry.to_string(),
        grants: options.grants.written.clone(),
        env: options
            .env
            .iter()
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect(),
        seed: options.seed,
        max_steps: options.max_steps,
        clock: Clock {
            real: options.real_clock,
            start_ms: clock_start_ms,
        },
        cwd,
        principal: options.principal.clone(),
        credentials: options.credentials.clone(),
        process: None,
        policies: options
            .policies
            .as_ref()
            .map(|held| held.notes())
            .unwrap_or_default(),
        labels: options
            .labels
            .as_ref()
            .map(|rules| rules.sources_written())
            .unwrap_or_default(),
        clearances: options
            .labels
            .as_ref()
            .map(|rules| rules.clearances_written())
            .unwrap_or_default(),
    }
}

/// Run `module`, recording it to `journal`.
fn record_into(
    module: &Module,
    options: &RunOptions,
    config: RunConfig,
    host: &mut (dyn Host + Send),
    journal: &Path,
    file: std::fs::File,
    recording: Recording,
) -> Result<(Result<Run, RuntimeError>, RecordSummary), String> {
    let shown = journal.display();
    if options.preview.is_some() {
        // A preview: the same journal, from a host that performs no act.
        let mut previewer = Preview::start(host, JournalFile::new(file, false), recording)
            .map_err(|e| format!("could not write the preview `{shown}`: {e}"))?;
        let outcome = wyrd_eval::run_in_world(module, options.entry, config, &mut previewer);
        let (_, summary) = previewer
            .finish(&outcome)
            .map_err(|e| format!("the preview `{shown}` could not be completed: {e}"))?;
        return Ok((outcome, summary));
    }
    // A durable run's journal is synced at each interaction, and each act's intent.
    let out = JournalFile::new(file, options.durable);
    let mut recorder = Recorder::start(host, out, recording)
        .map_err(|e| format!("could not write the journal `{shown}`: {e}"))?;
    let outcome = wyrd_eval::run_in_world(module, options.entry, config, &mut recorder);
    let (_, summary) = recorder
        .finish(&outcome)
        .map_err(|e| format!("the run's journal `{shown}` could not be completed: {e}"))?;
    Ok((outcome, summary))
}

/// The journal a report says a run was recorded to.
pub(crate) fn recorded_json(journal: &Path, summary: &RecordSummary) -> Value {
    json!({
        "path": journal.display().to_string(),
        "records": summary.records,
        "events": summary.events,
        "head": summary.head,
        "run_us": summary.run_us,
        "journal_us": summary.journal_us,
    })
}

/// The same, for a person.
pub(crate) fn recorded_line(journal: &Path, summary: &RecordSummary) -> String {
    format!(
        "recorded {}: {}, head {}",
        journal.display(),
        plural(summary.events, "interaction"),
        summary.head
    )
}

pub(crate) fn plural(n: usize, noun: &str) -> String {
    if n == 1 {
        format!("1 {noun}")
    } else {
        format!("{n} {noun}s")
    }
}

/// A journal's bytes as text, or where they stop being text.
fn as_text(bytes: &[u8]) -> Result<&str, Broken> {
    std::str::from_utf8(bytes).map_err(|error| {
        // Everything before the first bad byte is text; the lines it ends are the
        // records before the broken one.
        let line = std::str::from_utf8(&bytes[..error.valid_up_to()])
            .map_or(0, |text| text.matches('\n').count());
        Broken {
            record: line,
            reason: "is not UTF-8 text".to_string(),
        }
    })
}

/// Read a journal, checking it whole.
pub(crate) fn open(bytes: &[u8]) -> Result<Journal, Broken> {
    weft_journal::read(as_text(bytes)?)
}

fn broken_json(broken: &Broken) -> Value {
    json!({ "record": broken.record, "line": broken.line(), "reason": broken.reason })
}

// --- wyrd journal verify -------------------------------------------------------------

/// Check every link of a journal's chain, every blob against its hash, and every
/// reference against what the journal holds. Given `evidence`, a directory, also hash
/// each file the run cited again under it (M31.6): a file there that is not what was
/// cited fails the check, and one that is not there is reported missing.
#[must_use]
pub fn verify_report(
    path: &str,
    bytes: &[u8],
    evidence: Option<&Path>,
    json: bool,
) -> (String, bool) {
    match open(bytes) {
        Ok(journal) => {
            let complete = journal.end.is_some();
            let citations = crate::evidence::cited(&journal.events).len();
            let checked = evidence.map(|dir| crate::evidence::check(&journal, dir));
            let contradicted = checked
                .as_deref()
                .is_some_and(crate::evidence::contradicted);
            let shown_dir = evidence.map(|dir| dir.display().to_string());
            if json {
                let value = json!({
                    "schema": "wyrd.journal.verify.v0",
                    "journal": path,
                    "ok": !contradicted,
                    "complete": complete,
                    "records": journal.records,
                    "events": journal.events.len(),
                    "head": journal.head,
                    "derived_from": journal.header.redacted.as_ref().map(|r| &r.from_head),
                    "durable": journal.header.durable,
                    "ledger": journal.header.ledger,
                    "in_doubt": journal.in_doubt.as_ref().map(|intent| intent.index),
                    "resumptions": journal.resumptions.len(),
                    "citations": citations,
                    "evidence": checked.as_deref().zip(shown_dir.as_deref())
                        .map(|(checked, dir)| crate::evidence::check_json(dir, checked)),
                    "broken": null,
                });
                return (value.to_string(), contradicted);
            }
            let finished = match (complete, &journal.in_doubt) {
                (true, _) => "the run finished".to_string(),
                (false, None) if journal.header.durable => {
                    "the run stopped before it finished: `wyrd durable resume` goes on with it"
                        .to_string()
                }
                (false, None) => "the recording stops before the run finished".to_string(),
                (false, Some(intent)) => format!(
                    "the run stopped with event {} in flight (`{}`): `wyrd durable resume` \
                     goes on with it",
                    intent.index, intent.op
                ),
            };
            let mut out = format!(
                "{path}: intact — {}, {}; {finished}\nhead {}\n",
                plural(journal.records, "record"),
                plural(journal.events.len(), "interaction"),
                journal.head
            );
            if let Some(redaction) = &journal.header.redacted {
                out.push_str(&derived_line(redaction));
            }
            if journal.header.ledger {
                out.push_str(LEDGER_LINE);
            }
            match (&checked, &shown_dir) {
                (Some(checked), Some(dir)) => {
                    out.push_str(&crate::evidence::check_lines(dir, checked));
                }
                _ if citations > 0 => {
                    let _ = writeln!(
                        out,
                        "it cites {} as evidence: `wyrd journal verify {path} --evidence <dir>` \
                         hashes {} again",
                        plural(citations, "file"),
                        if citations == 1 { "it" } else { "them" }
                    );
                }
                _ => {}
            }
            (out, contradicted)
        }
        Err(broken) => {
            if json {
                let value = json!({
                    "schema": "wyrd.journal.verify.v0",
                    "journal": path,
                    "ok": false,
                    "broken": broken_json(&broken),
                });
                return (value.to_string(), true);
            }
            (format!("{path}: broken at {broken}\n"), true)
        }
    }
}

/// What a ledger says of itself (M28): what it holds, and what it cannot do.
const LEDGER_LINE: &str = "a ledger: what ran, and each interaction by what it touched and the \
                           hash of what passed; no payload, so it answers `wyrd why` and does \
                           not replay\n";

/// A process recorded through a session, in words: which SDK, and its ceiling, row by
/// row — so a reader never mistakes a process's journal for a run's (§15.4).
fn ceiling_lines(process: &weft_journal::ProcessNote) -> String {
    let mut out = format!(
        "recorded by {} — a process, not a Wyrd run; what this journal holds, and how finely:\n",
        process.sdk
    );
    for row in &process.ceiling {
        let _ = writeln!(out, "  {:<14} {}", row.guarantee, row.granularity);
    }
    out
}

/// A derived journal, in words: the recording it came from and what was left out.
fn derived_line(redaction: &weft_journal::Redaction) -> String {
    format!(
        "derived from {} by `wyrd journal redact`, without the response headers {}\n",
        redaction.from_head,
        redaction.dropped_response_headers.join(", ")
    )
}

// --- wyrd journal redact -------------------------------------------------------------

/// Write a copy of a journal fit to publish to `out`: the same run, with the response
/// headers named in `drop` left out of every recorded response. A broken journal is not
/// copied — what it holds can no longer be vouched for. The flag on the result says
/// whether nothing was written.
pub fn redact_report<W: std::io::Write>(
    path: &str,
    bytes: &[u8],
    drop: &[String],
    out_path: &str,
    out: W,
    json: bool,
) -> (String, bool) {
    let journal = match open(bytes) {
        Ok(journal) => journal,
        Err(broken) => {
            if json {
                let value = json!({
                    "schema": "wyrd.journal.redact.v0",
                    "journal": path,
                    "out": out_path,
                    "ok": false,
                    "broken": broken_json(&broken),
                });
                return (value.to_string(), true);
            }
            return (format!("{path}: broken at {broken}; not copied\n"), true);
        }
    };
    match weft_journal::redact(&journal, drop, out) {
        Ok(done) => {
            if json {
                let value = json!({
                    "schema": "wyrd.journal.redact.v0",
                    "journal": path,
                    "out": out_path,
                    "ok": true,
                    "from_head": done.from_head,
                    "head": done.head,
                    "dropped_response_headers": done.dropped,
                    "responses": done.responses,
                    "headers": done.headers,
                });
                return (value.to_string(), false);
            }
            let text = format!(
                "{out_path}: {path} without {} ({}), left out of {}\nhead {}\nderived from {}\n",
                plural(done.headers, "response header"),
                done.dropped.join(", "),
                plural(done.responses, "recorded response"),
                done.head,
                done.from_head
            );
            (text, false)
        }
        Err(error) => {
            if json {
                let value = json!({
                    "schema": "wyrd.journal.redact.v0",
                    "journal": path,
                    "out": out_path,
                    "ok": false,
                    "error": error.to_string(),
                });
                return (value.to_string(), true);
            }
            (format!("{out_path}: not written: {error}\n"), true)
        }
    }
}

// --- wyrd journal show ---------------------------------------------------------------

/// A time as `2026-11-13 10:42:07 UTC`, from milliseconds since the Unix epoch.
pub(crate) fn utc(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let (days, rest) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Days since the epoch to a civil date (H. Hinnant, "chrono-compatible low-level
    // date algorithms").
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02} UTC",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

/// Microseconds as `+12.3 ms`.
fn elapsed(us: u64) -> String {
    format!("+{}.{} ms", us / 1000, us % 1000 / 100)
}

/// Show what a recorded run was and did. Secret values — environment values, the
/// headers a program sent — are never shown, nor their hashes.
#[must_use]
pub fn show_report(path: &str, bytes: &[u8], json: bool) -> (String, bool) {
    let journal = match open(bytes) {
        Ok(journal) => journal,
        Err(broken) => {
            if json {
                let value = json!({
                    "schema": "wyrd.journal.show.v0",
                    "journal": path,
                    "broken": broken_json(&broken),
                });
                return (value.to_string(), true);
            }
            return (format!("{path}: broken at {broken}; not shown\n"), true);
        }
    };
    if json {
        return (show_json(path, &journal).to_string(), false);
    }
    (show_text(path, &journal), false)
}

fn show_json(path: &str, journal: &Journal) -> Value {
    let header = &journal.header;
    let env: Vec<Value> = header
        .env
        .iter()
        .map(|var| json!({ "name": var.name, "given": var.value.is_some() }))
        .collect();
    let end = journal.end.as_ref().map(|end| {
        json!({
            "status": end.status,
            "value": end.value,
            "error": end.error,
            "output": journal.output(),
            "performances": end.performances,
            "duration_us": end.duration_us,
        })
    });
    json!({
        "schema": "wyrd.journal.show.v0",
        "journal": path,
        "records": journal.records,
        "head": journal.head,
        "complete": journal.end.is_some(),
        "run": {
            "wyrd": header.wyrd,
            "recorded_at_ms": header.recorded_at_ms,
            "program": header.program,
            "entry": header.entry,
            "grants": header.grants,
            "env": env,
            "seed": header.seed,
            "max_steps": header.max_steps,
            "clock": header.clock,
            "cwd": header.cwd,
            "principal": header.principal,
            "credentials": header.credentials,
            "redacted": header.redacted,
            "process": header.process,
            "preview": header.preview,
            "durable": header.durable,
            "ledger": header.ledger,
            "policies": header.policies,
            "labels": header.labels,
            "clearances": header.clearances,
        },
        "in_doubt": journal.in_doubt,
        "resumptions": journal.resumptions,
        "evidence": crate::evidence::cited(&journal.events)
            .iter()
            .map(crate::evidence::cited_json)
            .collect::<Vec<_>>(),
        "events": journal.events.iter().map(|event| shown(event, journal)).collect::<Vec<_>>(),
        "end": end,
    })
}

/// What a durable run's journal says of itself: where it was resumed, and what was in
/// flight if it stopped again (M22).
fn durable_lines(journal: &Journal) -> String {
    let mut out =
        "durable: each act written down before it was made, each record synced\n".to_string();
    for resumed in &journal.resumptions {
        let again = resumed
            .again
            .as_ref()
            .map_or_else(String::new, |again| format!("; made again: {again}"));
        let _ = writeln!(
            out,
            "  resumed at event {}, {} by wyrd {}{again}",
            resumed.at_event,
            utc(resumed.at_ms),
            resumed.wyrd
        );
    }
    if let Some(intent) = &journal.in_doubt {
        let _ = writeln!(
            out,
            "  in flight when it stopped: event {} (`{}`), whether made is not known",
            intent.index, intent.op
        );
    }
    out
}

fn show_text(path: &str, journal: &Journal) -> String {
    let header = &journal.header;
    let mut out = String::new();
    let state = if journal.end.is_some() {
        "intact"
    } else {
        "intact, but the recording stops before the run finished"
    };
    let _ = writeln!(
        out,
        "{path} — {state}, {}, head {}",
        plural(journal.records, "record"),
        &journal.head[..16]
    );
    let _ = writeln!(
        out,
        "recorded {} by wyrd {}, in {}",
        utc(header.recorded_at_ms),
        header.wyrd,
        header.cwd
    );
    if let Some(redaction) = &header.redacted {
        out.push_str(&derived_line(redaction));
    }
    if let Some(process) = &header.process {
        out.push_str(&ceiling_lines(process));
    }
    if header.process.is_some() {
        // A process: its main file is its only identity, and its clock is the real one.
        let _ = writeln!(
            out,
            "program  {}, its main file, by hash {}",
            header.program.path,
            &header.program.source[..16]
        );
        let _ = writeln!(out, "clock    real");
    } else {
        let _ = writeln!(
            out,
            "program  {} ({})",
            header.program.path,
            plural(header.program.definitions.len(), "definition")
        );
        for def in &header.program.definitions {
            let _ = writeln!(
                out,
                "  {:<6} {:<20} {}",
                def.kind,
                def.name,
                &def.hash[..16]
            );
        }
        let clock = if header.clock.real {
            "real".to_string()
        } else {
            format!("virtual, at {} ms", header.clock.start_ms)
        };
        let _ = writeln!(
            out,
            "entry    {} · seed {} · max steps {} · clock {clock}",
            header.entry, header.seed, header.max_steps
        );
    }
    let grants = if header.grants.is_empty() {
        "nothing".to_string()
    } else {
        header.grants.join(", ")
    };
    let _ = writeln!(out, "granted  {grants}");
    if let Some(principal) = &header.principal {
        let _ = writeln!(out, "as       {}", principal.chain);
    }
    kind_lines(&mut out, journal);
    if !header.env.is_empty() {
        let env: Vec<String> = header
            .env
            .iter()
            .map(|var| {
                let how = if var.value.is_some() {
                    "given"
                } else {
                    "passed through"
                };
                format!("{} ({how})", var.name)
            })
            .collect();
        let _ = writeln!(out, "env      {}", env.join(", "));
    }
    out.push_str(&crate::evidence::show_lines(journal));
    show_interactions(&mut out, journal);
    out
}

/// What kind of record it is, where it is not a plain recording: a preview's, a durable
/// run's, a ledger; and the credentials the host attached.
fn kind_lines(out: &mut String, journal: &Journal) {
    let header = &journal.header;
    if let Some(note) = crate::preview::preview_note(journal) {
        let _ = writeln!(out, "{note}");
    }
    if header.durable {
        out.push_str(&durable_lines(journal));
    }
    if header.ledger {
        out.push_str(LEDGER_LINE);
    }
    if let Some(line) = crate::policy::notes_line(&header.policies) {
        let _ = writeln!(out, "held to {}", line.trim_start_matches("policies: "));
    }
    if !header.labels.is_empty() {
        let _ = writeln!(out, "labeled  {}", header.labels.join(", "));
    }
    if !header.clearances.is_empty() {
        let _ = writeln!(out, "cleared  {}", header.clearances.join(", "));
    }
    for note in &header.credentials {
        let _ = writeln!(
            out,
            "credential {}@{} from {} — attached by the host; the program never had it",
            note.header, note.authority, note.env
        );
    }
}

/// What the run did, grouped by the program operation each interaction served, and
/// how it ended.
fn show_interactions(out: &mut String, journal: &Journal) {
    let _ = writeln!(out, "\ninteractions");
    if journal.events.is_empty() {
        let _ = writeln!(out, "  none");
    }
    // Who acted is said where it is someone other than the principal the run acted as.
    let root = journal
        .header
        .principal
        .as_ref()
        .map_or("", |principal| principal.chain.as_str());
    let mut heading = None;
    for event in &journal.events {
        if heading != Some(&event.provenance) {
            let mut provenance = event.provenance.clone();
            if provenance.principal == root {
                provenance.principal.clear();
            }
            let _ = writeln!(out, "  {}", describe_provenance(&provenance));
            heading = Some(&event.provenance);
        }
        let _ = writeln!(
            out,
            "  {:>4}  {:>11}  {}",
            event.index,
            elapsed(event.at_us),
            describe(event, journal)
        );
    }

    match &journal.end {
        // A ledger holds the result and the output by hash.
        Some(end) if journal.header.ledger => {
            let how = match (crate::ledger::returned(end.value.as_ref()), &end.error) {
                (returned, None) if returned == "()" => "ok".to_string(),
                (_, Some(error)) => format!("with an error: {error}"),
                (returned, None) => format!("ok, returning {returned}"),
            };
            let _ = writeln!(
                out,
                "\nended {how}\n  output by hash {} · {}",
                crate::ledger::short(&end.output),
                elapsed(end.duration_us).trim_start_matches('+')
            );
        }
        Some(end) => {
            let lines = journal.output().map_or(0, |lines| lines.len());
            let how = match (&end.value, &end.error) {
                (Some(value), _) if value == &json!({ "kind": "unit" }) => "ok".to_string(),
                (Some(value), _) => format!("ok, returning {value}"),
                (None, Some(error)) => format!("with an error: {error}"),
                (None, None) => end.status.clone(),
            };
            let _ = writeln!(
                out,
                "\nended {how}\n  {} of output · {}",
                plural(lines, "line"),
                elapsed(end.duration_us).trim_start_matches('+')
            );
        }
        None => {
            let _ = writeln!(
                out,
                "\nno end recorded: the run stopped before it could finish recording"
            );
        }
    }
}

// --- wyrd replay ---------------------------------------------------------------------

/// How a replayed program differs from the recorded one, definition by definition.
#[derive(Debug, Default)]
struct Changes {
    /// Name, kind, recorded hash, current hash.
    changed: Vec<(String, String, String, String)>,
    added: Vec<String>,
    removed: Vec<String>,
}

impl Changes {
    fn of(recorded: &[Definition], now: &[Definition]) -> Changes {
        let mut changes = Changes::default();
        for def in now {
            match recorded
                .iter()
                .find(|r| r.name == def.name && r.kind == def.kind)
            {
                Some(before) if before.hash != def.hash => changes.changed.push((
                    def.name.clone(),
                    def.kind.clone(),
                    before.hash.clone(),
                    def.hash.clone(),
                )),
                Some(_) => {}
                None => changes.added.push(def.name.clone()),
            }
        }
        for def in recorded {
            if !now.iter().any(|d| d.name == def.name && d.kind == def.kind) {
                changes.removed.push(def.name.clone());
            }
        }
        changes
    }

    fn is_empty(&self) -> bool {
        self.changed.is_empty() && self.added.is_empty() && self.removed.is_empty()
    }

    fn json(&self) -> Value {
        let changed: Vec<Value> = self
            .changed
            .iter()
            .map(|(name, kind, before, now)| {
                json!({ "name": name, "kind": kind, "recorded": before, "now": now })
            })
            .collect();
        json!({ "changed": changed, "added": self.added, "removed": self.removed })
    }

    /// The differences in words: `` `summarize` changed (3c1f0a2b → 7d2e9b1c)``.
    fn sentence(&self) -> String {
        let mut parts: Vec<String> = self
            .changed
            .iter()
            .map(|(name, _, before, now)| {
                format!("`{name}` changed ({} → {})", &before[..8], &now[..8])
            })
            .collect();
        parts.extend(self.added.iter().map(|name| format!("`{name}` added")));
        parts.extend(self.removed.iter().map(|name| format!("`{name}` removed")));
        parts.join(", ")
    }
}

/// A replay that never started, and why.
fn not_replayed(path: &str, status: &str, reason: &str, json: bool) -> (String, bool) {
    if json {
        let value = json!({
            "schema": "wyrd.replay.v0",
            "journal": path,
            "status": status,
            "reason": reason,
        });
        return (value.to_string(), true);
    }
    (format!("not replayed: {reason}\n"), true)
}

/// Replay a recorded run offline: re-execute the program — the recorded one, or
/// `program` in its place — answering every interaction from the journal, and report
/// whether it made the same interactions, printed the same output, and ended the same
/// way.
#[must_use]
pub fn replay_report(
    path: &str,
    bytes: &[u8],
    program: Option<(&str, &str)>,
    compiled: bool,
    json: bool,
) -> (String, bool) {
    let journal = match open(bytes) {
        Ok(journal) => journal,
        Err(broken) => {
            let reason = format!("the journal is broken at {broken}");
            return not_replayed(path, "broken", &reason, json);
        }
    };
    if let Some(process) = &journal.header.process {
        let reason = format!(
            "`{path}` is the journal of a process recorded by {}, not of a Wyrd run: it \
             replays by running that program again under the SDK, with this journal as its \
             record (`wyrd session --replay {path}`)",
            process.sdk
        );
        return not_replayed(path, "process", &reason, json);
    }
    if journal.header.ledger {
        let reason = format!(
            "`{path}` is a ledger: it holds what ran and the hash of what passed, never what \
             passed, so there is nothing to answer a replay from; a run recorded with \
             `--record` replays"
        );
        return not_replayed(path, "ledger", &reason, json);
    }
    if journal.end.is_none() {
        let reason = "the recording stops before the run finished, so there is no ending to \
                      compare a replay with";
        return not_replayed(path, "incomplete", reason, json);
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
        return not_replayed(path, "rejected", &reason, json);
    }
    let changes = Changes::of(
        &journal.header.program.definitions,
        &definitions(&parsed.module),
    );
    let entry = journal.header.entry.clone();
    let mut config = match run_config(&journal) {
        Ok(config) => config,
        Err(why) => {
            let reason = format!("the recorded configuration cannot be used: {why}");
            return not_replayed(path, "broken", &reason, json);
        }
    };
    config.effect_bound = checked
        .effects_of(&entry)
        .map(|row| row.to_vec().into_iter().collect());
    // Compiled code performs nothing a journal records, so a run replays whichever way
    // its core runs (M20).
    if compiled {
        config.compile = Some(wyrd_native::tiered);
    }

    let missing = wyrd_eval::ungranted(&parsed.module, &entry, &config.grants);
    let (outcome, divergence, answered) = if let Some(first) = missing.first() {
        let divergence = Divergence {
            at: "the start".to_string(),
            recorded: format!("ran under {}", journal.header.grants.join(", ")),
            replayed: format!(
                "asks for `{}: {}`, which the recorded run was not granted",
                first.parameter, first.capability
            ),
        };
        (None, Some(divergence), 0)
    } else {
        let mut host = Replay::new(&journal);
        let outcome = wyrd_eval::run_in_world(&parsed.module, &entry, config, &mut host);
        let divergence = host.finish(&outcome);
        (Some(outcome), divergence, host.answered())
    };

    let status = match (&divergence, changes.is_empty()) {
        (Some(_), _) => "diverged",
        (None, true) => "replayed",
        (None, false) => "matched",
    };
    let report = Replayed {
        path,
        program_path: &program_path,
        journal: &journal,
        changes: &changes,
        outcome: outcome.as_ref(),
        divergence: divergence.as_ref(),
        answered,
        status,
    };
    let text = if json {
        report.json().to_string()
    } else {
        report.text()
    };
    (text, status == "diverged")
}

/// Everything a replay's report says.
struct Replayed<'a> {
    path: &'a str,
    program_path: &'a str,
    journal: &'a Journal,
    changes: &'a Changes,
    outcome: Option<&'a Result<Run, RuntimeError>>,
    divergence: Option<&'a Divergence>,
    answered: usize,
    status: &'a str,
}

impl Replayed<'_> {
    fn json(&self) -> Value {
        let (output, value, error) = match self.outcome {
            Some(Ok(run)) => (run.output.clone(), json!(run.value), Value::Null),
            Some(Err(failure)) => (
                failure.output.clone(),
                Value::Null,
                json!(failure.error.to_string()),
            ),
            None => (Vec::new(), Value::Null, Value::Null),
        };
        let mut program = self.changes.json();
        program["path"] = json!(self.program_path);
        program["recorded"] = json!(self.journal.header.program.path);
        json!({
            "schema": "wyrd.replay.v0",
            "journal": self.path,
            "status": self.status,
            "program": program,
            "divergence": self.divergence,
            "interactions": { "recorded": self.journal.events.len(), "answered": self.answered },
            "output": output,
            "value": value,
            "error": error,
            "native": self.native().map(|native| {
                json!({
                    "calls": native.calls,
                    "called_back": native.called_back,
                    "handed_back": native.handed_back,
                })
            }),
        })
    }

    /// How the replay's calls of compiled code went, if any were made: how many the
    /// compiled code finished, how many expressions it asked the run for, and how many
    /// calls it handed back to the interpreter.
    fn native(&self) -> Option<wyrd_eval::NativeStats> {
        match self.outcome {
            Some(Ok(run)) if run.native.calls + run.native.handed_back > 0 => Some(run.native),
            _ => None,
        }
    }

    fn text(&self) -> String {
        let mut out = String::new();
        let output = match self.outcome {
            Some(Ok(run)) => run.output.as_slice(),
            Some(Err(failure)) => failure.output.as_slice(),
            None => &[],
        };
        for line in output {
            let _ = writeln!(out, "{line}");
        }
        if !output.is_empty() {
            out.push('\n');
        }
        let events = plural(self.journal.events.len(), "interaction");
        match self.divergence {
            Some(divergence) => {
                let _ = writeln!(
                    out,
                    "diverged from {} at {}\n  recorded:  {}\n  this run:  {}",
                    self.path, divergence.at, divergence.recorded, divergence.replayed
                );
            }
            None if self.changes.is_empty() => {
                let _ = writeln!(
                    out,
                    "replayed {}: the same {events}, output, and result as the recorded run",
                    self.path
                );
                if let Some(native) = self.native() {
                    let number = |n: u64| usize::try_from(n).unwrap_or(usize::MAX);
                    let _ = writeln!(
                        out,
                        "  compiled code made {}, asked the run for {}, and handed {} back to \
                         the interpreter",
                        plural(number(native.calls), "call"),
                        plural(number(native.called_back), "expression"),
                        native.handed_back
                    );
                }
            }
            None => {
                let _ = writeln!(
                    out,
                    "matched {} with a changed program: the same {events}, output, and result",
                    self.path
                );
            }
        }
        if !self.changes.is_empty() {
            let _ = writeln!(
                out,
                "the program differs from the recorded one: {}",
                self.changes.sentence()
            );
        }
        out
    }
}

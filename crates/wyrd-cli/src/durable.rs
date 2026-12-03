//! Durable runs (M22, §13.5): `wyrd run --durable`, which journals a run so that it can
//! be resumed where it stops, and `wyrd durable resume`, which resumes it.
//!
//! A durable run's journal is a recording with two more promises. Every record is synced
//! to the disk as it is written, so what the journal holds survives the machine, not only
//! the process. And every act — a write, a request other than GET — is written down as
//! intended before it is made, so a run that stops while one is in flight says which.
//! Resuming runs the program again from its start, on the code its journal pins by hash,
//! answers every interaction the journal holds from it, and then goes on live, in the
//! same journal.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs::{File, OpenOptions};
use std::io::{self, BufWriter, Seek, SeekFrom, Write};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};
use weft_host::RealHost;
use weft_journal::{read_tail, run_config, Header, Intent, Journal, Recorder, Resume, Resumed};
use wyrd_check::Checked;
use wyrd_syntax::ast::{Item, Module};
use wyrd_syntax::diagnostic::codes;
use wyrd_syntax::{parse, Parsed};

use crate::journal::{definitions, plural, recorded_line};
use crate::keys::Keys;
use crate::{outcome_report, run_facts, RunOptions, VERSION};

/// A journal file. A durable run's is synced to the disk at each flush — after each
/// interaction, and after each act's intent — so what it holds survives the machine and
/// not only the process (M22).
pub(crate) struct JournalFile {
    out: BufWriter<File>,
    sync: bool,
}

impl JournalFile {
    pub(crate) fn new(file: File, sync: bool) -> Self {
        JournalFile {
            out: BufWriter::new(file),
            sync,
        }
    }
}

impl Write for JournalFile {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.out.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()?;
        if self.sync {
            self.out.get_ref().sync_data()?;
        }
        Ok(())
    }
}

/// The first `durable fn` that `entry` reaches, if it reaches one: a run of it has to be
/// durable (§13.5).
pub(crate) fn durable_reached<'m>(module: &'m Module, entry: &str) -> Option<&'m str> {
    crate::store::reachable(module, entry)
        .into_iter()
        .find_map(|item| match item {
            Item::Fn { sig, .. } if sig.durable => Some(sig.name.text.as_str()),
            _ => None,
        })
}

/// A run refused for reaching a `durable fn` with no journal to be durable in.
pub(crate) fn not_durable(path: &str, options: &RunOptions, function: &str, json: bool) -> String {
    let message = format!(
        "`{function}` is durable: a run that reaches it is journaled as it goes, so it can \
         be resumed where it stops, and this run has no journal to be durable in"
    );
    let repair = "give the run a journal to be durable in: `--durable run.wyj`";
    if json {
        let mut facts = run_facts(path, options, "refused");
        facts.insert(
            "refusals".into(),
            json!([{
                "code": codes::NOT_DURABLE,
                "message": message,
                "repair": { "description": repair, "flag": "--durable", "value": "run.wyj" },
            }]),
        );
        return Value::Object(facts).to_string();
    }
    format!(
        "not run:\nerror[{}]: {message}\n  repair: {repair}\n",
        codes::NOT_DURABLE
    )
}

/// Why a journal was not resumed, and what the operator can do about it, if anything.
struct NotResumed {
    /// One word for it, in the report's `why`.
    status: &'static str,
    reason: String,
    /// A diagnostic code, the repair in words, and the repair as data.
    repair: Option<(&'static str, String, Value)>,
}

impl NotResumed {
    fn plain(status: &'static str, reason: impl Into<String>) -> Self {
        NotResumed {
            status,
            reason: reason.into(),
            repair: None,
        }
    }

    fn report(&self, path: &str, json: bool) -> (String, i32) {
        // A run that already finished has nothing to resume, and nothing is wrong.
        let code = i32::from(self.status != "finished");
        if json {
            let mut value = json!({
                "schema": "wyrd.run.v0",
                "status": "not-resumed",
                "journal": path,
                "why": self.status,
                "reason": self.reason,
            });
            if let Some((diagnostic, description, fix)) = &self.repair {
                value["code"] = json!(diagnostic);
                let mut repair = json!({ "description": description });
                if let (Some(repair), Some(fix)) = (repair.as_object_mut(), fix.as_object()) {
                    repair.extend(fix.clone());
                }
                value["repair"] = repair;
            }
            return (value.to_string(), code);
        }
        let mut out = format!("not resumed — {}\n", self.reason);
        if let Some((diagnostic, description, _)) = &self.repair {
            let _ = writeln!(out, "error[{diagnostic}]\n  repair: {description}");
        }
        (out, code)
    }
}

/// An act that was in flight, in words.
fn in_flight(intent: &Intent) -> String {
    let arg = |key: &str| intent.args.get(key).and_then(Value::as_str).unwrap_or("?");
    match intent.op.as_str() {
        "fs.write" => format!("writing `{}`", arg("real")),
        "http" => format!("sending `{} {}`", arg("method"), arg("url")),
        op => format!("`{op}`"),
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
        })
}

/// `wyrd durable resume`: resume the durable run the journal at `path` holds, from where
/// it stopped. `again` sends a request that was in flight when it stopped again;
/// `compiled` runs the module's functions as compiled code (M20). Gives back the report
/// and an exit code: the run's own, or 1 for a journal not resumed.
///
/// A run that sealed payloads (M35) goes on only with its key, found in `keys`: what it
/// seals from here on is under the same key, and a run that had sealed nothing yet makes
/// its key there if it comes to.
#[must_use]
pub fn resume_report(
    path: &str,
    again: bool,
    compiled: bool,
    keys: &Keys,
    json: bool,
) -> (String, i32) {
    match resume(path, again, compiled, keys, json) {
        Ok(report) => report,
        Err(not) => not.report(path, json),
    }
}

/// The checks a journal passes before it is resumed, and the act in doubt, if one is,
/// as the resumption will write it down.
fn resumable(
    path: &str,
    journal: &weft_journal::Journal,
    again: bool,
) -> Result<Option<String>, NotResumed> {
    let header = &journal.header;
    if header.process.is_some() {
        return Err(NotResumed::plain(
            "process",
            "it is the journal of a process, which resumes by running that program again \
             under its SDK",
        ));
    }
    if header.ledger {
        return Err(NotResumed::plain(
            "ledger",
            "it is a ledger: it holds the hash of what passed, never what passed, so there \
             is nothing to go on from. A run recorded with `--durable` can be resumed",
        ));
    }
    if !header.durable {
        return Err(NotResumed::plain(
            "not-durable",
            "it is a recording, not a durable run's journal: its acts were not written down \
             before they were made, so one in flight when it stopped could not be told from \
             one never made. A run recorded with `--durable` can be resumed",
        ));
    }
    if let Some(end) = &journal.end {
        return Err(NotResumed::plain(
            "finished",
            format!(
                "nothing to resume: the run finished ({}); `wyrd replay {path}` runs it again \
                 offline",
                end.status
            ),
        ));
    }
    // It resumes from where it ran, so its paths lead where they led.
    let here = std::env::current_dir().and_then(std::fs::canonicalize);
    let there = std::fs::canonicalize(&header.cwd);
    if !matches!((&here, &there), (Ok(here), Ok(there)) if here == there) {
        return Err(NotResumed {
            status: "elsewhere",
            reason: format!(
                "the run ran in `{}`, and resumed from anywhere else its paths would lead \
                 elsewhere",
                header.cwd
            ),
            repair: Some((
                codes::RESUMED_ELSEWHERE,
                format!("resume it from `{}`", header.cwd),
                json!({ "cd": header.cwd }),
            )),
        });
    }
    match &journal.in_doubt {
        None => Ok(None),
        // Writing the same text to the same file twice leaves what writing it once does.
        Some(intent) if intent.op == "fs.write" => Ok(Some(format!(
            "{}, which is the same made twice",
            in_flight(intent)
        ))),
        Some(intent) if again => Ok(Some(format!(
            "{}, sent again as the operator said to",
            in_flight(intent)
        ))),
        Some(intent) => Err(NotResumed {
            status: "in-doubt",
            reason: format!(
                "the run stopped while {}, and whether that arrived is not known",
                in_flight(intent)
            ),
            repair: Some((
                codes::IN_DOUBT,
                "check the far side; to send it again, resume with `--again`".to_string(),
                json!({ "flag": "--again" }),
            )),
        }),
    }
}

/// The journal at `path`, and how much of it is whole: a line the run was writing when it
/// stopped is not a record, and is dropped.
fn read_journal(path: &str) -> Result<(Journal, usize), NotResumed> {
    let unread =
        |e: io::Error| NotResumed::plain("missing", format!("`{path}` could not be read: {e}"));
    let bytes = std::fs::read(path).map_err(unread)?;
    let text = std::str::from_utf8(&bytes)
        .map_err(|_| NotResumed::plain("broken", "the journal is not UTF-8 text"))?;
    read_tail(text).map_err(|broken| {
        if broken.rule == weft_journal::Rule::NoHeader {
            // The header is written before the run begins.
            return NotResumed::plain(
                "unstarted",
                "the run stopped before it began, and did nothing: run it again",
            );
        }
        NotResumed::plain("broken", format!("the journal is broken at {broken}"))
    })
}

/// The code the run started with, as its journal holds it: checked again, and held to
/// the hashes the journal pins (§13.5).
fn pinned(journal: &Journal, source: &str) -> Result<(Parsed, Checked), NotResumed> {
    let parsed = parse(source);
    let checked = wyrd_check::check_module(&parsed.module);
    if parsed.has_errors() || checked.has_errors() {
        return Err(NotResumed::plain(
            "rejected",
            "the program it recorded is rejected by this toolchain's checker",
        ));
    }
    if definitions(&parsed.module) != journal.header.program.definitions {
        return Err(NotResumed::plain(
            "changed",
            format!(
                "this toolchain hashes the recorded program differently from the one that \
                 recorded it (wyrd {}): resume it with that one",
                journal.header.wyrd
            ),
        ));
    }
    Ok((parsed, checked))
}

/// The world, as the run had it: the credentials it attached, read again.
fn world(header: &Header) -> Result<RealHost, NotResumed> {
    let specs: Vec<String> = header
        .credentials
        .iter()
        .map(|note| format!("{}@{}={}", note.header, note.authority, note.env))
        .collect();
    let (credentials, _) = crate::credentials(&specs, &BTreeMap::new()).map_err(|why| {
        NotResumed::plain(
            "credential",
            format!("{why}: the run attached it, so resuming it needs it too"),
        )
    })?;
    let host = RealHost::new()
        .map_err(|e| NotResumed::plain("missing", format!("finding the current directory: {e}")))?;
    Ok(host.with_credentials(credentials))
}

/// The journal, open to go on with, without what was being written when the run stopped.
fn reopened(path: &str, kept: usize) -> Result<File, NotResumed> {
    let mut file = OpenOptions::new()
        .write(true)
        .open(path)
        .map_err(|e| unwritable(path, &e))?;
    file.set_len(u64::try_from(kept).unwrap_or(u64::MAX))
        .map_err(|e| unwritable(path, &e))?;
    file.seek(SeekFrom::End(0))
        .map_err(|e| unwritable(path, &e))?;
    Ok(file)
}

fn unwritable(path: &str, e: &io::Error) -> NotResumed {
    NotResumed::plain("unwritable", format!("`{path}` could not be written: {e}"))
}

/// What a resumed run runs under, as its report says it: what the journal at `path`
/// recorded in its header, read into `config`.
fn recorded_options<'a>(
    header: &'a Header,
    config: &wyrd_eval::RunConfig,
    path: &str,
) -> RunOptions<'a> {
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
    options.record = Some(path.into());
    options.durable = true;
    options
}

fn resume(
    path: &str,
    again: bool,
    compiled: bool,
    keys: &Keys,
    json: bool,
) -> Result<(String, i32), NotResumed> {
    let (mut journal, kept) = read_journal(path)?;
    let again_note = resumable(path, &journal, again)?;
    // What the run sealed is read with its key, or the run does not go on (M35).
    let sealing = crate::journal::Sealing::of(&mut journal, keys);
    if let Some((why, _)) = sealing.locked(&journal, keys) {
        return Err(NotResumed::plain("sealed", why));
    }
    let keys = keys.fresh();
    let header = &journal.header;
    let source = journal.source().unwrap_or_default().to_string();
    let (parsed, checked) = pinned(&journal, &source)?;
    let mut config = run_config(&journal).map_err(|why| {
        NotResumed::plain(
            "broken",
            format!("the recorded configuration cannot be used: {why}"),
        )
    })?;
    config.effect_bound = checked
        .effects_of(&header.entry)
        .map(|row| row.to_vec().into_iter().collect());
    let mut options = recorded_options(header, &config, path);
    if compiled {
        config.compile = Some(wyrd_native::tiered);
        let native = wyrd_native::compile(&parsed.module)
            .map_err(|why| NotResumed::plain("uncompiled", why))?;
        let report = native.report();
        options.compiled = Some((report.iter().filter(|f| f.native).count(), report.len()));
    }

    let host = world(header)?;
    let file = reopened(path, kept)?;
    let at_ms = now_ms();
    let recorder = Recorder::resume(host, JournalFile::new(file, true), &journal, at_ms)
        .map_err(|e| unwritable(path, &e))?;
    // A journal that names a key goes on under it. One that names none yet is given
    // where to make one.
    let recorder = crate::keys::lend(recorder, Some(&keys));
    let resumed = Resumed {
        at_event: journal.events.len(),
        at_ms,
        wyrd: VERSION.to_string(),
        again: again_note.clone(),
    };
    let mut resume = Resume::new(&journal, recorder, resumed);
    let outcome = wyrd_eval::run_in_world(&parsed.module, &header.entry, config, &mut resume);
    let (_, resumption) = resume.finish(&outcome).map_err(|e| {
        NotResumed::plain(
            "unwritten",
            format!("the journal could not be completed: {e}"),
        )
    })?;
    if let Some(parted) = &resumption.parted {
        return Err(NotResumed::plain(
            "parted",
            format!(
                "the resumed run parted from its journal at {}: the journal holds {}, and \
                 this run asked for {}. Nothing new was made, and the journal is as it was",
                parted.at, parted.recorded, parted.replayed
            ),
        ));
    }
    let Some(summary) = resumption.recorded else {
        return Err(NotResumed::plain("unwritten", "the journal has no end"));
    };

    let (report, failed) = outcome_report(&header.program.path, &source, &options, &outcome, json);
    let live = summary.events.saturating_sub(resumption.answered);
    // The key the journal named when the run stopped, or the one made as it went on.
    let key = match &journal.key {
        Some(id) => Some(keys.named(id)),
        None => keys.made(),
    };
    if json {
        let mut facts = match serde_json::from_str(&report) {
            Ok(Value::Object(facts)) => facts,
            _ => run_facts(&header.program.path, &options, "error"),
        };
        facts.insert(
            "durable".into(),
            json!({
                "journal": path,
                "resumed_at": journal.events.len(),
                "answered": resumption.answered,
                "live": live,
                "again": again_note,
                "records": summary.records,
                "events": summary.events,
                "head": summary.head,
            }),
        );
        let report = crate::keys::under_key(Value::Object(facts).to_string(), true, key);
        return Ok((report, i32::from(failed)));
    }
    let mut out = report;
    let _ = writeln!(
        out,
        "resumed {path} at event {}: {} answered from its journal, {live} made live",
        journal.events.len(),
        plural(resumption.answered, "interaction")
    );
    if let Some(again) = &again_note {
        let _ = writeln!(out, "  in flight when it stopped, and made again: {again}");
    }
    let _ = writeln!(out, "{}", recorded_line(Path::new(path), &summary));
    let out = crate::keys::under_key(out, false, key);
    Ok((out, i32::from(failed)))
}

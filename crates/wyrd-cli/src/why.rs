//! `wyrd why`: the causal answer, at run level (§13.1; the flagship's fifth beat). For
//! an output of a recorded run — a file it wrote, any interaction, or its result — what
//! could have produced it: the interaction and the bytes it carried, by hash; the code —
//! the calls that led to it and every definition that had run before it, each with its
//! content hash and, from the store, its author and the instruction it was written
//! against; the authority, from the operator's grant down, and the principal it acted
//! as; every observation the run made before it — what it read, and what each model it
//! asked answered — every declassification it made before it, with its reason (M32);
//! and what the run was pinned to.
//!
//! An upper bound, and the report says so: everything listed *could* have contributed.
//! Which of it actually did is a question about values, and needs labels (Phase 4).

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::Path;

use serde_json::{json, Value};
use weft_journal::{blob_hash, describe, describe_provenance, is_keyed, shown, Event, Journal};
use wyrd_store::authorship::{Admission, Log};

use crate::journal::{open, plural, returned_json};
use crate::keys::Keys;

/// What `wyrd why` is asked about.
#[derive(Clone, Copy, Debug)]
pub enum Asked<'a> {
    /// A file the run wrote: as the program named it, or where it is.
    Output(&'a str),
    /// One interaction, by its index.
    Event(usize),
    /// The run's result: its value and its printed output.
    Result,
}

/// The interactions that observe the world, rather than act on it or find their way. A
/// citation is one: the run had a file, by hash (M31.6).
const OBSERVATIONS: &[&str] = &[
    "fs.read",
    "fs.list",
    "fs.exists",
    "http",
    "model",
    "env",
    "clock",
    "tool",
    "cite",
];

/// The operation a declassification is recorded as (M32).
const DECLASSIFY: &str = "declassify";

/// What the report says of its own reach (§11.1): stated in every answer.
const GRANULARITY: &str = "run-level: the code and observations listed are everything that \
                           could have contributed — an upper bound. Which of them actually did \
                           is a question about values, and needs labels (Phase 4).";

/// The store a report reads authors from.
enum Store {
    None,
    Read(Log),
    Broken(String),
}

/// A definition that ran before the output: where it first ran, and who wrote it.
struct Ran<'j> {
    name: String,
    kind: Option<String>,
    hash: Option<String>,
    /// The first interaction it ran before; `None` when it ran after the last one.
    first: Option<usize>,
    admission: Option<&'j Admission>,
}

/// Answer `wyrd why` about `asked` in the journal `bytes`, with authors from the store's
/// log `store` (the text of `<store_dir>/store.wys`, if there is one). The flag on the
/// result says whether it was refused. A result that was sealed (M35) is shown where the
/// run's key is in `keys`, and said to be sealed where it is not.
#[must_use]
pub fn why_report(
    path: &str,
    bytes: &[u8],
    asked: Asked<'_>,
    store: Option<&str>,
    store_dir: &str,
    keys: &Keys,
    json: bool,
) -> (String, bool) {
    let mut journal = match open(bytes) {
        Ok(journal) => journal,
        Err(broken) => {
            let reason =
                format!("the journal is broken at {broken}; nothing in it can be vouched for");
            return refuse(path, &reason, None, json);
        }
    };
    // An answer says what is known without the key, so a key that is not at hand, or is
    // not this file's, is no refusal.
    let _ = keys.open(&mut journal);
    let store = match store.map(Log::read) {
        None => Store::None,
        Some(Ok(log)) => Store::Read(log),
        Some(Err(broken)) => Store::Broken(broken.to_string()),
    };
    let target = match locate(&journal, asked) {
        Ok(target) => target,
        Err(why) => return refuse(path, &why, Some(&journal), json),
    };
    let answer = Answer::of(&journal, target, &store);
    if json {
        (
            answer.json(path, asked, &store, store_dir).to_string(),
            false,
        )
    } else {
        (answer.text(path, asked, &store, store_dir), false)
    }
}

/// Answer `wyrd why` from the ledgers in `dir`, the newest first (M28). For a file, the
/// answer is the run whose last write of it left it as it is now, by hash; when it has
/// changed since every run that wrote it, the newest run that wrote it, and the answer
/// says the file has changed. For an interaction or the result, the newest run.
///
/// A write that carried a label is in its ledger by a keyed hash (M35), and the file is
/// held to it with the run's key, from `keys`. Where the key is not there, whether the
/// file is as that run left it cannot be told, and the answer says so.
#[must_use]
pub fn from_ledgers(
    dir: &Path,
    asked: Asked<'_>,
    store: Option<&str>,
    store_dir: &str,
    keys: &Keys,
    json: bool,
) -> (String, bool) {
    let shown_dir = dir.display().to_string();
    let ledgers = crate::ledger::newest_first(dir);
    let Asked::Output(file) = asked else {
        let Some(newest) = ledgers.first() else {
            return refuse(&shown_dir, &no_ledgers(dir), None, json);
        };
        return match std::fs::read(newest) {
            Ok(bytes) => why_report(
                &newest.display().to_string(),
                &bytes,
                asked,
                store,
                store_dir,
                keys,
                json,
            ),
            Err(e) => refuse(
                &newest.display().to_string(),
                &format!("the ledger could not be read: {e}"),
                None,
                json,
            ),
        };
    };
    // What the file holds now, to be named as a ledger names what was written.
    let now = std::fs::read_to_string(file).ok();
    // The newest run that wrote the file, and whether what it wrote can be held to the
    // file at all.
    let mut newest_writer: Option<(String, Vec<u8>, Option<&'static str>)> = None;
    for ledger in &ledgers {
        let Ok(bytes) = std::fs::read(ledger) else {
            continue;
        };
        // A ledger that is broken vouches for nothing.
        let Ok(journal) = open(&bytes) else {
            continue;
        };
        let Ok(Some(index)) = locate(&journal, asked) else {
            continue;
        };
        let wrote = journal.events[index].args["text"].as_str();
        let same = now
            .as_deref()
            .zip(wrote)
            .map(|(now, wrote)| same_text(&journal, keys, now, wrote));
        let path = ledger.display().to_string();
        if same == Some(Some(true)) {
            let found = Found {
                file,
                ledgers: ledgers.len(),
                state: "as-written",
            };
            return found.add(
                why_report(&path, &bytes, asked, store, store_dir, keys, json),
                json,
            );
        }
        if newest_writer.is_none() {
            // Why what it wrote cannot be held to the file, where it cannot: its key is
            // not at hand, or was destroyed.
            let untold = (same == Some(None)).then(|| {
                if keys.gone(&journal).is_some() {
                    "shredded"
                } else {
                    "sealed"
                }
            });
            newest_writer = Some((path, bytes, untold));
        }
    }
    match newest_writer {
        Some((path, bytes, untold)) => {
            let found = Found {
                file,
                ledgers: ledgers.len(),
                state: match (&now, untold) {
                    (None, _) => "missing",
                    (Some(_), Some(untold)) => untold,
                    (Some(_), None) => "changed",
                },
            };
            found.add(
                why_report(&path, &bytes, asked, store, store_dir, keys, json),
                json,
            )
        }
        None if ledgers.is_empty() => refuse(&shown_dir, &no_ledgers(dir), None, json),
        None => {
            let reason = format!(
                "no run in the {} in `{shown_dir}` wrote `{file}`",
                plural(ledgers.len(), "ledger")
            );
            refuse(&shown_dir, &reason, None, json)
        }
    }
}

/// Whether `now`, a file's text, is what a ledger says a run wrote, by the name `wrote`.
/// `None` where it cannot be told: the write carried a label, so it is named by a keyed
/// hash (M35), and the run's key is not in `keys`, or was destroyed.
fn same_text(ledger: &Journal, keys: &Keys, now: &str, wrote: &str) -> Option<bool> {
    if !is_keyed(wrote) {
        return Some(blob_hash(now) == wrote);
    }
    // A ledger whose key was destroyed is not read with one, whatever is in `keys`.
    if keys.gone(ledger).is_some() {
        return None;
    }
    let sealer = keys.find(ledger.key.as_deref()?).ok()??;
    Some(sealer.name(now) == wrote)
}

/// Why there is nothing to ask.
fn no_ledgers(dir: &Path) -> String {
    format!(
        "no journal was named, and there is no ledger in `{}`: name one, or ask in the \
         directory the run was made from, where every run writes a ledger unless told not to",
        dir.display()
    )
}

/// How a search of the ledgers found the run it answers from.
struct Found<'a> {
    file: &'a str,
    /// How many ledgers there were to search.
    ledgers: usize,
    /// `as-written`: the file holds what this run wrote. `changed`: it holds something
    /// else now. `missing`: it is not there, or is not text. `sealed`: what this run
    /// wrote is named by a keyed hash, and its key is not at hand, so which of the first
    /// two it is cannot be told (M35). `shredded`: the same, and the key was destroyed.
    state: &'static str,
}

impl Found<'_> {
    /// Add to an answer how its run was found.
    fn add(&self, (report, failed): (String, bool), json: bool) -> (String, bool) {
        if json {
            if let Ok(Value::Object(mut facts)) = serde_json::from_str(&report) {
                facts.insert(
                    "found".into(),
                    json!({ "ledgers": self.ledgers, "file": self.state }),
                );
                return (Value::Object(facts).to_string(), failed);
            }
            return (report, failed);
        }
        let how = match self.state {
            "as-written" => format!(
                "the newest of {} whose write left `{}` as it is now, by hash",
                plural(self.ledgers, "ledger"),
                self.file
            ),
            "changed" => format!(
                "the newest of {} that wrote `{}`; it has changed since: what it holds now \
                 is not what this run wrote",
                plural(self.ledgers, "ledger"),
                self.file
            ),
            "sealed" => format!(
                "the newest of {} that wrote `{}`; what it wrote carried a label, so its \
                 ledger names it by a keyed hash, and the run's key is not at hand: whether \
                 the file is as this run left it cannot be told (`--keys <dir>` names the \
                 directory that holds the key)",
                plural(self.ledgers, "ledger"),
                self.file
            ),
            "shredded" => format!(
                "the newest of {} that wrote `{}`; what it wrote carried a label, so its \
                 ledger names it by a keyed hash, and the run's key was destroyed: whether \
                 the file is as this run left it cannot be told",
                plural(self.ledgers, "ledger"),
                self.file
            ),
            _ => format!(
                "the newest of {} that wrote `{}`; it is not there now",
                plural(self.ledgers, "ledger"),
                self.file
            ),
        };
        (format!("from the ledgers: {how}\n{report}"), failed)
    }
}

/// The interaction asked about, or `None` for the run's result.
fn locate(journal: &Journal, asked: Asked<'_>) -> Result<Option<usize>, String> {
    match asked {
        Asked::Event(index) if index < journal.events.len() => Ok(Some(index)),
        Asked::Event(index) => Err(format!(
            "the run made {}, numbered from 0; it made no interaction {index}",
            plural(journal.events.len(), "interaction")
        )),
        Asked::Result if journal.end.is_some() => Ok(None),
        Asked::Result => {
            Err("the recording stops before the run finished, so there is no result".to_string())
        }
        Asked::Output(file) => {
            let wanted = normal(file);
            journal
                .events
                .iter()
                .rev()
                .find(|event| {
                    event.op == "fs.write"
                        && (normal(&event.provenance.target) == wanted || {
                            let real = normal(event.args["real"].as_str().unwrap_or_default());
                            real == wanted || real.ends_with(&format!("/{wanted}"))
                        })
                })
                .map(|event| Some(event.index))
                .ok_or_else(|| format!("the run wrote no file `{file}`"))
        }
    }
}

/// A path to compare: forward slashes, no `\\?\` or `./` in front, and in one case, as
/// the filesystems it comes from compare them.
fn normal(path: &str) -> String {
    let path = path
        .strip_prefix(r"\\?\")
        .unwrap_or(path)
        .replace('\\', "/");
    path.strip_prefix("./").unwrap_or(&path).to_lowercase()
}

/// The outputs a run did produce: what a refusal offers in place of the one asked for.
fn produced(journal: &Journal) -> Value {
    let mut files: Vec<&str> = Vec::new();
    for event in &journal.events {
        if event.op == "fs.write" && !files.contains(&event.provenance.target.as_str()) {
            files.push(&event.provenance.target);
        }
    }
    json!({
        "files": files,
        "interactions": journal.events.len(),
        "result": journal.end.is_some(),
    })
}

fn refuse(path: &str, reason: &str, journal: Option<&Journal>, json: bool) -> (String, bool) {
    let outputs = journal.map(produced);
    let repair = outputs.as_ref().map(|outputs| {
        match outputs["files"].as_array().and_then(|files| files.first()) {
            Some(file) => format!(
                "wyrd why {path} --output {}",
                file.as_str().unwrap_or_default()
            ),
            None if outputs["result"] == true => format!("wyrd why {path} --result"),
            None => format!("wyrd journal show {path}"),
        }
    });
    if json {
        let value = json!({
            "schema": "wyrd.why.v0",
            "journal": path,
            "refused": reason,
            "outputs": outputs,
            "repair": repair,
        });
        return (value.to_string(), true);
    }
    let mut out = format!("{path}: no answer: {reason}\n");
    if let Some(outputs) = outputs {
        let files: Vec<&str> = outputs["files"]
            .as_array()
            .map(|files| files.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        if !files.is_empty() {
            let _ = writeln!(out, "it wrote: {}", files.join(", "));
        }
        let _ = writeln!(
            out,
            "it made {}{}",
            plural(
                usize::try_from(outputs["interactions"].as_u64().unwrap_or(0))
                    .unwrap_or(usize::MAX),
                "interaction"
            ),
            if outputs["result"] == true {
                ", and has a result"
            } else {
                ""
            }
        );
    }
    if let Some(repair) = repair {
        let _ = writeln!(out, "repair: {repair}");
    }
    (out, true)
}

/// Everything the report states, worked out once for both of its faces.
struct Answer<'j> {
    journal: &'j Journal,
    event: Option<&'j Event>,
    calls: Vec<String>,
    ran: Vec<Ran<'j>>,
    /// Whether the journal recorded what ran; if not, every definition is listed.
    recorded: bool,
    observations: Vec<&'j Event>,
    /// The declassifications the run made before the output (M32): what had labels
    /// taken off before it, by what authority, and why.
    declassified: Vec<&'j Event>,
}

impl<'j> Answer<'j> {
    fn of(journal: &'j Journal, target: Option<usize>, store: &'j Store) -> Self {
        let event = target.map(|index| &journal.events[index]);
        let before: &[Event] = match target {
            Some(index) => &journal.events[..=index],
            None => &journal.events,
        };
        let mut seen = BTreeSet::new();
        let mut names: Vec<(String, Option<usize>)> = Vec::new();
        for each in before {
            for name in &each.provenance.ran {
                if seen.insert(name.clone()) {
                    names.push((name.clone(), Some(each.index)));
                }
            }
        }
        if target.is_none() {
            if let Some(end) = &journal.end {
                for name in &end.ran {
                    if seen.insert(name.clone()) {
                        names.push((name.clone(), None));
                    }
                }
            }
        }
        let process = journal.header.process.is_some();
        let recorded = journal
            .events
            .iter()
            .any(|e| !e.provenance.ran.is_empty() || !e.provenance.calls.is_empty())
            || journal.end.as_ref().is_some_and(|end| !end.ran.is_empty());
        if !recorded && !process {
            // A journal recorded before calls were: every definition could have run.
            names = journal
                .header
                .program
                .definitions
                .iter()
                .map(|definition| (definition.name.clone(), None))
                .collect();
        }
        let log = match store {
            Store::Read(log) => Some(log),
            Store::None | Store::Broken(_) => None,
        };
        let ran = names
            .into_iter()
            .map(|(name, first)| {
                let definition = journal
                    .header
                    .program
                    .definitions
                    .iter()
                    .find(|definition| definition.name == name);
                let hash = definition.map(|definition| definition.hash.clone());
                Ran {
                    kind: definition.map(|definition| definition.kind.clone()),
                    admission: hash
                        .as_deref()
                        .and_then(|hash| log.and_then(|log| log.latest(hash))),
                    hash,
                    name,
                    first,
                }
            })
            .collect();
        let observations = journal
            .events
            .iter()
            .filter(|each| target.is_none_or(|index| each.index < index))
            .filter(|each| OBSERVATIONS.contains(&each.op.as_str()))
            .collect();
        let declassified = journal
            .events
            .iter()
            .filter(|each| target.is_none_or(|index| each.index < index))
            .filter(|each| each.op == DECLASSIFY)
            .collect();
        Answer {
            journal,
            event,
            calls: event
                .map(|event| event.provenance.calls.clone())
                .unwrap_or_default(),
            ran,
            recorded: recorded || process,
            observations,
            declassified,
        }
    }

    fn principal(&self) -> String {
        match self.event {
            Some(event) if !event.provenance.principal.is_empty() => {
                event.provenance.principal.clone()
            }
            _ => self
                .journal
                .header
                .principal
                .as_ref()
                .map_or_else(|| wyrd_eval::OPERATOR.to_string(), |p| p.chain.clone()),
        }
    }

    fn json(&self, path: &str, asked: Asked<'_>, store: &Store, store_dir: &str) -> Value {
        let header = &self.journal.header;
        let asked = match asked {
            Asked::Output(file) => json!({ "output": file }),
            Asked::Event(index) => json!({ "event": index }),
            Asked::Result => json!({ "result": true }),
        };
        let definitions: Vec<Value> = self
            .ran
            .iter()
            .map(|ran| {
                let admission = ran.admission;
                json!({
                    "kind": ran.kind,
                    "name": ran.name,
                    "hash": ran.hash,
                    "first_ran_before": ran.first,
                    "on_record": admission.is_some(),
                    "author": admission.map(|a| &a.author.chain),
                    "author_id": admission.map(|a| &a.author.id),
                    "instruction": admission.and_then(|a| a.instruction.as_ref()),
                    "how": admission.map(|a| &a.how),
                    "obligations": admission.and_then(|a| a.obligations.as_ref()),
                })
            })
            .collect();
        let result = match (self.event, &self.journal.end) {
            (None, Some(end)) => json!({
                "status": end.status,
                "value": returned_json(self.journal),
                "error": end.error,
                "output": self.journal.output(),
                "output_hash": end.output,
            }),
            _ => Value::Null,
        };
        let mut answer = json!({
            "schema": "wyrd.why.v0",
            "journal": path,
            "ledger": header.ledger,
            "head": self.journal.head,
            "asked": asked,
            "interaction": self.event.map(|event| shown(event, self.journal)),
            "result": result,
            "code": {
                "process": header.process.is_some(),
                "calls": self.calls,
                "recorded": self.recorded,
                "definitions": definitions,
                "program": header.program.path,
                "source": header.program.source,
            },
            "authority": {
                "lineage": self.event.map(|event| event.provenance.authority.clone()).unwrap_or_default(),
                "principal": self.principal(),
                "policies": crate::policy::notes_json(&header.policies),
            },
            "observations": self.observations.iter().map(|each| shown(each, self.journal)).collect::<Vec<_>>(),
            "models": self.models().iter().map(ModelCalled::json).collect::<Vec<_>>(),
            "evidence": crate::evidence::cited(self.observations.iter().copied())
                .iter()
                .map(crate::evidence::cited_json)
                .collect::<Vec<_>>(),
            "pinned": {
                "program": header.program.path,
                "source": header.program.source,
                "entry": header.entry,
                "seed": header.seed,
                "clock": header.clock,
                "grants": header.grants,
                "principal": header.principal.as_ref().map(|p| &p.chain),
                "credentials": header.credentials,
            },
            "store": store_json(store, store_dir),
            "granularity": GRANULARITY,
        });
        // Said only of a run that declassified: each one, with the labels it took off,
        // those it left, its reason, and the authority and principal it was made under.
        if !self.declassified.is_empty() {
            answer["declassifications"] = self
                .declassified
                .iter()
                .map(|each| shown(each, self.journal))
                .collect();
        }
        answer
    }

    fn text(&self, path: &str, asked: Asked<'_>, store: &Store, store_dir: &str) -> String {
        let mut out = String::new();
        let what = match (asked, self.event) {
            (Asked::Output(file), Some(event)) => {
                format!("why `{file}` — written at interaction {}", event.index)
            }
            (_, Some(event)) => format!("why interaction {}", event.index),
            (_, None) => "why the run's result".to_string(),
        };
        let _ = writeln!(out, "{what}, in {path} (head {})", &self.journal.head[..16]);
        self.text_target(&mut out);
        self.text_code(&mut out, store);
        self.text_authority(&mut out);
        self.text_observed(&mut out);
        self.text_declassified(&mut out);
        self.text_pinned(&mut out, store, store_dir);
        let _ = writeln!(out, "\n{GRANULARITY}");
        out
    }

    /// The interaction asked about, or how the run ended.
    fn text_target(&self, out: &mut String) {
        match (self.event, &self.journal.end) {
            (Some(event), _) => {
                let _ = writeln!(out, "\nthe interaction");
                let _ = writeln!(
                    out,
                    "  {:>3}  {}",
                    event.index,
                    describe(event, self.journal)
                );
                let _ = writeln!(out, "       for {}", describe_provenance(&event.provenance));
            }
            // A ledger holds the result by hash: what it was, not what it said.
            (None, Some(end)) if self.journal.header.ledger => {
                let ending = match end.status.as_str() {
                    "ok" => format!("returned {}", crate::ledger::returned(end.value.as_ref())),
                    _ => format!("stopped: {}", end.error.as_deref().unwrap_or_default()),
                };
                let _ = writeln!(out, "\nthe result");
                let _ = writeln!(
                    out,
                    "  {ending}; what it printed, {}",
                    crate::ledger::by_hash(&end.output)
                );
            }
            (None, Some(end)) => {
                // What a run that sealed payloads returned and printed is sealed too, and
                // is read only with its key (M35).
                let locked = self.journal.locked();
                let ending = match end.status.as_str() {
                    "ok" if locked && end.value.is_some() => {
                        "returned a value that is sealed".to_string()
                    }
                    "ok" => format!(
                        "returned {}",
                        self.journal
                            .value()
                            .map_or_else(|| "nothing".to_string(), |value| value.to_string())
                    ),
                    _ => format!("stopped: {}", end.error.as_deref().unwrap_or_default()),
                };
                let printed = match self.journal.output() {
                    Some(output) => format!("printed {}", plural(output.len(), "line")),
                    None if locked => "what it printed is sealed".to_string(),
                    None => "printed 0 lines".to_string(),
                };
                let _ = writeln!(out, "\nthe result");
                let _ = writeln!(out, "  {ending}; {printed}");
            }
            (None, None) => {}
        }
    }

    /// The calls that led here, and every definition that ran before it, with its
    /// author from the store.
    fn text_code(&self, out: &mut String, store: &Store) {
        let header = &self.journal.header;
        let _ = writeln!(out, "\nthe code");
        if header.process.is_some() {
            let _ = writeln!(
                out,
                "  a process: its code is its main file, {}, by hash {} — what ran inside it \
                 is its own (§15.4)",
                header.program.path,
                &header.program.source[..16]
            );
            return;
        }
        if !self.calls.is_empty() {
            let _ = writeln!(out, "  called from  {}", self.calls.join(" → "));
        }
        if !self.recorded {
            let _ = writeln!(
                out,
                "  this journal predates recorded calls: every definition of the program is \
                 listed, not only the ones that ran"
            );
        }
        let _ = writeln!(out, "  {} before it:", plural(self.ran.len(), "definition"));
        for ran in &self.ran {
            let hash = ran
                .hash
                .as_deref()
                .map_or("(not in the program)", |hash| &hash[..16]);
            let when = match ran.first {
                Some(index) => format!("by interaction {index}"),
                None if self.recorded => "after the last interaction".to_string(),
                None => String::new(),
            };
            let _ = writeln!(
                out,
                "    {:<6} {:<18} {}  {:<26} {}",
                ran.kind.as_deref().unwrap_or("fn"),
                ran.name,
                hash,
                when,
                author_of(ran, store)
            );
        }
    }

    /// The capability's lineage back to the operator's grant, and who acted.
    fn text_authority(&self, out: &mut String) {
        let _ = writeln!(out, "\nthe authority");
        if let Some(event) = self.event {
            if event.provenance.authority.is_empty() {
                let _ = writeln!(
                    out,
                    "  no capability: `{}` is ambient",
                    event.provenance.operation
                );
            }
            for step in &event.provenance.authority {
                let _ = writeln!(out, "  {step}");
            }
        } else {
            let _ = writeln!(out, "  granted {}", grants(&self.journal.header.grants));
        }
        let _ = writeln!(out, "  as {}", self.principal());
        if let Some(line) = crate::policy::notes_line(&self.journal.header.policies) {
            let _ = writeln!(out, "  held to {}", line.trim_start_matches("policies: "));
        }
    }

    /// Every observation the run made before the output.
    fn text_observed(&self, out: &mut String) {
        let until = if self.event.is_some() {
            "it"
        } else {
            "it ended"
        };
        let _ = writeln!(out, "\nwhat it observed before {until}");
        if self.observations.is_empty() {
            let _ = writeln!(
                out,
                "  nothing: it read no file, response, variable, or clock, and asked no model"
            );
        }
        for each in &self.observations {
            // Which actor made it, where one did (M24).
            let by = if each.provenance.actor.is_empty() {
                String::new()
            } else {
                format!(", in actor `{}`", each.provenance.actor)
            };
            let _ = writeln!(
                out,
                "  {:>3}  {}{by}",
                each.index,
                describe(each, self.journal)
            );
        }
        // The models whose answers it had, named: what a model said is an observation
        // like any other, and no more checked than a file's contents.
        let mut asked: Vec<(String, usize)> = Vec::new();
        for call in self.models() {
            match asked.iter_mut().find(|(model, _)| *model == call.model) {
                Some((_, calls)) => *calls += 1,
                None => asked.push((call.model, 1)),
            }
        }
        if !asked.is_empty() {
            let named: Vec<String> = asked
                .iter()
                .map(|(model, calls)| format!("{model} ({})", plural(*calls, "call")))
                .collect();
            let _ = writeln!(out, "  models asked: {}", named.join(", "));
        }
        // The evidence it cited, named: another tool's output, which the run had by hash
        // and checked no more than a file it read (M31.6).
        let cited = crate::evidence::cited(self.observations.iter().copied());
        if let Some(line) = crate::evidence::why_line(&cited) {
            let _ = writeln!(out, "  {line}");
        }
    }

    /// Every declassification the run made before the output (M32): data that had a
    /// label taken off before it could have reached it. Nothing is said of a run that
    /// made none.
    fn text_declassified(&self, out: &mut String) {
        if self.declassified.is_empty() {
            return;
        }
        let until = if self.event.is_some() {
            "it"
        } else {
            "it ended"
        };
        let _ = writeln!(out, "\nwhat it declassified before {until}");
        for each in &self.declassified {
            let _ = writeln!(out, "  {:>3}  {}", each.index, describe(each, self.journal));
            let _ = writeln!(out, "       for {}", describe_provenance(&each.provenance));
        }
    }

    /// The model calls among the observations, each with what it used.
    fn models(&self) -> Vec<ModelCalled> {
        self.observations
            .iter()
            .filter(|each| each.op == "model")
            .map(|each| {
                let arg = |key: &str| each.args.get(key).and_then(Value::as_str).unwrap_or("?");
                let answer = each.result.get("ok");
                let count = |key: &str| answer.and_then(|ok| ok.get(key)).and_then(Value::as_u64);
                ModelCalled {
                    index: each.index,
                    model: format!("{}/{}", arg("provider"), arg("model")),
                    answered: answer.is_some(),
                    input_tokens: count("input_tokens"),
                    output_tokens: count("output_tokens"),
                    cost_nanodollars: count("cost_nanodollars"),
                }
            })
            .collect()
    }

    /// What the run was pinned to, and where its authors came from.
    fn text_pinned(&self, out: &mut String, store: &Store, store_dir: &str) {
        let header = &self.journal.header;
        let clock = if header.clock.real {
            "the real clock".to_string()
        } else {
            format!("a virtual clock at {} ms", header.clock.start_ms)
        };
        let _ = writeln!(out, "\npinned");
        let _ = writeln!(
            out,
            "  program {} (source {}), entry {}, seed {}, {clock}",
            header.program.path,
            &header.program.source[..16],
            header.entry,
            header.seed
        );
        let _ = writeln!(out, "  granted {}", grants(&header.grants));
        let _ = writeln!(out, "  {}", store_line(store, store_dir));
    }
}

/// One model call a run made before the output asked about.
struct ModelCalled {
    index: usize,
    /// `provider/id`.
    model: String,
    /// Whether the service answered; a call that failed observed only the failure.
    answered: bool,
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    /// At the operator's price, if they gave one.
    cost_nanodollars: Option<u64>,
}

impl ModelCalled {
    fn json(&self) -> Value {
        json!({
            "index": self.index,
            "model": self.model,
            "answered": self.answered,
            "input_tokens": self.input_tokens,
            "output_tokens": self.output_tokens,
            "cost_nanodollars": self.cost_nanodollars,
        })
    }
}

/// Who wrote a definition, as the store records it.
fn author_of(ran: &Ran<'_>, store: &Store) -> String {
    match (ran.admission, store) {
        (Some(admission), _) => {
            let mut who = format!("{} by {}", admission.how, admission.author.chain);
            if let Some(instruction) = &admission.instruction {
                let _ = write!(
                    who,
                    ", against instruction {}",
                    &instruction[..16.min(instruction.len())]
                );
            }
            who
        }
        (None, Store::Read(_)) => "not on the record".to_string(),
        (None, _) => String::new(),
    }
}

fn grants(written: &[String]) -> String {
    if written.is_empty() {
        "nothing".to_string()
    } else {
        written.join(", ")
    }
}

fn store_json(store: &Store, dir: &str) -> Value {
    match store {
        Store::None => json!({ "path": dir, "found": false }),
        Store::Read(log) => json!({
            "path": dir,
            "found": true,
            "head": log.head(),
            "admissions": log.admissions().count(),
        }),
        Store::Broken(reason) => json!({ "path": dir, "found": true, "broken": reason }),
    }
}

fn store_line(store: &Store, dir: &str) -> String {
    match store {
        Store::None => format!("no store at {dir}: who wrote the code is not known"),
        Store::Read(log) => format!(
            "authors from the store at {dir} (head {}, {})",
            &log.head()[..16],
            plural(log.admissions().count(), "admission")
        ),
        Store::Broken(reason) => {
            format!("the store at {dir} is broken ({reason}): authors not read")
        }
    }
}

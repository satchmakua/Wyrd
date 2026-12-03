//! The T0 ledger a run writes unless told not to (M28, §13.3, ADR-0029): what ran, as
//! whom, under which grants, and each interaction with the world by what it touched and
//! the hash of what passed, never the payload, and of a secret one not even the hash.
//! It is enough for `wyrd why`, and not for replay. It is meant to be cheap enough to
//! leave on, which is the point of it (§18, G3).

use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use weft_journal::{blob_hash, RecordSummary};

use crate::journal::plural;

/// Where a run's ledger goes unless the operator says otherwise: beside the store, in the
/// directory the run is made from.
pub const LEDGERS: &str = ".wyrd/ledger";

/// Where a run's ledger is written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LedgerAt {
    /// The next `run-<n>.wyl` in this directory, which is made if it is not there.
    Next(PathBuf),
    /// This file, which is replaced if it is there.
    File(PathBuf),
}

/// Open the ledger `at` names: where it is, and the file to write it to.
pub(crate) fn open(at: &LedgerAt) -> Result<(PathBuf, File), String> {
    match at {
        LedgerAt::File(path) => File::create(path)
            .map(|file| (path.clone(), file))
            .map_err(|e| format!("could not create the ledger `{}`: {e}", path.display())),
        LedgerAt::Next(dir) => {
            std::fs::create_dir_all(dir).map_err(|e| {
                format!(
                    "could not make the directory for ledgers, `{}`: {e}",
                    dir.display()
                )
            })?;
            let mut next = numbered(dir).into_iter().max().map_or(1, |n| n + 1);
            // Two runs at once can find the same number: the first to make the file has
            // it, and the other takes the next.
            for _ in 0..1_000 {
                let path = PathBuf::from(format!("{}/run-{next}.wyl", dir.display()));
                match OpenOptions::new().write(true).create_new(true).open(&path) {
                    Ok(file) => return Ok((path, file)),
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => next += 1,
                    Err(e) => {
                        return Err(format!(
                            "could not create the ledger `{}`: {e}",
                            path.display()
                        ))
                    }
                }
            }
            Err(format!(
                "found no free name for a ledger in `{}`",
                dir.display()
            ))
        }
    }
}

/// The numbers of the ledgers in `dir`: `run-<n>.wyl`, by `n`.
fn numbered(dir: &Path) -> Vec<u64> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .filter_map(|entry| {
            let name = entry.ok()?.file_name();
            name.to_str()?
                .strip_prefix("run-")?
                .strip_suffix(".wyl")?
                .parse()
                .ok()
        })
        .collect()
}

/// Every ledger in `dir`, the newest first.
pub(crate) fn newest_first(dir: &Path) -> Vec<PathBuf> {
    let mut numbers = numbered(dir);
    numbers.sort_unstable_by(|a, b| b.cmp(a));
    numbers
        .into_iter()
        .map(|n| PathBuf::from(format!("{}/run-{n}.wyl", dir.display())))
        .collect()
}

/// The ledger a report says a run wrote, and what it cost the run.
pub(crate) fn ledger_json(path: &Path, summary: &RecordSummary) -> Value {
    json!({
        "path": path.display().to_string(),
        "records": summary.records,
        "events": summary.events,
        "head": summary.head,
        "run_us": summary.run_us,
        "ledger_us": summary.journal_us,
    })
}

/// The same, for a person.
pub(crate) fn ledger_line(path: &Path, summary: &RecordSummary) -> String {
    format!(
        "ledger {}: {}",
        path.display(),
        plural(summary.events, "interaction")
    )
}

/// What a ledger says a run gave back: `()`, which can be told by its hash, since that
/// is known; anything else only by its hash.
pub(crate) fn returned(value: Option<&Value>) -> String {
    let unit = blob_hash(&json!({ "kind": "unit" }).to_string());
    match value.and_then(Value::as_str) {
        Some(hash) if hash == unit => "()".to_string(),
        Some(hash) => format!("a value, {}", by_hash(hash)),
        None => "nothing".to_string(),
    }
}

/// A hash, as a report shows it.
pub(crate) fn short(hash: &str) -> &str {
    hash.get(..16).unwrap_or(hash)
}

/// What a ledger names a payload by, in words: `by hash 1a2b…`, or, for one that carried
/// a label (M35), `by keyed hash keyed:1a2b…`, which nobody without the run's key can
/// hold a guess against.
pub(crate) fn by_hash(name: &str) -> String {
    match name.strip_prefix(weft_journal::KEYED) {
        Some(digits) => format!("by keyed hash {}{}", weft_journal::KEYED, short(digits)),
        None => format!("by hash {}", short(name)),
    }
}

/// Add to a run's report the ledger it wrote.
pub(crate) fn with_ledger(
    report: String,
    json: bool,
    ledger: &Path,
    summary: &RecordSummary,
) -> String {
    if json {
        if let Ok(Value::Object(mut facts)) = serde_json::from_str(&report) {
            facts.insert("ledger".into(), ledger_json(ledger, summary));
            return Value::Object(facts).to_string();
        }
        return report;
    }
    format!("{report}{}\n", ledger_line(ledger, summary))
}

/// Add to a run's report that its ledger could not be completed: the run was made, and
/// what it did is not all written down.
pub(crate) fn unfinished(report: String, json: bool, ledger: &Path, problem: &str) -> String {
    if json {
        if let Ok(Value::Object(mut facts)) = serde_json::from_str(&report) {
            facts.insert(
                "ledger".into(),
                json!({ "path": ledger.display().to_string(), "error": problem }),
            );
            return Value::Object(facts).to_string();
        }
        return report;
    }
    format!(
        "{report}ledger {}: not completed — {problem}\n",
        ledger.display()
    )
}

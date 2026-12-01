//! Evidence a run cited (M31.6, ADR-0038): files another tool made, such as a Kinescope
//! bundle or a gatecheck report, that a session cited by hash. `wyrd journal show` lists
//! them, `wyrd why` names the ones cited before an output, and `wyrd journal verify
//! --evidence <dir>` hashes each again where it should be and says which match.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use weft_journal::{evidence_of, Event, Journal};
use wyrd_eval::Evidence;

use crate::journal::plural;

/// One citation a journal records as answered: the file the run had, by hash.
pub(crate) struct Cited<'j> {
    pub(crate) event: &'j Event,
    /// What kind of evidence the run said it was.
    pub(crate) kind: &'j str,
    /// The path as the process wrote it.
    pub(crate) path: &'j str,
    /// What the file held when it was cited.
    pub(crate) evidence: Evidence,
}

/// Every citation in `events` that was answered, in order. A citation the world
/// answered with a failure cited nothing, and is not evidence.
pub(crate) fn cited<'j>(events: impl IntoIterator<Item = &'j Event>) -> Vec<Cited<'j>> {
    events
        .into_iter()
        .filter(|event| event.op == "cite")
        .filter_map(|event| {
            let arg = |key: &str| event.args.get(key).and_then(Value::as_str);
            Some(Cited {
                event,
                kind: arg("kind")?,
                path: arg("path")?,
                evidence: evidence_of(event.result.get("ok")?)?,
            })
        })
        .collect()
}

/// What a file held, as a report gives it.
fn evidence_json(evidence: &Evidence) -> Value {
    json!({ "size": evidence.size, "blake3": evidence.blake3, "sha256": evidence.sha256 })
}

/// A citation as `--json` faces give it.
pub(crate) fn cited_json(cited: &Cited<'_>) -> Value {
    json!({
        "event": cited.event.index,
        "kind": cited.kind,
        "path": cited.path,
        "size": cited.evidence.size,
        "blake3": cited.evidence.blake3,
        "sha256": cited.evidence.sha256,
    })
}

/// `wyrd journal show`'s list of a journal's evidence, each hash in full, so that it can
/// be checked by hand; empty when the run cited nothing.
pub(crate) fn show_lines(journal: &Journal) -> String {
    let citations = cited(&journal.events);
    if citations.is_empty() {
        return String::new();
    }
    let mut out = "\nevidence\n".to_string();
    for each in &citations {
        let _ = writeln!(
            out,
            "  {:>4}  {}  {}  {}",
            each.event.index,
            each.kind,
            each.path,
            plural(
                usize::try_from(each.evidence.size).unwrap_or(usize::MAX),
                "byte"
            )
        );
        let _ = writeln!(out, "        blake3 {}", each.evidence.blake3);
        let _ = writeln!(out, "        sha256 {}", each.evidence.sha256);
    }
    out
}

/// What became of one citation when its file was looked for again.
pub(crate) enum Found {
    /// The same size and the same hashes.
    Matches,
    /// Something else is there now.
    Changed(Evidence),
    /// Nothing that can be hashed is there, and why.
    Missing(String),
}

/// One citation, checked.
pub(crate) struct Checked<'j> {
    pub(crate) cited: Cited<'j>,
    /// Where the file was looked for.
    pub(crate) at: PathBuf,
    pub(crate) found: Found,
}

/// Each citation in `journal`, its file looked for under `dir` and hashed again. `dir`
/// stands where the run's directory stood: a path the process wrote relative is looked
/// for under `dir`, and one it wrote absolute where it names. Each file is hashed once,
/// however often it was cited.
pub(crate) fn check<'j>(journal: &'j Journal, dir: &Path) -> Vec<Checked<'j>> {
    let mut hashed: BTreeMap<PathBuf, Result<Evidence, String>> = BTreeMap::new();
    cited(&journal.events)
        .into_iter()
        .map(|cited| {
            let at = wyrd_eval::host::locate(dir, cited.path);
            let now = hashed
                .entry(at.clone())
                .or_insert_with(|| weft_host::digest(&at));
            let found = match now {
                Ok(now) if *now == cited.evidence => Found::Matches,
                Ok(now) => Found::Changed(now.clone()),
                Err(why) => Found::Missing(why.clone()),
            };
            Checked { cited, at, found }
        })
        .collect()
}

/// How many matched, changed, and are missing.
fn counts(checked: &[Checked<'_>]) -> (usize, usize, usize) {
    let mut counts = (0, 0, 0);
    for each in checked {
        match each.found {
            Found::Matches => counts.0 += 1,
            Found::Changed(_) => counts.1 += 1,
            Found::Missing(_) => counts.2 += 1,
        }
    }
    counts
}

/// Whether the evidence contradicts the record: a file that is there and is not what
/// was cited. A file that is missing is not checked, and contradicts nothing.
pub(crate) fn contradicted(checked: &[Checked<'_>]) -> bool {
    counts(checked).1 > 0
}

/// A hash, short, as a line of a report shows it.
fn short(hash: &str) -> &str {
    hash.get(..16).unwrap_or(hash)
}

/// The size and the hash a report line gives for what a file held.
fn held(evidence: &Evidence) -> String {
    format!(
        "{}, blake3 {}",
        plural(usize::try_from(evidence.size).unwrap_or(usize::MAX), "byte"),
        short(&evidence.blake3)
    )
}

/// `wyrd journal verify --evidence`'s lines: a count, then each citation as it was found.
pub(crate) fn check_lines(dir: &str, checked: &[Checked<'_>]) -> String {
    let (matched, changed, missing) = counts(checked);
    let mut out = format!(
        "evidence under {dir}: {} — {matched} {}, {changed} changed, {missing} missing\n",
        plural(checked.len(), "citation"),
        if matched == 1 { "matches" } else { "match" },
    );
    for each in checked {
        let what = format!(
            "{}  {} (event {})",
            each.cited.kind, each.cited.path, each.cited.event.index
        );
        let how = match &each.found {
            Found::Matches => format!("matches  {what}: {}", held(&each.cited.evidence)),
            Found::Changed(now) => format!(
                "changed  {what}: cited {}; found {} at {}",
                held(&each.cited.evidence),
                held(now),
                each.at.display()
            ),
            Found::Missing(why) => format!("missing  {what}: {why} at {}", each.at.display()),
        };
        let _ = writeln!(out, "  {how}");
    }
    if changed > 0 {
        let _ = writeln!(
            out,
            "the evidence is not what the run cited: {} changed since",
            plural(changed, "file")
        );
    }
    out
}

/// The same, for `--json`.
pub(crate) fn check_json(dir: &str, checked: &[Checked<'_>]) -> Value {
    let (matched, changed, missing) = counts(checked);
    let citations: Vec<Value> = checked
        .iter()
        .map(|each| {
            let (status, found, why) = match &each.found {
                Found::Matches => ("matches", Some(evidence_json(&each.cited.evidence)), None),
                Found::Changed(now) => ("changed", Some(evidence_json(now)), None),
                Found::Missing(why) => ("missing", None, Some(why.as_str())),
            };
            json!({
                "event": each.cited.event.index,
                "kind": each.cited.kind,
                "path": each.cited.path,
                "at": each.at.display().to_string(),
                "status": status,
                "cited": evidence_json(&each.cited.evidence),
                "found": found,
                "why": why,
            })
        })
        .collect();
    json!({
        "dir": dir,
        "cited": checked.len(),
        "matched": matched,
        "changed": changed,
        "missing": missing,
        "citations": citations,
    })
}

/// What `wyrd why` says the run cited before the output: each kind, path, and hash.
pub(crate) fn why_line(citations: &[Cited<'_>]) -> Option<String> {
    if citations.is_empty() {
        return None;
    }
    let named: Vec<String> = citations
        .iter()
        .map(|each| {
            format!(
                "{} `{}` (blake3 {})",
                each.kind,
                each.path,
                short(&each.evidence.blake3)
            )
        })
        .collect();
    Some(format!("evidence cited: {}", named.join(", ")))
}

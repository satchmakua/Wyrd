//! `wyrd journal verify` held to the journal format's conformance corpus (M31.8,
//! `docs/spec/journal.md`), and to the second verifier, written in Python's standard library
//! alone, on the journals this repository publishes.
//!
//! The corpus itself is made, and held to what Weft writes, by `weft-journal`'s
//! `tests/conformance.rs`; the Python verifier is held to it by the SDK's own tests. Here the
//! two meet: every verdict from the command, and the same verdict from both on the published
//! G1, planner, and Golem journals. CI requires Python 3; elsewhere the comparison is skipped,
//! with a notice, when none is found (`WYRD_PYTHON` names one). The five larger G1 journals
//! take the Python verifier about a minute and are checked on demand:
//! `cargo test -p wyrd-cli --test conformance -- --ignored`.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn corpus() -> PathBuf {
    repo().join("conformance/journal")
}

fn python() -> Option<String> {
    if let Ok(python) = std::env::var("WYRD_PYTHON") {
        return Some(python);
    }
    ["python3", "python"].into_iter().find_map(|candidate| {
        let out = Command::new(candidate).arg("--version").output().ok()?;
        let said = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        (out.status.success() && said.starts_with("Python 3")).then(|| candidate.to_string())
    })
}

/// `wyrd journal verify --json` on `path`.
fn wyrd_verdict(path: &Path) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_wyrd"))
        .args(["journal", "verify", "--json"])
        .arg(path)
        .output()
        .unwrap();
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["schema"], "wyrd.journal.verify.v0");
    assert_eq!(out.status.success(), report["broken"].is_null());
    report
}

/// The second verifier's `--json` reports on `paths`, in order.
fn python_verdicts(python: &str, paths: &[PathBuf]) -> Vec<Value> {
    let out = Command::new(python)
        .args(["-m", "weft.journal", "verify", "--json"])
        .args(paths)
        .current_dir(repo().join("sdk/python"))
        .output()
        .unwrap();
    assert!(
        out.status.code().is_some_and(|code| code <= 1),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let reports: Vec<Value> = String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(reports.len(), paths.len());
    for report in &reports {
        assert_eq!(report["schema"], "weft.journal.verify.v0");
    }
    reports
}

/// What a report says of a journal, in the corpus's terms: where it is broken and by which
/// rule, or what an intact one holds.
fn verdict(report: &Value) -> Value {
    let broken = &report["broken"];
    if !broken.is_null() {
        assert_eq!(broken["line"], broken["record"].as_u64().unwrap() + 1);
        return serde_json::json!({
            "intact": false,
            "record": broken["record"],
            "rule": broken["rule"],
        });
    }
    let fact = |name: &str| report[name].clone();
    serde_json::json!({
        "intact": true,
        "records": fact("records"),
        "events": fact("events"),
        "complete": fact("complete"),
        "durable": fact("durable"),
        "ledger": fact("ledger"),
        "in_doubt": fact("in_doubt"),
        "resumptions": fact("resumptions"),
        "derived_from": fact("derived_from"),
        "head": fact("head"),
    })
}

#[test]
fn wyrd_journal_verify_gives_every_verdict_in_the_corpus() {
    let verdicts: Value =
        serde_json::from_str(&std::fs::read_to_string(corpus().join("verdicts.json")).unwrap())
            .unwrap();
    let cases = verdicts["cases"].as_array().unwrap();
    assert!(cases.len() > 40);
    for case in cases {
        let file = case["file"].as_str().unwrap();
        let report = wyrd_verdict(&corpus().join(file));
        assert_eq!(verdict(&report), case["verdict"], "{file}");
    }
}

/// The journals this repository publishes: the G1 runs' (smallest first), the planner's,
/// and the Golem experiment's.
fn published() -> Vec<PathBuf> {
    let mut g1: Vec<PathBuf> = std::fs::read_dir(repo().join("bench/results"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.to_string_lossy().ends_with(".public.wyj"))
        .collect();
    g1.sort_by_key(|path| std::fs::metadata(path).unwrap().len());
    let plans = repo().join("crates/reeve/results/plans-1/plans");
    let mut planner: Vec<PathBuf> = std::fs::read_dir(&plans)
        .unwrap()
        .map(|entry| entry.unwrap().path().join("planner.public.wyj"))
        .collect();
    planner.sort();
    let mut all = g1;
    all.extend(planner);
    all.push(repo().join("experiments/golem/results/flagship.golem.wyj"));
    all
}

/// Both verifiers on `paths`: every journal intact, and the same verdict from each.
fn both_agree_on(paths: &[PathBuf]) {
    let Some(python) = python() else {
        assert!(
            std::env::var_os("CI").is_none(),
            "CI needs Python 3 for the second verifier (WYRD_PYTHON names one)"
        );
        eprintln!("skipped: no Python 3 found; set WYRD_PYTHON to compare the verifiers");
        return;
    };
    let theirs = python_verdicts(&python, paths);
    for (path, report) in paths.iter().zip(&theirs) {
        let ours = verdict(&wyrd_verdict(path));
        assert_eq!(ours["intact"], true, "{}", path.display());
        assert_eq!(verdict(report), ours, "{}", path.display());
    }
}

#[test]
fn both_verifiers_agree_on_the_planner_and_golem_journals_and_the_first_g1_run() {
    let all = published();
    assert_eq!(
        all.len(),
        6 + 10 + 1,
        "six G1 runs, ten plans, one Golem run"
    );
    let mut quick: Vec<PathBuf> = all[6..].to_vec();
    quick.push(all[0].clone()); // the first G1 run's, the smallest: 4 MB
    both_agree_on(&quick);
}

#[test]
#[ignore = "the Python verifier hashes 50 MB at about 2 MB a second: a minute, on demand"]
fn both_verifiers_agree_on_every_published_g1_journal() {
    both_agree_on(&published()[1..6]);
}

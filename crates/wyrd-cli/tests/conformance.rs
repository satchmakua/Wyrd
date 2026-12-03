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
//!
//! A verdict takes no key (M35), so the corpus's sealed cases are first read with a key
//! directory that holds none. They are then read with the corpus's published key at hand
//! (`seal.json`: a key nothing real is ever recorded under), which is where the command opens
//! what a case seals, finds the payload that is not what its name says, and finds the copy
//! of a key that a tombstone says was destroyed.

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

/// A directory of one test's own, made empty.
fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A key directory that holds no key. Tests share it, and none writes to it.
fn no_keys() -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("conformance-no-keys");
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Put the corpus's published key in `dir`, in the file Weft keeps a key in. Gives the
/// key's id.
fn keep_the_published_key(dir: &Path) -> String {
    let answers: Value =
        serde_json::from_str(&std::fs::read_to_string(corpus().join("seal.json")).unwrap())
            .unwrap();
    let id = answers["id"].as_str().unwrap().to_string();
    let file = answers["key_file"].as_str().unwrap();
    std::fs::write(dir.join(format!("{id}.key")), file).unwrap();
    id
}

/// The corpus's cases: each a file and its verdict.
fn cases() -> Vec<Value> {
    let verdicts: Value =
        serde_json::from_str(&std::fs::read_to_string(corpus().join("verdicts.json")).unwrap())
            .unwrap();
    verdicts["cases"].as_array().unwrap().clone()
}

/// How many sealed payloads the journal at `path` holds.
fn sealed_payloads(path: &Path) -> usize {
    std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .skip(1)
        .filter(|line| {
            let record = line.split_once(' ').expect("a link, then a record").1;
            let record: Value = serde_json::from_str(record).unwrap();
            record["kind"] == "sealed"
        })
        .count()
}

/// `wyrd journal verify --json` on `path`, with the key directory `keys`. The command
/// fails exactly where its report is not `ok`.
fn wyrd_verify(path: &Path, keys: &Path) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_wyrd"))
        .args(["journal", "verify", "--json"])
        .arg(path)
        .arg("--keys")
        .arg(keys)
        .output()
        .unwrap();
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["schema"], "wyrd.journal.verify.v0");
    assert_eq!(
        out.status.success(),
        report["ok"] == true,
        "{}",
        path.display()
    );
    report
}

/// The same with no key at hand, which is how a verdict is given: the check then fails
/// only where the file is broken.
fn wyrd_verdict(path: &Path) -> Value {
    let report = wyrd_verify(path, &no_keys());
    assert_eq!(
        report["ok"] == true,
        report["broken"].is_null(),
        "{}",
        path.display()
    );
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
        "key": fact("key"),
        "sealed": fact("sealed"),
        "shredded": fact("shredded"),
        "head": fact("head"),
    })
}

#[test]
fn wyrd_journal_verify_gives_every_verdict_in_the_corpus() {
    let cases = cases();
    assert!(cases.len() > 70);
    let mut shredded = 0;
    for case in &cases {
        let file = case["file"].as_str().unwrap();
        let report = wyrd_verdict(&corpus().join(file));
        assert_eq!(verdict(&report), case["verdict"], "{file}");
        if !report["broken"].is_null() {
            continue;
        }
        // With no key at hand nothing is opened, and only a tombstone says a key is gone.
        for unsaid in ["opened", "unopened", "key_kept"] {
            assert!(report[unsaid].is_null(), "{file}: {unsaid}");
        }
        let gone = report["shredded"] == true;
        assert_eq!(report["tombstone"].is_null(), !gone, "{file}");
        assert_eq!(report["key_destroyed"].is_null(), !gone, "{file}");
        if gone {
            assert_eq!(report["key_destroyed"]["in_record"], true, "{file}");
            assert_eq!(report["tombstone"]["key"], report["key"], "{file}");
            shredded += 1;
        }
    }
    assert_eq!(shredded, 3);
}

#[test]
fn with_the_published_key_at_hand_a_sealed_case_is_opened_or_contradicted() {
    let keys = scratch("conformance-keys");
    let id = keep_the_published_key(&keys);
    let (mut opened, mut rewritten, mut kept) = (0, 0, 0);
    for case in cases() {
        let (file, expected) = (case["file"].as_str().unwrap(), &case["verdict"]);
        if expected["key"].is_null() {
            continue; // broken, or a file that names no key
        }
        let path = corpus().join(file);
        let report = wyrd_verify(&path, &keys);
        // What a verdict says does not turn on the key.
        assert_eq!(verdict(&report), *expected, "{file}");
        assert_eq!(report["key"], id.as_str(), "{file}");
        if expected["shredded"] == true {
            // The record says its key was destroyed, and the key is here: a copy was kept.
            // Nothing is opened under it.
            assert_eq!(report["ok"], false, "{file}");
            let copy = report["key_kept"].as_str().expect("the copy's path");
            assert!(copy.ends_with(&format!("{id}.key")), "{file}: {copy}");
            assert_eq!(report["key_destroyed"]["in_record"], true, "{file}");
            assert!(report["opened"].is_null(), "{file}");
            kept += 1;
        } else if file == "sealed-rewritten.wyj" {
            // Intact to a verdict. With the key, one payload is not what its name says.
            assert_eq!(report["ok"], false, "{file}");
            let why = report["unopened"].as_str().expect("why it does not open");
            assert!(why.contains("does not open under the key"), "{why}");
            assert!(report["opened"].is_null(), "{file}");
            assert!(report["broken"].is_null(), "{file}");
            rewritten += 1;
        } else {
            // Every payload the file holds opens, and is what its name says. A ledger
            // holds none.
            assert_eq!(report["ok"], true, "{file}: {report}");
            let held = sealed_payloads(&path);
            assert_eq!(held == 0, expected["ledger"] == true, "{file}");
            assert_eq!(report["opened"], held, "{file}");
            for unsaid in ["unopened", "key_kept", "key_destroyed"] {
                assert!(report[unsaid].is_null(), "{file}: {unsaid}");
            }
            opened += held;
        }
    }
    assert_eq!((opened, rewritten, kept), (48, 1, 3));
}

#[test]
fn a_journal_from_before_sealing_has_no_key_to_destroy() {
    let dir = scratch("conformance-unsealed");
    // `every-operation.wyj` keeps what carried a label in the clear, as every journal did
    // before payloads were sealed; `smallest.wyj` is of a run that handled nothing labeled.
    for (file, in_the_clear) in [("every-operation.wyj", true), ("smallest.wyj", false)] {
        let before = std::fs::read(corpus().join(file)).unwrap();
        std::fs::write(dir.join(file), &before).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_wyrd"))
            .current_dir(&dir)
            .args(["--json", "journal", "shred", file])
            .args(["--as", "human:satchel", "--authority", "retention policy 7"])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{file}");
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["schema"], "wyrd.journal.shred.v0");
        assert_eq!(report["ok"], false, "{file}");
        assert_eq!(report["status"], "refused", "{file}");
        assert_eq!(report["why"], "unsealed", "{file}");
        // Nothing would make it shreddable: there is no flag to offer.
        assert!(report["repair"].is_null(), "{file}");
        let reason = report["reason"].as_str().unwrap();
        assert!(reason.contains("it names no key"), "{reason}");
        // It does not pass for erasure: the report says what the file still holds.
        assert_eq!(
            reason.contains("keeps them in the clear"),
            in_the_clear,
            "{reason}"
        );
        assert_eq!(
            reason.contains("no command takes them out of it"),
            in_the_clear,
            "{reason}"
        );
        // Nothing was written: not to the file, and no key directory was made.
        assert_eq!(std::fs::read(dir.join(file)).unwrap(), before, "{file}");
        assert!(!dir.join(".wyrd").exists(), "{file}");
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
fn both_verifiers_agree_on_a_record_the_command_shredded() {
    // The corpus's tombstones are written by its generator. This one is written by the
    // command, on a copy of the corpus's sealed journal, with a copy of its published key.
    let dir = scratch("conformance-shredded");
    let keys = dir.join("keys");
    std::fs::create_dir_all(&keys).unwrap();
    let id = keep_the_published_key(&keys);
    let sealed = std::fs::read(corpus().join("sealed.wyj")).unwrap();
    let journal = dir.join("run.wyj");
    std::fs::write(&journal, &sealed).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_wyrd"))
        .current_dir(&dir)
        .args(["--json", "journal", "shred", "run.wyj", "--keys", "keys"])
        .args(["--as", "human:satchel", "--authority", "retention policy 7"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["schema"], "wyrd.journal.shred.v0");
    assert_eq!(report["status"], "shredded");
    assert_eq!(report["key"], id.as_str());
    assert!(!keys.join(format!("{id}.key")).exists());
    // The record is the sealed journal, byte for byte, and one record more.
    let after = std::fs::read(&journal).unwrap();
    assert!(after.starts_with(&sealed));
    let ours = verdict(&wyrd_verdict(&journal));
    let was = cases()
        .into_iter()
        .find(|case| case["file"] == "sealed.wyj")
        .unwrap();
    assert_eq!(
        ours["records"],
        was["verdict"]["records"].as_u64().unwrap() + 1
    );
    assert_eq!(ours["sealed"], was["verdict"]["sealed"]);
    assert_eq!(ours["shredded"], true);
    assert_eq!(ours["head"], report["head"]);
    both_agree_on(&[journal]);
}

#[test]
#[ignore = "the Python verifier hashes 50 MB at about 2 MB a second: a minute, on demand"]
fn both_verifiers_agree_on_every_published_g1_journal() {
    both_agree_on(&published()[1..6]);
}

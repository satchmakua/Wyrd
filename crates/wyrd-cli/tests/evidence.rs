//! Evidence cited by hash (M31.6, ADR-0038): a session cites a Kinescope bundle and a
//! gatecheck report, both made by one live run of those tools and kept in
//! `examples/evidence/`, and `wyrd journal verify --evidence` hashes them again.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::Value;

/// The fixtures, as gatecheck and Kinescope wrote them: their sizes, and their SHA-256
/// hashes as Python's `hashlib` computed them, apart from anything here.
const BUNDLE: (&str, u64, &str) = (
    "kinescope-run.zip",
    4020,
    "0fee2d27141278237efc980966c8d51b5ccdad96e6573394ff3e1043639d20ee",
);
const REPORT: (&str, u64, &str) = (
    "gatecheck-run.json",
    3140,
    "390b5861c7f2f087bf0ea7cd24cdfd206e4fbdae817c45fcad6af033a6960a17",
);

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/evidence")
}

/// A directory with the evidence in `evidence/` and an agent's main file.
fn sandbox(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("evidence")).unwrap();
    for (file, _, _) in [BUNDLE, REPORT] {
        fs::copy(fixtures().join(file), dir.join("evidence").join(file)).unwrap();
    }
    fs::write(dir.join("secret.txt"), "not evidence").unwrap();
    fs::write(dir.join("agent.py"), "print('an agent')\n").unwrap();
    dir
}

/// Run `wyrd session` in `dir` with `args`, feeding it `requests`, one per line.
fn session(dir: &Path, args: &[&str], requests: &[&str]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_wyrd"))
        .current_dir(dir)
        .arg("session")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn wyrd session");
    let mut stdin = child.stdin.take().unwrap();
    for request in requests {
        writeln!(stdin, "{request}").unwrap();
    }
    drop(stdin);
    child.wait_with_output().unwrap()
}

fn wyrd(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_wyrd"))
        .current_dir(dir)
        .args(args)
        .output()
        .expect("run wyrd")
}

fn text(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Every line a session wrote, each one JSON.
fn lines(out: &Output) -> Vec<Value> {
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|line| serde_json::from_str(line).unwrap_or_else(|e| panic!("{e}: {line}")))
        .collect()
}

const CITE_BUNDLE: &str =
    r#"{"id": 1, "op": "cite", "path": "evidence/kinescope-run.zip", "kind": "kinescope.bundle"}"#;
const CITE_REPORT: &str =
    r#"{"id": 2, "op": "cite", "path": "evidence/gatecheck-run.json", "kind": "gatecheck.report"}"#;
const WRITE: &str =
    r#"{"id": 3, "op": "fs.write", "path": "out/summary.txt", "text": "2 of 3 passed"}"#;
const CLOSE: &str = r#"{"id": 4, "op": "close", "status": "ok", "value": "done"}"#;

/// Record a session that cites both files and writes a summary, to a journal and a
/// ledger: the answers it was given.
fn record(dir: &Path) -> Vec<Value> {
    let out = session(
        dir,
        &[
            "--grant",
            "fs.read=evidence",
            "--grant",
            "fs.write=out",
            "--record",
            "run.wyj",
            "--ledger",
            "run.wyl",
            "--program",
            "agent.py",
        ],
        &[CITE_BUNDLE, CITE_REPORT, WRITE, CLOSE],
    );
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    lines(&out)
}

/// What a session answered a citation of `file`, held to the file's bytes.
fn assert_cites(answer: &Value, (file, size, sha256): (&str, u64, &str)) {
    let held = &answer["ok"];
    assert_eq!(held["size"], size, "{answer}");
    assert_eq!(held["sha256"], sha256, "{answer}");
    let bytes = fs::read(fixtures().join(file)).unwrap();
    let blake3 = blake3::hash(&bytes).to_hex().to_string();
    assert_eq!(held["blake3"], blake3.as_str(), "{answer}");
}

/// A journal's or a ledger's records, each its JSON.
fn records(path: &Path) -> Vec<Value> {
    fs::read_to_string(path)
        .unwrap()
        .lines()
        .skip(1)
        .map(|line| serde_json::from_str(&line[65..]).unwrap())
        .collect()
}

#[test]
fn a_session_cites_a_kinescope_bundle_and_a_gatecheck_report_and_verify_finds_both() {
    let dir = sandbox("evidence-cite");
    let answers = record(&dir);
    assert_cites(&answers[1], BUNDLE);
    assert_cites(&answers[2], REPORT);
    assert_eq!(answers[4]["ok"]["mode"], "record");
    assert_eq!(answers[4]["ok"]["ledger"]["path"], "run.wyl");

    // The journal holds each citation by kind, path, size, and hash, and not the bytes.
    let journal = fs::read_to_string(dir.join("run.wyj")).unwrap();
    let cites: Vec<Value> = records(&dir.join("run.wyj"))
        .into_iter()
        .filter(|record| record["op"] == "cite")
        .collect();
    assert_eq!(cites.len(), 2);
    assert_eq!(cites[0]["args"]["kind"], "kinescope.bundle");
    assert_eq!(cites[0]["args"]["path"], "evidence/kinescope-run.zip");
    assert_eq!(cites[0]["provenance"]["operation"], "Fs.cite");
    assert_eq!(cites[1]["result"]["ok"]["sha256"], REPORT.2);
    assert!(
        !journal.contains("qwen2.5"),
        "the report's text is not in the journal"
    );

    // Verified against where they were cited from, both match.
    let verified = wyrd(&dir, &["journal", "verify", "run.wyj", "--evidence", "."]);
    let said = text(&verified);
    assert_eq!(verified.status.code(), Some(0), "{said}");
    assert!(said.contains("intact"), "{said}");
    assert!(
        said.contains("evidence under .: 2 citations — 2 match, 0 changed, 0 missing"),
        "{said}"
    );
    assert!(
        said.contains("matches  kinescope.bundle  evidence/kinescope-run.zip (event"),
        "{said}"
    );
    let json = wyrd(
        &dir,
        &["journal", "verify", "run.wyj", "--evidence", ".", "--json"],
    );
    let json: Value = serde_json::from_slice(&json.stdout).unwrap();
    assert_eq!(json["ok"], true);
    assert_eq!(json["citations"], 2);
    assert_eq!(json["evidence"]["matched"], 2);
    assert_eq!(json["evidence"]["citations"][0]["status"], "matches");

    // Without a directory, verify says the journal cites evidence and how to check it.
    let plain = text(&wyrd(&dir, &["journal", "verify", "run.wyj"]));
    assert!(plain.contains("it cites 2 files as evidence"), "{plain}");

    // `show` lists the evidence with each hash in full.
    let shown = text(&wyrd(&dir, &["journal", "show", "run.wyj"]));
    assert!(shown.contains("\nevidence\n"), "{shown}");
    assert!(shown.contains("kinescope.bundle  evidence/kinescope-run.zip  4020 bytes"));
    assert!(shown.contains(&format!("sha256 {}", BUNDLE.2)), "{shown}");
    assert!(shown.contains("cite evidence/gatecheck-run.json as gatecheck.report → 3140 bytes"));
    let shown: Value =
        serde_json::from_slice(&wyrd(&dir, &["journal", "show", "run.wyj", "--json"]).stdout)
            .unwrap();
    assert_eq!(shown["evidence"][1]["kind"], "gatecheck.report");
    assert_eq!(shown["evidence"][1]["sha256"], REPORT.2);

    // `why` names what the run behind the summary cited.
    let why = text(&wyrd(
        &dir,
        &["why", "run.wyj", "--output", "out/summary.txt"],
    ));
    assert!(
        why.contains("evidence cited: kinescope.bundle `evidence/kinescope-run.zip`"),
        "{why}"
    );
    assert!(
        why.contains("gatecheck.report `evidence/gatecheck-run.json`"),
        "{why}"
    );

    // The ledger holds the citations' hashes, and no payload at all.
    let ledger = records(&dir.join("run.wyl"));
    assert_eq!(ledger[0]["kind"], "run", "a ledger begins with its header");
    assert_eq!(ledger[0]["ledger"], true);
    assert!(ledger.iter().all(|record| record["kind"] != "blob"));
    let ledgered: Vec<&Value> = ledger
        .iter()
        .filter(|record| record["op"] == "cite")
        .collect();
    assert_eq!(ledgered.len(), 2);
    assert_eq!(ledgered[0]["result"], cites[0]["result"]);
    assert_eq!(ledgered[1]["result"], cites[1]["result"]);
    let from_ledger = wyrd(&dir, &["journal", "verify", "run.wyl", "--evidence", "."]);
    assert_eq!(from_ledger.status.code(), Some(0), "{}", text(&from_ledger));
    assert!(text(&from_ledger).contains("2 match"));
}

#[test]
fn a_changed_byte_fails_the_check_by_name_and_a_deleted_file_is_missing() {
    let dir = sandbox("evidence-changed");
    record(&dir);
    // The evidence as someone else has it: one byte of the bundle different.
    let elsewhere = dir.join("elsewhere");
    fs::create_dir_all(elsewhere.join("evidence")).unwrap();
    for (file, _, _) in [BUNDLE, REPORT] {
        fs::copy(
            dir.join("evidence").join(file),
            elsewhere.join("evidence").join(file),
        )
        .unwrap();
    }
    let bundle = elsewhere.join("evidence").join(BUNDLE.0);
    let mut bytes = fs::read(&bundle).unwrap();
    bytes[2000] ^= 1;
    fs::write(&bundle, &bytes).unwrap();

    let changed = wyrd(
        &dir,
        &["journal", "verify", "run.wyj", "--evidence", "elsewhere"],
    );
    let said = text(&changed);
    assert_eq!(changed.status.code(), Some(1), "{said}");
    assert!(said.contains("1 matches, 1 changed, 0 missing"), "{said}");
    assert!(
        said.contains("changed  kinescope.bundle  evidence/kinescope-run.zip (event"),
        "{said}"
    );
    assert!(
        said.contains("the evidence is not what the run cited: 1 file changed since"),
        "{said}"
    );
    let json = wyrd(
        &dir,
        &[
            "journal",
            "verify",
            "run.wyj",
            "--evidence",
            "elsewhere",
            "--json",
        ],
    );
    let json: Value = serde_json::from_slice(&json.stdout).unwrap();
    assert_eq!(json["ok"], false, "a changed file fails the check");
    assert_eq!(json["broken"], Value::Null, "the journal itself is intact");
    assert_eq!(json["evidence"]["changed"], 1);
    assert_eq!(json["evidence"]["citations"][0]["status"], "changed");

    // A file that is not there is missing: reported, and not a contradiction.
    fs::write(&bundle, fs::read(fixtures().join(BUNDLE.0)).unwrap()).unwrap();
    fs::remove_file(elsewhere.join("evidence").join(REPORT.0)).unwrap();
    let missing = wyrd(
        &dir,
        &["journal", "verify", "run.wyj", "--evidence", "elsewhere"],
    );
    let said = text(&missing);
    assert_eq!(missing.status.code(), Some(0), "{said}");
    assert!(said.contains("1 matches, 0 changed, 1 missing"), "{said}");
    assert!(
        said.contains("missing  gatecheck.report  evidence/gatecheck-run.json (event"),
        "{said}"
    );
    assert!(said.contains("not found at"), "{said}");
}

#[test]
fn a_citation_outside_the_grants_is_refused_as_a_read_is() {
    let dir = sandbox("evidence-refused");
    let grants = ["--grant", "fs.read=evidence"];
    let read = session(
        &dir,
        &grants,
        &[r#"{"id": 1, "op": "fs.read", "path": "secret.txt"}"#],
    );
    let cite = session(
        &dir,
        &grants,
        &[
            r#"{"id": 1, "op": "cite", "path": "secret.txt", "kind": "a.secret"}"#,
            r#"{"id": 2, "op": "cite", "path": "evidence/gatecheck-run.json", "kind": "gatecheck.report"}"#,
        ],
    );
    let (read, cite) = (lines(&read), lines(&cite));
    assert!(read[1]["denied"].is_object(), "{}", read[1]);
    assert_eq!(cite[1]["denied"], read[1]["denied"], "the same refusal");
    assert!(cite[1]["denied"]["grant"]
        .as_str()
        .unwrap()
        .starts_with("--grant fs.read="));
    assert!(
        cite[2]["stopped"].is_string(),
        "a denial ends the session: {}",
        cite[2]
    );

    // A file that is not there, and a kind that is not a name, are the process's to
    // handle, and the session goes on.
    let failed = session(
        &dir,
        &grants,
        &[
            r#"{"id": 1, "op": "cite", "path": "evidence/nothing.zip", "kind": "kinescope.bundle"}"#,
            r#"{"id": 2, "op": "cite", "path": "evidence/kinescope-run.zip", "kind": "a bundle"}"#,
            r#"{"id": 3, "op": "cite", "path": "evidence/kinescope-run.zip"}"#,
            CITE_BUNDLE,
        ],
    );
    let failed = lines(&failed);
    assert_eq!(failed[1]["err"], "not found");
    assert!(failed[2]["err"].as_str().unwrap().contains("is not a kind"));
    assert!(failed[3]["invalid"]
        .as_str()
        .unwrap()
        .contains("needs `kind`"));
    assert_cites(&failed[4], BUNDLE);
}

#[test]
fn a_recorded_citation_replays_with_the_files_gone() {
    let dir = sandbox("evidence-replay");
    let recorded = record(&dir);
    fs::remove_dir_all(dir.join("evidence")).unwrap();
    let out = session(
        &dir,
        &["--replay", "run.wyj"],
        &[CITE_BUNDLE, CITE_REPORT, WRITE, CLOSE],
    );
    let replayed = lines(&out);
    assert_eq!(out.status.code(), Some(0), "{replayed:?}");
    assert_eq!(replayed[1], recorded[1], "the record answers");
    assert_eq!(replayed[2], recorded[2]);
    assert_eq!(replayed[4]["ok"]["matched"], true);

    // A replay that cites something else parts from the record there.
    let other = session(&dir, &["--replay", "run.wyj"], &[CITE_REPORT, CLOSE]);
    let other = lines(&other);
    assert!(other[1]["stopped"].is_string(), "{}", other[1]);
    assert_eq!(other[2]["ok"]["matched"], false);
}

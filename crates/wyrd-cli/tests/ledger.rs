//! The T0 ledger (M28): every run writes one unless told not to. It holds what ran, as
//! whom, under which grants, and each interaction with the world by what it touched and
//! the hash of what passed, never a payload. With no journal named, `wyrd why` answers
//! from the ledgers; nothing replays from one.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;
use weft_journal::blob_hash;

fn wyrd(dir: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_wyrd"));
    command.current_dir(dir);
    command
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn repo_file(path: &str) -> String {
    fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(path),
    )
    .unwrap()
}

/// `examples/report.wy` and its data in a fresh directory.
fn staged(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("ledger")
        .join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("examples/data")).unwrap();
    fs::write(
        dir.join("examples/data/observations.json"),
        repo_file("examples/data/observations.json"),
    )
    .unwrap();
    fs::write(
        dir.join("examples/report.wy"),
        repo_file("examples/report.wy"),
    )
    .unwrap();
    dir
}

const GRANTS: [&str; 4] = [
    "--grant",
    "fs.read=examples/data",
    "--grant",
    "fs.write=out",
];

/// A `--json` command's report, and its exit code.
fn json(dir: &Path, args: &[&str]) -> (Value, Option<i32>) {
    let out = wyrd(dir).arg("--json").args(args).output().unwrap();
    let value = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "{e}: {}{}",
            stdout(&out),
            String::from_utf8_lossy(&out.stderr)
        )
    });
    (value, out.status.code())
}

/// Run `report.wy` under its grants, with `extra` flags.
fn run(dir: &Path, extra: &[&str]) -> Value {
    let mut args = vec!["run", "examples/report.wy"];
    args.extend(GRANTS);
    args.extend(extra);
    let (report, _) = json(dir, &args);
    report
}

/// The events of a ledger or a journal, as JSON.
fn events(path: &Path) -> Vec<Value> {
    let text = fs::read_to_string(path).unwrap();
    let journal = weft_journal::read(&text).unwrap_or_else(|e| panic!("{e:?}"));
    journal
        .events
        .iter()
        .map(|event| serde_json::to_value(event).unwrap())
        .collect()
}

fn names(answer: &Value) -> Vec<String> {
    let mut names: Vec<String> = answer["code"]["definitions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["name"].as_str().unwrap().to_string())
        .collect();
    names.sort();
    names
}

#[test]
fn every_run_writes_a_ledger_that_holds_no_payload() {
    let dir = staged("every-run");
    let first = run(&dir, &[]);
    assert_eq!(first["status"], "ok", "{first}");
    assert_eq!(first["ledger"]["path"], ".wyrd/ledger/run-1.wyl", "{first}");
    assert_eq!(first["ledger"]["events"], 6, "{first}");
    assert!(first["ledger"]["ledger_us"].as_u64().is_some(), "{first}");
    assert!(first["ledger"]["run_us"].as_u64().is_some(), "{first}");
    assert_eq!(
        run(&dir, &[])["ledger"]["path"],
        ".wyrd/ledger/run-2.wyl",
        "the next run takes the next number"
    );

    // What passed is not in it, only its hash: not the file read, not the file written.
    let ledger = fs::read_to_string(dir.join(".wyrd/ledger/run-1.wyl")).unwrap();
    let written = fs::read_to_string(dir.join("out/report.txt")).unwrap();
    for payload in ["PDX", "coldest: GEG", "wind_kph", "wrote out/report.txt"] {
        assert!(!ledger.contains(payload), "{payload} is in the ledger");
    }
    assert!(ledger.contains(&blob_hash(&written)), "{ledger}");
    assert!(ledger.contains(&blob_hash(&repo_file("examples/data/observations.json"))));

    // It says what it is, and a chain that holds is intact.
    let (verified, code) = json(&dir, &["journal", "verify", ".wyrd/ledger/run-1.wyl"]);
    assert_eq!(code, Some(0), "{verified}");
    assert_eq!(verified["ok"], true);
    assert_eq!(verified["ledger"], true);
    let (shown, _) = json(&dir, &["journal", "show", ".wyrd/ledger/run-1.wyl"]);
    assert_eq!(shown["run"]["ledger"], true, "{shown}");
    assert_eq!(shown["events"][5]["op"], "fs.write", "{shown}");
    let text = stdout(
        &wyrd(&dir)
            .args(["journal", "show", ".wyrd/ledger/run-1.wyl"])
            .output()
            .unwrap(),
    );
    assert!(text.contains("a ledger: what ran"), "{text}");
    assert!(text.contains("ended ok\n  output by hash "), "{text}");

    // Told where, it writes there; told not to, it writes none.
    let kept = run(&dir, &["--ledger", "kept.wyl"]);
    assert_eq!(kept["ledger"]["path"], "kept.wyl", "{kept}");
    assert!(dir.join("kept.wyl").is_file());
    let none = run(&dir, &["--no-ledger"]);
    assert_eq!(none["status"], "ok", "{none}");
    assert!(none.get("ledger").is_none(), "{none}");
    assert!(!dir.join(".wyrd/ledger/run-3.wyl").exists());
}

#[test]
fn a_ledger_holds_what_the_journal_of_the_same_run_does_by_hash() {
    let dir = staged("beside");
    let report = run(&dir, &["--record", "run.wyj"]);
    assert_eq!(report["status"], "ok", "{report}");
    assert_eq!(report["journal"]["events"], report["ledger"]["events"]);
    let (journal, ledger) = (
        events(&dir.join("run.wyj")),
        events(&dir.join(".wyrd/ledger/run-1.wyl")),
    );
    assert_eq!(journal.len(), ledger.len());
    for (kept, hashed) in journal.iter().zip(&ledger) {
        // The same interaction, made for the same reason by the same code.
        assert_eq!(kept["op"], hashed["op"]);
        assert_eq!(kept["provenance"], hashed["provenance"]);
    }
    // A journal names a payload by the hash it keeps it under; a ledger by that hash
    // alone.
    let read = journal.iter().position(|e| e["op"] == "fs.read").unwrap();
    assert_eq!(journal[read]["result"]["ok"], ledger[read]["result"]["ok"]);
    let write = journal.iter().position(|e| e["op"] == "fs.write").unwrap();
    assert_eq!(
        journal[write]["args"]["text"],
        ledger[write]["args"]["text"]
    );
}

#[test]
fn a_ledger_does_not_replay_and_is_not_executed_or_resumed() {
    let dir = staged("not-replayed");
    run(&dir, &[]);
    let (replayed, code) = json(&dir, &["replay", ".wyrd/ledger/run-1.wyl"]);
    assert_eq!(code, Some(1), "{replayed}");
    assert_eq!(replayed["status"], "ledger", "{replayed}");
    assert!(
        replayed["reason"]
            .as_str()
            .unwrap()
            .contains("a run recorded with `--record` replays"),
        "{replayed}"
    );
    run(&dir, &["--preview", "p.wyj"]);
    let (executed, code) = json(&dir, &["run", "--execute", ".wyrd/ledger/run-2.wyl"]);
    assert_eq!(code, Some(1), "{executed}");
    assert_eq!(executed["status"], "not-executed", "{executed}");
    assert!(
        executed["reason"]
            .as_str()
            .unwrap()
            .contains("it is a ledger"),
        "{executed}"
    );
    let (resumed, code) = json(&dir, &["durable", "resume", ".wyrd/ledger/run-1.wyl"]);
    assert_eq!(code, Some(1), "{resumed}");
    assert!(resumed.to_string().contains("it is a ledger"), "{resumed}");
}

#[test]
fn why_answers_from_the_ledgers_when_no_journal_is_named() {
    let dir = staged("why");
    let first = run(&dir, &[]);
    assert_eq!(first["status"], "ok", "{first}");
    let (answer, code) = json(&dir, &["why", "--output", "out/report.txt"]);
    assert_eq!(code, Some(0), "{answer}");
    assert_eq!(answer["schema"], "wyrd.why.v0");
    assert_eq!(answer["journal"], ".wyrd/ledger/run-1.wyl");
    assert_eq!(answer["ledger"], true);
    assert_eq!(answer["found"]["file"], "as-written", "{answer}");
    assert_eq!(answer["interaction"]["op"], "fs.write");
    assert_eq!(
        names(&answer),
        ["line", "load", "main", "summarize", "temperature"]
    );
    let observed: Vec<&str> = answer["observations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o["op"].as_str().unwrap())
        .collect();
    assert_eq!(observed, ["fs.read"], "{answer}");

    // A later run that wrote something else, and then the file put back as the first
    // run left it: the answer is the run whose write the file holds, not the newest.
    let first_report = fs::read_to_string(dir.join("out/report.txt")).unwrap();
    let data = dir.join("examples/data/observations.json");
    fs::write(
        &data,
        fs::read_to_string(&data).unwrap().replace("PDX", "PDQ"),
    )
    .unwrap();
    run(&dir, &[]);
    let second_report = fs::read_to_string(dir.join("out/report.txt")).unwrap();
    assert_ne!(first_report, second_report);
    let (answer, _) = json(&dir, &["why", "--output", "out/report.txt"]);
    assert_eq!(answer["journal"], ".wyrd/ledger/run-2.wyl");
    assert_eq!(answer["found"]["file"], "as-written");
    fs::write(dir.join("out/report.txt"), &first_report).unwrap();
    let (answer, _) = json(&dir, &["why", "--output", "out/report.txt"]);
    assert_eq!(answer["journal"], ".wyrd/ledger/run-1.wyl", "{answer}");
    assert_eq!(
        answer["found"],
        serde_json::json!({"ledgers": 2, "file": "as-written"})
    );

    // Changed by hand since any run wrote it: the newest run that wrote it, saying so.
    fs::write(dir.join("out/report.txt"), "edited by hand\n").unwrap();
    let text = stdout(
        &wyrd(&dir)
            .args(["why", "--output", "out/report.txt"])
            .output()
            .unwrap(),
    );
    assert!(
        text.starts_with(
            "from the ledgers: the newest of 2 ledgers that wrote `out/report.txt`; it has \
             changed since"
        ),
        "{text}"
    );
    assert!(text.contains("in .wyrd/ledger/run-2.wyl"), "{text}");
    fs::remove_file(dir.join("out/report.txt")).unwrap();
    let (answer, _) = json(&dir, &["why", "--output", "out/report.txt"]);
    assert_eq!(answer["found"]["file"], "missing", "{answer}");

    // The result: the newest run's, by hash.
    let (answer, _) = json(&dir, &["why", "--result"]);
    assert_eq!(answer["journal"], ".wyrd/ledger/run-2.wyl");
    let value = answer["result"]["value"].as_str().unwrap();
    assert_eq!(value.len(), 64, "{answer}");
    assert!(answer["result"]["output"].is_null(), "{answer}");
    assert_eq!(
        answer["result"]["output_hash"],
        blob_hash(r#"["wrote out/report.txt"]"#)
    );
    let text = stdout(&wyrd(&dir).args(["why", "--result"]).output().unwrap());
    assert!(
        text.contains("returned (); what it printed, by hash "),
        "{text}"
    );

    // A file no run wrote is refused, and so is asking where there is no ledger.
    let (refused, code) = json(&dir, &["why", "--output", "nowhere.txt"]);
    assert_eq!(code, Some(1));
    assert!(
        refused["refused"]
            .as_str()
            .unwrap()
            .contains("wrote `nowhere.txt`"),
        "{refused}"
    );
    let empty = staged("why-empty");
    let (refused, code) = json(&empty, &["why", "--result"]);
    assert_eq!(code, Some(1));
    assert!(
        refused["refused"]
            .as_str()
            .unwrap()
            .contains("there is no ledger"),
        "{refused}"
    );
}

#[test]
fn a_preview_ledger_holds_what_reached_the_world_and_an_execution_what_it_met() {
    let dir = staged("preview");
    let previewed = run(&dir, &["--preview", "p.wyj"]);
    assert_eq!(previewed["status"], "previewed", "{previewed}");
    // The preview's write never reached the world, so it is not in the ledger; what the
    // preview observed is.
    let ledger = dir.join(".wyrd/ledger/run-1.wyl");
    let ops: Vec<String> = events(&ledger)
        .iter()
        .map(|e| e["op"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(
        ops,
        [
            "fs.resolve",
            "fs.resolve",
            "fs.resolve",
            "fs.read",
            "fs.resolve"
        ]
    );
    let (shown, _) = json(&dir, &["journal", "show", ".wyrd/ledger/run-1.wyl"]);
    assert_eq!(shown["run"]["preview"], true, "{shown}");
    let text = stdout(
        &wyrd(&dir)
            .args(["journal", "show", ".wyrd/ledger/run-1.wyl"])
            .output()
            .unwrap(),
    );
    assert!(text.contains("a preview's ledger"), "{text}");
    // Everything that ran is still there, though the write it ran before is not.
    let (from_ledger, _) = json(&dir, &["why", ".wyrd/ledger/run-1.wyl", "--result"]);
    let (from_journal, _) = json(&dir, &["why", "p.wyj", "--result"]);
    assert_eq!(names(&from_ledger), names(&from_journal));
    assert_eq!(names(&from_ledger).len(), 5);

    // An execution's ledger holds the run as it met it: what the preview answered, and
    // the act it made.
    let (executed, code) = json(&dir, &["run", "--execute", "p.wyj"]);
    assert_eq!(code, Some(0), "{executed}");
    assert_eq!(
        executed["ledger"]["path"], ".wyrd/ledger/run-2.wyl",
        "{executed}"
    );
    assert_eq!(executed["ledger"]["events"], 6, "{executed}");
    let (answer, _) = json(&dir, &["why", "--output", "out/report.txt"]);
    assert_eq!(answer["journal"], ".wyrd/ledger/run-2.wyl", "{answer}");
    assert_eq!(answer["found"]["file"], "as-written");
}

#[test]
fn a_ledger_that_cannot_be_written_stops_the_run_before_it_starts() {
    let dir = staged("unwritable");
    let report = run(&dir, &["--ledger", "no/such/dir/run.wyl"]);
    assert_eq!(report["status"], "error", "{report}");
    assert!(
        report["error"]
            .as_str()
            .unwrap()
            .contains("could not create the ledger"),
        "{report}"
    );
    assert!(!dir.join("out/report.txt").exists(), "nothing ran");
}

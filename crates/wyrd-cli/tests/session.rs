//! `wyrd session`: Weft served to a process over JSON lines — recorded, verified,
//! shown, and replayed — driven here by a scripted process on standard input.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::Value;

fn sandbox(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("data")).unwrap();
    fs::write(dir.join("data/in.txt"), "hello").unwrap();
    fs::write(dir.join("secret.txt"), "not for you").unwrap();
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

/// Every line a session wrote, each one JSON.
fn lines(out: &Output) -> Vec<Value> {
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|line| serde_json::from_str(line).unwrap_or_else(|e| panic!("{e}: {line}")))
        .collect()
}

const READ: &str = r#"{"id": 1, "op": "fs.read", "path": "data/in.txt"}"#;
const TOOL: &str = r#"{"id": 2, "op": "tool", "name": "upper", "args": "hello"}"#;
const TOOL_RAN: &str = r#"{"id": 2, "op": "tool.result", "ok": "HELLO"}"#;
const CLOSE: &str = r#"{"id": 3, "op": "close", "status": "ok", "value": "done"}"#;

fn record(dir: &Path) -> Vec<Value> {
    let out = session(
        dir,
        &[
            "--grant",
            "fs.read=data",
            "--record",
            "run.wyj",
            "--program",
            "agent.py",
        ],
        &[READ, TOOL, TOOL_RAN, CLOSE],
    );
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    lines(&out)
}

#[test]
fn a_recorded_session_states_its_ceiling_and_replays_from_the_record() {
    let dir = sandbox("session-record");
    let recorded = record(&dir);
    assert_eq!(recorded[0]["schema"], "wyrd.session.v0");
    assert_eq!(recorded[0]["mode"], "record");
    assert_eq!(recorded[1]["ok"], "hello");
    assert_eq!(recorded[2]["run"], true);
    assert_eq!(recorded[3]["ok"], "HELLO");
    let summary = &recorded[4]["ok"];
    assert_eq!(summary["mode"], "record");
    assert_eq!(summary["calls"], 2);
    assert_eq!(summary["journal"]["path"], "run.wyj");

    // The journal verifies, and says it is a process's, and how finely it holds.
    let wyrd = || {
        let mut command = Command::new(env!("CARGO_BIN_EXE_wyrd"));
        command.current_dir(&dir);
        command
    };
    let verified = wyrd()
        .args(["journal", "verify", "run.wyj"])
        .output()
        .unwrap();
    assert_eq!(verified.status.code(), Some(0));
    let shown = String::from_utf8_lossy(
        &wyrd()
            .args(["journal", "show", "run.wyj"])
            .output()
            .unwrap()
            .stdout,
    )
    .into_owned();
    assert!(shown.contains("a process, not a Wyrd run"), "{shown}");
    assert!(
        shown.contains("per call: each call is answered from the record"),
        "{shown}"
    );
    assert!(shown.contains("call the tool `upper`"), "{shown}");
    let shown_json: Value = serde_json::from_slice(
        &wyrd()
            .args(["journal", "show", "--json", "run.wyj"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    assert_eq!(
        shown_json["run"]["process"]["ceiling"][3]["guarantee"],
        "replay"
    );
    // `wyrd replay` replays a Wyrd run, and says how a process's journal replays instead.
    let refused: Value = serde_json::from_slice(
        &wyrd()
            .args(["replay", "--json", "run.wyj"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    assert_eq!(refused["status"], "process");
    assert!(refused["reason"]
        .as_str()
        .unwrap()
        .contains("wyrd session --replay"));

    // Replayed with the file gone: the record answers, and the tool is not asked to run.
    fs::remove_file(dir.join("data/in.txt")).unwrap();
    let out = session(
        &dir,
        &["--replay", "run.wyj", "--program", "agent.py"],
        &[READ, TOOL, CLOSE],
    );
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    let replayed = lines(&out);
    assert_eq!(replayed[0]["mode"], "replay");
    assert_eq!(replayed[1]["ok"], "hello");
    assert_eq!(
        replayed[2]["ok"], "HELLO",
        "answered from the record, not run"
    );
    let summary = &replayed[3]["ok"];
    assert_eq!(summary["matched"], true);
    assert_eq!(summary["program_changed"], false);
}

#[test]
fn a_replay_that_does_something_else_parts_from_its_record() {
    let dir = sandbox("session-diverge");
    record(&dir);
    let other = r#"{"id": 1, "op": "fs.read", "path": "data/other.txt"}"#;
    let out = session(&dir, &["--replay", "run.wyj"], &[other, CLOSE]);
    assert_eq!(out.status.code(), Some(1));
    let replayed = lines(&out);
    assert!(replayed[1]["stopped"].is_string(), "{}", replayed[1]);
    let summary = &replayed[2]["ok"];
    assert_eq!(summary["matched"], false);
    assert_eq!(summary["divergence"]["at"], "event 1");

    // A replay runs under its journal's grants, and takes no others.
    let out = session(&dir, &["--replay", "run.wyj", "--grant", "net=*"], &[CLOSE]);
    assert_eq!(out.status.code(), Some(1));
    assert!(lines(&out)[0]["refused"]
        .as_str()
        .unwrap()
        .contains("--grant"));
    // Nor does it replay a Wyrd run's journal: `wyrd replay` does.
    fs::write(dir.join("job.wy"), "module job\nfn main() -> Int { 1 }\n").unwrap();
    let ran = Command::new(env!("CARGO_BIN_EXE_wyrd"))
        .current_dir(&dir)
        .args(["run", "job.wy", "--record", "job.wyj"])
        .output()
        .unwrap();
    assert_eq!(ran.status.code(), Some(0));
    let out = session(&dir, &["--replay", "job.wyj"], &[CLOSE]);
    assert!(lines(&out)[0]["refused"]
        .as_str()
        .unwrap()
        .contains("wyrd replay"));
}

#[test]
fn a_session_that_cannot_start_says_why_in_place_of_its_greeting() {
    let dir = sandbox("session-refused");
    for (flags, named) in [
        (vec!["--grant", "disk=everything"], "--grant"),
        (vec!["--as", "wizard:merlin"], "--as"),
        (vec!["--credential", "no-at-sign"], "--credential"),
    ] {
        let out = session(&dir, &flags, &[CLOSE]);
        assert_eq!(out.status.code(), Some(1));
        let first = &lines(&out)[0];
        assert_eq!(first["schema"], "wyrd.session.v0");
        assert!(
            first["refused"].as_str().unwrap().contains(named),
            "{first}"
        );
    }
}

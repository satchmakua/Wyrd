//! `wyrd why`: the run-level causal answer for an output of a recorded run (M12) — the
//! interaction, the code that ran before it and who wrote it, the authority, every
//! observation before it, and what the run was pinned to.

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::Value;
use weft_journal::{read, Record, Writer};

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

/// `report.wy` and its data in a fresh directory, admitted to a store as
/// `human:satchel`, then recorded.
fn recorded(name: &str, source: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("examples/data")).unwrap();
    fs::write(
        dir.join("examples/data/observations.json"),
        repo_file("examples/data/observations.json"),
    )
    .unwrap();
    fs::write(dir.join("report.wy"), source).unwrap();
    let admitted = wyrd(&dir)
        .args(["admit", "report.wy", "--author", "human:satchel"])
        .output()
        .unwrap();
    assert_eq!(admitted.status.code(), Some(0), "{}", stdout(&admitted));
    let ran = wyrd(&dir)
        .args(["run", "report.wy", "--grant", "fs.read=examples/data"])
        .args([
            "--grant",
            "fs.write=out",
            "--as",
            "human:satchel",
            "--record",
            "run.wyj",
        ])
        .output()
        .unwrap();
    assert_eq!(ran.status.code(), Some(0), "{}", stdout(&ran));
    dir
}

fn why_json(dir: &Path, args: &[&str]) -> Value {
    let out = wyrd(dir)
        .arg("--json")
        .arg("why")
        .args(args)
        .output()
        .unwrap();
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e}: {}", stdout(&out)))
}

fn names(answer: &Value) -> Vec<String> {
    answer["code"]["definitions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["name"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn why_names_the_write_the_code_its_authors_the_read_and_the_grant() {
    let dir = recorded("why-report", &repo_file("examples/report.wy"));
    let out = wyrd(&dir)
        .args(["why", "run.wyj", "--output", "out/report.txt"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", stdout(&out));
    let text = stdout(&out);
    assert!(text.contains("called from  main"), "{text}");
    for name in ["load", "summarize", "line", "temperature", "main"] {
        assert!(text.contains(name), "{name} is named: {text}");
    }
    assert!(text.contains("adopted by human:satchel"), "{text}");
    assert!(text.contains("observations.json"), "{text}");
    assert!(
        text.contains("granted fs.read=examples/data, fs.write=out"),
        "{text}"
    );
    assert!(text.contains("as human:satchel"), "{text}");
    assert!(
        text.contains("seed 0") && text.contains("virtual clock"),
        "{text}"
    );
    assert!(text.contains("an upper bound"), "{text}");

    let answer = why_json(&dir, &["run.wyj", "--output", "out/report.txt"]);
    assert_eq!(answer["schema"], "wyrd.why.v0");
    assert_eq!(answer["interaction"]["op"], "fs.write");
    assert_eq!(answer["code"]["calls"], serde_json::json!(["main"]));
    assert!(answer["code"]["recorded"].as_bool().unwrap());
    let mut ran = names(&answer);
    ran.sort();
    assert_eq!(ran, ["line", "load", "main", "summarize", "temperature"]);
    for definition in answer["code"]["definitions"].as_array().unwrap() {
        assert_eq!(
            definition["hash"].as_str().map(str::len),
            Some(64),
            "{definition}"
        );
        assert_eq!(definition["author"], "human:satchel", "{definition}");
    }
    // The read of the observations, by hash, is what it observed before the write.
    let observed = answer["observations"].as_array().unwrap();
    assert_eq!(observed.len(), 1);
    assert_eq!(observed[0]["op"], "fs.read");
    assert_eq!(
        observed[0]["result"]["ok"]["blob"].as_str().map(str::len),
        Some(64)
    );
    assert!(observed[0]["args"]["real"]
        .as_str()
        .unwrap()
        .ends_with("observations.json"));
    // The authority, back to the operator's grant, and the principal.
    assert!(answer["authority"]["lineage"][0]
        .as_str()
        .unwrap()
        .contains("granted"));
    assert_eq!(answer["authority"]["principal"], "human:satchel");
    assert_eq!(
        answer["pinned"]["grants"],
        serde_json::json!(["fs.read=examples/data", "fs.write=out"])
    );
    assert_eq!(answer["pinned"]["seed"], 0);
    assert_eq!(answer["store"]["found"], true);

    // The read itself: under `main → load`, through the read-only capability `load` was
    // handed, whose lineage goes back to the grant.
    let read_at = observed[0]["index"].as_u64().unwrap().to_string();
    let read = why_json(&dir, &["run.wyj", "--event", &read_at]);
    assert_eq!(read["code"]["calls"], serde_json::json!(["main", "load"]));
    let lineage = read["authority"]["lineage"].as_array().unwrap();
    assert_eq!(lineage.len(), 2, "{lineage:?}");
    assert!(lineage[1].as_str().unwrap().contains("read-only"));
}

#[test]
fn an_edited_program_names_only_what_ran() {
    // `summarize` no longer formats each observation: `line` never runs.
    let edited = repo_file("examples/report.wy").replace(
        "        report += line(observation) ++ \"\\n\"",
        "        report += \"-\\n\"",
    );
    assert_ne!(edited, repo_file("examples/report.wy"), "the edit applies");
    let dir = recorded("why-edited", &edited);
    let answer = why_json(&dir, &["run.wyj", "--output", "out/report.txt"]);
    let ran = names(&answer);
    assert!(ran.contains(&"summarize".to_string()), "{ran:?}");
    assert!(
        ran.contains(&"temperature".to_string()),
        "sorted_by calls it: {ran:?}"
    );
    assert!(!ran.contains(&"line".to_string()), "{ran:?}");
}

#[test]
fn an_output_never_produced_is_refused_with_the_ones_that_were() {
    let dir = recorded("why-refused", &repo_file("examples/report.wy"));
    let out = wyrd(&dir)
        .args(["why", "run.wyj", "--output", "out/missing.txt"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stdout(&out).contains("repair: wyrd why run.wyj --output out/report.txt"),
        "{}",
        stdout(&out)
    );
    let refused = why_json(&dir, &["run.wyj", "--event", "99"]);
    assert!(refused["refused"]
        .as_str()
        .unwrap()
        .contains("no interaction 99"));
    assert_eq!(
        refused["outputs"]["files"],
        serde_json::json!(["out/report.txt"])
    );

    // A journal with one byte changed is refused: nothing in it can be vouched for.
    let journal = fs::read_to_string(dir.join("run.wyj")).unwrap();
    let flipped = journal.replacen("\"fs.write\"", "\"fs.writf\"", 1);
    assert_ne!(flipped, journal);
    fs::write(dir.join("flipped.wyj"), flipped).unwrap();
    let broken = why_json(&dir, &["flipped.wyj", "--result"]);
    assert!(
        broken["refused"].as_str().unwrap().contains("broken"),
        "{broken}"
    );
}

#[test]
fn the_result_names_everything_that_ran() {
    let dir = recorded("why-result", &repo_file("examples/report.wy"));
    let answer = why_json(&dir, &["run.wyj", "--result"]);
    assert!(answer["interaction"].is_null());
    assert_eq!(answer["result"]["status"], "ok");
    assert_eq!(
        answer["result"]["output"],
        serde_json::json!(["wrote out/report.txt"])
    );
    assert_eq!(names(&answer).len(), 5);
    assert_eq!(answer["observations"].as_array().unwrap().len(), 1);
}

#[test]
fn a_journal_from_before_calls_were_recorded_lists_every_definition_and_says_so() {
    let dir = recorded("why-older", &repo_file("examples/report.wy"));
    // The same run as an older toolchain would have recorded it: no calls, nothing ran.
    let journal = read(&fs::read_to_string(dir.join("run.wyj")).unwrap()).unwrap();
    let mut out = Vec::new();
    let mut writer = Writer::new(&mut out).unwrap();
    let mut blobs: Vec<_> = journal.blobs.values().cloned().collect();
    blobs.sort_by(|a, b| a.hash.cmp(&b.hash));
    for blob in blobs {
        writer.blob(&blob.text, blob.secret).unwrap();
    }
    writer
        .write(&Record::Run(Box::new(journal.header.clone())))
        .unwrap();
    for event in &journal.events {
        let mut event = event.clone();
        event.provenance.calls.clear();
        event.provenance.ran.clear();
        writer.write(&Record::Event(event)).unwrap();
    }
    let mut end = journal.end.clone().unwrap();
    end.ran.clear();
    writer.write(&Record::End(end)).unwrap();
    writer.flush().unwrap();
    drop(writer);
    fs::write(dir.join("older.wyj"), out).unwrap();

    let answer = why_json(&dir, &["older.wyj", "--output", "out/report.txt"]);
    assert_eq!(answer["code"]["recorded"], false);
    assert_eq!(names(&answer).len(), 5, "every definition of the program");
    let text = stdout(
        &wyrd(&dir)
            .args(["why", "older.wyj", "--result"])
            .output()
            .unwrap(),
    );
    assert!(text.contains("predates recorded calls"), "{text}");
}

#[test]
fn a_process_journal_answers_at_process_granularity() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("why-process");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("data")).unwrap();
    fs::write(dir.join("data/in.txt"), "hello").unwrap();
    fs::write(dir.join("agent.py"), "print('an agent')\n").unwrap();
    let mut child = wyrd(&dir)
        .args([
            "session",
            "--grant",
            "fs.read=data",
            "--record",
            "run.wyj",
            "--program",
            "agent.py",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    for request in [
        r#"{"id": 1, "op": "fs.read", "path": "data/in.txt"}"#,
        r#"{"id": 2, "op": "tool", "name": "upper", "args": "hello"}"#,
        r#"{"id": 2, "op": "tool.result", "ok": "HELLO"}"#,
        r#"{"id": 3, "op": "close", "status": "ok"}"#,
    ] {
        writeln!(stdin, "{request}").unwrap();
    }
    drop(stdin);
    assert_eq!(child.wait_with_output().unwrap().status.code(), Some(0));

    let answer = why_json(&dir, &["run.wyj", "--result"]);
    assert_eq!(answer["code"]["process"], true);
    assert!(answer["code"]["definitions"].as_array().unwrap().is_empty());
    let ops: Vec<&str> = answer["observations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|each| each["op"].as_str().unwrap())
        .collect();
    assert_eq!(ops, ["fs.read", "tool"]);
    assert_eq!(answer["observations"][1]["result"]["ok"]["bytes"], 5);
    let text = stdout(
        &wyrd(&dir)
            .args(["why", "run.wyj", "--result"])
            .output()
            .unwrap(),
    );
    assert!(
        text.contains("a process: its code is its main file"),
        "{text}"
    );
}

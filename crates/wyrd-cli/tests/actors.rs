//! Actors (M24, §13.6), against the built binary: `wyrd run` says what a run's actors
//! did; a recorded run with actors names the actor behind each interaction and replays
//! as the same run; a failure passed up to the run is reported with the actor's name;
//! and a durable run with actors, stopped anywhere, resumes to the end it would have had.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_wyrd")
}

fn wyrd(dir: &Path, args: &[&str]) -> Output {
    Command::new(binary())
        .current_dir(dir)
        .args(args)
        .output()
        .expect("the binary runs")
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A fresh directory for one test.
fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("wyrd-actors-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("out")).unwrap();
    dir
}

/// A directory holding `examples/actors.wy` and its jobs, laid out as in the repository.
fn example(name: &str) -> PathBuf {
    let dir = scratch(name);
    fs::create_dir_all(dir.join("examples/data")).unwrap();
    for file in ["examples/actors.wy", "examples/data/jobs.txt"] {
        fs::copy(repo().join(file), dir.join(file)).unwrap();
    }
    dir
}

const EXAMPLE: [&str; 6] = [
    "examples/actors.wy",
    "--grant",
    "fs.read=examples/data",
    "--grant",
    "fs.write=out",
    "--json",
];

/// `wyrd run` on the example, with `extra` flags: as text, or as JSON with `--json`.
fn run_example(dir: &Path, json: bool, extra: &[&str]) -> Output {
    let mut args = vec!["run"];
    args.extend(&EXAMPLE[..5]);
    if json {
        args.push(EXAMPLE[5]);
    }
    args.extend(extra);
    wyrd(dir, &args)
}

/// A journal's records, as JSON: every whole one.
fn records(path: &Path) -> Vec<Value> {
    fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .skip(1)
        .filter_map(|line| line.split_once(' '))
        .filter_map(|(_, record)| serde_json::from_str(record).ok())
        .collect()
}

/// A journal's events, without their times, which differ from run to run.
fn events(path: &Path) -> Vec<Value> {
    records(path)
        .into_iter()
        .filter(|record| record["kind"] == "event")
        .map(|mut event| {
            event.as_object_mut().unwrap().remove("at_us");
            event
        })
        .collect()
}

#[test]
fn the_example_says_what_its_actors_did() {
    let dir = example("report");
    let out = run_example(&dir, false, &[]);
    let text = stdout(&out);
    assert!(out.status.success(), "{text}");
    for line in [
        "<actor worker>: running, 1 done",
        "<actor worker#2>: running, 2 done",
        "wrote out/actors.txt: 4 results, 10 messages",
        "main -> Ok(4)",
        "actors: 4 spawned, 10 messages delivered, 1 failed, 1 restarted",
    ] {
        assert!(text.contains(line), "{line}\n{text}");
    }
    assert_eq!(
        fs::read_to_string(dir.join("out/actors.txt")).unwrap(),
        "27: 111 steps\n97: 118 steps\n871: 178 steps\n6171: 261 steps\n"
    );

    let out = run_example(&dir, true, &[]);
    let report: Value = serde_json::from_slice(&out.stdout).expect("JSON");
    assert_eq!(report["schema"], "wyrd.run.v0");
    assert_eq!(report["status"], "ok", "{report}");
    assert_eq!(
        report["actors"],
        json!({
            "spawned": 4, "delivered": 10, "failed": 1, "restarted": 1,
            "stopped": 0, "escalated": 0, "undelivered": 0,
        })
    );
    // The report reads back as it was written.
    let again: Value = serde_json::from_str(&report.to_string()).unwrap();
    assert_eq!(again, report);

    // A run with no actors says nothing of them.
    fs::write(dir.join("plain.wy"), "module m\nfn main() { 1 }\n").unwrap();
    let plain = stdout(&wyrd(&dir, &["run", "plain.wy"]));
    assert!(!plain.contains("actors:"), "{plain}");
    let plain: Value =
        serde_json::from_slice(&wyrd(&dir, &["run", "plain.wy", "--json"]).stdout).expect("JSON");
    assert!(plain.get("actors").is_none(), "{plain}");
}

#[test]
fn a_recorded_run_with_actors_names_them_and_replays_as_the_same_run() {
    let dir = example("record");
    let out = run_example(&dir, false, &["--record", "run.wyj"]);
    assert!(out.status.success(), "{}", stdout(&out));

    // The read is the reader's; the write is the run's own code's.
    let shown = stdout(&wyrd(&dir, &["journal", "show", "run.wyj"]));
    assert!(
        shown.contains("Fs.read `examples/data/jobs.txt`") && shown.contains("in actor `reader`"),
        "{shown}"
    );
    let actors: Vec<(String, String)> = events(&dir.join("run.wyj"))
        .iter()
        .filter(|event| event["op"] != "fs.resolve")
        .map(|event| {
            (
                event["op"].as_str().unwrap_or_default().to_string(),
                event["provenance"]["actor"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
            )
        })
        .collect();
    assert_eq!(
        actors,
        [
            ("fs.read".to_string(), "reader".to_string()),
            ("fs.write".to_string(), String::new()),
        ]
    );

    // What the report was written from was read by the reader.
    let why = stdout(&wyrd(
        &dir,
        &["why", "run.wyj", "--output", "out/actors.txt"],
    ));
    assert!(
        why.contains("jobs.txt →") && why.contains(", in actor `reader`"),
        "{why}"
    );

    let replayed = wyrd(&dir, &["replay", "run.wyj"]);
    assert!(
        stdout(&replayed).contains("the same 6 interactions"),
        "{}",
        stdout(&replayed)
    );
    let replayed: Value =
        serde_json::from_slice(&wyrd(&dir, &["replay", "run.wyj", "--json"]).stdout).unwrap();
    assert_eq!(replayed["status"], "replayed", "{replayed}");

    // The same program with its reader renamed makes the same read as another actor: the
    // replay parts from the record there.
    let program = fs::read_to_string(dir.join("examples/actors.wy")).unwrap();
    fs::write(
        dir.join("renamed.wy"),
        program.replace("\"reader\"", "\"loader\""),
    )
    .unwrap();
    let parted = wyrd(&dir, &["replay", "run.wyj", "--program", "renamed.wy"]);
    let text = stdout(&parted);
    assert_eq!(parted.status.code(), Some(1), "{text}");
    assert!(
        text.contains("in actor `reader`") && text.contains("in actor `loader`"),
        "{text}"
    );
}

#[test]
fn a_failure_passed_up_to_the_run_is_reported_with_the_actors_name() {
    let dir = scratch("escalated");
    fs::write(
        dir.join("prog.wy"),
        r#"module m

fn share(total: Int, n: Int) -> Int {
    total + 100 / n
}

fn main() -> Int {
    let a = Actor.spawn("splitter", share, 0, Supervisor.restart(1))
    Actor.send(a, 4)
    Actor.send(a, 0)
    Actor.send(a, 0)
    Actor.run()
}
"#,
    )
    .unwrap();
    let out = wyrd(&dir, &["run", "prog.wy"]);
    let text = stdout(&out);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(
        text.contains(
            "runtime error[W3010]: actor `splitter` failed again after 1 restart: division by zero"
        ),
        "{text}"
    );
    let report: Value =
        serde_json::from_slice(&wyrd(&dir, &["run", "prog.wy", "--json"]).stdout).unwrap();
    assert_eq!(report["status"], "error", "{report}");
    assert_eq!(report["code"], "W3010", "{report}");
    // Where the behavior went wrong: `100 / n`, on line 4.
    assert_eq!(report["line"], 4, "{report}");
    assert_eq!(report["column"], 13, "{report}");
}

/// A durable run whose actor reads `COUNT` numbers, writes 100 divided by each, and says
/// so. One number is 0: the actor fails on it, and its supervisor restarts it.
const DURABLE: &str = r#"module m

durable fn main(fs: Fs) -> Int uses { io.fs.read, io.fs.write, io.print, clock, spawn } {
    let writer = Actor.spawn("writer", fn(count, i) {
        let n = fs.read("in/" ++ i ++ ".txt").unwrap().trim().to_int().unwrap()
        fs.write("out/" ++ i ++ ".txt", "" ++ (100 / n)).unwrap()
        io.print("wrote " ++ i)
        clock.sleep(WAIT)
        count + 1
    }, 0, Supervisor.restart(3))
    for i in range(0, COUNT) {
        Actor.send(writer, i)
    }
    Actor.run()
    Actor.state(writer)
}
"#;

const DURABLE_GRANTS: [&str; 4] = ["--grant", "fs.read=in", "--grant", "fs.write=out"];

/// A directory with the durable program and `count` numbers, the third of them 0.
fn durable_sandbox(name: &str, count: usize, wait_ms: u64) -> PathBuf {
    let dir = scratch(name);
    fs::create_dir_all(dir.join("in")).unwrap();
    for i in 0..count {
        let n = if i == 2 { 0 } else { i * 10 + 3 };
        fs::write(dir.join(format!("in/{i}.txt")), format!("{n}\n")).unwrap();
    }
    let program = DURABLE
        .replace("COUNT", &count.to_string())
        .replace("WAIT", &wait_ms.to_string());
    fs::write(dir.join("prog.wy"), program).unwrap();
    dir
}

/// What the durable program comes to for `count` numbers: the messages after the
/// restart, and the files it writes.
fn durable_end(count: usize) -> (u64, Vec<(String, String)>) {
    let files = (0..count)
        .filter(|i| *i != 2)
        .map(|i| (format!("{i}.txt"), (100 / (i * 10 + 3)).to_string()))
        .collect();
    (u64::try_from(count - 3).unwrap(), files)
}

/// The files a run left in `out/`, by name, with what each holds.
fn outputs(dir: &Path) -> Vec<(String, String)> {
    let mut files: Vec<(String, String)> = fs::read_dir(dir.join("out"))
        .unwrap()
        .map(|entry| {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            (name, fs::read_to_string(&path).unwrap())
        })
        .collect();
    files.sort();
    files
}

fn durably(dir: &Path, journal: &str, real_clock: bool) -> Command {
    let mut command = Command::new(binary());
    command
        .current_dir(dir)
        .args(["run", "prog.wy"])
        .args(DURABLE_GRANTS)
        .args(["--durable", journal]);
    if real_clock {
        command.arg("--real-clock");
    }
    command
}

#[test]
fn a_durable_run_with_actors_cut_anywhere_resumes_to_the_same_end() {
    let count = 4;
    let (total, files) = durable_end(count);
    let dir = durable_sandbox("cut", count, 10);
    let whole = durably(&dir, "whole.wyj", false).output().unwrap();
    assert!(whole.status.success(), "{}", stdout(&whole));
    assert!(
        stdout(&whole).contains(&format!("main -> {total}")),
        "{}",
        stdout(&whole)
    );
    assert_eq!(outputs(&dir), files);
    let want = events(&dir.join("whole.wyj"));
    assert!(
        want.iter().all(|event| event["op"] == "fs.resolve"
            || event["provenance"]["actor"] == "writer"
            || event["provenance"]["operation"] == "grant"),
        "every interaction but the grants' is the writer's"
    );

    // Every way the run could have been stopped: after each record, and halfway through
    // writing each line. Each is resumed, from an empty `out/`, and comes to the same end.
    let bytes = fs::read(dir.join("whole.wyj")).unwrap();
    let lines: Vec<&[u8]> = bytes
        .split(|b| *b == b'\n')
        .filter(|l| !l.is_empty())
        .collect();
    let header = lines
        .iter()
        .position(|line| String::from_utf8_lossy(line).contains("\"kind\":\"run\""))
        .unwrap();
    let mut resumed = 0;
    for k in header + 1..lines.len() {
        let mut kept: Vec<u8> = lines[..k].join(&b'\n');
        kept.push(b'\n');
        let mut torn = kept.clone();
        torn.extend_from_slice(&lines[k][..lines[k].len() / 2]);
        for (name, cut) in [
            (format!("after line {k}"), kept),
            (format!("torn {k}"), torn),
        ] {
            for file in fs::read_dir(dir.join("out")).unwrap() {
                fs::remove_file(file.unwrap().path()).unwrap();
            }
            fs::write(dir.join("cut.wyj"), &cut).unwrap();
            let out = wyrd(&dir, &["--json", "durable", "resume", "cut.wyj"]);
            let report: Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(report["status"], "ok", "{name}: {report}");
            assert_eq!(report["value"]["value"], total, "{name}: {report}");
            assert_eq!(report["actors"]["restarted"], 1, "{name}: {report}");
            assert_eq!(events(&dir.join("cut.wyj")), want, "{name}");
            resumed += 1;
        }
    }
    assert!(resumed >= 10, "{resumed} cuts resumed");
}

#[test]
fn a_durable_run_with_actors_killed_partway_resumes_to_the_same_end() {
    // On the host's clock, so that the run is still going when it is killed: each
    // message waits a quarter of a second.
    // Both runs are made in one directory, so the paths they resolve are the same.
    let count = 6;
    let (total, files) = durable_end(count);
    let dir = durable_sandbox("killed", count, 250);
    let whole = durably(&dir, "whole.wyj", true).output().unwrap();
    assert!(whole.status.success(), "{}", stdout(&whole));
    let want = events(&dir.join("whole.wyj"));
    for file in fs::read_dir(dir.join("out")).unwrap() {
        fs::remove_file(file.unwrap().path()).unwrap();
    }

    let journal = dir.join("run.wyj");
    let mut child = durably(&dir, "run.wyj", true)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    // Kill it once two of its writes are on the record.
    let started = Instant::now();
    loop {
        let writes = events(&journal)
            .iter()
            .filter(|event| event["op"] == "fs.write")
            .count();
        if writes >= 2 {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "the run never wrote twice"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    child.kill().unwrap();
    child.wait().unwrap();
    let ends = records(&journal)
        .iter()
        .filter(|record| record["kind"] == "end")
        .count();
    assert_eq!(ends, 0, "the kill landed before the run ended");

    let resumed = wyrd(&dir, &["--json", "durable", "resume", "run.wyj"]);
    let report: Value = serde_json::from_slice(&resumed.stdout).unwrap();
    assert_eq!(report["status"], "ok", "{report}");
    assert_eq!(report["value"]["value"], total, "{report}");
    assert_eq!(events(&journal), want);
    assert_eq!(outputs(&dir), files);
    let replayed = stdout(&wyrd(&dir, &["replay", "run.wyj"]));
    assert!(replayed.contains("the same"), "{replayed}");
}

//! `wyrd run --compiled` and `wyrd replay --compiled` (M20, M20.5), against the built
//! binary: a program that reads a file, prints, and writes one, with its pure functions —
//! numbers and text — run as native code. Compiled code performs no effects, so the run
//! does in the world what an interpreted run does, its journal holds the same
//! interactions with the same provenance, each recording replays the other way, and `why`
//! names the same code. The same holds for the flagship's routine, and for the published
//! journal of the sixth G1 run, whose harness is a real program of thirty functions.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A directory holding the example and its data, as the example expects to find them.
fn sandbox(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("wyrd-tiered-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("examples/data")).unwrap();
    std::fs::create_dir_all(dir.join("out")).unwrap();
    std::fs::copy(
        repo().join("examples/data/numbers.txt"),
        dir.join("examples/data/numbers.txt"),
    )
    .unwrap();
    // The example's longest run is sought below 300000, which takes an interpreted run
    // tens of seconds; these tests seek it below 3000.
    let program = std::fs::read_to_string(repo().join("examples/tiered.wy")).unwrap();
    std::fs::write(
        dir.join("examples/tiered.wy"),
        program.replace("300000", "3000"),
    )
    .unwrap();
    dir
}

/// A JSON value without its times, which differ run to run.
fn untimed(mut value: Value) -> Value {
    match &mut value {
        Value::Object(map) => {
            map.remove("at_us");
            map.remove("duration_us");
            for (_, inner) in map.iter_mut() {
                *inner = untimed(inner.take());
            }
        }
        Value::Array(items) => {
            for inner in items.iter_mut() {
                *inner = untimed(inner.take());
            }
        }
        _ => {}
    }
    value
}

fn wyrd(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_wyrd"))
        .current_dir(dir)
        .args(args)
        .output()
        .expect("the binary runs")
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Run the example, recorded to `journal`, compiled or not.
fn run(dir: &Path, journal: &str, compiled: bool) -> Output {
    let mut args = vec![
        "run",
        "examples/tiered.wy",
        "--grant",
        "fs.read=examples/data",
        "--grant",
        "fs.write=out",
        "--max-steps",
        "1000000000",
        "--record",
        journal,
    ];
    if compiled {
        args.push("--compiled");
    }
    wyrd(dir, &args)
}

/// A journal's events and its end, without the times, which differ run to run.
fn interactions(path: &Path) -> Vec<Value> {
    let text = std::fs::read_to_string(path).unwrap();
    text.lines()
        .skip(1)
        .filter_map(|line| line.split_once(' '))
        .map(|(_, record)| serde_json::from_str::<Value>(record).unwrap())
        .filter(|record| record["kind"] == "event" || record["kind"] == "end")
        .map(untimed)
        .collect()
}

#[test]
fn a_compiled_run_does_in_the_world_what_an_interpreted_one_does() {
    let dir = sandbox("world");
    let interpreted = run(&dir, "interpreted.wyj", false);
    assert!(interpreted.status.success(), "{}", stdout(&interpreted));
    let wrote_interpreted = std::fs::read_to_string(dir.join("out/tiered.txt")).unwrap();
    let compiled = run(&dir, "compiled.wyj", true);
    assert!(compiled.status.success(), "{}", stdout(&compiled));
    let wrote_compiled = std::fs::read_to_string(dir.join("out/tiered.txt")).unwrap();
    assert_eq!(wrote_compiled, wrote_interpreted);
    assert!(
        wrote_compiled.contains("837799: 524 steps, composite"),
        "{wrote_compiled}"
    );
    // The same lines printed, and the same result; the compiled run says how much of
    // it was compiled.
    let (a, b) = (stdout(&interpreted), stdout(&compiled));
    // Every function compiles since M20.6: `main` is the one native call, and its three
    // effects — the read, the print, the write — it asks the run for.
    assert!(
        b.contains(
            "main -> Ok(8)  (3 effect performances, seed 0, compiled: 5 of 5 functions, \
             1 native call, 3 calls back)"
        ),
        "{b}"
    );
    let printed = |text: &str| {
        text.lines()
            .take_while(|line| !line.is_empty())
            .map(str::to_string)
            .collect::<Vec<_>>()
    };
    assert_eq!(printed(&a), printed(&b));

    // The journals hold the same interactions, provenance and all — `ran` included,
    // which names the functions that ran as native code.
    let (a, b) = (
        interactions(&dir.join("interpreted.wyj")),
        interactions(&dir.join("compiled.wyj")),
    );
    assert_eq!(a, b);
    let write = a
        .iter()
        .find(|e| e["op"] == "fs.write")
        .expect("the report is written");
    let ran: Vec<&str> = write["provenance"]["ran"]
        .as_array()
        .unwrap()
        .iter()
        .map(|name| name.as_str().unwrap())
        .collect();
    assert_eq!(ran, ["collatz", "line", "longest_below", "prime"]);
}

#[test]
fn each_recording_replays_the_other_way() {
    let dir = sandbox("replay");
    assert!(run(&dir, "interpreted.wyj", false).status.success());
    assert!(run(&dir, "compiled.wyj", true).status.success());
    for (journal, compiled) in [("compiled.wyj", false), ("interpreted.wyj", true)] {
        let mut args = vec!["--json", "replay", journal];
        if compiled {
            args.push("--compiled");
        }
        let out = wyrd(&dir, &args);
        let replayed: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(replayed["status"], "replayed", "{journal}: {replayed}");
        assert_eq!(replayed["interactions"]["answered"], 6, "{journal}");
    }
}

/// `wyrd why` for an output of a recorded run, without what differs between two recordings
/// of the same run: the journal's own name and head, and the times.
fn why(dir: &Path, journal: &str, output: &str) -> Value {
    let out = wyrd(dir, &["--json", "why", journal, "--output", output]);
    let mut answer: Value = serde_json::from_slice(&out.stdout).unwrap();
    let map = answer.as_object_mut().unwrap();
    map.remove("journal");
    map.remove("head");
    untimed(answer)
}

#[test]
fn why_names_the_same_code_either_way() {
    let dir = sandbox("why");
    assert!(run(&dir, "interpreted.wyj", false).status.success());
    assert!(run(&dir, "compiled.wyj", true).status.success());
    let a = why(&dir, "interpreted.wyj", "out/tiered.txt");
    let b = why(&dir, "compiled.wyj", "out/tiered.txt");
    assert_eq!(a, b);
    assert!(a.to_string().contains("longest_below"), "{a}");
}

#[test]
fn the_flagships_routine_runs_the_same_with_its_core_compiled() {
    // The flagship (M14.5) as its revision left it, every function compiled (M20.6):
    // `assess` judges the readings itself, and `fetch_obs` and `main` ask the run for
    // their reads, their write, and the function literal `fetch_obs` maps with. What the
    // run writes, its interactions with their provenance, each recording's replay the
    // other way, and the causal answer for its output are the same.
    let flagship = repo().join("examples/flagship");
    let dir = std::env::temp_dir().join(format!("wyrd-tiered-flagship-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("data/obs")).unwrap();
    for file in ["forecast.wy", "ticket.md", "patch-2.wy", "data/obs/PDX.txt"] {
        std::fs::copy(flagship.join(file), dir.join(file)).unwrap();
    }
    for admit in [
        &["admit", "forecast.wy", "--author", "human:satchel"][..],
        &[
            "admit",
            "forecast.wy",
            "--patch",
            "patch-2.wy",
            "--author",
            "human:satchel/agent:patchbot/model:scripted@1",
            "--instruction",
            "ticket.md",
        ],
    ] {
        let out = wyrd(&dir, admit);
        assert!(out.status.success(), "{admit:?}: {}", stdout(&out));
    }
    let built: Value =
        serde_json::from_slice(&wyrd(&dir, &["--json", "build", "forecast.wy"]).stdout).unwrap();
    let native: Vec<&str> = built["functions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["native"] == true)
        .map(|f| f["name"].as_str().unwrap())
        .collect();
    assert_eq!(native, ["fetch_obs", "assess", "main"], "{built}");

    let run = |journal: &str, compiled: bool| -> String {
        let mut args = vec![
            "run",
            "forecast.wy",
            "--grant",
            "fs.read=data",
            "--grant",
            "fs.write=out",
            "--as",
            "human:satchel",
            "--record",
            journal,
        ];
        if compiled {
            args.push("--compiled");
        }
        let out = wyrd(&dir, &args);
        assert!(out.status.success(), "{}", stdout(&out));
        std::fs::read_to_string(dir.join("out/forecast.txt")).unwrap()
    };
    let wrote = run("interpreted.wyj", false);
    assert_eq!(run("compiled.wyj", true), wrote);
    assert_eq!(
        interactions(&dir.join("interpreted.wyj")),
        interactions(&dir.join("compiled.wyj"))
    );
    for (journal, compiled) in [("compiled.wyj", false), ("interpreted.wyj", true)] {
        let mut args = vec!["--json", "replay", journal];
        if compiled {
            args.push("--compiled");
        }
        let replayed: Value = serde_json::from_slice(&wyrd(&dir, &args).stdout).unwrap();
        assert_eq!(replayed["status"], "replayed", "{journal}: {replayed}");
        if compiled {
            assert_eq!(replayed["native"]["calls"], 1, "{replayed}");
        }
    }
    let a = why(&dir, "interpreted.wyj", "out/forecast.txt");
    assert_eq!(a, why(&dir, "compiled.wyj", "out/forecast.txt"));
    assert!(a.to_string().contains("assess"), "{a}");
}

#[test]
fn the_sixth_g1_journal_replays_with_its_whole_harness_compiled() {
    // Every one of the harness's thirty functions runs as compiled code (M20.6), asking
    // the run for its effects: the replay makes the recorded run's interactions, prints
    // its output, and ends with its result. A change to diagnostics stops this journal
    // replaying, and comes with a new measurement (bench/results/README.md); this then
    // names the new measurement's journal.
    let repo = repo();
    let built: Value =
        serde_json::from_slice(&wyrd(&repo, &["--json", "build", "bench/learnability.wy"]).stdout)
            .unwrap();
    let functions = built["functions"].as_array().unwrap().len();
    assert_eq!(functions, 30, "{built}");
    assert_eq!(built["compiled"], 30, "every function compiles: {built}");
    let out = wyrd(
        &repo,
        &[
            "--json",
            "replay",
            "bench/results/learnability-6.public.wyj",
            "--compiled",
        ],
    );
    let replayed: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(replayed["status"], "replayed", "{replayed}");
    assert_eq!(replayed["interactions"]["answered"], 622, "{replayed}");
    assert!(
        replayed["native"]["calls"]
            .as_u64()
            .is_some_and(|calls| calls > 0),
        "{replayed}"
    );
    assert!(
        replayed["native"]["called_back"]
            .as_u64()
            .is_some_and(|asked| asked > 0),
        "{replayed}"
    );
    assert_eq!(replayed["native"]["handed_back"], 0, "{replayed}");
}

#[test]
fn a_compiled_run_keeps_the_runs_budget_of_steps() {
    // The budget is the run's: compiled code spends from it, and a run that uses it up
    // in compiled code says so, with the run's budget named.
    let dir = sandbox("budget");
    let out = wyrd(
        &dir,
        &[
            "--json",
            "run",
            "examples/tiered.wy",
            "--grant",
            "fs.read=examples/data",
            "--grant",
            "fs.write=out",
            "--max-steps",
            "100000",
            "--compiled",
        ],
    );
    let failed: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(failed["code"], "W3009", "{failed}");
    assert!(
        failed["error"]
            .as_str()
            .is_some_and(|e| e.contains("whole budget of 100000 steps in compiled code")),
        "{failed}"
    );
}

#[test]
fn a_write_before_a_failure_in_compiled_code_is_made_once() {
    // `save` asks the run for the write; then `main` unwraps a number that is not there,
    // and hands its call back. Running it again answers the write from the record, so
    // the journal holds one write — the same journal an interpreted run makes,
    // provenance and all — and the failure is the interpreter's.
    let dir = sandbox("once");
    std::fs::write(
        dir.join("once.wy"),
        r#"module m
fn save(fs: Fs, name: Str, text: Str) -> Result uses { io.fs.write } {
    fs.write("out/" ++ name, text)
}
fn main(fs: Fs) -> Int uses { io.fs.write } {
    save(fs, "first.txt", "one")
    "two".to_int().unwrap()
}
"#,
    )
    .unwrap();
    let record = |journal: &str, compiled: bool| -> Value {
        let mut args = vec![
            "--json",
            "run",
            "once.wy",
            "--grant",
            "fs.write=out",
            "--record",
            journal,
        ];
        if compiled {
            args.push("--compiled");
        }
        let mut report: Value = serde_json::from_slice(&wyrd(&dir, &args).stdout).unwrap();
        // How much compiled, and the journal's and the ledger's own names, heads, and
        // times, are all that differ; the journals' events are compared below.
        let facts = report.as_object_mut().unwrap();
        facts.remove("compiled");
        facts.remove("journal");
        assert!(facts.remove("ledger").is_some(), "{report}");
        report
    };
    let interpreted = record("interpreted.wyj", false);
    assert_eq!(interpreted["code"], "W3000", "{interpreted}");
    assert_eq!(record("compiled.wyj", true), interpreted);
    let (a, b) = (
        interactions(&dir.join("interpreted.wyj")),
        interactions(&dir.join("compiled.wyj")),
    );
    assert_eq!(a, b);
    let writes = b.iter().filter(|event| event["op"] == "fs.write").count();
    assert_eq!(writes, 1, "{b:#?}");
}

#[test]
fn a_call_on_a_capability_in_compiled_code_goes_to_the_broker() {
    // A pure function may be handed a capability and pass it along — here inside a list,
    // where the checker cannot see what it is — so compiled code can hold one. It answers
    // no call on it: the interpreter takes the call to the broker, which refuses an
    // operation the capability does not have, as it does when nothing is compiled.
    let dir = sandbox("authority");
    std::fs::write(
        dir.join("label.wy"),
        "module m\n\
         fn label(caps: List) -> Str { caps.get(0).unwrap().to_str() }\n\
         fn main(fs: Fs) -> Str uses { io.fs.read } { label([fs]) }\n",
    )
    .unwrap();
    let outcome = |compiled: bool| -> Value {
        let mut args = vec![
            "--json",
            "run",
            "label.wy",
            "--grant",
            "fs.read=examples/data",
        ];
        if compiled {
            args.push("--compiled");
        }
        let mut report: Value = serde_json::from_slice(&wyrd(&dir, &args).stdout).unwrap();
        // Only a compiled run says how much of it compiled, and each run names its own
        // ledger; the rest is the same.
        let facts = report.as_object_mut().unwrap();
        let reported = facts.remove("compiled");
        assert!(facts.remove("ledger").is_some(), "{report}");
        assert_eq!(reported.is_some(), compiled, "{report}");
        report
    };
    let interpreted = outcome(false);
    assert_eq!(interpreted["code"], "W2110", "{interpreted}");
    assert_eq!(outcome(true), interpreted);
}

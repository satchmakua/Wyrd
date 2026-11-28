//! `wyrd run --component` (M23), against the built binary: the flagship's routine made
//! inside Weft's component under Wasmtime records the journal a run made here records,
//! and that journal verifies, replays, and explains as the native one does. What the
//! broker inside refuses, it refuses as the broker here does.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::OnceLock;

use serde_json::Value;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The component's module, built from the guest crate for wasm32 once per test run, into
/// a target directory of its own so it does not wait on the build this test is part of.
fn component() -> &'static str {
    static MODULE: OnceLock<String> = OnceLock::new();
    MODULE.get_or_init(|| {
        let target = repo().join("target").join("component");
        let status = Command::new(env!("CARGO"))
            .current_dir(repo())
            .args(["build", "--release", "-j", "4", "-p", "weft-component"])
            .args(["--target", "wasm32-unknown-unknown", "--target-dir"])
            .arg(&target)
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("RUSTFLAGS")
            .env_remove("CARGO_ENCODED_RUSTFLAGS")
            .env_remove("RUSTC_WORKSPACE_WRAPPER")
            .env_remove("RUSTC_WRAPPER")
            .status()
            .expect("cargo runs");
        assert!(status.success(), "the component builds");
        let module = target.join("wasm32-unknown-unknown/release/weft_component.wasm");
        assert!(module.exists(), "{}", module.display());
        module.display().to_string()
    })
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

/// The flagship's files in a directory of their own, with its module admitted and its
/// change accepted, as its first beats leave them.
fn flagship(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("wyrd-component-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("data/obs")).unwrap();
    let here = repo().join("examples/flagship");
    for file in ["forecast.wy", "ticket.md", "patch-1.wy", "patch-2.wy"] {
        fs::copy(here.join(file), dir.join(file)).unwrap();
    }
    for entry in fs::read_dir(here.join("data/obs")).unwrap() {
        let path = entry.unwrap().path();
        fs::copy(&path, dir.join("data/obs").join(path.file_name().unwrap())).unwrap();
    }
    let author = "human:satchel/agent:patchbot/model:scripted@1";
    assert!(
        wyrd(&dir, &["admit", "forecast.wy", "--author", "human:satchel"])
            .status
            .success()
    );
    assert!(wyrd(
        &dir,
        &[
            "admit",
            "forecast.wy",
            "--patch",
            "patch-2.wy",
            "--author",
            author,
            "--instruction",
            "ticket.md"
        ]
    )
    .status
    .success());
    dir
}

const RUN: [&str; 8] = [
    "run",
    "forecast.wy",
    "--grant",
    "fs.read=data",
    "--grant",
    "fs.write=out",
    "--as",
    "human:satchel",
];

/// A journal's records as JSON, without the times that differ from run to run.
fn untimed(path: &Path) -> Vec<Value> {
    fs::read_to_string(path)
        .unwrap()
        .lines()
        .skip(1)
        .map(|line| {
            let mut record: Value = serde_json::from_str(line.split_once(' ').unwrap().1).unwrap();
            if let Some(record) = record.as_object_mut() {
                for time in ["at_us", "recorded_at_ms", "duration_us"] {
                    record.remove(time);
                }
            }
            record
        })
        .collect()
}

#[test]
fn the_flagship_routine_inside_the_component_records_the_journal_a_run_here_records() {
    let dir = flagship("same");
    let mut native = RUN.to_vec();
    native.extend(["--record", "native.wyj"]);
    let here = wyrd(&dir, &native);
    assert!(here.status.success(), "{}", stdout(&here));
    let forecast = fs::read_to_string(dir.join("out/forecast.txt")).unwrap();
    fs::remove_dir_all(dir.join("out")).unwrap();

    let mut inside = vec!["--json"];
    inside.extend(RUN);
    inside.extend(["--record", "component.wyj", "--component", component()]);
    let out = wyrd(&dir, &inside);
    assert!(out.status.success(), "{}", stdout(&out));
    let report: Value = serde_json::from_slice(&out.stdout).expect("a JSON report");
    assert_eq!(report["schema"], "wyrd.run.v0");
    assert_eq!(report["status"], "ok");
    assert_eq!(report["value"]["value"], "PDX: freezing (4 readings)");
    let weft = &report["component"];
    assert_eq!(weft["hash"].as_str().map(str::len), Some(64), "{weft}");
    assert_eq!(
        weft["imports"],
        serde_json::json!(["weft:run/host@0.1.0", "weft:run/journal@0.1.0"])
    );
    assert_eq!(report["journal"]["events"], 6);
    // Four places located, two grants and two paths resolved, a file read and one
    // written: the six interactions, and the four that are not, crossed to the host.
    assert_eq!(weft["crossed"]["host"], 10, "{weft}");
    assert_eq!(
        fs::read_to_string(dir.join("out/forecast.txt")).unwrap(),
        forecast,
        "the same forecast, written by the run inside"
    );

    // The same journal: header, every interaction with its provenance, and the end.
    assert_eq!(
        untimed(&dir.join("component.wyj")),
        untimed(&dir.join("native.wyj"))
    );
    // Which the toolchain reads as it reads its own.
    let verified = stdout(&wyrd(&dir, &["journal", "verify", "component.wyj"]));
    assert!(verified.contains("intact"), "{verified}");
    let replayed = stdout(&wyrd(&dir, &["replay", "component.wyj"]));
    assert!(replayed.contains("the same 6 interactions"), "{replayed}");
    let why = |journal: &str| {
        let text = stdout(&wyrd(
            &dir,
            &["why", journal, "--output", "out/forecast.txt"],
        ));
        let head = text
            .split("(head ")
            .nth(1)
            .map(|rest| rest[..16].to_string());
        let text = text.replace(journal, "<journal>");
        head.map_or(text.clone(), |head| text.replace(&head, "<head>"))
    };
    assert_eq!(why("component.wyj"), why("native.wyj"));
}

#[test]
fn a_run_with_actors_inside_the_component_records_the_journal_a_run_here_records() {
    // `examples/actors.wy` (M24): its scheduler and supervisors are the interpreter's, so
    // inside the component they deliver, fail, and restart as they do here.
    let dir = std::env::temp_dir().join(format!("wyrd-component-actors-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("examples/data")).unwrap();
    fs::create_dir_all(dir.join("out")).unwrap();
    for file in ["examples/actors.wy", "examples/data/jobs.txt"] {
        fs::copy(repo().join(file), dir.join(file)).unwrap();
    }
    let run = [
        "--json",
        "run",
        "examples/actors.wy",
        "--grant",
        "fs.read=examples/data",
        "--grant",
        "fs.write=out",
    ];
    let mut native = run.to_vec();
    native.extend(["--record", "native.wyj"]);
    let here: Value = serde_json::from_slice(&wyrd(&dir, &native).stdout).expect("JSON");
    assert_eq!(here["status"], "ok", "{here}");
    let mut inside = run.to_vec();
    inside.extend(["--record", "component.wyj", "--component", component()]);
    let there: Value = serde_json::from_slice(&wyrd(&dir, &inside).stdout).expect("JSON");
    assert_eq!(there["status"], "ok", "{there}");
    assert_eq!(there["value"], here["value"]);
    assert_eq!(there["output"], here["output"]);
    assert_eq!(there["actors"], here["actors"]);
    assert_eq!(there["actors"]["restarted"], 1, "{there}");
    assert_eq!(
        untimed(&dir.join("component.wyj")),
        untimed(&dir.join("native.wyj"))
    );
}

#[test]
fn what_the_broker_inside_refuses_it_refuses_as_the_broker_here_does() {
    // A read outside the granted directory: the component's broker, reading this host's
    // paths by its rules, refuses it with the same diagnostic, the same limit as data,
    // and the same repair as the broker here.
    let dir = flagship("refused");
    fs::write(dir.join("secret.txt"), "not granted\n").unwrap();
    fs::write(
        dir.join("peek.wy"),
        "module peek\nfn main(fs: Fs) -> Str uses { io.fs.read } {\n    fs.read(\"secret.txt\").unwrap_or(\"none\")\n}\n",
    )
    .unwrap();
    let peek = ["--json", "run", "peek.wy", "--grant", "fs.read=data"];
    let mut here: Value = serde_json::from_slice(&wyrd(&dir, &peek).stdout).unwrap();
    let mut inside_args = peek.to_vec();
    inside_args.extend(["--component", component()]);
    let mut inside: Value = serde_json::from_slice(&wyrd(&dir, &inside_args).stdout).unwrap();
    assert_eq!(here["status"], "error", "{here}");
    assert_eq!(here["code"], "W2110", "{here}");
    assert!(inside
        .as_object_mut()
        .unwrap()
        .remove("component")
        .is_some());
    // The run made here writes a ledger; a run inside the component writes none yet.
    assert!(here.as_object_mut().unwrap().remove("ledger").is_some());
    assert!(inside.get("ledger").is_none(), "{inside}");
    assert_eq!(inside, here);
}

#[test]
fn a_run_refused_before_it_starts_is_refused_the_same_inside_the_component() {
    // Nothing is granted by default, wherever the run would have been made.
    let dir = flagship("default-deny");
    let refused = ["run", "forecast.wy", "--as", "human:satchel"];
    let here = wyrd(&dir, &refused);
    let mut inside_args = refused.to_vec();
    inside_args.extend(["--component", component()]);
    let inside = wyrd(&dir, &inside_args);
    assert_eq!(inside.status.code(), Some(1));
    assert_eq!(stdout(&inside), stdout(&here));
}

#[test]
fn a_run_with_no_component_to_run_in_is_refused_with_the_build_as_its_repair() {
    let dir = flagship("no-component");
    let mut args = vec!["--json"];
    args.extend(RUN);
    args.extend(["--component", "nowhere.wasm"]);
    let out = wyrd(&dir, &args);
    assert_eq!(out.status.code(), Some(1));
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["status"], "refused");
    let refusal = &report["refusals"][0];
    assert_eq!(refusal["code"], "W6001", "{report}");
    assert!(refusal["repair"]["command"]
        .as_str()
        .is_some_and(|command| command.contains("-p weft-component")));
    assert!(!dir.join("out/forecast.txt").exists(), "nothing ran");
    let text = stdout(&wyrd(&dir, &args[1..]));
    assert!(text.contains("error[W6001]"), "{text}");
}

//! Weft's component under Wasmtime (M23): what it imports, and runs made inside it held
//! to the same runs made in this process.

mod common;

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use common::weft;

use weft_component::{Answer, Request, SCHEMA};
use weft_journal::{read, Clock, Recorder, Recording};
use wyrd_eval::{Grants, NoWorld, Outcome, RunConfig};

/// A journal's bytes, shared with the component's host so a test can read them after.
#[derive(Clone, Default)]
struct Shared(Arc<Mutex<Vec<u8>>>);

impl Write for Shared {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn request(source: &str, grants: &[&str], recording: Option<Recording>) -> Request {
    Request {
        schema: SCHEMA.to_string(),
        source: source.to_string(),
        entry: "main".to_string(),
        seed: 7,
        max_steps: 10_000_000,
        grants: grants.iter().map(ToString::to_string).collect(),
        env: Vec::new(),
        real_clock: false,
        clock_start_ms: 0,
        principal: wyrd_eval::operator(),
        recording,
    }
}

fn finished(answer: &Answer) -> &wyrd_eval::Finished {
    match &answer.outcome {
        Ok(Outcome::Finished(finished)) => finished,
        other => panic!("the run did not finish: {other:?}"),
    }
}

#[test]
fn the_component_imports_the_world_a_run_reaches_and_nothing_else() {
    let weft = weft();
    assert_eq!(
        weft.imports,
        ["weft:run/host@0.1.0", "weft:run/journal@0.1.0"],
        "no system interface, no WASI: only what weft.wit declares"
    );
    assert_eq!(weft.hash.len(), 64);
}

#[test]
fn a_program_runs_inside_the_component_as_it_runs_here() {
    let source = "module m\nfn fib(n: Int) -> Int {\n    if n < 2 { n } else { fib(n - 1) + fib(n - 2) }\n}\nfn main() -> Int uses { io.print, random } {\n    io.print(\"rolled \" ++ random.next_int(6))\n    fib(20)\n}\n";
    let ran = weft()
        .run(&request(source, &[], None), NoWorld, Shared::default())
        .expect("the run starts");
    let answer = ran.answer.expect("an answer");
    let inside = finished(&answer);
    let parsed = wyrd_syntax::parse(source);
    let here = wyrd_eval::run_module(
        &parsed.module,
        "main",
        RunConfig {
            seed: 7,
            effect_bound: wyrd_check::check_module(&parsed.module)
                .effects_of("main")
                .map(|row| row.to_vec().into_iter().collect()),
            ..RunConfig::default()
        },
    );
    assert_eq!(Outcome::Finished(inside.clone()), Outcome::of(&here));
    assert_eq!(inside.shown, "6765");
    assert_eq!(ran.crossed.host, 0, "nothing reached the world");
}

/// A directory with a file to read and a place to write.
fn sandbox(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("weft-component-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("data")).unwrap();
    fs::create_dir_all(dir.join("out")).unwrap();
    fs::write(dir.join("data/n.txt"), "21\n").unwrap();
    fs::canonicalize(dir).unwrap()
}

const FILES: &str = "module m\nfn main(fs: Fs) -> Int uses { io.fs.read, io.fs.write } {\n    let n = fs.read(\"data/n.txt\").unwrap_or(\"0\").trim().to_int().unwrap_or(0)\n    match fs.write(\"out/doubled.txt\", \"\" ++ (n * 2)) {\n        Ok(done) -> n * 2,\n        Err(why) -> 0 - 1,\n    }\n}\n";

fn recording(source: &str, dir: &Path, grants: &[&str]) -> Recording {
    Recording {
        policies: Vec::new(),
        labels: Vec::new(),
        clearances: Vec::new(),
        wyrd: "test".to_string(),
        recorded_at_ms: 0,
        program_path: "prog.wy".to_string(),
        source: source.to_string(),
        definitions: Vec::new(),
        entry: "main".to_string(),
        grants: grants.iter().map(ToString::to_string).collect(),
        env: Vec::new(),
        seed: 7,
        max_steps: 10_000_000,
        clock: Clock {
            real: false,
            start_ms: 0,
        },
        cwd: dir.display().to_string(),
        principal: wyrd_eval::operator(),
        credentials: Vec::new(),
        process: None,
        durable: false,
    }
}

/// A journal's events, without their times.
fn events(text: &str) -> Vec<weft_journal::Event> {
    read(text)
        .expect("intact")
        .events
        .into_iter()
        .map(|mut event| {
            event.at_us = 0;
            event
        })
        .collect()
}

#[test]
fn a_recorded_run_inside_the_component_writes_the_journal_a_run_here_writes() {
    let grants = ["fs.read=data", "fs.write=out"];
    // Here, through the real host.
    let dir = sandbox("here");
    let parsed = wyrd_syntax::parse(FILES);
    let mut here = Vec::new();
    let mut recorder = Recorder::start(
        weft_host::RealHost::in_dir(&dir),
        &mut here,
        recording(FILES, &dir, &grants),
    )
    .unwrap();
    let config = RunConfig {
        seed: 7,
        grants: Grants::parse(&grants).unwrap(),
        effect_bound: wyrd_check::check_module(&parsed.module)
            .effects_of("main")
            .map(|row| row.to_vec().into_iter().collect()),
        ..RunConfig::default()
    };
    let outcome = wyrd_eval::run_in_world(&parsed.module, "main", config, &mut recorder);
    recorder.finish(&outcome).unwrap();
    let here = String::from_utf8(here).unwrap();

    // Inside the component, through the same host, in a directory like it.
    let dir_inside = sandbox("inside");
    let journal = Shared::default();
    let ran = weft()
        .run(
            &request(FILES, &grants, Some(recording(FILES, &dir_inside, &grants))),
            weft_host::RealHost::in_dir(&dir_inside),
            journal.clone(),
        )
        .expect("the run starts");
    let answer = ran.answer.expect("an answer");
    assert_eq!(finished(&answer).shown, "42");
    assert_eq!(
        fs::read_to_string(dir_inside.join("out/doubled.txt")).unwrap(),
        "42"
    );
    let inside = String::from_utf8(journal.0.lock().unwrap().clone()).unwrap();

    // The same interactions, with the same provenance; only where they happened and
    // when differ.
    let rehome = |text: &str, dir: &Path| {
        let escaped = serde_json::to_string(&dir.display().to_string()).unwrap();
        text.replace(&escaped[1..escaped.len() - 1], "<dir>")
    };
    let here_events = events(&here);
    let inside_events = events(&inside);
    assert_eq!(here_events.len(), inside_events.len());
    assert_eq!(
        rehome(&serde_json::to_string(&here_events).unwrap(), &dir),
        rehome(&serde_json::to_string(&inside_events).unwrap(), &dir_inside),
    );
    assert_eq!(
        answer.recorded.as_ref().map(|summary| summary.events),
        Some(inside_events.len())
    );
}

#[test]
fn a_recursion_past_the_depth_limit_stops_with_the_interpreters_diagnostic() {
    // The component's stacks are sized for the interpreter's depth limit: a recursion
    // within it finishes, and one past it stops with the interpreter's own diagnostic,
    // as it does here, not with a trap.
    for depth in [19_000, 30_000] {
        let source = format!(
            "module m\nfn down(n: Int) -> Int {{\n    if n == 0 {{ 0 }} else {{ 1 + down(n - 1) }}\n}}\nfn main() -> Int {{\n    down({depth})\n}}\n"
        );
        let ran = weft()
            .run(&request(&source, &[], None), NoWorld, Shared::default())
            .expect("the run starts");
        let inside = ran
            .answer
            .expect("an answer, not a trap")
            .outcome
            .expect("an outcome");
        let parsed = wyrd_syntax::parse(&source);
        let here = Outcome::of(&wyrd_eval::run_module(
            &parsed.module,
            "main",
            RunConfig {
                seed: 7,
                effect_bound: Some(std::collections::BTreeSet::new()),
                ..RunConfig::default()
            },
        ));
        assert_eq!(inside, here, "depth {depth}");
        println!("depth {depth}: {inside:?}");
    }
}

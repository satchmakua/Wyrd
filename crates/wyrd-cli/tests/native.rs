//! `wyrd build` and `wyrd run --native` (M19), against the built binary: the integer core
//! compiled with Cranelift, the reasons the rest is not, and a compiled run that gives
//! what the interpreter gives, or refuses with the interpreter as the repair.

use std::path::PathBuf;
use std::process::{Command, Output};

use serde_json::Value;

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn wyrd(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_wyrd"))
        .current_dir(repo())
        .args(args)
        .output()
        .expect("the binary runs")
}

fn json(out: &Output) -> Value {
    serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|why| panic!("not JSON ({why}): {}", String::from_utf8_lossy(&out.stdout)))
}

#[test]
fn build_says_which_functions_compiled_and_why_the_others_did_not() {
    let out = wyrd(&["build", "--json", "examples/native.wy"]);
    assert!(out.status.success());
    let built = json(&out);
    assert_eq!(built["schema"], "wyrd.build.v0");
    assert_eq!(built["compiled"], 4);
    let names: Vec<&str> = built["functions"]
        .as_array()
        .expect("functions")
        .iter()
        .filter(|f| f["native"] == true)
        .map(|f| f["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["collatz", "prime", "fib", "main"]);

    // A program outside the core says why, function by function.
    let out = wyrd(&["build", "--json", "examples/forecast.wy"]);
    let built = json(&out);
    assert_eq!(built["compiled"], 0);
    assert!(built["functions"]
        .as_array()
        .unwrap()
        .iter()
        .all(|f| f["native"] == false && f["why_not"].is_string()));

    let text = String::from_utf8_lossy(&wyrd(&["build", "examples/native.wy"]).stdout).into_owned();
    assert!(
        text.contains("4 of 4 functions compiled to native code"),
        "{text}"
    );
}

#[test]
fn a_compiled_run_gives_what_the_interpreter_gives() {
    let native = json(&wyrd(&["run", "--json", "--native", "examples/native.wy"]));
    // From the repository's root, so it writes no ledger there (M28).
    let interpreted = json(&wyrd(&[
        "run",
        "--json",
        "--no-ledger",
        "examples/native.wy",
        "--max-steps",
        "1000000000",
    ]));
    assert_eq!(native["schema"], "wyrd.run.v0");
    assert_eq!(native["status"], "ok");
    assert_eq!(native["value"], interpreted["value"]);
    assert_eq!(native["native"]["compiled"], 4);
    assert!(native["native"]["steps"]
        .as_u64()
        .is_some_and(|steps| steps > 0));

    let out = wyrd(&["run", "--native", "examples/native.wy"]);
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(
        text.contains("main -> 261168025  (native: 4 of 4 functions compiled"),
        "{text}"
    );
}

#[test]
fn an_entry_point_outside_the_core_is_refused_with_the_interpreter_as_the_repair() {
    let out = wyrd(&["run", "--json", "--native", "examples/wordfreq.wy"]);
    assert!(!out.status.success());
    let refused = json(&out);
    assert_eq!(refused["status"], "refused");
    assert_eq!(refused["refusals"][0]["code"], "W4001");
    assert_eq!(refused["refusals"][0]["repair"]["flag"], "--native");
    // Its effects are asked of the run (M20.6), and compiled code alone has no run.
    assert!(refused["refusals"][0]["message"]
        .as_str()
        .is_some_and(|why| why.contains("asks the run") && why.contains("--compiled")));
    // Compiled code reaches nothing outside itself, so it takes no grants.
    let out = wyrd(&[
        "run",
        "--native",
        "examples/native.wy",
        "--grant",
        "net=api.example.com",
    ]);
    assert!(!out.status.success());
}

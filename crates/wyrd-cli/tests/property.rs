//! `wyrd test` (M27), against the built binary: the contracts of `examples/contracts.wy`
//! hold at the inputs they are run on, and the one that draws randomness is not run; a
//! contract that fails is reported with the smallest input found that still fails it,
//! and the command exits 1; the same seed draws the same inputs; `wyrd verify` and
//! `wyrd admit` carry what the tests found.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn wyrd(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_wyrd"))
        .current_dir(dir)
        .args(args)
        .output()
        .expect("the binary runs")
}

fn json(out: &Output) -> Value {
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "JSON ({e}): {}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    })
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn scratch(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("wyrd-property-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a scratch directory");
    for (file, text) in files {
        std::fs::write(dir.join(file), text).expect("write");
    }
    dir
}

#[test]
fn the_examples_contracts_hold_and_the_one_that_draws_randomness_is_not_run() {
    let out = wyrd(&repo(), &["test", "examples/contracts.wy", "--json"]);
    assert_eq!(out.status.code(), Some(0), "{}", stdout(&out));
    let report = json(&out);
    assert_eq!(report["schema"], "wyrd.test.v0");
    assert_eq!(report["status"], "held");
    assert_eq!(
        (report["cases"].as_u64(), report["seed"].as_u64()),
        (Some(100), Some(0))
    );
    let functions = report["functions"].as_array().unwrap();
    let status: Vec<(&str, &str)> = functions
        .iter()
        .map(|f| (f["name"].as_str().unwrap(), f["status"].as_str().unwrap()))
        .collect();
    assert_eq!(
        status,
        [
            ("clamp", "held"),
            ("hottest", "held"),
            ("tally", "held"),
            ("first_or", "held"),
            ("next", "held"),
            ("trimmed", "held"),
            ("roll", "not_run"),
        ]
    );
    for f in functions.iter().filter(|f| f["status"] == "held") {
        assert_eq!(f["cases"], 100, "{f}");
        assert!(f["drawn"].as_u64().unwrap() >= 100, "{f}");
    }
    let roll = &functions[6];
    assert!(
        roll["why"].as_str().unwrap().contains("uses { random }"),
        "{roll}"
    );
    assert_eq!(roll["requires"][0], "sides > 0");
    assert_eq!(
        report["summary"],
        serde_json::json!({ "functions": 7, "held": 6, "failed": 0, "not_run": 1 })
    );
    // The same seed draws the same inputs: the same report, byte for byte.
    let again = wyrd(&repo(), &["test", "examples/contracts.wy", "--json"]);
    assert_eq!(again.stdout, out.stdout);
    // Another seed draws others, and they hold too.
    let other = json(&wyrd(
        &repo(),
        &[
            "test",
            "examples/contracts.wy",
            "--json",
            "--seed",
            "7",
            "--cases",
            "300",
        ],
    ));
    assert_eq!(other["summary"]["held"], 6, "{other}");
    assert_eq!(other["functions"][0]["cases"], 300);
    let text = stdout(&wyrd(&repo(), &["test", "examples/contracts.wy"]));
    assert!(
        text.contains("7 functions state a contract: 6 held, 0 failed, 1 not run"),
        "{text}"
    );
    assert!(text.contains("tested, not proved"), "{text}");
}

const BROKEN: &str = "module m

// The total of a list of numbers, which its contract says is never below zero: it is,
// for any list with more taken away than added.
fn total(xs: List[Int]) -> Int
    ensures result >= 0
{
    var sum = 0
    for x in xs {
        sum += x
    }
    sum
}

// The magnitude of a number: never below zero, unless the number has none that fits.
fn magnitude(n: Int) -> Int
    ensures result >= 0
{
    if n < 0 { 0 - n } else { n }
}
";

#[test]
fn a_contract_that_fails_is_shown_at_the_smallest_input_found() {
    let dir = scratch("broken", &[("broken.wy", BROKEN)]);
    let out = wyrd(&dir, &["test", "broken.wy", "--json", "--cases", "1000"]);
    assert_eq!(out.status.code(), Some(1), "{}", stdout(&out));
    let report = json(&out);
    assert_eq!(report["status"], "failed");
    let total = &report["functions"][0];
    assert_eq!(total["status"], "failed", "{total}");
    assert_eq!(total["counterexample"][0]["name"], "xs");
    assert_eq!(total["counterexample"][0]["written"], "[-1]");
    assert_eq!(total["failure"]["kind"], "ensures");
    assert_eq!(total["failure"]["text"], "result >= 0");
    assert_eq!(total["failure"]["written_result"], "-1");
    // The other stops on an input it admits: the smallest number's magnitude overflows.
    let magnitude = &report["functions"][1];
    assert_eq!(magnitude["status"], "failed", "{magnitude}");
    assert_eq!(
        magnitude["counterexample"][0]["written"],
        "-9223372036854775808"
    );
    assert_eq!(magnitude["failure"]["kind"], "stopped");
    assert_eq!(magnitude["failure"]["code"], "W3006");
    let text = stdout(&wyrd(&dir, &["test", "broken.wy", "--cases", "1000"]));
    assert!(text.contains("FAILED after holding at"), "{text}");
    assert!(text.contains("at xs = [-1]"), "{text}");
    assert!(
        text.contains("`ensures result >= 0` does not hold: the call gave back -1"),
        "{text}"
    );
    assert!(text.contains("the call stopped with `W3006`"), "{text}");
}

#[test]
fn a_program_the_checker_rejects_is_not_run() {
    let dir = scratch(
        "rejected",
        &[(
            "bad.wy",
            "module m\nfn f(n: Int) -> Int ensures result > n { m }\n",
        )],
    );
    let out = wyrd(&dir, &["test", "bad.wy", "--json"]);
    assert_eq!(out.status.code(), Some(1));
    let report = json(&out);
    assert_eq!(report["status"], "rejected", "{report}");
    assert_eq!(report["diagnostics"][0]["code"], "W0207");
}

#[test]
fn verify_and_admit_carry_what_the_tests_found() {
    let report = json(&wyrd(
        &repo(),
        &["verify", "examples/contracts.wy", "--json"],
    ));
    let summary = &report["summary"];
    assert_eq!(summary["property_tested"], 6, "{summary}");
    assert_eq!(summary["property_failed"], 0, "{summary}");
    assert_eq!(summary["property_not_run"], 1, "{summary}");
    assert!(
        summary["line"]
            .as_str()
            .unwrap()
            .ends_with("; property tests: 6 held at 100 cases, 0 failed, 1 not run"),
        "{summary}"
    );
    let clamp = &report["definitions"][2];
    assert_eq!(clamp["name"], "clamp");
    assert_eq!(clamp["property_test"]["status"], "held");
    assert!(
        clamp["summary"]
            .as_str()
            .unwrap()
            .ends_with("; property-tested: held at 100 cases"),
        "{clamp}"
    );
    // A function with no contract is not tested, and its line says nothing of tests.
    let main = report["definitions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["name"] == "main")
        .unwrap();
    assert!(main["property_test"].is_null(), "{main}");

    // Admission records what the tests found with the change.
    let dir = scratch("admit", &[("broken.wy", BROKEN)]);
    let out = wyrd(&dir, &["admit", "broken.wy", "--author", "human:satchel"]);
    let text = stdout(&out);
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert!(
        text.contains("total: structural: total; types gradual")
            && text.contains("property-tested: failed at xs = [-1]"),
        "{text}"
    );
}

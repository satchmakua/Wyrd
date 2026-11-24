//! `wyrd verify` (M25), against the built binary: every Wyrd program in the repository
//! verifies, its report reads back as it was written, it names nothing proved, and its
//! text and JSON faces agree. A program the checker rejects is not verified.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn wyrd(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_wyrd"))
        .current_dir(repo())
        .args(args)
        .output()
        .expect("the binary runs")
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// The repository's programs: the examples, the flagship's module, Reeve's library and
/// planner, and the G1 harness. Left out: a file meant to be rejected, and the patches
/// and plans that are fragments, admitted into or assembled with a module.
const PROGRAMS: &[&str] = &[
    "examples/actors.wy",
    "examples/broker.wy",
    "examples/contracts.wy",
    "examples/dedupe.wy",
    "examples/delegate.wy",
    "examples/dice.wy",
    "examples/durable.wy",
    "examples/fetch.wy",
    "examples/forecast.wy",
    "examples/issues.wy",
    "examples/native.wy",
    "examples/report.wy",
    "examples/tiered.wy",
    "examples/triage.wy",
    "examples/wordfreq.wy",
    "examples/flagship/forecast.wy",
    "crates/reeve/wyrd/github.wy",
    "crates/reeve/wyrd/planner.wy",
    "bench/learnability.wy",
];

/// Every string anywhere in a JSON value.
fn strings(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::String(text) => out.push(text.clone()),
        Value::Array(items) => items.iter().for_each(|item| strings(item, out)),
        Value::Object(fields) => fields.iter().for_each(|(key, item)| {
            out.push(key.clone());
            strings(item, out);
        }),
        _ => {}
    }
}

#[test]
fn every_program_in_the_repository_verifies_and_nothing_is_reported_proved() {
    let mut functions = 0;
    for program in PROGRAMS {
        let out = wyrd(&["--json", "verify", program]);
        assert!(out.status.success(), "{program}: {}", stdout(&out));
        let report: Value = serde_json::from_slice(&out.stdout).expect("JSON");
        assert_eq!(report["schema"], "wyrd.verify.v0", "{program}");
        assert_eq!(report["status"], "verified", "{program}: {report}");
        // It reads back as it was written.
        let again: Value = serde_json::from_str(&report.to_string()).unwrap();
        assert_eq!(again, report, "{program}");
        let mut said = Vec::new();
        strings(&report, &mut said);
        for text in &said {
            assert!(
                !text.contains("proved") && !text.contains("proven"),
                "{program}: {text}"
            );
        }
        assert_eq!(
            report["absent"],
            serde_json::json!(["affinity and resources", "shapes", "index bounds"]),
            "{program}"
        );
        // Every function is graded in every class, and each site says what holds it.
        for definition in report["definitions"].as_array().unwrap() {
            if definition["kind"] != "fn" {
                assert!(
                    definition["classes"].as_array().unwrap().is_empty(),
                    "{definition}"
                );
                continue;
            }
            functions += 1;
            let classes: Vec<&str> = definition["classes"]
                .as_array()
                .unwrap()
                .iter()
                .map(|graded| graded["class"].as_str().unwrap())
                .collect();
            assert_eq!(
                classes,
                [
                    "names",
                    "effects",
                    "capabilities",
                    "handlers",
                    "bodies",
                    "types",
                    "exhaustiveness"
                ],
                "{program}"
            );
            for graded in definition["classes"].as_array().unwrap() {
                let sites = graded["sites"].as_array().unwrap();
                let grade = graded["grade"].as_str().unwrap();
                match grade {
                    "total" => assert!(sites.is_empty(), "{program}: {graded}"),
                    "left_to_run_time" | "not_checked" => {
                        assert!(!sites.is_empty(), "{program}: {graded}");
                    }
                    "gradual" => assert_eq!(graded["class"], "types"),
                    other => panic!("{program}: a grade `{other}`"),
                }
                for site in sites {
                    assert!(site["line"].as_u64().unwrap() > 0, "{site}");
                    assert!(!site["at_run_time"].as_str().unwrap().is_empty());
                }
            }
        }
        // The text face gives the same summary, class by class.
        let text = stdout(&wyrd(&["verify", program]));
        let summary = &report["summary"];
        assert!(
            text.contains(&format!(
                "stated types: gradual, {} of {} expressions typed",
                summary["typed"], summary["expressions"]
            )),
            "{program}\n{text}"
        );
        assert!(text.contains("not in the language"), "{program}\n{text}");
    }
    assert!(functions > 80, "{functions} functions");
}

#[test]
fn a_program_the_checker_rejects_is_not_verified() {
    let out = wyrd(&["--json", "verify", "examples/capability.wy"]);
    assert_eq!(out.status.code(), Some(1));
    let report: Value = serde_json::from_slice(&out.stdout).expect("JSON");
    assert_eq!(report["status"], "rejected", "{report}");
    assert!(!report["diagnostics"].as_array().unwrap().is_empty());
    assert!(report.get("definitions").is_none(), "{report}");
    let text = stdout(&wyrd(&["verify", "examples/capability.wy"]));
    assert!(text.contains("not verified"), "{text}");
}

#[test]
fn the_canonical_example_reports_the_sites_it_leaves_to_the_run() {
    // `forecast.wy` calls methods of values from the modules it imports: names leaves
    // those to the run, and says so, site by site.
    let out = wyrd(&["--json", "verify", "examples/forecast.wy"]);
    let report: Value = serde_json::from_slice(&out.stdout).expect("JSON");
    let summary = &report["summary"];
    assert_eq!(summary["left_to_run_time"], 3, "{summary}");
    // Its one `match` covers every case it can be given (M26).
    assert_eq!(summary["unchecked_matches"], 0, "{summary}");
    assert_eq!(summary["deep"], 1, "{summary}");
    let fetch = report["definitions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["name"] == "fetch_obs")
        .expect("fetch_obs");
    assert_eq!(fetch["contracts"][0]["clause"], "requires");
    assert_eq!(fetch["contracts"][0]["tier"], "deep");
    assert_eq!(fetch["contracts"][0]["status"], "stated");
    assert_eq!(fetch["effects"]["source"], "declared");
    let names = &fetch["classes"][0];
    assert_eq!(names["grade"], "left_to_run_time");
    assert!(
        names["sites"][0]["what"]
            .as_str()
            .unwrap()
            .contains("`.valid`"),
        "{names}"
    );
}

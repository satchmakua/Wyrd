//! `wyrd audit` (M30, ADR-0035, §16.1), against the built binary: what an entry point can
//! ever do and what it takes, everything it reaches and who wrote it, what the checker
//! held it to, and, under the grants and policies given, whether a run of it would
//! start. It runs nothing.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::{json, Value};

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

fn json_of(out: &Output) -> Value {
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e}: {}", stdout(out)))
}

/// A directory holding the examples an audit is tried on, laid out as in the repository.
fn example(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("wyrd-audit-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("examples/data")).unwrap();
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for file in [
        "examples/delegate.wy",
        "examples/broker.wy",
        "examples/report.wy",
        "examples/issues.wy",
        "examples/policies.wyp",
        "examples/data/observations.json",
    ] {
        fs::copy(repo.join(file), dir.join(file)).unwrap();
    }
    dir
}

#[test]
fn an_audit_says_what_an_entry_point_can_do_and_what_it_takes() {
    let dir = example("ceiling");
    let out = wyrd(&dir, &["--json", "audit", "examples/delegate.wy"]);
    assert!(out.status.success(), "{}", stdout(&out));
    let audit = json_of(&out);
    assert_eq!(audit["schema"], "wyrd.audit.v0");
    assert_eq!(audit["status"], "audited");
    let ceiling = &audit["ceiling"];
    assert_eq!(ceiling["row"], json!(["io.fs.read", "io.print"]));
    assert_eq!(ceiling["row_source"], "declared");
    // It only reads, so the least grant that supplies its `Fs` is a reading one.
    assert_eq!(
        ceiling["takes"],
        json!([{"parameter": "fs", "capability": "Fs", "flag": "--grant fs.read=<path>"}])
    );
    assert_eq!(ceiling["principal"], json!(["me"]));
    // Everything it reaches, each by its hash and row.
    let reached: Vec<&str> = audit["reach"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["name"].as_str().unwrap())
        .collect();
    assert_eq!(reached, ["load", "count_sites", "main"]);
    assert_eq!(audit["reach"][0]["hash"].as_str().unwrap().len(), 64);
    assert_eq!(audit["reach"][1]["row"], json!([]));
    // What the checker held it to, as `wyrd verify` says it.
    assert_eq!(audit["obligations"]["schema"], "wyrd.verify.v0");
    assert_eq!(audit["obligations"]["summary"]["functions"], 3);
    assert_eq!(audit["obligations"]["summary"]["left_to_run_time"], 0);
    assert!(audit["run"].is_null());
    assert_eq!(audit["not_yet"].as_array().unwrap().len(), 2);
    // As text: before anything runs, and what every run needs.
    let text = stdout(&wyrd(&dir, &["audit", "examples/delegate.wy"]));
    assert!(
        text.starts_with("examples/delegate.wy: an audit of `main`, before anything runs"),
        "{text}"
    );
    assert!(
        text.contains("performs   at most `uses { io.fs.read, io.print }` (declared)"),
        "{text}"
    );
    assert!(
        text.contains("a run is refused until it is granted `--grant fs.read=<path>`"),
        "{text}"
    );
}

#[test]
fn under_grants_and_policies_an_audit_says_whether_a_run_would_start() {
    let dir = example("run");
    let refused = wyrd(
        &dir,
        &[
            "--json",
            "audit",
            "examples/broker.wy",
            "--grant",
            "net=*",
            "--policy",
            "examples/policies.wyp",
        ],
    );
    assert_eq!(refused.status.code(), Some(1));
    let audit = json_of(&refused);
    assert_eq!(audit["status"], "refused");
    assert_eq!(audit["run"]["would_start"], false);
    let refusal = &audit["run"]["refusals"][0];
    assert_eq!(refusal["policy"], "GitHubOnly");
    assert_eq!(refusal["repair"]["add"], json!(["net=api.github.com"]));
    // Each rule, and what it does to this entry point.
    let bears: Vec<(&str, &str)> = audit["policies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| (b["policy"].as_str().unwrap(), b["bears"].as_str().unwrap()))
        .collect();
    assert!(bears.contains(&("GitHubOnly", "not-met")), "{bears:?}");
    assert!(
        bears.contains(&("TestedContracts", "for-admissions")),
        "{bears:?}"
    );
    assert!(
        bears.contains(&("AgentsReadOnly", "does-not-apply")),
        "{bears:?}"
    );
    // Granted what the policy allows: it would start.
    let allowed = wyrd(
        &dir,
        &[
            "--json",
            "audit",
            "examples/broker.wy",
            "--grant",
            "net=api.github.com",
            "--policy",
            "examples/policies.wyp",
        ],
    );
    assert!(allowed.status.success(), "{}", stdout(&allowed));
    assert_eq!(json_of(&allowed)["run"]["would_start"], true);
    // Granted nothing it takes: it would not start, and says what it lacks.
    let lacking = json_of(&wyrd(
        &dir,
        &[
            "--json",
            "audit",
            "examples/delegate.wy",
            "--as",
            "human:satchel",
        ],
    ));
    assert_eq!(lacking["run"]["would_start"], false);
    assert_eq!(lacking["run"]["ungranted"][0]["parameter"], "fs");
}

#[test]
fn an_audit_names_who_wrote_what_it_reaches() {
    let dir = example("authors");
    let admitted = wyrd(
        &dir,
        &[
            "admit",
            "examples/delegate.wy",
            "--author",
            "human:satchel/agent:helper",
        ],
    );
    assert!(admitted.status.success(), "{}", stdout(&admitted));
    let audit = json_of(&wyrd(&dir, &["--json", "audit", "examples/delegate.wy"]));
    for definition in audit["reach"].as_array().unwrap() {
        assert_eq!(definition["recorded"], true, "{definition}");
        assert_eq!(
            definition["admission"]["author"]["chain"],
            "human:satchel/agent:helper"
        );
    }
    assert!(audit["store"]["entries"].as_u64().unwrap() > 0);
    let text = stdout(&wyrd(&dir, &["audit", "examples/delegate.wy"]));
    assert!(text.contains("human:satchel/agent:helper ·"), "{text}");
}

#[test]
fn a_declared_capability_is_listed_with_what_narrows_it() {
    let dir = example("declared");
    let audit = json_of(&wyrd(&dir, &["--json", "audit", "examples/issues.wy"]));
    let declared = &audit["ceiling"]["declares"][0];
    assert_eq!(declared["name"], "Issues");
    let by: Vec<&str> = declared["narrowed_by"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p.as_str().unwrap())
        .collect();
    assert!(by.contains(&"repo") && by.contains(&"label"), "{by:?}");
}

#[test]
fn an_audit_runs_nothing_and_refuses_what_does_not_check() {
    let dir = example("nothing");
    // The report example writes a file when it runs; audited, under its grants, it
    // writes nothing and keeps no ledger.
    let out = wyrd(
        &dir,
        &[
            "audit",
            "examples/report.wy",
            "--grant",
            "fs.read=examples/data",
            "--grant",
            "fs.write=out",
        ],
    );
    assert!(out.status.success(), "{}", stdout(&out));
    assert!(
        stdout(&out).contains("a run of it would start"),
        "{}",
        stdout(&out)
    );
    assert!(!dir.join("out").exists());
    assert!(!dir.join(".wyrd").exists());
    // A module the checker rejects is not audited, and an entry point it lacks is said so.
    fs::write(dir.join("broken.wy"), "module m\nfn main() { nope }\n").unwrap();
    let broken = wyrd(&dir, &["--json", "audit", "broken.wy"]);
    assert_eq!(broken.status.code(), Some(1));
    assert_eq!(json_of(&broken)["status"], "rejected");
    let missing = wyrd(
        &dir,
        &[
            "--json",
            "audit",
            "examples/delegate.wy",
            "--entry",
            "absent",
        ],
    );
    assert_eq!(missing.status.code(), Some(1));
    assert_eq!(json_of(&missing)["status"], "no-entry");
}

//! The Phase 3 gate (§17, M30, ADR-0035): *structural checks total across the standard
//! library; T0 overhead within budget*, held as a test so that it stays met.
//!
//! - Wyrd's standard library is its prelude: every row has a signature the checker
//!   reads programs against and an effect class (`wyrd-eval/tests/signatures.rs` holds
//!   each signature to the interpreter).
//! - The libraries written in Wyrd, Reeve's tool library and its planner, are total:
//!   no structural site left to run time.
//! - Every other Wyrd module the repository ships is reported, with its sites pinned by
//!   name, so the published number changes only on purpose.
//! - T0's overhead is G3 as measured on Reeve's workload (M28), held to its budget.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;
use wyrd_check::prelude;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn verify(file: &str) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_wyrd"))
        .current_dir(root())
        .args(["--json", "verify", file])
        .output()
        .expect("the binary runs");
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{file}: {e}"))
}

#[test]
fn every_row_of_the_standard_library_has_a_signature_and_an_effect_class() {
    let effects = wyrd_check::policy::effects();
    let mut signatures: Vec<(&str, &str)> = Vec::new();
    // Functions and methods perform nothing: their class is pure, by the table they are in.
    signatures.extend(prelude::FUNCTIONS.iter().map(|f| (f.path, f.sig)));
    signatures.extend(prelude::METHODS.iter().map(|m| (m.name, m.sig)));
    // Ambient operations and capability operations each name the effect they perform.
    for operation in prelude::OPERATIONS {
        assert!(effects.contains(operation.effect), "{}", operation.path);
        signatures.push((operation.path, operation.sig));
    }
    for capability in prelude::CAPABILITIES {
        for operation in capability.operations {
            assert!(
                effects.contains(operation.effect),
                "{}.{}",
                capability.name,
                operation.name
            );
            signatures.push((operation.name, operation.sig));
        }
    }
    for (name, sig) in &signatures {
        assert!(
            wyrd_check::ty::Signature::parse(sig).is_some(),
            "`{name}`'s signature `{sig}` does not read"
        );
    }
    assert!(signatures.len() > 100, "{}", signatures.len());
    eprintln!(
        "the standard library: {} rows ({} functions, {} methods, {} operations, {} capability \
         operations), each with a signature and an effect class",
        signatures.len(),
        prelude::FUNCTIONS.len(),
        prelude::METHODS.len(),
        prelude::OPERATIONS.len(),
        prelude::CAPABILITIES
            .iter()
            .map(|c| c.operations.len())
            .sum::<usize>()
    );
}

/// What a report leaves to run time: each site, by definition and class.
fn sites(file: &str, report: &Value) -> Vec<(String, String, String, String)> {
    let mut found = Vec::new();
    for definition in report["definitions"].as_array().into_iter().flatten() {
        for graded in definition["classes"].as_array().into_iter().flatten() {
            for site in graded["sites"].as_array().into_iter().flatten() {
                found.push((
                    file.to_string(),
                    definition["name"].as_str().unwrap_or_default().to_string(),
                    graded["class"].as_str().unwrap_or_default().to_string(),
                    format!("{}:{}", site["line"], site["column"]),
                ));
            }
        }
    }
    found
}

#[test]
fn the_libraries_written_in_wyrd_are_total() {
    for file in [
        "crates/reeve/wyrd/github.wy",
        "crates/reeve/wyrd/planner.wy",
    ] {
        let report = verify(file);
        assert_eq!(report["schema"], "wyrd.verify.v0");
        assert_ne!(report["status"], "rejected", "{file}: {report}");
        let summary = &report["summary"];
        assert!(summary["functions"].as_u64().unwrap() > 0, "{file}");
        assert_eq!(
            summary["left_to_run_time"],
            0,
            "{file}: {:?}",
            sites(file, &report)
        );
        assert_eq!(summary["types_not_held"], 0, "{file}");
        assert_eq!(summary["unchecked_matches"], 0, "{file}");
    }
}

/// Every `.wy` file the repository ships, outside the build and the local stores.
fn shipped() -> Vec<String> {
    fn walk(dir: &Path, root: &Path, found: &mut Vec<String>) {
        let skip = [
            "target",
            ".git",
            ".wyrd",
            ".reeve",
            "experiments",
            "node_modules",
        ];
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if path.is_dir() {
                if !skip.contains(&name.as_str()) {
                    walk(&path, root, found);
                }
            } else if path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("wy"))
            {
                let rel = path
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                found.push(rel);
            }
        }
    }
    let root = root().canonicalize().unwrap();
    let mut found = Vec::new();
    walk(&root, &root, &mut found);
    found.sort();
    found
}

#[test]
fn every_other_module_is_reported_with_its_sites_pinned_by_name() {
    let mut modules = 0;
    let mut fragments = 0;
    let mut functions = 0;
    let mut left = Vec::new();
    for file in shipped() {
        let report = verify(&file);
        // A plan, a patch, or a refusal example: a fragment of a module, or one meant to
        // be refused. The checker's own tests hold those.
        if report["status"] == "rejected" {
            fragments += 1;
            continue;
        }
        modules += 1;
        functions += report["summary"]["functions"].as_u64().unwrap();
        assert_eq!(report["summary"]["types_not_held"], 0, "{file}");
        assert_eq!(report["summary"]["unchecked_matches"], 0, "{file}");
        left.extend(sites(&file, &report));
    }
    let pinned: BTreeSet<(&str, &str, &str)> = left
        .iter()
        .map(|(file, name, class, _)| (file.as_str(), name.as_str(), class.as_str()))
        .collect();
    // The design's north-star program calls methods its sketch names and no type has;
    // the G1 harness's one site is the effect row's known blind spot, `.get` on a value
    // whose type is not known. Both are kept as they are, and nothing else is left.
    assert_eq!(
        pinned,
        BTreeSet::from([
            ("bench/learnability.wy", "api_error", "effects"),
            ("examples/forecast.wy", "fetch_obs", "names"),
            ("examples/forecast.wy", "main", "names"),
        ]),
        "{left:?}"
    );
    assert_eq!(left.len(), 4, "{left:?}");
    eprintln!(
        "the repository: {modules} modules ({fragments} fragments not counted), {functions} \
         functions, total except {} sites left to run time: {left:?}",
        left.len()
    );
}

#[test]
fn t0_is_within_its_budget_on_an_agent_workload() {
    // G3 (§18): low single-digit percent on an I/O-bound agent workload. Measured on
    // Reeve's own (M28), reading the real GitHub API: what the ledger cost each run.
    let text =
        std::fs::read_to_string(root().join("crates/reeve/results/g3/summary.json")).unwrap();
    let summary: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(summary["schema"], "reeve.g3.v0");
    let rounds = summary["rounds"].as_array().unwrap();
    assert!(rounds.len() >= 10);
    let (mut ledger, mut run) = (0u64, 0u64);
    let mut shares: Vec<f64> = Vec::new();
    for round in rounds {
        let (l, r) = (
            round["ledger_us"].as_u64().unwrap(),
            round["run_us"].as_u64().unwrap(),
        );
        ledger += l;
        run += r;
        #[allow(clippy::cast_precision_loss)]
        shares.push(l as f64 / r as f64);
    }
    shares.sort_by(f64::total_cmp);
    let median = f64::midpoint(shares[(shares.len() - 1) / 2], shares[shares.len() / 2]);
    let worst = shares[shares.len() - 1];
    #[allow(clippy::cast_precision_loss)]
    let together = ledger as f64 / run as f64;
    // Low single-digit percent: every round, and all of them together, under 1%.
    for share in [median, worst, together] {
        assert!(share < 0.01, "{share}");
    }
    eprintln!(
        "T0: the median round {:.3}% of its run, at most {:.3}%, all {} rounds together {:.3}%",
        median * 100.0,
        worst * 100.0,
        rounds.len(),
        together * 100.0
    );
}

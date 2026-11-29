//! Policy (M29, ADR-0034), against the built binary: `wyrd policy` reads a policy file
//! to its canonical form and hashes; `wyrd check`, `wyrd run`, and `wyrd admit` hold
//! the module, the run, and the admission to it; and a run's journal names each policy
//! it was held to, which replay holds it to again.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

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

fn json(out: &Output) -> Value {
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "{e}: {}{}",
            stdout(out),
            String::from_utf8_lossy(&out.stderr)
        )
    })
}

/// A directory holding the delegation example and its data, laid out as in the
/// repository, and `policy` written to `policy.wyp`.
fn example(name: &str, policy: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("wyrd-policy-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("examples/data")).unwrap();
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for file in [
        "examples/delegate.wy",
        "examples/broker.wy",
        "examples/policies.wyp",
        "examples/data/observations.json",
    ] {
        fs::copy(repo.join(file), dir.join(file)).unwrap();
    }
    fs::write(dir.join("policy.wyp"), policy).unwrap();
    dir
}

const DELEGATE: [&str; 7] = [
    "run",
    "examples/delegate.wy",
    "--grant",
    "fs.read=examples/data",
    "--as",
    "human:satchel",
    "--no-ledger",
];

#[test]
fn a_policy_file_reads_to_its_canonical_form_and_a_hash_layout_cannot_change() {
    let dir = example("read", "");
    let out = wyrd(&dir, &["--json", "policy", "examples/policies.wyp"]);
    assert!(out.status.success(), "{}", stdout(&out));
    let report = json(&out);
    assert_eq!(report["schema"], "wyrd.policy.v0");
    let names: Vec<&str> = report["policies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "ModelSpend",
            "GitHubOnly",
            "AgentsReadOnly",
            "TestedContracts"
        ]
    );
    let first = &report["policies"][0];
    assert_eq!(first["hash"].as_str().unwrap().len(), 64);
    assert_eq!(first["rules"][0]["kind"], "require");
    assert_eq!(
        first["rules"][0]["rule"],
        "require model.usd <= 5 when principal.kind == \"model\""
    );
    assert_eq!(report["policies"][3]["rules"][0]["kind"], "deny-admit");
    // The same rules, written otherwise and commented: the same hashes.
    fs::write(
        dir.join("again.wyp"),
        "policy ModelSpend { require model.usd <= 5.00 when principal.kind == \"model\" } // here",
    )
    .unwrap();
    let again = json(&wyrd(&dir, &["--json", "policy", "again.wyp"]));
    assert_eq!(again["policies"][0]["hash"], first["hash"]);
    // As text: each policy, its short hash, and where each rule is held.
    let text = stdout(&wyrd(&dir, &["policy", "examples/policies.wyp"]));
    let short = &first["hash"].as_str().unwrap()[..12];
    assert!(
        text.contains(&format!("policy ModelSpend  {short}")),
        "{text}"
    );
    assert!(text.contains("held by `wyrd admit`"), "{text}");
}

#[test]
fn a_policy_that_names_what_is_not_there_is_refused_with_the_nearest_name() {
    let dir = example("malformed", "policy P { require model.usdd <= 5 }\n");
    let out = wyrd(&dir, &["--json", "policy", "policy.wyp"]);
    assert_eq!(out.status.code(), Some(1));
    let report = json(&out);
    let found = &report["diagnostics"][0];
    assert_eq!(found["code"], "W7001");
    assert_eq!(found["repair"]["replacement"], "model.usd");
    // A run named with it is not started.
    let mut args = DELEGATE.to_vec();
    args.extend(["--policy", "policy.wyp"]);
    let out = wyrd(&dir, &args);
    assert_eq!(out.status.code(), Some(1));
    assert!(stdout(&out).contains("does not check"), "{}", stdout(&out));
}

#[test]
fn the_checker_holds_a_module_to_an_effect_a_policy_denies_outright() {
    let dir = example("check", "policy NoNetwork { deny effect io.net }\n");
    let checked = json(&wyrd(
        &dir,
        &[
            "--json",
            "check",
            "examples/broker.wy",
            "--policy",
            "policy.wyp",
        ],
    ));
    assert_eq!(checked["ok"], false);
    let codes: Vec<&str> = checked["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["code"].as_str().unwrap())
        .collect();
    assert!(
        !codes.is_empty() && codes.iter().all(|c| *c == "W7002"),
        "{codes:?}"
    );
    // Without the policy, the module checks.
    let checked = json(&wyrd(&dir, &["--json", "check", "examples/broker.wy"]));
    assert_eq!(checked["ok"], true);
}

#[test]
fn a_run_is_refused_before_it_starts_with_the_grant_that_meets_the_rule() {
    let dir = example("preflight", "");
    let out = wyrd(
        &dir,
        &[
            "--json",
            "run",
            "examples/broker.wy",
            "--grant",
            "net=*",
            "--policy",
            "examples/policies.wyp",
            "--no-ledger",
        ],
    );
    assert_eq!(out.status.code(), Some(1));
    let report = json(&out);
    assert_eq!(report["schema"], "wyrd.run.v0");
    assert_eq!(report["status"], "refused");
    let refusal = &report["refusals"][0];
    assert_eq!(refusal["code"], "W7003");
    assert_eq!(refusal["policy"], "GitHubOnly");
    assert_eq!(refusal["repair"]["remove"], serde_json::json!(["net=*"]));
    assert_eq!(
        refusal["repair"]["add"],
        serde_json::json!(["net=api.github.com"])
    );
    assert_eq!(report["policies"].as_array().unwrap().len(), 4);
    // As text: not run, the rule, and the repair.
    let text = stdout(&wyrd(
        &dir,
        &[
            "run",
            "examples/broker.wy",
            "--grant",
            "net=*",
            "--policy",
            "examples/policies.wyp",
            "--no-ledger",
        ],
    ));
    assert!(
        text.starts_with("not run — a policy the run is held to refuses it"),
        "{text}"
    );
    assert!(
        text.contains("repair: run with `--grant net=api.github.com` in place of `--grant net=*`"),
        "{text}"
    );
}

#[test]
fn an_effect_is_refused_to_an_as_blocks_principal_and_replay_refuses_it_again() {
    let policy = "policy AnalystsReadNothing {\n    deny effect io.fs.read when principal.chain contains \"agent:analyst\"\n}\n";
    let dir = example("runtime", policy);
    let mut args = DELEGATE.to_vec();
    args.extend(["--policy", "policy.wyp", "--record", "run.wyj"]);
    let out = wyrd(&dir, &args);
    assert_eq!(out.status.code(), Some(1));
    let text = stdout(&out);
    // The person's own read went ahead; the analyst's, inside `as analyst { … }`, did not.
    assert!(
        text.contains("loaded 204 bytes, as human:satchel"),
        "{text}"
    );
    assert!(
        text.contains("runtime error[W7004]: policy `AnalystsReadNothing`"),
        "{text}"
    );
    assert!(text.contains("to `human:satchel/agent:analyst`"), "{text}");
    // The journal names the policy, and a replay holds the run to it again.
    let shown = json(&wyrd(&dir, &["--json", "journal", "show", "run.wyj"]));
    assert_eq!(shown["run"]["policies"][0]["name"], "AnalystsReadNothing");
    let replayed = wyrd(&dir, &["replay", "run.wyj"]);
    assert!(
        stdout(&replayed).contains("the same"),
        "{}",
        stdout(&replayed)
    );
}

#[test]
fn a_run_held_to_policies_says_so_on_the_record_and_one_held_to_none_is_unchanged() {
    let dir = example("record", "");
    let mut args = DELEGATE.to_vec();
    args.extend(["--policy", "examples/policies.wyp", "--record", "held.wyj"]);
    let out = wyrd(&dir, &args);
    assert!(out.status.success(), "{}", stdout(&out));
    let shown = stdout(&wyrd(&dir, &["journal", "show", "held.wyj"]));
    assert!(shown.contains("held to ModelSpend@"), "{shown}");
    let why = stdout(&wyrd(&dir, &["why", "held.wyj", "--result"]));
    assert!(why.contains("held to ModelSpend@"), "{why}");
    let why = json(&wyrd(&dir, &["--json", "why", "held.wyj", "--result"]));
    assert_eq!(why["authority"]["policies"].as_array().unwrap().len(), 4);
    let replayed = stdout(&wyrd(&dir, &["replay", "held.wyj"]));
    assert!(replayed.contains("the same 5 interactions"), "{replayed}");
    // A run held to no policy writes a header with no `policies` in it at all.
    let mut args = DELEGATE.to_vec();
    args.extend(["--record", "plain.wyj"]);
    assert!(wyrd(&dir, &args).status.success());
    let plain = fs::read_to_string(dir.join("plain.wyj")).unwrap();
    assert!(!plain.contains("\"policies\""), "{plain}");
    let held = fs::read_to_string(dir.join("held.wyj")).unwrap();
    assert!(held.contains("\"policies\""));
}

#[test]
fn an_admission_a_policy_refuses_writes_nothing() {
    let dir = example("admit", "");
    fs::write(
        dir.join("bad.wy"),
        "module m\n\nfn twice(n: Int) -> Int\n    requires n > -1000 && n < 1000\n    ensures result == n + n + 1\n{\n    n * 2\n}\n",
    )
    .unwrap();
    fs::write(
        dir.join("good.wy"),
        "module m\n\nfn twice(n: Int) -> Int\n    requires n > -1000 && n < 1000\n    ensures result == n + n\n{\n    n * 2\n}\n",
    )
    .unwrap();
    let author = "human:satchel/model:x@2026-11";
    let out = wyrd(
        &dir,
        &[
            "admit",
            "bad.wy",
            "--author",
            author,
            "--policy",
            "examples/policies.wyp",
        ],
    );
    assert_eq!(out.status.code(), Some(1));
    let text = stdout(&out);
    assert!(text.contains("W7005"), "{text}");
    assert!(text.contains("policy `TestedContracts`"), "{text}");
    assert!(!dir.join(".wyrd").exists(), "nothing was written");
    // Without the policy, the failure is recorded and the admission made (M27).
    assert!(wyrd(&dir, &["admit", "bad.wy", "--author", author])
        .status
        .success());
    // A contract that holds is admitted under the policy.
    let out = wyrd(
        &dir,
        &[
            "admit",
            "good.wy",
            "--author",
            author,
            "--policy",
            "examples/policies.wyp",
        ],
    );
    assert!(out.status.success(), "{}", stdout(&out));
}

#[test]
fn an_execution_is_held_to_the_policies_its_preview_was() {
    let dir = example("execute", "");
    let mut args = DELEGATE.to_vec();
    args.extend(["--policy", "examples/policies.wyp", "--preview", "p.wyj"]);
    assert!(wyrd(&dir, &args).status.success());
    let out = wyrd(
        &dir,
        &[
            "run",
            "--execute",
            "p.wyj",
            "--record",
            "done.wyj",
            "--no-ledger",
        ],
    );
    assert!(out.status.success(), "{}", stdout(&out));
    let shown = json(&wyrd(&dir, &["--json", "journal", "show", "done.wyj"]));
    assert_eq!(shown["run"]["policies"].as_array().unwrap().len(), 4);
    // An execution takes its policies from the preview, and no others.
    let out = wyrd(
        &dir,
        &[
            "run",
            "--execute",
            "p.wyj",
            "--policy",
            "policy.wyp",
            "--no-ledger",
        ],
    );
    assert_ne!(out.status.code(), Some(0));
}

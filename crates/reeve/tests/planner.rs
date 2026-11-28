//! The planner through the built binary, against a scripted model on a loopback port:
//! it writes a plan from the request alone, revises it from the compiler's diagnostics,
//! stops within five rounds, and its plan is admitted to the store as its author's.

mod common;

use common::{github, printed, reeve, scripted_model, workspace, TRIAGE};

fn reply(plan: &str, limits: &str) -> String {
    format!("Here is the plan.\n\n```wyrd\n{plan}```\n\n```json\n{limits}\n```\n")
}

#[test]
fn the_planner_revises_from_the_diagnostics_until_the_plan_checks() {
    let (gh, _) = github("t0k", Vec::new(), Vec::new());
    let broken = TRIAGE.replace("issues.list(", "issues.lst(");
    let model = scripted_model(
        "p1an",
        vec![
            reply(&broken, r#"{"labels": ["bug"], "writes": 10}"#),
            reply(TRIAGE, r#"{"labels": ["bug"], "writes": 10}"#),
        ],
    );
    let endpoint = format!("{}/v1/messages", model.base);
    let ws = workspace(
        "planner",
        &gh,
        &[
            "--planner-endpoint",
            &endpoint,
            "--planner-credential",
            "TEST_PLANNER_KEY",
        ],
    );
    let request = "Label every open issue whose title mentions a crash as `bug`, and comment that it was labelled.";
    let out = reeve(
        &ws,
        &["plan", "triage", "--request", request, "--json"],
        &[("TEST_PLANNER_KEY", "p1an")],
    );
    let (text, code) = printed(&out);
    assert_eq!(code, 0, "{text}");
    let made: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(made["planning"]["converged"], true, "{made}");
    assert_eq!(made["planning"]["rounds"], 2, "{made}");
    let author = made["author"].as_str().unwrap();
    assert!(
        author.starts_with("human:satchel/agent:reeve/model:claude-opus-5-5@20"),
        "{author}"
    );
    assert_eq!(made["admitted"]["admitted"], true, "{made}");

    // Two calls, no tools in either, and the second carried the first plan's diagnostic.
    let asked = model.seen();
    assert_eq!(asked.len(), 2);
    assert!(asked.iter().all(|s| !s.body.contains("\"tools\"")));
    assert!(
        asked[0].body.contains("mentions a crash"),
        "the request reached the model"
    );
    assert!(
        asked[1].body.contains("W0208"),
        "the diagnostic reached the model"
    );
    // With where the plan's lines are, since it was checked after the library.
    let first = reeve::routine::LIBRARY.split('\n').count() + 1;
    assert!(
        asked[1]
            .body
            .contains(&format!("the plan's line 1 is line {first}")),
        "the second prompt says where the plan starts"
    );
    // The planner read nothing from the repository: it has no way to.
    assert!(gh.seen().is_empty());

    // The plan, its limits, and the planner's journal are on disk; the journal holds.
    let dir = ws.join("plans").join("triage");
    assert_eq!(
        std::fs::read_to_string(dir.join("plan.wy")).unwrap().trim(),
        TRIAGE.trim()
    );
    assert!(std::fs::read_to_string(dir.join("plan.limits.json"))
        .unwrap()
        .contains("bug"));
    let journal = std::fs::read_to_string(dir.join("planner-001.wyj")).unwrap();
    let read = weft_journal::read(&journal).expect("the planner's journal holds");
    let models = read.events.iter().filter(|e| e.op == "model").count();
    assert_eq!(models, 2);
    // What the planning cost, the journal's share included, is kept beside the plan.
    let planning: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("plan.planning.json")).unwrap())
            .unwrap();
    assert_eq!(planning["models"]["calls"], 2, "{planning}");
    assert!(planning["journal_us"].as_u64().is_some(), "{planning}");
    assert!(planning["run_us"].as_u64().is_some(), "{planning}");
    assert!(planning["ledger_us"].as_u64().is_some(), "{planning}");
    assert!(
        dir.join("planner-001.wyl").is_file(),
        "the ledger is beside the journal"
    );
    // And it is a plan Reeve can warrant.
    let warrant = reeve(&ws, &["warrant", "triage"], &[]);
    assert!(warrant.status.success(), "{}", printed(&warrant).0);

    on_the_record(&ws, &dir);
}

/// On the record: the library and the entry point are the person's; the plan is its
/// author's, against the request it was written for.
fn on_the_record(ws: &std::path::Path, dir: &std::path::Path) {
    let (authors, code) = reeve::wyrd(&[
        "authors".into(),
        dir.join("admitted.wy").display().to_string(),
        "--store".into(),
        ws.join(".wyrd").display().to_string(),
        "--json".into(),
    ])
    .unwrap();
    assert_eq!(code, 0, "{authors}");
    let authors: serde_json::Value = serde_json::from_str(&authors).unwrap();
    let by = |name: &str| {
        let found = authors["definitions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|d| d["admission"]["name"] == name)
            .unwrap_or_else(|| panic!("`{name}` is on the record: {authors}"));
        found["admission"].clone()
    };
    let plan = by("plan");
    assert!(
        plan["author"]["chain"]
            .as_str()
            .unwrap()
            .starts_with("human:satchel/agent:reeve/model:claude-opus-5-5@"),
        "{plan}"
    );
    assert!(plan["instruction"].is_string(), "{plan}");
    assert_eq!(by("github")["author"]["chain"], "human:satchel");
    assert_eq!(by("main")["author"]["chain"], "human:satchel");
}

#[test]
fn a_planner_that_never_converges_stops_within_its_budget() {
    let (gh, _) = github("t0k", Vec::new(), Vec::new());
    let broken = TRIAGE.replace("issues.list(", "issues.lst(");
    let model = scripted_model("p1an", vec![reply(&broken, "{}")]);
    let endpoint = format!("{}/v1/messages", model.base);
    let ws = workspace(
        "planner-never",
        &gh,
        &[
            "--planner-endpoint",
            &endpoint,
            "--planner-credential",
            "TEST_PLANNER_KEY",
        ],
    );
    let out = reeve(
        &ws,
        &["plan", "never", "--request", "Label crashes as `bug`."],
        &[("TEST_PLANNER_KEY", "p1an")],
    );
    let (text, code) = printed(&out);
    assert_eq!(code, 2, "{text}");
    assert!(
        text.contains("no plan that checks within five rounds"),
        "{text}"
    );
    assert_eq!(model.seen().len(), 5, "five rounds, no more");
    let dir = ws.join("plans").join("never");
    assert!(!dir.join("plan.wy").exists(), "no plan was written");
    assert!(dir.join("plan.unfinished.wy").exists());
    // A plan that does not exist cannot be warranted, previewed, or approved.
    assert_ne!(
        reeve(&ws, &["warrant", "never"], &[]).status.code(),
        Some(0)
    );
    assert_ne!(
        reeve(&ws, &["approve", "never"], &[]).status.code(),
        Some(0)
    );
}

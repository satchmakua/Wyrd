//! The learnability suite (`bench/learnability-tasks.json`, M13): it carries every
//! `WyrdBench` task exactly as written here, and every authoring task in it is
//! well-formed and solvable — its reference checks cleanly, fills every hole, keeps the
//! task's definitions, and produces the task's expected result.

use std::path::PathBuf;

use serde_json::Value as Json;
use wyrd_bench::TASKS;

fn suite_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../bench/learnability-tasks.json")
}

/// Print `WyrdBench`'s tasks as the suite's repair tasks:
/// `cargo test -p wyrd-bench --test learnability -- --ignored --nocapture export`.
#[test]
#[ignore = "prints the repair tasks for the suite file"]
fn export() {
    let tasks: Vec<Json> = TASKS
        .iter()
        .map(|task| {
            let mut row = serde_json::json!({
                "name": task.name,
                "kind": "repair",
                "category": task.category,
                "source": task.source,
            });
            if let Some(expected) = task.expected {
                row["expected"] = expected.into();
            }
            row
        })
        .collect();
    println!("{}", serde_json::to_string_pretty(&tasks).unwrap());
}

/// The card names every method and function the compiler's repairs reach for. With the
/// card, a model avoids what it does not list, even where a diagnostic names it: the
/// fourth measurement's audit found `skip`, `is_none`, a map's `len`, and `to_str`
/// written around rather than used.
#[test]
fn the_card_names_what_the_repairs_reach_for() {
    use wyrd_check::{habits, prelude};
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../bench/learnability-card.md");
    let card = std::fs::read_to_string(path).expect("the card");
    let named = |name: &str| {
        card.contains(&format!("`{name}`"))
            || card.contains(&format!("`{name}("))
            || card.contains(&format!(".{name}("))
    };
    let mut reach: std::collections::BTreeSet<&str> = std::collections::BTreeSet::new();
    for table in [habits::NAMES, habits::FUNCTIONS_AS_METHODS, habits::METHODS] {
        reach.extend(table.iter().map(|alias| alias.wyrd));
    }
    reach.extend(habits::KIND_METHODS.iter().map(|(_, alias)| alias.wyrd));
    reach.extend(
        habits::FUNCTIONS_AS_CALLS
            .iter()
            .map(|(_, method, _)| *method),
    );
    reach.extend(habits::ARITIES.iter().map(|(_, _, method)| *method));
    reach.extend(["sort", "reverse"].into_iter().filter_map(habits::copying));
    // And what the type checker's repairs and the parser's write: `.unwrap()` and
    // `.unwrap_or(…)` for an `Option`, a conversion, a test, a count.
    reach.extend([
        "unwrap",
        "unwrap_or",
        "is_some",
        "is_empty",
        "to_float",
        "to_str",
        "range",
        "get",
        "skip",
    ]);
    let missing: Vec<&str> = reach
        .into_iter()
        .filter(|name| prelude::is_method(name) || prelude::function(name).is_some())
        .filter(|name| !named(name))
        .collect();
    assert!(
        missing.is_empty(),
        "the card does not name {missing:?}, which a repair reaches for"
    );
}

fn suite() -> Vec<Json> {
    let text = std::fs::read_to_string(suite_path()).expect("the suite file");
    let suite: Json = serde_json::from_str(&text).expect("the suite is JSON");
    assert_eq!(suite["schema"], "wyrd.learnability.tasks.v0");
    suite["tasks"].as_array().expect("a task list").clone()
}

#[test]
fn the_suite_holds_every_wyrdbench_task_as_written() {
    type Row = (String, String, String, Option<String>);
    let repair: Vec<Row> = suite()
        .iter()
        .filter(|task| task["kind"] == "repair")
        .map(|task| {
            (
                task["name"].as_str().unwrap().to_string(),
                task["category"].as_str().unwrap().to_string(),
                task["source"].as_str().unwrap().to_string(),
                task["expected"].as_str().map(str::to_string),
            )
        })
        .collect();
    let bench: Vec<Row> = TASKS
        .iter()
        .map(|task| {
            (
                task.name.to_string(),
                serde_json::to_value(task.category)
                    .unwrap()
                    .as_str()
                    .unwrap()
                    .to_string(),
                task.source.to_string(),
                task.expected.map(str::to_string),
            )
        })
        .collect();
    assert_eq!(
        repair, bench,
        "regenerate the repair tasks with the `export` test"
    );
}

/// What `wyrd.run` does: check, then run `main` with nothing granted.
fn run(source: &str) -> wyrd_eval::Run {
    let parsed = wyrd_syntax::parse(source);
    assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
    let checked = wyrd_check::check_module(&parsed.module);
    assert!(checked.diagnostics.is_empty(), "{:?}", checked.diagnostics);
    let config = wyrd_eval::RunConfig {
        effect_bound: checked
            .effects_of("main")
            .map(|row| row.to_vec().into_iter().collect()),
        ..wyrd_eval::RunConfig::default()
    };
    wyrd_eval::run_in_world(&parsed.module, "main", config, &mut wyrd_eval::NoWorld)
        .expect("the reference runs")
}

fn definitions(source: &str) -> Vec<String> {
    wyrd_syntax::parse(source)
        .module
        .items
        .iter()
        .filter(|item| item.is_definition())
        .filter_map(|item| item.name().map(str::to_string))
        .collect()
}

#[test]
fn every_authoring_task_is_well_formed_and_solvable() {
    let authoring: Vec<Json> = suite()
        .into_iter()
        .filter(|task| task["kind"] == "author")
        .collect();
    assert!(authoring.len() >= 10, "{} authoring tasks", authoring.len());
    for task in &authoring {
        let name = task["name"].as_str().unwrap();
        let source = task["source"].as_str().unwrap();
        let reference = task["reference"].as_str().unwrap();
        assert!(
            !task["spec"].as_str().unwrap().is_empty(),
            "{name}: a specification"
        );
        // The task as posed: it parses and checks, holes and all.
        let posed = wyrd_syntax::parse(source);
        assert!(
            posed.diagnostics.is_empty(),
            "{name}: {:?}",
            posed.diagnostics
        );
        let checked = wyrd_check::check_module(&posed.module);
        assert!(
            checked.diagnostics.is_empty(),
            "{name}: {:?}",
            checked.diagnostics
        );
        assert!(
            source.contains("???"),
            "{name}: the task has a hole to fill"
        );
        // The reference: no holes, every definition the task had, and the result.
        assert!(
            !reference.contains("???"),
            "{name}: the reference fills every hole"
        );
        let kept = definitions(reference);
        for definition in definitions(source) {
            assert!(kept.contains(&definition), "{name}: keeps `{definition}`");
        }
        let ran = run(reference);
        assert_eq!(
            ran.value.to_string(),
            task["expected"].as_str().unwrap(),
            "{name}"
        );
        if let Some(output) = task.get("expected_output") {
            let output: Vec<String> = serde_json::from_value(output.clone()).unwrap();
            assert_eq!(ran.output, output, "{name}: output");
        }
    }
}

//! `wyrd test <file>` (M27): property tests for contracts (§11.1's deep tier). Each
//! function that states a `requires` or an `ensures` is run on inputs generated from
//! its parameters' types: those its `requires` admits. Each `ensures` is checked on what
//! the call gave back, and whatever fails is shrunk to a smallest counterexample.
//!
//! A contract that held is reported as holding at the inputs it was run on, never as
//! proved. The command exits 1 when a contract fails, or when the checker rejects the
//! program, which then is not run at all.

use std::fmt::Write as _;

use serde_json::{json, Value as Json};
use wyrd_check::check_module;
use wyrd_check::obligations::{PropertyTest, Report};
use wyrd_eval::property::{test_module, Failed, Failing, Outcome, TestConfig, Tested};
use wyrd_syntax::ast::{FnSig, Item, Module};
use wyrd_syntax::format::format_expression;
use wyrd_syntax::parse;

/// The schema of `wyrd test --json`.
const SCHEMA: &str = "wyrd.test.v0";

/// Property-test the contracts of `source`, `cases` inputs each, drawn from `seed`.
/// Returns the report and the exit code: 1 when a contract fails or the checker rejects
/// the program, 0 otherwise.
#[must_use]
pub fn test_report(path: &str, source: &str, cases: u32, seed: u64, json: bool) -> (String, i32) {
    let parsed = parse(source);
    let mut diagnostics = parsed.diagnostics.clone();
    if parsed.is_whole() {
        diagnostics.extend(check_module(&parsed.module).diagnostics);
    }
    diagnostics.sort_by_key(|d| (d.span.start, d.span.end));
    if !diagnostics.is_empty() {
        if json {
            let value = json!({
                "schema": SCHEMA,
                "file": path,
                "status": "rejected",
                "diagnostics": diagnostics,
            });
            return (value.to_string(), 1);
        }
        let mut out = String::new();
        for diagnostic in &diagnostics {
            out.push_str(&diagnostic.render(source));
            out.push('\n');
        }
        let _ = writeln!(
            out,
            "\n{path}: not tested — the checker rejects it; `wyrd check` gives the repair of \
             each diagnostic"
        );
        return (out, 1);
    }
    let config = TestConfig { cases, seed };
    let tested = test_module(&parsed.module, config);
    let failed = tested
        .iter()
        .any(|t| matches!(t.outcome, Outcome::Failed(_)));
    let report = if json {
        report_json(path, source, &parsed.module, config, &tested).to_string()
    } else {
        report_text(path, source, &parsed.module, config, &tested)
    };
    (report, i32::from(failed))
}

/// Run the property tests of `module`, which the checker accepts, and write what each
/// found into `report`, so the obligations of each function say it (M27).
pub(crate) fn attach(report: &mut Report, module: &Module) {
    for tested in test_module(module, TestConfig::default()) {
        let Some(definition) = report
            .definitions
            .iter_mut()
            .find(|definition| definition.name == tested.function)
        else {
            continue;
        };
        let sig = signature(module, &tested.function);
        definition.tested = Some(match &tested.outcome {
            Outcome::Held { cases, .. } => PropertyTest::Held { cases: *cases },
            Outcome::Failed(failed) => PropertyTest::Failed {
                at: counterexample(failed),
                how: sig.map_or_else(String::new, |sig| how(sig, &failed.how)),
            },
            Outcome::NotRun(why) => PropertyTest::NotRun { why: why.clone() },
        });
    }
}

/// The signature of the function `name`.
fn signature<'m>(module: &'m Module, name: &str) -> Option<&'m FnSig> {
    module.items.iter().find_map(|item| match item {
        Item::Fn { sig, .. } if sig.name.text == name => Some(sig),
        _ => None,
    })
}

/// The input a contract failed at, each parameter as a program writes it.
pub(crate) fn counterexample(failed: &Failed) -> String {
    if failed.counterexample.is_empty() {
        return "the one call it takes no arguments for".to_string();
    }
    failed
        .counterexample
        .iter()
        .map(|(name, value)| format!("{name} = {}", value.written()))
        .collect::<Vec<_>>()
        .join(", ")
}

/// How a contract failed, in a sentence.
pub(crate) fn how(sig: &FnSig, failing: &Failing) -> String {
    match failing {
        Failing::Broken { clause, result } => format!(
            "`ensures {}` does not hold: the call gave back {}",
            clause_text(sig, true, *clause),
            result.written()
        ),
        Failing::Stopped(error) => format!(
            "the call stopped with `{}`: {}",
            error.error.code(),
            error.error
        ),
        Failing::Clause {
            ensures,
            clause,
            error,
        } => format!(
            "`{} {}` stopped with `{}`: {}",
            if *ensures { "ensures" } else { "requires" },
            clause_text(sig, *ensures, *clause),
            error.error.code(),
            error.error
        ),
    }
}

/// A clause of `sig` as the canonical form writes it.
fn clause_text(sig: &FnSig, ensures: bool, index: usize) -> String {
    let clauses = if ensures { &sig.ensures } else { &sig.requires };
    clauses
        .get(index)
        .map_or_else(String::new, |clause| format_expression(clause, 0))
}

fn counted(n: u32, noun: &str) -> String {
    if n == 1 {
        format!("1 {noun}")
    } else {
        format!("{n} {noun}s")
    }
}

fn report_json(
    path: &str,
    source: &str,
    module: &Module,
    config: TestConfig,
    tested: &[Tested],
) -> Json {
    let mut held = 0;
    let mut failed = 0;
    let mut not_run = 0;
    let functions: Vec<Json> = tested
        .iter()
        .map(|t| {
            let at = t.span.locate(source);
            let sig = signature(module, &t.function);
            let clauses = |ensures: bool| -> Vec<String> {
                sig.map_or_else(Vec::new, |sig| {
                    let all = if ensures { &sig.ensures } else { &sig.requires };
                    all.iter().map(|c| format_expression(c, 0)).collect()
                })
            };
            let mut entry = json!({
                "name": t.function,
                "line": at.line,
                "column": at.col,
                "requires": clauses(false),
                "ensures": clauses(true),
            });
            match &t.outcome {
                Outcome::Held { cases, drawn } => {
                    held += 1;
                    entry["status"] = "held".into();
                    entry["cases"] = (*cases).into();
                    entry["drawn"] = (*drawn).into();
                }
                Outcome::NotRun(why) => {
                    not_run += 1;
                    entry["status"] = "not_run".into();
                    entry["why"] = why.clone().into();
                }
                Outcome::Failed(f) => {
                    failed += 1;
                    entry["status"] = "failed".into();
                    entry["passed"] = f.passed.into();
                    entry["shrinks"] = f.shrinks.into();
                    entry["counterexample"] = f
                        .counterexample
                        .iter()
                        .map(|(name, value)| {
                            json!({ "name": name, "written": value.written(), "value": value })
                        })
                        .collect::<Vec<_>>()
                        .into();
                    entry["failure"] = failure_json(source, sig, &f.how);
                }
            }
            entry
        })
        .collect();
    json!({
        "schema": SCHEMA,
        "file": path,
        "status": if failed > 0 { "failed" } else { "held" },
        "cases": config.cases,
        "seed": config.seed,
        "functions": functions,
        "summary": {
            "functions": tested.len(),
            "held": held,
            "failed": failed,
            "not_run": not_run,
        },
    })
}

fn failure_json(source: &str, sig: Option<&FnSig>, failing: &Failing) -> Json {
    match failing {
        Failing::Broken { clause, result } => json!({
            "kind": "ensures",
            "clause": clause,
            "text": sig.map(|sig| clause_text(sig, true, *clause)),
            "result": result,
            "written_result": result.written(),
        }),
        Failing::Stopped(error) => {
            let at = error.span.locate(source);
            json!({
                "kind": "stopped",
                "code": error.error.code(),
                "message": error.error.to_string(),
                "line": at.line,
                "column": at.col,
            })
        }
        Failing::Clause {
            ensures,
            clause,
            error,
        } => {
            let at = error.span.locate(source);
            json!({
                "kind": "clause",
                "of": if *ensures { "ensures" } else { "requires" },
                "clause": clause,
                "text": sig.map(|sig| clause_text(sig, *ensures, *clause)),
                "code": error.error.code(),
                "message": error.error.to_string(),
                "line": at.line,
                "column": at.col,
            })
        }
    }
}

fn report_text(
    path: &str,
    source: &str,
    module: &Module,
    config: TestConfig,
    tested: &[Tested],
) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "{path}: property tests of each contract, up to {} each, seed {}",
        counted(config.cases, "input"),
        config.seed
    );
    let (mut held, mut failed, mut not_run) = (0, 0, 0);
    for t in tested {
        let at = t.span.locate(source);
        let sig = signature(module, &t.function);
        let _ = writeln!(out, "\n{}:{}  fn {}", at.line, at.col, t.function);
        if let Some(sig) = sig {
            for clause in &sig.requires {
                let _ = writeln!(out, "    requires {}", format_expression(clause, 0));
            }
            for clause in &sig.ensures {
                let _ = writeln!(out, "    ensures  {}", format_expression(clause, 0));
            }
        }
        match &t.outcome {
            Outcome::Held { cases, drawn } => {
                held += 1;
                if t.requires == 0 {
                    let _ = writeln!(out, "  held at {}", counted(*cases, "input"));
                } else {
                    let _ = writeln!(
                        out,
                        "  held at {} its `requires` admitted, of {drawn} drawn",
                        counted(*cases, "input")
                    );
                }
            }
            Outcome::NotRun(why) => {
                not_run += 1;
                let _ = writeln!(out, "  not run: {why}");
            }
            Outcome::Failed(f) => {
                failed += 1;
                let _ = writeln!(
                    out,
                    "  FAILED after holding at {}, at {}",
                    counted(f.passed, "input"),
                    counterexample(f)
                );
                if let Some(sig) = sig {
                    let _ = writeln!(out, "  {}", how(sig, &f.how));
                }
                let _ = writeln!(
                    out,
                    "  (the smallest input found that still fails, after {})",
                    counted(f.shrinks, "smaller one")
                );
            }
        }
    }
    let _ = writeln!(
        out,
        "\n{}: {held} held, {failed} failed, {not_run} not run",
        match tested.len() {
            1 => "1 function states a contract".to_string(),
            n => format!("{n} functions state a contract"),
        }
    );
    if held > 0 {
        let _ = writeln!(
            out,
            "each contract that held did so at the inputs it was run on: tested, not proved"
        );
    }
    out
}

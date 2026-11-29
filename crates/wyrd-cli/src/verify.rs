//! `wyrd verify <file>` (M25): the obligation report (§11.1). For each definition, each
//! structural class at the grade the checker holds it, with every site it leaves to the
//! run, each contract clause with the tier that could discharge it, and what property
//! tests found of each contract (M27, `wyrd test`). A program the checker rejects is not
//! verified: its diagnostics come first.
//!
//! Nothing it prints is called proved. A report with sites left to the run is still a
//! report, and the command exits 0; it exits 1 only when the program is rejected.

use std::fmt::Write as _;

use serde_json::{json, Value};
use wyrd_check::obligations::{
    self, Class, Definition, Grade, Held, PropertyTest, Report, Tier, ABSENT,
};
use wyrd_check::{check_module, EffectSource};
use wyrd_syntax::parse;

/// The schema of `wyrd verify --json`.
const SCHEMA: &str = "wyrd.verify.v0";

/// What gradual types hold nowhere, so no site can be listed for it (ADR-0010).
const UNTYPED: &str = "a literal pattern is not held to the type of what it matches";

/// The obligation report of `source`, or its diagnostics if the checker rejects it.
/// Returns the report and whether the program was rejected.
#[must_use]
pub fn obligations_report(path: &str, source: &str, json: bool) -> (String, bool) {
    let parsed = parse(source);
    let mut diagnostics = parsed.diagnostics.clone();
    let checked = parsed.is_whole().then(|| check_module(&parsed.module));
    if let Some(checked) = &checked {
        diagnostics.extend(checked.diagnostics.iter().cloned());
    }
    diagnostics.sort_by_key(|d| (d.span.start, d.span.end));
    let Some(checked) = checked.filter(|_| diagnostics.is_empty()) else {
        if json {
            let value = json!({
                "schema": SCHEMA,
                "file": path,
                "status": "rejected",
                "diagnostics": diagnostics,
            });
            return (value.to_string(), true);
        }
        let mut out = String::new();
        for diagnostic in &diagnostics {
            out.push_str(&diagnostic.render(source));
            out.push('\n');
        }
        let _ = writeln!(
            out,
            "\n{path}: not verified — the checker rejects it ({}); `wyrd check` gives the \
             repair of each",
            counted(diagnostics.len(), "diagnostic")
        );
        return (out, true);
    };
    let mut report = obligations::report(&parsed.module, &checked);
    crate::property::attach(&mut report, &parsed.module);
    if json {
        (report_json(path, source, &report).to_string(), false)
    } else {
        (report_text(path, source, &report), false)
    }
}

fn counted(n: usize, noun: &str) -> String {
    if n == 1 {
        format!("1 {noun}")
    } else {
        format!("{n} {noun}s")
    }
}

/// A class's name as JSON gives it.
fn class_key(class: Class) -> &'static str {
    match class {
        Class::Names => "names",
        Class::Effects => "effects",
        Class::Capabilities => "capabilities",
        Class::Handlers => "handlers",
        Class::Bodies => "bodies",
        Class::Types => "types",
        Class::Exhaustiveness => "exhaustiveness",
    }
}

/// A grade as JSON gives it.
fn grade_key(grade: Grade) -> &'static str {
    match grade {
        Grade::Total => "total",
        Grade::LeftToRunTime => "left_to_run_time",
        Grade::Gradual => "gradual",
    }
}

fn tier_key(tier: Tier) -> &'static str {
    match tier {
        Tier::Arithmetic => "arithmetic",
        Tier::Deep => "deep",
    }
}

fn source_key(source: EffectSource) -> &'static str {
    match source {
        EffectSource::Declared => "declared",
        EffectSource::Inferred => "inferred",
    }
}

fn site_json(source: &str, site: &Held) -> Value {
    let at = site.span.locate(source);
    json!({
        "line": at.line,
        "column": at.col,
        "what": site.what,
        "at_run_time": site.at_run_time,
    })
}

fn definition_json(source: &str, definition: &Definition) -> Value {
    let at = definition.span.locate(source);
    let classes: Vec<Value> = definition
        .classes
        .iter()
        .map(|graded| {
            json!({
                "class": class_key(graded.class),
                "grade": grade_key(graded.grade),
                "codes": graded.class.codes(),
                "sites": graded.held.iter().map(|site| site_json(source, site)).collect::<Vec<_>>(),
            })
        })
        .collect();
    let contracts: Vec<Value> = definition
        .contracts
        .iter()
        .map(|contract| {
            let at = contract.span.locate(source);
            json!({
                "clause": contract.clause,
                "text": contract.text,
                "tier": tier_key(contract.tier),
                "status": "stated",
                "line": at.line,
                "column": at.col,
            })
        })
        .collect();
    json!({
        "name": definition.name,
        "kind": definition.kind,
        "line": at.line,
        "column": at.col,
        "effects": definition.row.as_ref().map(|(row, source)| json!({
            "row": row.to_vec(),
            "source": source_key(*source),
        })),
        "classes": classes,
        "types": definition.typed.map(|(expressions, typed)| json!({
            "expressions": expressions,
            "typed": typed,
        })),
        "handler_arms": definition.handler_arms,
        "contracts": contracts,
        "property_test": definition.tested.as_ref().map(property_json),
        "summary": definition.line(),
    })
}

/// What property tests found of a function's contract, as JSON gives it.
fn property_json(tested: &PropertyTest) -> Value {
    match tested {
        PropertyTest::Held { cases } => json!({ "status": "held", "cases": cases }),
        PropertyTest::Failed { at, how } => json!({ "status": "failed", "at": at, "how": how }),
        PropertyTest::NotRun { why } => json!({ "status": "not_run", "why": why }),
    }
}

pub(crate) fn report_json(path: &str, source: &str, report: &Report) -> Value {
    let summary = report.summary();
    json!({
        "schema": SCHEMA,
        "file": path,
        "status": "verified",
        "definitions": report
            .definitions
            .iter()
            .map(|definition| definition_json(source, definition))
            .collect::<Vec<_>>(),
        "absent": ABSENT,
        "summary": {
            "functions": summary.functions,
            "holes": summary.holes,
            "declarations": summary.declarations,
            "left_to_run_time": summary.left_to_run_time,
            "types_not_held": summary.types_not_held,
            "unchecked_matches": summary.unchecked_matches,
            "not_held_anywhere": [UNTYPED],
            "expressions": summary.expressions,
            "typed": summary.typed,
            "arithmetic": summary.arithmetic,
            "deep": summary.deep,
            "discharged": 0,
            "property_tested": summary.property_held,
            "property_failed": summary.property_failed,
            "property_not_run": summary.property_not_run,
            "line": summary.line(),
        },
    })
}

/// Each site of a class, a line for what was left and one for what holds it.
fn sites_text(out: &mut String, source: &str, sites: &[Held]) {
    for site in sites {
        let at = site.span.locate(source);
        let _ = writeln!(
            out,
            "      {:>5}  {}",
            format!("{}:{}", at.line, at.col),
            site.what
        );
        let _ = writeln!(out, "             {}", site.at_run_time);
    }
}

pub(crate) fn function_text(out: &mut String, source: &str, definition: &Definition) {
    let row = definition
        .row
        .as_ref()
        .map_or_else(String::new, |(row, source)| {
            let effects = if row.is_empty() {
                " ".to_string()
            } else {
                format!(" {} ", row.to_vec().join(", "))
            };
            format!("uses {{{effects}}} ({})", source_key(*source))
        });
    let _ = writeln!(
        out,
        "\n{:<4} {:<28} {row}",
        definition.kind, definition.name
    );
    if definition.kind == "hole" {
        let _ = writeln!(
            out,
            "  a hole: its signature is checked, and its body is not written (`wyrd holes`)"
        );
    }
    let total: Vec<&str> = definition
        .classes
        .iter()
        .filter(|graded| graded.grade == Grade::Total)
        .map(|graded| graded.class.name())
        .collect();
    if !total.is_empty() {
        let _ = writeln!(out, "  {:<16} {}", "total", total.join(", "));
    }
    for graded in &definition.classes {
        match graded.grade {
            Grade::Total => {}
            Grade::Gradual => {
                let (expressions, typed) = definition.typed.unwrap_or((0, 0));
                let _ = writeln!(
                    out,
                    "  {:<16} gradual: {typed} of {expressions} expressions typed",
                    graded.class.name()
                );
                sites_text(out, source, &graded.held);
            }
            grade @ Grade::LeftToRunTime => {
                let _ = writeln!(out, "  {:<16} {}", graded.class.name(), grade.name());
                sites_text(out, source, &graded.held);
            }
        }
    }
    for contract in &definition.contracts {
        let status = match contract.tier {
            Tier::Arithmetic => "arithmetic: stated, not discharged",
            Tier::Deep => "deep: stated",
        };
        let _ = writeln!(
            out,
            "  {:<16} {}   {status}",
            contract.clause, contract.text
        );
    }
    match &definition.tested {
        None => {}
        Some(PropertyTest::Held { cases }) => {
            let admitted = if definition.contracts.iter().any(|c| c.clause == "requires") {
                " its `requires` admits"
            } else {
                ""
            };
            let _ = writeln!(
                out,
                "  {:<16} held at {}{admitted} (`wyrd test`)",
                "property tests",
                counted(*cases as usize, "input")
            );
        }
        Some(PropertyTest::Failed { at, how }) => {
            let _ = writeln!(out, "  {:<16} FAILED at {at}", "property tests");
            let _ = writeln!(out, "  {:<16} {how}", "");
        }
        Some(PropertyTest::NotRun { why }) => {
            let _ = writeln!(out, "  {:<16} not run: {why}", "property tests");
        }
    }
}

fn report_text(path: &str, source: &str, report: &Report) -> String {
    let summary = report.summary();
    let mut out = String::new();
    let mut what = vec![counted(summary.functions, "function")];
    if summary.holes > 0 {
        what.push(counted(summary.holes, "hole"));
    }
    if summary.declarations > 0 {
        what.push(counted(summary.declarations, "declaration"));
    }
    let _ = writeln!(
        out,
        "{path}: the obligations of {} (§11.1)",
        what.join(", ")
    );
    for definition in &report.definitions {
        if matches!(definition.kind, "fn" | "hole") {
            function_text(&mut out, source, definition);
        }
    }
    let declarations: Vec<String> = report
        .definitions
        .iter()
        .filter(|d| !matches!(d.kind, "fn" | "hole"))
        .map(|d| format!("{} {}", d.kind, d.name))
        .collect();
    if !declarations.is_empty() {
        let _ = writeln!(
            out,
            "\ndeclarations     {}: no body to check",
            declarations.join(", ")
        );
    }
    let _ = writeln!(out);
    summary_text(&mut out, &summary);
    out
}

/// What a report comes to, class by class: the lines that end `wyrd verify`'s report,
/// and that `wyrd audit` shows for what an entry point reaches (M30).
pub(crate) fn summary_text(out: &mut String, summary: &obligations::Summary) {
    let left = match summary.left_to_run_time {
        0 => String::new(),
        n => format!(" except {} left to run time", counted(n, "site")),
    };
    let _ = writeln!(
        out,
        "structural   names, effects, capabilities, handlers, bodies: total over {}{left}",
        counted(summary.functions, "function"),
    );
    let _ = writeln!(
        out,
        "             stated types: gradual, {} of {} expressions typed, {} not held; {}",
        summary.typed,
        summary.expressions,
        counted(summary.types_not_held, "site"),
        UNTYPED
    );
    let exhaustiveness = match summary.unchecked_matches {
        0 => "total: every `match` covers every case of what it is given".to_string(),
        1 => "total except 1 `match` whose cases the checker cannot list, left to run time"
            .to_string(),
        n => format!(
            "total except {n} `match`es whose cases the checker cannot list, left to run time"
        ),
    };
    let _ = writeln!(out, "             exhaustiveness: {exhaustiveness}");
    let _ = writeln!(
        out,
        "             {}: not in the language",
        ABSENT.join(", ")
    );
    let _ = writeln!(
        out,
        "arithmetic   {} stated, 0 discharged (no solver yet)",
        summary.arithmetic
    );
    let _ = writeln!(out, "deep         {} stated", summary.deep);
    let tested = summary.property_held + summary.property_failed + summary.property_not_run;
    if tested > 0 {
        let held = match summary.held_cases {
            Some((fewest, most)) if fewest == most => format!(
                "{} held at {}",
                summary.property_held,
                counted(fewest as usize, "input")
            ),
            Some((fewest, most)) => format!(
                "{} held at {fewest} to {most} inputs",
                summary.property_held
            ),
            None => "0 held".to_string(),
        };
        let _ = writeln!(
            out,
            "property     {} with a contract: {held}, {} failed, {} not run (`wyrd test`)",
            counted(tested, "function"),
            summary.property_failed,
            summary.property_not_run
        );
    }
    if summary.arithmetic + summary.deep > 0 {
        let _ = writeln!(
            out,
            "             a contract is not evaluated when the program runs"
        );
    }
}

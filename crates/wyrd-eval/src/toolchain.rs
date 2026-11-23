//! The toolchain as pure functions a program can call (§16.5): `wyrd.check` says what
//! the checker finds in a source text, `wyrd.run` runs one in a world that grants
//! nothing, and `wyrd.hash` names a text by its content, as the journal does. They only
//! compute — they reach nothing, so they perform no effect — and a run that calls them
//! stays deterministic, journaled, and replayable.
//!
//! The learnability harness (M13) is the first program that needs them: it checks a
//! model's candidate program, then runs it, states the hash of the suite it measured,
//! and its own run is the published record.

use std::collections::BTreeMap;

use wyrd_check::check_module;
use wyrd_syntax::ast::{FnBody, Item};
use wyrd_syntax::{parse, Diagnostic, Span};

use crate::host::NoWorld;
use crate::value::{Key, Value};
use crate::{run_in_world, RunConfig};

/// The most evaluation steps `wyrd.run` gives a program: enough for any task-sized
/// program, few enough that one that never ends is reported quickly.
const RUN_STEPS: u64 = 1_000_000;

fn record(fields: Vec<(&str, Value)>) -> Value {
    Value::map(
        fields
            .into_iter()
            .map(|(name, value)| (Key::Str(name.into()), value))
            .collect::<BTreeMap<_, _>>(),
    )
}

/// Where a span starts and ends, as lines and columns of `source`.
fn place(span: Span, source: &str) -> Vec<(&'static str, Value)> {
    let start = span.locate(source);
    let end = Span {
        start: span.end,
        end: span.end,
    }
    .locate(source);
    vec![
        ("line", Value::int(i64::from(start.line))),
        ("column", Value::int(i64::from(start.col))),
        ("end_line", Value::int(i64::from(end.line))),
        ("end_column", Value::int(i64::from(end.col))),
    ]
}

fn diagnostic(d: &Diagnostic, source: &str) -> Value {
    let repair = d.repair.as_ref().map(|repair| {
        let mut fields = vec![
            ("description", Value::str(repair.description.as_str())),
            ("replacement", Value::str(repair.replacement.as_str())),
        ];
        fields.extend(place(repair.span, source));
        record(fields)
    });
    let mut fields = vec![
        ("code", Value::str(d.code)),
        ("message", Value::str(d.message.as_str())),
        ("repair", Value::option(repair)),
    ];
    fields.extend(place(d.span, source));
    record(fields)
}

/// `wyrd.check(source)`: `{diagnostics, holes, hole_names, unwritten, definitions}` —
/// every diagnostic with its place and repair, how many holes are still open — functions
/// declared `= ???`, and `???` in a body (M26) — and which functions are holes, the
/// functions nothing has written yet (a hole, or a signature
/// with no body at all), and the names the module defines. A source that does not parse
/// reports its parse diagnostics alone, as `wyrd check` does — unless every one is a
/// habit read as the Wyrd form it means, which leaves a tree whole enough to check.
pub(crate) fn check(source: &str) -> Value {
    let parsed = parse(source);
    let mut diagnostics = parsed.diagnostics.clone();
    // Holes in bodies (`???`, M26): as unwritten as a function declared `= ???`.
    let mut in_bodies = 0;
    if parsed.is_whole() {
        let checked = check_module(&parsed.module);
        in_bodies = checked.holes.len();
        diagnostics.extend(checked.diagnostics);
        diagnostics.sort_by_key(|d| (d.span.start, d.span.end));
    }
    // The functions with a body of the given kind, by name, in source order.
    let named = |wanted: fn(&FnBody) -> bool| -> Vec<Value> {
        parsed
            .module
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Fn { sig, body, .. } if wanted(body) => {
                    Some(Value::str(sig.name.text.as_str()))
                }
                _ => None,
            })
            .collect()
    };
    let hole_names = named(|body| matches!(body, FnBody::Hole { .. }));
    // A signature with no body is as unwritten as a hole: giving it one empties nothing.
    let unwritten = named(|body| matches!(body, FnBody::Hole { .. } | FnBody::Signature));
    let holes = hole_names.len() + in_bodies;
    let definitions = parsed
        .module
        .items
        .iter()
        .filter(|item| item.is_definition())
        .filter_map(Item::name)
        .map(Value::str)
        .collect();
    record(vec![
        (
            "diagnostics",
            Value::list(diagnostics.iter().map(|d| diagnostic(d, source)).collect()),
        ),
        (
            "holes",
            Value::int(i64::try_from(holes).unwrap_or(i64::MAX)),
        ),
        ("hole_names", Value::list(hole_names)),
        ("unwritten", Value::list(unwritten)),
        ("definitions", Value::list(definitions)),
    ])
}

/// `wyrd.run(source, entry)`: `Ok({value, output})` — the entry point's result as text,
/// and what it printed — or `Err(diagnostic)`: why it did not run, or the runtime error
/// that stopped it, in the shape `wyrd.check` gives a diagnostic — a code, its place,
/// and a repair wherever one can be named (§6.3). The program is checked first and runs
/// only if it checks cleanly, with nothing granted, on the virtual clock and seed 0, for
/// at most [`RUN_STEPS`] steps.
pub(crate) fn run(source: &str, entry: &str) -> Value {
    let parsed = parse(source);
    if parsed.has_errors() {
        return Value::err(not_run("parse", &parsed.diagnostics, source));
    }
    let checked = check_module(&parsed.module);
    if checked.has_errors() {
        return Value::err(not_run("check", &checked.diagnostics, source));
    }
    let config = RunConfig {
        step_limit: RUN_STEPS,
        effect_bound: checked
            .effects_of(entry)
            .map(|row| row.to_vec().into_iter().collect()),
        ..RunConfig::default()
    };
    match run_in_world(&parsed.module, entry, config, &mut NoWorld) {
        Ok(run) => Value::ok(record(vec![
            ("value", Value::str(run.value.to_string())),
            (
                "output",
                Value::list(run.output.into_iter().map(Value::str).collect()),
            ),
        ])),
        Err(failure) => Value::err(diagnostic(&failure.diagnostic(), source)),
    }
}

/// Why a program was not run: the first diagnostic that stopped it, with its code,
/// place, and repair, its message saying how many more there are.
fn not_run(stage: &str, diagnostics: &[Diagnostic], source: &str) -> Value {
    let first = &diagnostics[0];
    let more = match diagnostics.len() {
        1 => String::new(),
        n => format!(" (and {} more)", n - 1),
    };
    let stopped = Diagnostic {
        message: format!("it does not {stage}: {}{more}", first.message),
        ..first.clone()
    };
    diagnostic(&stopped, source)
}

/// The BLAKE3 hash of `text`, in hex: the name the journal gives the same bytes when a
/// run reads them, so a report that states it can be checked against its journal (§6.2).
pub(crate) fn hash(text: &str) -> Value {
    Value::str(wyrd_store::ContentHash::of(text.as_bytes()).to_hex())
}

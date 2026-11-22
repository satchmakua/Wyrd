//! `wyrd run --component` (M23, ADR-0024): the run made inside Weft's WebAssembly
//! component, under Wasmtime. The component is the parser, the checker, the interpreter
//! with its broker, and the journal, built for wasm32; it reaches the world only through
//! its imports, which this process answers with the same real host a run made here
//! reaches. So what the run may do is decided inside the component, the same way, and
//! its journal is the component's record, written here as it writes it.

use std::fmt::Write as _;
use std::io::Write;
use std::path::Path;

use serde_json::{json, Value};
use weft_component::{Request, SCHEMA};
use weft_wasmtime::{Crossed, Weft};
use wyrd_syntax::diagnostic::codes;

use crate::durable::JournalFile;
use crate::{journal, report_of, run_facts, spend, with_journal, with_models, RunOptions};

/// How to build the component this run needs.
const BUILD: &str = "cargo build --release -p weft-component --target wasm32-unknown-unknown";

/// Run a program inside the component at `component`, reaching the world through
/// `host`. Returns the report and whether the run failed.
pub(crate) fn run_report(
    path: &str,
    source: &str,
    options: &RunOptions,
    component: &str,
    host: weft_host::RealHost,
    json: bool,
) -> (String, bool) {
    let (parsed, _) = match crate::preflight(path, source, options, json) {
        Ok(ready) => ready,
        Err(refused) => return refused,
    };
    let weft = match std::fs::read(component)
        .map_err(|e| format!("`{component}` could not be read: {e}"))
        .and_then(|bytes| Weft::load(&bytes))
    {
        Ok(weft) => weft,
        Err(why) => return no_component(path, options, &why, json),
    };
    let recording = options
        .record
        .as_ref()
        .map(|_| journal::recording(path, source, &parsed.module, options, 0));
    let journal: Box<dyn Write + Send> = match &options.record {
        None => Box::new(std::io::sink()),
        Some(journal) => match std::fs::File::create(journal) {
            Ok(file) => Box::new(JournalFile::new(file, false)),
            Err(e) => {
                let problem = format!("could not create the journal `{}`: {e}", journal.display());
                return crate::not_recorded(path, options, &problem, json);
            }
        },
    };
    let request = Request {
        schema: SCHEMA.to_string(),
        source: source.to_string(),
        entry: options.entry.to_string(),
        seed: options.seed,
        max_steps: options.max_steps,
        grants: options.grants.written.clone(),
        env: options
            .env
            .iter()
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect(),
        real_clock: options.real_clock,
        clock_start_ms: 0,
        principal: options.principal.clone(),
        recording,
    };
    let ran = match weft.run(&request, spend::Counted::new(host), journal) {
        Ok(ran) => ran,
        Err(why) => return no_component(path, options, &why, json),
    };
    let answer = match ran.answer {
        Ok(answer) => answer,
        Err(why) => return stopped(path, options, &why, json),
    };
    let outcome = match answer.outcome {
        Ok(outcome) => outcome,
        Err(why) => return stopped(path, options, &why, json),
    };
    let (report, failed) = report_of(path, source, options, &outcome, json);
    let report = with_models(report, json, &ran.host.models);
    let report = match (&options.record, &answer.recorded) {
        (Some(journal), Some(summary)) => with_journal(report, json, journal, summary),
        _ => report,
    };
    (
        with_component(report, json, component, &weft, ran.crossed),
        failed,
    )
}

/// Add to a run's report the component it was made inside: which one, by hash, what it
/// imports, and how often the run crossed out of it.
fn with_component(
    report: String,
    json: bool,
    component: &str,
    weft: &Weft,
    crossed: Crossed,
) -> String {
    if json {
        if let Ok(Value::Object(mut facts)) = serde_json::from_str(&report) {
            facts.insert(
                "component".into(),
                json!({
                    "path": component,
                    "hash": weft.hash,
                    "imports": weft.imports,
                    "compile_us": u64::try_from(weft.compiled_in.as_micros()).unwrap_or(u64::MAX),
                    "crossed": crossed,
                }),
            );
            return Value::Object(facts).to_string();
        }
        return report;
    }
    let mut out = report;
    let _ = writeln!(
        out,
        "inside the component {} ({}): {} to the world, {} to the journal, compiled in {} ms",
        &weft.hash[..16],
        Path::new(component).display(),
        crate::count(usize::try_from(crossed.host).unwrap_or(usize::MAX), "call"),
        crate::count(
            usize::try_from(crossed.journal).unwrap_or(usize::MAX),
            "call"
        ),
        weft.compiled_in.as_millis(),
    );
    out
}

/// The report of a run with no component to be made in (`W6001`): the repair builds it.
fn no_component(path: &str, options: &RunOptions, why: &str, json: bool) -> (String, bool) {
    if json {
        let mut facts = run_facts(path, options, "refused");
        facts.insert(
            "refusals".into(),
            json!([{
                "code": codes::NO_COMPONENT,
                "message": why,
                "repair": {
                    "description": "build the component, and name the module the build writes",
                    "command": BUILD,
                    "flag": "--component",
                    "value": "target/wasm32-unknown-unknown/release/weft_component.wasm",
                },
            }]),
        );
        return (Value::Object(facts).to_string(), true);
    }
    (
        format!(
            "not run — no component to run it in:\nerror[{}]: {why}\n  repair: build it with \
             `{BUILD}`, and run with `--component \
             target/wasm32-unknown-unknown/release/weft_component.wasm`\n",
            codes::NO_COMPONENT
        ),
        true,
    )
}

/// The report of a run the component stopped without an outcome: a trap, or a request
/// it would not make.
fn stopped(path: &str, options: &RunOptions, why: &str, json: bool) -> (String, bool) {
    if json {
        let mut facts = run_facts(path, options, "error");
        facts.insert("error".into(), why.into());
        return (Value::Object(facts).to_string(), true);
    }
    (
        format!("the run inside the component stopped: {why}\n"),
        true,
    )
}

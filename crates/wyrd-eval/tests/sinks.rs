//! The operations that send data out of a run (§11.3). The prelude lists them
//! (`prelude::SINKS`): a run holds labels at them (M31, ADR-0036), and `wyrd audit`
//! reports the calls of them a module makes (M33, ADR-0042). This holds the list to
//! what a run does: given labeled data, every operation of a prelude capability is
//! refused if the list has it, and carried out if it does not.
//!
//! A policy's flow rules are held at the same operations (M34, ADR-0043), before the
//! clearances: what a rule denies is refused there whatever was cleared, and nowhere
//! else.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use wyrd_check::place::Sink;
use wyrd_check::policy::Policies;
use wyrd_check::prelude;
use wyrd_eval::{
    run_in_world, Declassification, Grants, Host, HttpRequest, HttpResponse, ModelAnswer,
    ModelCall, Provenance, RunConfig,
};
use wyrd_syntax::parse;

/// A host that answers everything, and counts what it was asked to do.
#[derive(Default)]
struct Open {
    asked: usize,
}

impl Host for Open {
    fn fs_locate(&mut self, path: &str) -> PathBuf {
        wyrd_eval::host::locate(Path::new("/work"), path)
    }

    fn fs_resolve(&mut self, path: &str) -> Result<PathBuf, String> {
        Ok(self.fs_locate(path))
    }

    fn fs_read(&mut self, _real: &Path) -> Result<String, String> {
        self.asked += 1;
        Ok("text".to_string())
    }

    fn fs_write(&mut self, _real: &Path, _text: &str) -> Result<(), String> {
        self.asked += 1;
        Ok(())
    }

    fn fs_list(&mut self, _real: &Path) -> Result<Vec<String>, String> {
        self.asked += 1;
        Ok(Vec::new())
    }

    fn fs_exists(&mut self, _real: &Path) -> bool {
        self.asked += 1;
        true
    }

    fn http(&mut self, _request: &HttpRequest) -> Result<HttpResponse, String> {
        self.asked += 1;
        Ok(HttpResponse {
            status: 200,
            headers: Vec::new(),
            body: "ok".to_string(),
        })
    }

    fn model(&mut self, _call: &ModelCall) -> Result<ModelAnswer, String> {
        self.asked += 1;
        Ok(ModelAnswer {
            text: "{\"title\": \"t\"}".to_string(),
            input_tokens: 1,
            output_tokens: 1,
            stop: "end".to_string(),
        })
    }

    fn env(&mut self, _name: &str) -> Option<String> {
        None
    }

    fn now_ms(&mut self) -> i64 {
        0
    }

    fn sleep_ms(&mut self, _ms: u64) {}

    fn tool(
        &mut self,
        _name: &str,
        _args: &str,
        run: &mut dyn FnMut() -> Result<String, String>,
    ) -> Result<String, String> {
        run()
    }

    fn cite(&mut self, _citation: &wyrd_eval::Citation) -> Result<wyrd_eval::Evidence, String> {
        Err("this test's world has no file to cite".to_string())
    }

    fn declassify(&mut self, _act: &Declassification) {}

    fn provenance(&mut self, _provenance: &Provenance) {}
}

/// A call of each operation of each prelude capability that takes data, given a
/// labeled value: what the secret's text is, and the call.
const CALLS: &[(&str, &str, &str, &str)] = &[
    ("Fs", "read", "data/a.txt", "fs.read(secret.text)"),
    (
        "Fs",
        "write",
        "words",
        "fs.write(\"out/a.txt\", secret.text)",
    ),
    ("Fs", "list", "data", "fs.list(secret.text)"),
    ("Fs", "exists", "data/a.txt", "fs.exists(secret.text)"),
    ("Net", "get", "http://api.example/x", "net.get(secret.text)"),
    (
        "Net",
        "post",
        "words",
        "net.post(\"http://api.example/x\", secret.text)",
    ),
    (
        "Net",
        "put",
        "words",
        "net.put(\"http://api.example/x\", secret.text)",
    ),
    (
        "Net",
        "patch",
        "words",
        "net.patch(\"http://api.example/x\", secret.text)",
    ),
    (
        "Net",
        "delete",
        "http://api.example/x",
        "net.delete(secret.text)",
    ),
    ("Model", "complete", "words", "model.complete(secret.text)"),
    (
        "Model",
        "extract",
        "words",
        "model.extract(secret.text, Map.from([[\"title\", \"Str\"]]))",
    ),
];

const GRANTS: [&str; 3] = ["fs=.", "net=api.example", "model=anthropic/claude-opus-5-5"];

/// The label cleared for each place a call in [`CALLS`] sends to.
const CLEARS: [&str; 3] = [
    "s=fs:out",
    "s=net:api.example",
    "s=model:anthropic/claude-opus-5-5",
];

/// Run one call with nothing cleared: the code the run stopped with, if it stopped, and
/// how many times the host was asked to do anything.
fn run(text: &str, call: &str) -> (Option<&'static str>, usize) {
    run_held(text, call, &[], None)
}

/// Run one call under these clearances and this policy file.
fn run_held(
    text: &str,
    call: &str,
    clears: &[&str],
    policy: Option<&str>,
) -> (Option<&'static str>, usize) {
    let source = format!(
        "module m\n\nstruct Secret {{ text: Str @ {{s}} }}\n\n\
         fn main(fs: Fs, net: Net, model: Model) -> Str \
         uses {{ io.fs.read, io.fs.write, io.net, io.model, spawn }} {{\n    \
         let secret = Secret {{ text: \"{text}\" }}\n    {call}\n    \"done\"\n}}\n"
    );
    let parsed = parse(&source);
    assert!(!parsed.has_errors(), "{source}\n{:#?}", parsed.diagnostics);
    let checked = wyrd_check::check_module(&parsed.module);
    assert!(
        checked.diagnostics.is_empty(),
        "{source}\n{:#?}",
        checked.diagnostics
    );
    let clears: Vec<String> = clears.iter().map(ToString::to_string).collect();
    let config = RunConfig {
        grants: Grants::parse(&GRANTS).expect("well-formed grants"),
        effect_bound: checked
            .effects_of("main")
            .map(|row| row.to_vec().into_iter().collect()),
        labels: (!clears.is_empty()).then(|| {
            Arc::new(wyrd_eval::labels::Rules::parse(&[], &clears).expect("well-formed clearances"))
        }),
        policies: policy.map(|text| {
            let read = wyrd_check::policy::read(text);
            assert!(
                read.diagnostics.is_empty(),
                "{text}\n{:#?}",
                read.diagnostics
            );
            Arc::new(Policies::new(read.policies).expect("one policy of each name"))
        }),
        ..RunConfig::default()
    };
    let mut host = Open::default();
    let outcome = run_in_world(&parsed.module, "main", config, &mut host);
    (
        outcome.err().map(|failure| failure.error.code()),
        host.asked,
    )
}

#[test]
fn a_run_holds_labels_at_the_operations_the_prelude_lists_and_at_no_other() {
    for &(capability, operation, text, call) in CALLS {
        let (stopped, asked) = run(text, call);
        if prelude::is_sink(capability, operation) {
            // Refused before the host is asked to do anything.
            assert_eq!(stopped, Some("W8001"), "{capability}.{operation}");
            assert_eq!(asked, 0, "{capability}.{operation}");
        } else {
            assert_eq!(stopped, None, "{capability}.{operation}");
            assert_eq!(asked, 1, "{capability}.{operation}");
        }
    }
}

#[test]
fn a_flow_rule_is_held_at_every_sink_whatever_is_cleared_and_at_no_other_operation() {
    for &(capability, operation, text, call) in CALLS {
        let named = format!("{capability}.{operation}");
        // Cleared for where it goes, every operation is carried out.
        assert_eq!(run_held(text, call, &CLEARS, None), (None, 1), "{named}");
        // A rule that denies the label stops each sink before the host is asked to do
        // anything, and no clearance lets it go.
        let denied = run_held(text, call, &CLEARS, Some("policy P { deny flow {s} }"));
        // So does one that names no label, which denies every label.
        let any = run_held(text, call, &CLEARS, Some("policy P { deny flow }"));
        if prelude::is_sink(capability, operation) {
            assert_eq!(denied, (Some("W7006"), 0), "{named}");
            assert_eq!(any, (Some("W7006"), 0), "{named}");
        } else {
            assert_eq!(denied, (None, 1), "{named}");
            assert_eq!(any, (None, 1), "{named}");
        }
        // A rule over a label the data does not carry refuses nothing.
        let other = run_held(text, call, &CLEARS, Some("policy P { deny flow {other} }"));
        assert_eq!(other, (None, 1), "{named}");
        // With nothing cleared, the policy still speaks first: its refusal offers no
        // flag, where the clearances' would offer one the policy then refuses.
        let first = run_held(text, call, &[], Some("policy P { deny flow {s} }"));
        if prelude::is_sink(capability, operation) {
            assert_eq!(first, (Some("W7006"), 0), "{named}");
        }
    }
}

#[test]
fn a_flow_rule_covers_the_kind_of_sink_it_names_and_lets_its_exceptions_go() {
    let sinks = CALLS
        .iter()
        .filter(|(capability, operation, _, _)| prelude::is_sink(capability, operation));
    for &(capability, operation, text, call) in sinks {
        let named = format!("{capability}.{operation}");
        for kind in Sink::ALL {
            let rule = format!("policy P {{ deny flow {{s}} to {} }}", kind.word());
            let expected = if kind.capability() == capability {
                (Some("W7006"), 0)
            } else {
                (None, 1)
            };
            assert_eq!(
                run_held(text, call, &CLEARS, Some(&rule)),
                expected,
                "{named} under `{rule}`"
            );
        }
        // Where the call sends, as a clearance and an exception both name it.
        let here = CLEARS
            .iter()
            .filter_map(|clear| clear.strip_prefix("s="))
            .find(|place| place.starts_with(&capability.to_lowercase()))
            .expect("a place for each kind of sink");
        let excepted = format!("policy P {{ deny flow {{s}} except [\"{here}\"] }}");
        assert_eq!(
            run_held(text, call, &CLEARS, Some(&excepted)),
            (None, 1),
            "{named} under `{excepted}`"
        );
        // An exception is not a clearance: the rule lets it go, and the label still has
        // to be cleared.
        assert_eq!(
            run_held(text, call, &[], Some(&excepted)),
            (Some("W8001"), 0),
            "{named} under `{excepted}`, nothing cleared"
        );
        let elsewhere = "policy P { deny flow {s} except \
                         [\"fs:elsewhere\", \"net:other.example\", \"model:anthropic/other\"] }";
        assert_eq!(
            run_held(text, call, &CLEARS, Some(elsewhere)),
            (Some("W7006"), 0),
            "{named} under `{elsewhere}`"
        );
    }
}

#[test]
fn a_supervisor_never_retries_what_a_flow_rule_or_a_clearance_refused() {
    // An actor does this with the labeled text it is sent, under a supervisor that
    // restarts it five times.
    let actor = |behavior: &str| {
        format!(
            "let writer = Actor.spawn(\"writer\", fn(n, text) {{\n        {behavior}\n        \
             n + 1\n    }}, 0, Supervisor.restart(5))\n    \
             Actor.send(writer, secret.text)\n    Actor.run()"
        )
    };
    let write = actor("fs.write(\"out/a.txt\", text).unwrap()");
    // Cleared, and held to no rule, it writes.
    assert_eq!(run_held("words", &write, &CLEARS, None), (None, 1));
    // What a flow rule denies ends the run there: it is no failure of the behavior's
    // own, and a restart would only be refused again.
    let rule = "policy P { deny flow {s} to fs }";
    assert_eq!(
        run_held("words", &write, &CLEARS, Some(rule)),
        (Some("W7006"), 0)
    );
    // So does a refusal for want of a clearance.
    assert_eq!(run_held("words", &write, &[], None), (Some("W8001"), 0));
    // A failure of the behavior's own is its supervisor's to answer: the actor is
    // restarted, and the run goes on.
    let fails = actor("100 / n");
    assert_eq!(run_held("words", &fails, &CLEARS, Some(rule)), (None, 0));
}

#[test]
fn every_operation_that_takes_data_is_tried_and_the_list_names_only_real_ones() {
    // A new operation of a prelude capability has to be given a line here, which is
    // where it is decided whether it sends data out.
    for capability in prelude::CAPABILITIES {
        for operation in capability.operations {
            let tried = CALLS
                .iter()
                .any(|(of, name, _, _)| *of == capability.name && *name == operation.name);
            // `declassify` takes a label off; it sends nothing anywhere.
            assert!(
                tried || capability.name == "Declassify",
                "`{}.{}` is not tried",
                capability.name,
                operation.name
            );
        }
    }
    for (capability, operation) in prelude::SINKS {
        let known = prelude::capability(capability)
            .is_some_and(|known| known.operations.iter().any(|op| op.name == *operation));
        assert!(known, "`{capability}.{operation}` is no operation");
    }
    let sinks = CALLS
        .iter()
        .filter(|(capability, operation, _, _)| prelude::is_sink(capability, operation))
        .count();
    assert_eq!(sinks, prelude::SINKS.len());
}

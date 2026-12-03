//! Declassification (§11.3, M32, ADR-0041), as the interpreter and the broker decide
//! it: what is taken off a value and what it is given, which capability covers that,
//! what the host is told, and what is refused before anything is told at all.

use std::path::{Path, PathBuf};

use wyrd_eval::labels::{within, Labels};
use wyrd_eval::{
    run_in_world, Declassification, EvalError, Grants, Host, HttpRequest, HttpResponse,
    ModelAnswer, ModelCall, Provenance, Run, RunConfig, RuntimeError,
};
use wyrd_store::Principal;
use wyrd_syntax::parse;

/// A host that keeps what it is told: each declassification, the operation it was told
/// of just before, and each file written.
#[derive(Default)]
struct Desk {
    acts: Vec<(Provenance, Declassification)>,
    told: Provenance,
    written: Vec<(String, String)>,
}

impl Host for Desk {
    fn fs_locate(&mut self, path: &str) -> PathBuf {
        wyrd_eval::host::locate(Path::new("/work"), path)
    }

    fn fs_resolve(&mut self, path: &str) -> Result<PathBuf, String> {
        Ok(self.fs_locate(path))
    }

    fn fs_read(&mut self, _real: &Path) -> Result<String, String> {
        Ok("text".to_string())
    }

    fn fs_write(&mut self, real: &Path, text: &str) -> Result<(), String> {
        self.written
            .push((real.to_string_lossy().replace('\\', "/"), text.to_string()));
        Ok(())
    }

    fn fs_list(&mut self, _real: &Path) -> Result<Vec<String>, String> {
        Ok(Vec::new())
    }

    fn fs_exists(&mut self, _real: &Path) -> bool {
        true
    }

    fn http(&mut self, _request: &HttpRequest) -> Result<HttpResponse, String> {
        Err("no network here".to_string())
    }

    fn model(&mut self, _call: &ModelCall) -> Result<ModelAnswer, String> {
        Err("no model here".to_string())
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

    fn declassify(&mut self, act: &Declassification) {
        self.acts.push((self.told.clone(), act.clone()));
    }

    fn provenance(&mut self, provenance: &Provenance) {
        self.told = provenance.clone();
    }
}

const HEAD: &str = "module m

use std.labels.{declassify}

struct Person { id: Str, email: Str @ {pii}, team: Str @ {internal} }

fn person() -> Person {
    Person { id: \"a1\", email: \"ada@example.com\", team: \"compilers\" }
}
";

/// Run `body` after the declarations every test shares, checked first, with the entry
/// point's row as the run's bound.
fn run_with(
    body: &str,
    grants: &[&str],
    tweak: impl FnOnce(&mut RunConfig),
) -> (Result<Run, RuntimeError>, Desk) {
    let source = format!("{HEAD}\n{body}\n");
    let parsed = parse(&source);
    assert!(!parsed.has_errors(), "{source}\n{:#?}", parsed.diagnostics);
    let checked = wyrd_check::check_module(&parsed.module);
    assert!(
        checked.diagnostics.is_empty(),
        "{source}\n{:#?}",
        checked.diagnostics
    );
    let mut config = RunConfig {
        grants: Grants::parse(grants).expect("well-formed grants"),
        effect_bound: checked
            .effects_of("main")
            .map(|row| row.to_vec().into_iter().collect()),
        ..RunConfig::default()
    };
    tweak(&mut config);
    let mut desk = Desk::default();
    let outcome = run_in_world(&parsed.module, "main", config, &mut desk);
    (outcome, desk)
}

fn run(body: &str, grants: &[&str]) -> (Result<Run, RuntimeError>, Desk) {
    run_with(body, grants, |_| {})
}

fn finished(body: &str, grants: &[&str]) -> (Run, Desk) {
    let (outcome, desk) = run(body, grants);
    (
        outcome.unwrap_or_else(|e| panic!("the run should finish: {e}\n{body}")),
        desk,
    )
}

/// The denial a run ended in: what it says, and the flag that would have allowed it.
fn denied(body: &str, grants: &[&str]) -> (String, Option<String>, Desk) {
    let (outcome, desk) = run(body, grants);
    match outcome.expect_err("the broker should refuse").error {
        EvalError::Denied { message, grant, .. } => (message, grant, desk),
        other => panic!("expected a denial, got {other:?}"),
    }
}

/// Why a run would not make a declassification, whatever its capability covers.
fn refused(body: &str, grants: &[&str]) -> (String, Desk) {
    let (outcome, desk) = run(body, grants);
    let failure = outcome.expect_err("the declassification should be refused");
    assert_eq!(failure.error.code(), "W8003", "{failure:?}");
    match failure.error {
        EvalError::DeclassifyRefused(why) => (why, desk),
        other => panic!("expected a refused declassification, got {other:?}"),
    }
}

#[test]
fn it_takes_off_what_the_capability_covers_and_the_host_is_told() {
    let (run, desk) = finished(
        "fn main(d: Declassify) -> Str uses { declassify } {
    declassify(person().email, to: {}, using: d, reason: \"the address is published\")
}",
        &["declassify=pii"],
    );
    assert!(within(&run.value).is_empty(), "{}", run.value.shown());
    assert_eq!(run.value.to_string(), "ada@example.com");
    assert_eq!(
        run.performances, 1,
        "a declassification is performed, and counted"
    );

    let [(told, act)] = desk.acts.as_slice() else {
        panic!("one declassification: {:?}", desk.acts);
    };
    assert_eq!(act.removed, ["pii"]);
    assert!(act.to.is_empty());
    assert_eq!(act.reason, "the address is published");
    // What was declassified, with the label it carried beside it.
    let value: serde_json::Value = serde_json::from_str(&act.value).unwrap();
    assert_eq!(value["value"], "ada@example.com");
    assert_eq!(value["labels"], serde_json::json!(["pii"]));
    // By what authority, and as whom.
    assert_eq!(told.operation, "Declassify.declassify");
    assert_eq!(told.authority, ["#0 `Declassify` granted for pii"]);
    assert_eq!(told.principal, "human:operator");
    assert_eq!(told.calls, ["main"]);
}

#[test]
fn the_result_carries_exactly_the_labels_it_is_told_to_keep() {
    // A label the value did not carry is put on: `to` says what the result is.
    let (run, desk) = finished(
        "fn main(d: Declassify) -> Str uses { declassify } {
    declassify(person().email, to: {internal}, using: d, reason: \"aggregate, k>=50\")
}",
        &["declassify=pii"],
    );
    assert_eq!(within(&run.value), Labels::of(["internal"]));
    assert!(
        run.value.shown().ends_with("@ {internal}"),
        "{}",
        run.value.shown()
    );
    assert_eq!(desk.acts[0].1.removed, ["pii"]);
    assert_eq!(desk.acts[0].1.to, ["internal"]);

    // A label it carried and keeps is not taken off, so no capability has to cover it.
    let (run, desk) = finished(
        "fn main(d: Declassify) -> Str uses { declassify } {
    let p = person()
    declassify(p.email ++ \" of \" ++ p.team, to: {internal}, using: d, reason: \"a contact line\")
}",
        &["declassify=pii"],
    );
    assert_eq!(within(&run.value), Labels::of(["internal"]));
    assert_eq!(desk.acts[0].1.removed, ["pii"]);

    // Every label inside a value is taken off, wherever it is, and the labels kept are
    // on the whole of it: what is taken out of it carries them.
    let (run, desk) = finished(
        "fn main(d: Declassify) -> Person uses { declassify } {
    declassify(person(), to: {}, using: d, reason: \"a test fixture, not a person\")
}",
        &["declassify=pii", "declassify=internal"],
    );
    assert!(within(&run.value).is_empty(), "{}", run.value.shown());
    assert_eq!(desk.acts[0].1.removed, ["internal", "pii"]);
    let (run, _) = finished(
        "fn main(d: Declassify) -> Str uses { declassify } {
    let p = declassify(person(), to: {internal}, using: d, reason: \"a directory entry\")
    p.id
}",
        &["declassify=pii"],
    );
    assert_eq!(within(&run.value), Labels::of(["internal"]));

    // Nothing to take off is still a declassification, made and told.
    let (run, desk) = finished(
        "fn main(d: Declassify) -> Str uses { declassify } {
    declassify(\"plain\", to: {}, using: d, reason: \"nothing was held\")
}",
        &["declassify=pii"],
    );
    assert!(within(&run.value).is_empty());
    assert!(desk.acts[0].1.removed.is_empty());
}

#[test]
fn the_operation_it_stands_for_takes_labels_worked_out_as_the_program_runs() {
    let (run, desk) = finished(
        "fn main(d: Declassify) -> Str uses { declassify } {
    let keep = \"internal,reviewed\".split(\",\")
    d.declassify(person().email, keep, \"a reviewed line\")
}",
        &["declassify=pii"],
    );
    assert_eq!(within(&run.value), Labels::of(["internal", "reviewed"]));
    assert_eq!(desk.acts[0].1.to, ["internal", "reviewed"]);
}

#[test]
fn a_label_the_capability_does_not_cover_is_refused_and_nothing_is_told() {
    let body = "fn main(d: Declassify) -> Str uses { declassify } {
    let p = person()
    declassify(p.email ++ p.team, to: {}, using: d, reason: \"both\")
}";
    let (message, grant, desk) = denied(body, &["declassify=internal"]);
    assert_eq!(
        message,
        "this run's grant of `Declassify` does not authorize taking `pii` off a value \
         (granted: internal)"
    );
    assert_eq!(grant.as_deref(), Some("--grant declassify=pii"));
    assert!(desk.acts.is_empty());
    // Given the flag the refusal names, it is made.
    let (run, desk) = finished(body, &["declassify=internal", "declassify=pii"]);
    assert!(within(&run.value).is_empty());
    assert_eq!(desk.acts[0].1.removed, ["internal", "pii"]);
}

#[test]
fn it_is_narrowed_metered_and_revoked_like_any_capability() {
    // A narrowing only ever shrinks, and a refusal by it names no flag: it is the
    // program's own.
    let (message, grant, desk) = denied(
        "fn main(d: Declassify) -> Str uses { declassify } {
    let only = d.narrow(labels: [\"internal\"])
    declassify(person().email, to: {}, using: only, reason: \"r\")
}",
        &["declassify=pii", "declassify=internal"],
    );
    assert_eq!(
        message,
        "capability `Declassify` does not authorize taking `pii` off a value (allowed: internal)"
    );
    assert_eq!(grant, None);
    assert!(desk.acts.is_empty());
    // What it keeps, it still covers, and the record says how it came to be.
    let (_, desk) = finished(
        "fn main(d: Declassify) -> Str uses { declassify } {
    let only = d.narrow(labels: [\"internal\"])
    declassify(person().team, to: {}, using: only, reason: \"a team's name\")
}",
        &["declassify=pii", "declassify=internal"],
    );
    assert_eq!(
        desk.acts[0].0.authority,
        [
            "#0 `Declassify` granted for internal, pii",
            "#1 narrowed to internal"
        ]
    );
    // Naming a label the grant does not have gains nothing.
    let (message, _, _) = denied(
        "fn main(d: Declassify) -> Str uses { declassify } {
    declassify(person().email, to: {}, using: d.narrow(labels: [\"pii\", \"internal\"]), reason: \"r\")
}",
        &["declassify=internal"],
    );
    assert!(
        message.contains("this run's grant of `Declassify`"),
        "{message}"
    );

    // A budget of uses: the second is refused.
    let (message, _, desk) = denied(
        "fn main(d: Declassify) -> Str uses { declassify } {
    let once = d.metered(times: 1)
    let first = declassify(person().email, to: {}, using: once, reason: \"one\")
    declassify(person().email, to: {}, using: once, reason: \"two\")
}",
        &["declassify=pii"],
    );
    assert_eq!(message, "capability `Declassify` has exhausted its budget");
    assert_eq!(desk.acts.len(), 1);

    // Revoked, it covers nothing.
    let (message, _, desk) = denied(
        "fn main(d: Declassify) -> Str uses { declassify } {
    let child = d.narrow(labels: [\"pii\"])
    d.revoke()
    declassify(person().email, to: {}, using: child, reason: \"r\")
}",
        &["declassify=pii"],
    );
    assert_eq!(message, "capability `Declassify` has been revoked");
    assert!(desk.acts.is_empty());
}

#[test]
fn nothing_is_granted_by_default() {
    // An entry point that asks for one no grant supplies does not start.
    let (outcome, _) = run(
        "fn main(d: Declassify) -> Str uses { declassify } {
    declassify(person().email, to: {}, using: d, reason: \"r\")
}",
        &[],
    );
    match outcome.expect_err("it should not start").error {
        EvalError::Ungranted {
            capability, grant, ..
        } => assert_eq!(
            (capability.as_str(), grant.as_str()),
            ("Declassify", "declassify")
        ),
        other => panic!("expected an ungranted capability, got {other:?}"),
    }
    // The one in `RootCaps` covers nothing, and says so even with nothing to take off.
    let (message, grant, desk) = denied(
        "fn main(root: RootCaps) -> Str uses { declassify } {
    declassify(\"plain\", to: {}, using: root.declassify, reason: \"r\")
}",
        &[],
    );
    assert_eq!(message, "this run was not granted `Declassify`");
    assert_eq!(grant.as_deref(), Some("--grant declassify=<label>"));
    assert!(desk.acts.is_empty());
    // Granted, the same field declassifies.
    let (run, desk) = finished(
        "fn main(root: RootCaps) -> Str uses { declassify } {
    declassify(person().email, to: {}, using: root.declassify, reason: \"r\")
}",
        &["declassify=pii"],
    );
    assert!(within(&run.value).is_empty());
    assert_eq!(desk.acts.len(), 1);
}

#[test]
fn the_reason_is_text_that_says_something_and_carries_no_label() {
    let grants = ["declassify=pii"];
    let (why, desk) = refused(
        "fn main(d: Declassify) -> Str uses { declassify } {
    declassify(person().email, to: {}, using: d, reason: \"  \")
}",
        &grants,
    );
    assert_eq!(
        why,
        "a declassification states its reason, and this one is empty"
    );
    assert!(desk.acts.is_empty());

    // A reason made from the data would put the data in the record, in the clear.
    let (why, desk) = refused(
        "fn main(d: Declassify) -> Str uses { declassify } {
    let p = person()
    declassify(p.email, to: {}, using: d, reason: \"sending \" ++ p.email)
}",
        &grants,
    );
    assert!(why.starts_with("the reason carries {pii}"), "{why}");
    assert!(desk.acts.is_empty());

    // The labels to keep are names.
    let (why, _) = refused(
        "fn main(d: Declassify) -> Str uses { declassify } {
    d.declassify(person().email, [\"not a label\"], \"r\")
}",
        &grants,
    );
    assert!(why.starts_with("`not a label` is not a label"), "{why}");
}

#[test]
fn the_entry_points_row_bounds_it_and_the_acting_principal_is_who_made_it() {
    // Held to the row an auditor reads, as every operation is.
    let (outcome, desk) = run_with(
        "fn main(d: Declassify) -> Str uses { declassify } {
    declassify(person().email, to: {}, using: d, reason: \"r\")
}",
        &["declassify=pii"],
        |config| config.effect_bound = Some(std::collections::BTreeSet::new()),
    );
    assert!(
        matches!(
            outcome.expect_err("outside the row").error,
            EvalError::EffectOutsideRow { ref effect, .. } if effect == "declassify"
        ),
        "the row bounds it"
    );
    assert!(desk.acts.is_empty());

    // Inside `as`, it is the derived principal's act.
    let (_, desk) = run_with(
        "fn main(d: Declassify, me: Principal) -> Str uses { declassify } {
    as me.derive(\"agent:release\") {
        declassify(person().email, to: {}, using: d, reason: \"r\")
    }
}",
        &["declassify=pii"],
        |config| config.principal = Principal::parse("human:satchel").unwrap(),
    );
    assert_eq!(desk.acts[0].0.principal, "human:satchel/agent:release");
}

#[test]
fn a_handler_may_answer_in_its_place_and_takes_no_label_off() {
    // What a handler gives back carries what it was computed from: answering the
    // operation is not declassifying, and nothing is told.
    let (run, desk) = finished(
        "fn main(d: Declassify) -> Str uses { declassify } {
    handle declassify(person().email, to: {}, using: d, reason: \"r\") {
        Declassify.declassify(value, to, reason) -> resume(value)
    }
}",
        &["declassify=pii"],
    );
    assert_eq!(within(&run.value), Labels::of(["pii"]));
    assert!(desk.acts.is_empty());
    // The capability is asked first, handler or no handler.
    let (message, _, _) = denied(
        "fn main(d: Declassify) -> Str uses { declassify } {
    handle declassify(person().email, to: {}, using: d, reason: \"r\") {
        Declassify.declassify(value, to, reason) -> resume(value)
    }
}",
        &["declassify=internal"],
    );
    assert!(
        message.contains("does not authorize taking `pii` off"),
        "{message}"
    );
}

#[test]
fn the_grant_alone_turns_labels_on_and_what_was_declassified_can_leave() {
    // No field declares a label and no source is labeled: the result still carries the
    // label it was told to keep, through what is computed from it.
    let (outcome, desk) = run(
        "fn main(d: Declassify, fs: Fs) -> Str uses { declassify, io.fs.write } {
    let kept = declassify(\"draft\", to: {internal}, using: d, reason: \"mark it\")
    let line = kept ++ \"!\"
    fs.write(\"out/line.txt\", line).unwrap()
    line
}",
        &["declassify=pii", "fs.write=out"],
    );
    let failure = outcome.expect_err("nothing clears `internal` for the file");
    assert_eq!(failure.error.code(), "W8001", "{failure:?}");
    assert!(desk.written.is_empty());

    // Declassified to nothing, a labeled value goes where nothing was cleared for it.
    let (run, desk) = finished(
        "fn main(d: Declassify, fs: Fs) -> Str uses { declassify, io.fs.write } {
    let line = declassify(person().email, to: {}, using: d, reason: \"published\")
    fs.write(\"out/line.txt\", line).unwrap()
    line
}",
        &["declassify=pii", "fs.write=out"],
    );
    assert!(within(&run.value).is_empty());
    assert_eq!(desk.written.len(), 1);
    assert_eq!(desk.written[0].1, "ada@example.com");
    assert_eq!(desk.acts.len(), 1);
}

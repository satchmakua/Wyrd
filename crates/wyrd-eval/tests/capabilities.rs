//! Integration tests for capabilities a module declares (§9.4).
//!
//! A declared capability is an interface: the broker governs it — narrowing, metering,
//! revocation — and a handler says what its operations do, since nothing outside the
//! program implements it. The broker's own unit tests cover its rules in isolation;
//! these check them *through the language*. The prelude's `Fs` and `Net`, which reach
//! the world, are tested in `world.rs`.

use wyrd_eval::{run_module, EvalError, RunConfig, Value};
use wyrd_syntax::parse;

const CAP: &str = "capability Net { fn get(self, url: Url) -> Response uses { io.net } }";

fn run(src: &str) -> Result<wyrd_eval::Run, wyrd_eval::RuntimeError> {
    let parsed = parse(src);
    assert!(
        !parsed.has_errors(),
        "source should parse cleanly: {:#?}",
        parsed.diagnostics
    );
    run_module(&parsed.module, "main", RunConfig::default())
}

/// A program whose `go(root)` has the given body, run with every `Net.get` answered
/// by a handler in `main`.
fn program(body: &str) -> String {
    format!(
        "module m\n{CAP}\n\
         fn go(root: Net) uses {{ io.net, io.print }} {{\n{body}\n}}\n\
         fn main(root: Net) uses {{ io.net, io.print }} {{\n\
             handle go(root) {{ Net.get(url) -> resume(\"answered \" ++ url) }}\n\
         }}"
    )
}

fn denial(src: &str) -> String {
    match run(src).expect_err("the broker should refuse").error {
        EvalError::Denied { message, .. } => message,
        other => panic!("expected a capability denial, got {other:?}"),
    }
}

#[test]
fn a_declared_capability_needs_no_grant_and_is_answered_by_a_handler() {
    // It reaches the world only through its handler, which would need real
    // capabilities of its own, so the runtime mints it without a grant.
    let out = run(&program("root.get(\"https://a.example/x\")")).expect("the handler answers");
    assert_eq!(out.value, Value::str("answered https://a.example/x"));
    assert_eq!(out.performances, 1, "one operation, counted once");
}

#[test]
fn a_declared_operation_with_no_handler_has_no_meaning() {
    let src =
        format!("module m\n{CAP}\nfn main(root: Net) {{ root.get(\"https://a.example/x\") }}");
    let err = run(&src).expect_err("nothing implements a declared capability");
    assert_eq!(
        err.error,
        EvalError::Unimplemented {
            capability: "Net".into(),
            operation: "get".into()
        }
    );
}

#[test]
fn a_narrowed_capability_reaches_only_its_allowlist() {
    let allowed = program(
        "let api = root.narrow(hosts: [\"api.weather.gov\"])\n\
         api.get(\"https://api.weather.gov/obs\")",
    );
    assert!(
        run(&allowed).is_ok(),
        "the permitted host must be reachable"
    );

    let denied = program(
        "let api = root.narrow(hosts: [\"api.weather.gov\"])\n\
         api.get(\"https://evil.example/exfiltrate\")",
    );
    let message = denial(&denied);
    assert!(message.contains("evil.example"), "got: {message}");
    assert!(message.contains("api.weather.gov"), "names the allowlist");
}

#[test]
fn the_broker_refuses_before_any_handler_is_asked() {
    // Authority and meaning are separate concerns: the broker decides *whether* the
    // operation may proceed, a handler decides *what it does* (§9.3). A handler
    // cannot grant what the capability does not have.
    let denied = program(
        "let api = root.narrow(hosts: [\"a.example\"])\n\
         api.get(\"https://b.example/x\")",
    );
    let err = run(&denied).expect_err("denied before the handler");
    assert!(matches!(err.error, EvalError::Denied { .. }), "{err:?}");
}

#[test]
fn attenuation_is_strictly_weakening() {
    // Re-narrowing with a broader list must not widen authority — otherwise
    // "attenuation" would be a suggestion rather than a guarantee.
    let src = program(
        "let api = root.narrow(hosts: [\"api.weather.gov\"])\n\
         let wider = api.narrow(hosts: [\"evil.example\"])\n\
         wider.get(\"https://evil.example/x\")",
    );
    assert!(
        run(&src).is_err(),
        "a derived capability may never exceed its parent"
    );
}

#[test]
fn metering_is_consumed_and_then_denies() {
    let src = program(
        "let api = root.metered(requests: 1)\n\
         api.get(\"https://a.example/one\")\n\
         api.get(\"https://a.example/two\")",
    );
    let message = denial(&src);
    assert!(message.contains("budget"), "got: {message}");
}

#[test]
fn revocation_kills_the_capability_immediately() {
    let src = program(
        "let api = root.narrow(hosts: [\"a.example\"])\n\
         api.revoke()\n\
         api.get(\"https://a.example/x\")",
    );
    let message = denial(&src);
    assert!(message.contains("revoked"), "got: {message}");
}

#[test]
fn an_undeclared_operation_is_refused() {
    // Holding `Net` does not confer operations `Net` never declared.
    let message = denial(&program("root.raw_socket(\"x\")"));
    assert!(message.contains("raw_socket"), "got: {message}");
}

#[test]
fn a_denied_run_still_reports_what_it_printed() {
    let src = program(
        "io.print(\"before\")\n\
         let api = root.narrow(hosts: [\"a.example\"])\n\
         api.get(\"https://b.example/x\")",
    );
    let err = run(&src).expect_err("denied");
    assert_eq!(
        err.output,
        vec!["before".to_string()],
        "output produced before the failure must not be discarded"
    );
}

//! Integration tests for capabilities and the broker (§9.4) — the wedge.
//!
//! The broker's own unit tests cover attenuation, metering, and revocation in
//! isolation. These check the same properties *through the language*: that a program
//! can only reach what the capability it was handed authorizes.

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

#[test]
fn the_entry_point_receives_a_root_grant() {
    // §9.4: the entry point receives root grants; nothing else can mint authority.
    let src =
        format!("module m\n{CAP}\nfn main(root: Net) {{ root.get(\"https://a.example/x\") }}");
    let out = run(&src).expect("a root grant is unrestricted");
    assert_eq!(
        out.value,
        Value::Str {
            value: "<Net.get ok>".to_string()
        }
    );
    assert_eq!(out.performances, 1, "the operation went through the broker");
}

#[test]
fn a_narrowed_capability_reaches_only_its_allowlist() {
    let allowed = format!(
        "module m\n{CAP}\n\
         fn main(root: Net) {{\n\
             let api = root.narrow(hosts: [\"api.weather.gov\"])\n\
             api.get(\"https://api.weather.gov/obs\")\n\
         }}"
    );
    assert!(
        run(&allowed).is_ok(),
        "the permitted host must be reachable"
    );

    let denied = format!(
        "module m\n{CAP}\n\
         fn main(root: Net) {{\n\
             let api = root.narrow(hosts: [\"api.weather.gov\"])\n\
             api.get(\"https://evil.example/exfiltrate\")\n\
         }}"
    );
    let err = run(&denied).expect_err("a narrowed capability must not reach further");
    match err.error {
        EvalError::Denied(message) => {
            assert!(message.contains("evil.example"), "got: {message}");
            assert!(message.contains("api.weather.gov"), "names the allowlist");
        }
        other => panic!("expected a capability denial, got {other:?}"),
    }
}

#[test]
fn attenuation_is_strictly_weakening() {
    // Re-narrowing with a broader list must not widen authority — otherwise
    // "attenuation" would be a suggestion rather than a guarantee.
    let src = format!(
        "module m\n{CAP}\n\
         fn main(root: Net) {{\n\
             let api = root.narrow(hosts: [\"api.weather.gov\"])\n\
             let wider = api.narrow(hosts: [\"evil.example\"])\n\
             wider.get(\"https://evil.example/x\")\n\
         }}"
    );
    assert!(
        run(&src).is_err(),
        "a derived capability may never exceed its parent"
    );
}

#[test]
fn metering_is_consumed_and_then_denies() {
    let src = format!(
        "module m\n{CAP}\n\
         fn main(root: Net) {{\n\
             let api = root.metered(requests: 1)\n\
             api.get(\"https://a.example/one\")\n\
             api.get(\"https://a.example/two\")\n\
         }}"
    );
    let err = run(&src).expect_err("the second call exceeds the budget");
    assert!(
        matches!(err.error, EvalError::Denied(ref m) if m.contains("budget")),
        "got: {:?}",
        err.error
    );
}

#[test]
fn revocation_kills_the_capability_immediately() {
    let src = format!(
        "module m\n{CAP}\n\
         fn main(root: Net) {{\n\
             let api = root.narrow(hosts: [\"a.example\"])\n\
             api.revoke()\n\
             api.get(\"https://a.example/x\")\n\
         }}"
    );
    let err = run(&src).expect_err("a revoked capability authorizes nothing");
    assert!(
        matches!(err.error, EvalError::Denied(ref m) if m.contains("revoked")),
        "got: {:?}",
        err.error
    );
}

#[test]
fn an_undeclared_operation_is_refused() {
    // Holding `Net` does not confer operations `Net` never declared.
    let src = format!("module m\n{CAP}\nfn main(root: Net) {{ root.raw_socket(\"x\") }}");
    let err = run(&src).expect_err("only declared operations are authorized");
    assert!(
        matches!(err.error, EvalError::Denied(ref m) if m.contains("raw_socket")),
        "got: {:?}",
        err.error
    );
}

#[test]
fn a_handler_can_answer_a_brokered_operation() {
    // Authority and meaning are separate concerns: the broker decides *whether* the
    // operation may proceed, a handler decides *what it does* (§9.3) — which is how
    // mocking and recording work without touching the code under test.
    let src = format!(
        "module m\n{CAP}\n\
         fn fetch(api: Net) -> Response uses {{ io.net }} {{ api.get(\"https://a.example/x\") }}\n\
         fn main(root: Net) {{ handle fetch(root) {{ Net.get(u) -> resume(\"mocked\") }} }}"
    );
    let out = run(&src).expect("the handler answers");
    assert_eq!(
        out.value,
        Value::Str {
            value: "mocked".to_string()
        }
    );
}

#[test]
fn a_denied_run_still_reports_what_it_printed() {
    let src = format!(
        "module m\n{CAP}\n\
         fn main(root: Net) uses {{ io.print }} {{\n\
             io.print(\"before\")\n\
             let api = root.narrow(hosts: [\"a.example\"])\n\
             api.get(\"https://b.example/x\")\n\
         }}"
    );
    let err = run(&src).expect_err("denied");
    assert_eq!(
        err.output,
        vec!["before".to_string()],
        "output produced before the failure must not be discarded"
    );
}

//! Integration tests for the interpreter and its one-shot effect handlers (§9.3).

use wyrd_eval::{run_module, EvalError, Run, RunConfig, Value};
use wyrd_syntax::parse;

/// Run `src`'s `main`, asserting it parses cleanly.
fn run(src: &str) -> Run {
    run_seeded(src, 0)
}

fn run_seeded(src: &str, seed: u64) -> Run {
    let parsed = parse(src);
    assert!(
        !parsed.has_errors(),
        "source should parse cleanly: {:#?}",
        parsed.diagnostics
    );
    let config = RunConfig {
        seed,
        ..RunConfig::default()
    };
    run_module(&parsed.module, "main", config).expect("run should succeed")
}

#[test]
fn evaluates_arithmetic_and_returns_a_value() {
    let out = run("module m\nfn main() { 2 + 3 * 4 }");
    assert_eq!(out.value, Value::Int { value: 14 });
}

#[test]
fn a_program_prints() {
    let out = run("module m\nfn main() uses { io.print } { io.print(\"hello\") }");
    assert_eq!(out.output, vec!["hello".to_string()]);
}

#[test]
fn calls_and_locals_work() {
    let out = run("module m\n\
         fn double(n: Int) -> Int { n * 2 }\n\
         fn main() { let x = double(21)  x }");
    assert_eq!(out.value, Value::Int { value: 42 });
}

#[test]
fn concat_renders_both_sides() {
    let out = run("module m\nfn main() { \"n = \" ++ 7 }");
    assert_eq!(
        out.value,
        Value::Str {
            value: "n = 7".to_string()
        }
    );
}

#[test]
fn ambient_effects_reach_the_default_handler() {
    // No handler installed: Weft's role answers `clock` (§9.3), and it is virtual, so
    // the value is reproducible rather than wall-clock (§13.8).
    let out = run("module m\nfn main() uses { clock } { clock.now() }");
    assert_eq!(out.value, Value::Int { value: 0 });
    assert_eq!(out.performances, 1);
}

#[test]
fn an_installed_handler_overrides_the_ambient_one() {
    // The whole point of handlers: same body, different meaning (§9.3).
    let out = run("module m\n\
         fn now() -> Int uses { clock } { clock.now() }\n\
         fn main() { handle now() { clock.now() -> resume(1234) } }");
    assert_eq!(out.value, Value::Int { value: 1234 });
}

#[test]
fn a_handler_arm_binds_the_operations_arguments() {
    let out = run("module m\n\
         fn pick() -> Int uses { random } { random.next_int(10) }\n\
         fn main() { handle pick() { random.next_int(bound) -> resume(bound) } }");
    assert_eq!(
        out.value,
        Value::Int { value: 10 },
        "the arm should see the argument the operation was performed with"
    );
}

#[test]
fn the_same_seed_reproduces_the_same_run() {
    let src = "module m\n\
               fn main() uses { random } { [random.next_int(1000), random.next_int(1000)] }";
    let a = run_seeded(src, 42);
    let b = run_seeded(src, 42);
    assert_eq!(a.value, b.value, "same seed must give the same draws");

    let c = run_seeded(src, 43);
    assert_ne!(
        a.value, c.value,
        "a different seed must give different draws"
    );
}

#[test]
fn handlers_nest_innermost_first() {
    let out = run("module m\n\
         fn now() -> Int uses { clock } { clock.now() }\n\
         fn outer() -> Int { handle now() { clock.now() -> resume(1) } }\n\
         fn main() { handle outer() { clock.now() -> resume(2) } }");
    assert_eq!(
        out.value,
        Value::Int { value: 1 },
        "the innermost handler answers"
    );
}

#[test]
fn a_function_can_be_passed_as_a_value() {
    // The shape §9.3's `with_seed(seed, body)` needs.
    let out = run("module m\n\
         fn pick() -> Int uses { random } { random.next_int(6) }\n\
         fn under(body: Fn) -> Int { handle body() { random.next_int(b) -> resume(3) } }\n\
         fn main() { under(pick) }");
    assert_eq!(out.value, Value::Int { value: 3 });
}

#[test]
fn an_unhandled_unknown_effect_is_a_runtime_error() {
    let parsed = parse("module m\nfn main() { mystery.op() }");
    assert!(!parsed.has_errors());
    let err = run_module(&parsed.module, "main", RunConfig::default())
        .expect_err("an unknown operation is not callable");
    // `mystery.op` is not in the vocabulary and `mystery` names nothing, so the run
    // must fail — and it should say *which* name is missing rather than something
    // vaguer.
    assert!(
        matches!(err.error, EvalError::Unbound(ref name) if name == "mystery"),
        "expected `mystery` to be reported unbound, got {:?}",
        err.error
    );
}

#[test]
fn runaway_recursion_is_bounded_not_hung() {
    let parsed =
        parse("module m\nfn loop_forever() { loop_forever() }\nfn main() { loop_forever() }");
    assert!(!parsed.has_errors());
    let err = run_module(&parsed.module, "main", RunConfig::default())
        .expect_err("infinite recursion must be reported, not hang");
    assert!(
        matches!(
            err.error,
            EvalError::StackOverflow(_) | EvalError::StepLimit(_)
        ),
        "expected a bound to trip, got {:?}",
        err.error
    );
}

#[test]
fn a_missing_entry_point_is_an_error() {
    let parsed = parse("module m\nfn other() { 1 }");
    let err = run_module(&parsed.module, "main", RunConfig::default()).expect_err("no main");
    assert!(matches!(err.error, EvalError::Unbound(_)));
}

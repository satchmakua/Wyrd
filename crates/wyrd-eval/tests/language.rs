//! Integration tests for the language a real program needs: control flow, mutable
//! state, records, enums, `Result` / `Option` with `?`, aborting handlers, checked
//! arithmetic, and deep recursion.
//!
//! Every program here is also run through the checker first, as `wyrd run` does, so a
//! test cannot pass on code the toolchain would refuse to run.

use wyrd_eval::{run_module, EvalError, Run, RunConfig, RuntimeError, Value};
use wyrd_syntax::parse;

fn try_run_with(src: &str, config: RunConfig) -> Result<Run, RuntimeError> {
    let parsed = parse(src);
    assert!(
        !parsed.has_errors(),
        "source should parse cleanly: {:#?}",
        parsed.diagnostics
    );
    let checked = wyrd_check::check_module(&parsed.module);
    assert!(
        checked.diagnostics.is_empty(),
        "source should check cleanly: {:#?}",
        checked.diagnostics
    );
    run_module(&parsed.module, "main", config)
}

fn try_run(src: &str) -> Result<Run, RuntimeError> {
    try_run_with(src, RunConfig::default())
}

fn run(src: &str) -> Run {
    try_run(src).unwrap_or_else(|e| panic!("run should succeed, got: {e}"))
}

fn value(src: &str) -> Value {
    run(src).value
}

#[test]
fn if_is_an_expression_with_else_if_chains() {
    let src = "module m
fn sign(n: Int) -> Int { if n > 0 { 1 } else if n < 0 { -1 } else { 0 } }
fn main() { [sign(5), sign(-3), sign(0)] }";
    assert_eq!(
        value(src),
        Value::list(vec![Value::int(1), Value::int(-1), Value::int(0)])
    );
}

#[test]
fn while_loops_honour_break_and_continue() {
    let src = "module m
fn main() {
    var i = 0
    var odd_sum = 0
    while true {
        i += 1
        if i > 9 { break }
        if i % 2 == 0 { continue }
        odd_sum += i
    }
    odd_sum
}";
    assert_eq!(value(src), Value::int(25));
}

#[test]
fn for_walks_lists_and_strings() {
    let src = r#"module m
fn main() {
    var total = 0
    for x in [1, 2, 3, 4] { total += x }
    var letters = ""
    for c in "abc" { letters = c ++ letters }
    [total, letters]
}"#;
    assert_eq!(
        value(src),
        Value::list(vec![Value::int(10), Value::str("cba")])
    );
}

#[test]
fn return_leaves_the_function_from_inside_a_loop() {
    let src = "module m
fn first_over(xs: List, limit: Int) -> Int {
    for x in xs {
        if x > limit { return x }
    }
    -1
}
fn main() { [first_over([1, 5, 9], 4), first_over([1, 2], 4)] }";
    assert_eq!(value(src), Value::list(vec![Value::int(5), Value::int(-1)]));
}

#[test]
fn and_or_short_circuit() {
    // `boom` would fail the run if it were ever called.
    let src = "module m
fn boom() -> Bool { 1 / 0 == 0 }
fn main() { [false && boom(), true || boom(), true && false] }";
    assert_eq!(
        value(src),
        Value::list(vec![
            Value::bool(false),
            Value::bool(true),
            Value::bool(false)
        ])
    );
}

#[test]
fn records_are_values_with_field_update() {
    let src = "module m
struct Point { x: Int, y: Int }
struct Segment { from: Point, to: Point }
fn main() {
    let origin = Point { x: 0, y: 0 }
    var p = origin
    p.x = 3
    var s = Segment { to: p, from: origin }
    s.to.y += 4
    [origin.x, p.x, s.to.y, s.from == origin]
}";
    // Writing through `p` and `s` never touches `origin` (value semantics), and field
    // order in a literal does not matter.
    assert_eq!(
        value(src),
        Value::list(vec![
            Value::int(0),
            Value::int(3),
            Value::int(4),
            Value::bool(true),
        ])
    );
}

#[test]
fn a_record_literal_must_match_its_struct() {
    let missing = try_run("module m\nstruct P { x: Int, y: Int }\nfn main() { P { x: 1 } }")
        .expect_err("a missing field is an error");
    assert!(
        missing.to_string().contains("missing field `y`"),
        "{missing}"
    );

    let unknown = try_run("module m\nstruct P { x: Int }\nfn main() { P { x: 1, z: 2 } }")
        .expect_err("an unknown field is an error");
    assert!(unknown.to_string().contains("no field `z`"), "{unknown}");
}

#[test]
fn lists_have_value_semantics_too() {
    let src = "module m
fn main() {
    let a = [1, 2]
    var b = a
    b += [3]
    [a, b]
}";
    assert_eq!(
        value(src),
        Value::list(vec![
            Value::list(vec![Value::int(1), Value::int(2)]),
            Value::list(vec![Value::int(1), Value::int(2), Value::int(3)]),
        ])
    );
}

#[test]
fn enums_construct_and_match_with_payloads() {
    let src = "module m
enum Shape { Circle(Int), Rect(Int, Int), Empty }
fn area(s: Shape) -> Int {
    match s {
        Shape.Circle(r) -> 3 * r * r,
        Rect(w, h) -> w * h,
        Empty -> 0,
    }
}
fn main() { [area(Shape.Circle(2)), area(Shape.Rect(3, 4)), area(Shape.Empty)] }";
    assert_eq!(
        value(src),
        Value::list(vec![Value::int(12), Value::int(12), Value::int(0)])
    );
}

#[test]
fn a_qualified_pattern_checks_the_enum_too() {
    let src = "module m
enum A { X }
enum B { X }
fn which(v: A) -> Int { match v { B.X -> 2, A.X -> 1 } }
fn main() { which(A.X) }";
    assert_eq!(value(src), Value::int(1));
}

#[test]
fn question_mark_on_err_returns_early_from_the_enclosing_function() {
    // The roadmap's M7 test: `?` on `Err` leaves the function, so nothing after it runs.
    let src = r#"module m
fn parse_digit(s: Str) -> Result {
    if s == "1" { Ok(1) } else { Err("not a digit: " ++ s) }
}
fn sum(a: Str, b: Str) -> Result uses { io.print } {
    let x = parse_digit(a)?
    io.print("after the first")
    let y = parse_digit(b)?
    io.print("after the second")
    Ok(x + y)
}
fn main() uses { io.print } { [sum("1", "1"), sum("1", "x"), sum("y", "1")] }"#;
    let out = run(src);
    assert_eq!(
        out.value,
        Value::list(vec![
            Value::ok(Value::int(2)),
            Value::err(Value::str("not a digit: x")),
            Value::err(Value::str("not a digit: y")),
        ])
    );
    assert_eq!(
        out.output,
        ["after the first", "after the second", "after the first"],
        "each `?` on an Err must stop its function right there"
    );
}

#[test]
fn question_mark_works_on_options() {
    let src = "module m
fn head(xs: List) -> Option { for x in xs { return Some(x) } None }
fn first_plus_one(xs: List) -> Option { let x = head(xs)? Some(x + 1) }
fn main() { [first_plus_one([4, 5]), first_plus_one([])] }";
    assert_eq!(
        value(src),
        Value::list(vec![Value::some(Value::int(5)), Value::none()])
    );
}

#[test]
fn an_arm_that_does_not_resume_aborts_the_handled_computation() {
    // The roadmap's M7 test: the `handle` evaluates to the arm's value, and the rest of
    // the handled computation never runs.
    let src = r#"module m
fn work() -> Int uses { clock, io.print } {
    let t = clock.now()
    io.print("never printed")
    t
}
fn main() {
    handle work() { clock.now() -> -1 }
}"#;
    let out = run(src);
    assert_eq!(out.value, Value::int(-1));
    assert!(out.output.is_empty(), "{:?}", out.output);
}

#[test]
fn an_arm_may_choose_between_resuming_and_aborting() {
    let src = "module m
fn pick() -> Int uses { random } { random.next_int(10) + 100 }
fn guarded(cap: Int) -> Int {
    handle pick() {
        random.next_int(bound) -> if bound > cap { 0 } else { resume(bound) },
    }
}
fn main() { [guarded(5), guarded(50)] }";
    // Bound 10 exceeds a cap of 5: abort with 0. Under a cap of 50 it resumes with 10,
    // and `pick` finishes normally.
    assert_eq!(
        value(src),
        Value::list(vec![Value::int(0), Value::int(110)])
    );
}

#[test]
fn an_abort_unwinds_only_to_its_own_handle() {
    let src = "module m
fn inner() -> Int uses { clock } { clock.now() + 1 }
fn middle() -> Int uses { clock } { handle inner() { random.next_u64() -> 7 } + 1000 }
fn main() { handle middle() { clock.now() -> 5 } }";
    // `clock.now` is answered by the outer handler, which aborts: the outer `handle`
    // evaluates to 5, skipping `+ 1` and `+ 1000` alike.
    assert_eq!(value(src), Value::int(5));
}

#[test]
fn integer_overflow_is_a_runtime_error_not_a_wrap() {
    let err = try_run("module m\nfn main() { 9223372036854775807 + 1 }")
        .expect_err("overflow must not wrap");
    assert_eq!(err.error, EvalError::Overflow("+"));

    let err = try_run("module m\nfn main() { 7 % 0 }").expect_err("division by zero");
    assert_eq!(err.error, EvalError::DivisionByZero);
}

#[test]
fn unit_and_bool_patterns_match() {
    let src = "module m
fn f(r: Result) -> Int { match r { Ok(()) -> 1, Err(_) -> 2 } }
fn g(b: Bool) -> Int { match b { true -> 10, false -> 20 } }
fn main() { [f(Ok(())), f(Err(0)), g(true), g(false)] }";
    assert_eq!(
        value(src),
        Value::list(vec![
            Value::int(1),
            Value::int(2),
            Value::int(10),
            Value::int(20),
        ])
    );
}

#[test]
fn a_ten_thousand_deep_recursion_completes() {
    // The roadmap's M7 test. A tree-walker recurses natively; the interpreter runs on
    // its own thread with a stack sized for the depth limit.
    let src = "module m
fn depth(n: Int) -> Int { if n == 0 { 0 } else { depth(n - 1) + 1 } }
fn main() { depth(10000) }";
    assert_eq!(value(src), Value::int(10_000));
}

#[test]
fn exhausting_the_native_stack_is_a_diagnostic_not_a_crash() {
    // A small stack and a huge depth limit: the guard must stop evaluation before the
    // process overflows its stack.
    let config = RunConfig {
        depth_limit: 10_000_000,
        stack_bytes: Some(8 * 1024 * 1024),
        ..RunConfig::default()
    };
    let src = "module m
fn depth(n: Int) -> Int { if n == 0 { 0 } else { depth(n - 1) + 1 } }
fn main() { depth(1000000) }";
    let err = try_run_with(src, config).expect_err("the stack guard must trip");
    assert!(
        matches!(err.error, EvalError::StackExhausted(_)),
        "{:?}",
        err.error
    );
}

#[test]
fn an_infinite_loop_hits_the_step_limit() {
    let config = RunConfig {
        step_limit: 10_000,
        ..RunConfig::default()
    };
    let err = try_run_with("module m\nfn main() { while true {} }", config)
        .expect_err("an infinite loop must be reported, not hang");
    assert_eq!(err.error, EvalError::StepLimit(10_000));
}

#[test]
fn values_render_unambiguously() {
    let src = r#"module m
struct P { name: Str, at: Float }
enum Risk { Low, High(Int) }
fn main() uses { io.print } {
    io.print([1, "1", 2.0])
    io.print(P { name: "pdx", at: 1.5 })
    io.print([Risk.Low, Risk.High(3), Some(Ok(())), None])
}"#;
    assert_eq!(
        run(src).output,
        [
            r#"[1, "1", 2.0]"#,
            r#"P { name: "pdx", at: 1.5 }"#,
            "[Risk.Low, Risk.High(3), Some(Ok(())), None]",
        ]
    );
}

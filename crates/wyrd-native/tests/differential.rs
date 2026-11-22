//! Compiled code holds to the interpreter, which is the language's reference semantics:
//! every program here runs both ways, and gives the same value, or stops with the same
//! diagnostic at the same place. A run's step budget is the one place the two count
//! differently (a compiled step is a call or a turn of a loop), so there only the code
//! is held to.

use wyrd_eval::{run_module, EvalError, RunConfig, RuntimeError};
use wyrd_native::{compile, Limits};
use wyrd_syntax::parse;

/// What a run came to: the value as text, or the failure's code, message, and place.
#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    Value(String),
    Failed {
        code: &'static str,
        message: String,
        at: (u32, u32),
    },
}

fn failed(error: &RuntimeError) -> Outcome {
    Outcome::Failed {
        code: error.error.code(),
        message: error.error.to_string(),
        at: (error.span.start, error.span.end),
    }
}

fn interpreted(src: &str, steps: u64) -> Outcome {
    let parsed = parse(src);
    assert!(!parsed.has_errors(), "{:#?}", parsed.diagnostics);
    let config = RunConfig {
        step_limit: steps,
        ..RunConfig::default()
    };
    match run_module(&parsed.module, "main", config) {
        Ok(run) => Outcome::Value(run.value.to_string()),
        Err(error) => failed(&error),
    }
}

fn compiled(src: &str, steps: u64) -> Outcome {
    let parsed = parse(src);
    let native = compile(&parsed.module).expect("the machine can be targeted");
    assert_eq!(native.why_not("main"), None, "{:#?}", native.report());
    let limits = Limits {
        steps,
        ..Limits::default()
    };
    match native.run("main", limits) {
        Ok(run) => Outcome::Value(run.value.to_string()),
        Err(error) => failed(&error),
    }
}

const PROGRAMS: &[(&str, &str)] = &[
    (
        "recursion",
        "module m
fn fib(n: Int) -> Int { if n < 2 { n } else { fib(n - 1) + fib(n - 2) } }
fn main() -> Int { fib(20) }",
    ),
    (
        "a loop over a var",
        "module m
fn main() -> Int {
    var total = 0
    var i = 1
    while i <= 100 {
        total += i
        i += 1
    }
    total
}",
    ),
    (
        "break and continue",
        "module m
fn main() -> Int {
    var total = 0
    var i = 0
    while true {
        i += 1
        if i > 50 { break }
        if i % 2 == 0 { continue }
        if i % 7 == 0 { continue }
        total += i
    }
    total
}",
    ),
    (
        "a Bool result",
        "module m
fn prime(n: Int) -> Bool {
    if n < 2 { return false }
    var d = 2
    while d * d <= n {
        if n % d == 0 { return false }
        d += 1
    }
    true
}
fn main() -> Bool { prime(97) && !prime(91) }",
    ),
    (
        "short circuits skip what would fail",
        "module m
fn boom() -> Bool { 9223372036854775807 + 1 > 0 }
fn main() -> Bool { (false && boom()) || (true || boom()) }",
    ),
    (
        "remainders",
        "module m
fn gcd(a: Int, b: Int) -> Int { if b == 0 { a } else { gcd(b, a % b) } }
fn main() -> Int { gcd(1071, 462) * 1000 + (0 - 7) / 2 * 10 + (0 - 7) % 2 }",
    ),
    (
        "collatz",
        "module m
fn steps(start: Int) -> Int {
    var n = start
    var count = 0
    while n != 1 {
        n = if n % 2 == 0 { n / 2 } else { 3 * n + 1 }
        count += 1
    }
    count
}
fn main() -> Int { steps(27) }",
    ),
    (
        "shadowing in a block",
        "module m
fn main() -> Int {
    let x = 1
    let y = {
        let x = 2
        x * 10
    }
    x + y
}",
    ),
    (
        "a var parameter",
        "module m
fn count(var n: Int) -> Int {
    var c = 0
    while n > 0 {
        n -= 1
        c += 1
    }
    c
}
fn main() -> Int { count(12) }",
    ),
    (
        "a return from inside a loop",
        "module m
fn first_square_over(limit: Int) -> Int {
    var i = 0
    while true {
        if i * i > limit { return i }
        i += 1
    }
    0 - 1
}
fn main() -> Int { first_square_over(1000) }",
    ),
    (
        "mutual recursion",
        "module m
fn even(n: Int) -> Bool { if n == 0 { true } else { odd(n - 1) } }
fn odd(n: Int) -> Bool { if n == 0 { false } else { even(n - 1) } }
fn main() -> Bool { even(1000) == true }",
    ),
    (
        "an overflowing sum",
        "module m
fn main() -> Int {
    let big = 9223372036854775807
    big + 1
}",
    ),
    (
        "an overflowing product in a loop",
        "module m
fn main() -> Int {
    var x = 1
    var i = 0
    while i < 100 {
        x = x * 3
        i += 1
    }
    x
}",
    ),
    (
        "a compound assignment that overflows",
        "module m
fn main() -> Int {
    var x = 0 - 9223372036854775807
    x -= 2
    x
}",
    ),
    (
        "division by zero",
        "module m
fn ratio(a: Int, b: Int) -> Int { a / b }
fn main() -> Int { ratio(10, 5) + ratio(1, 0) }",
    ),
    (
        "a remainder by zero",
        "module m
fn main() -> Int { 7 % (3 - 3) }",
    ),
    (
        "the least Int divided by -1",
        "module m
fn main() -> Int {
    let least = 0 - 9223372036854775807 - 1
    least / (0 - 1)
}",
    ),
    (
        "the least Int negated",
        "module m
fn main() -> Int {
    let least = 0 - 9223372036854775807 - 1
    let negated = -least
    negated
}",
    ),
    (
        "recursion past the depth limit",
        "module m
fn down(n: Int) -> Int { if n == 0 { 0 } else { down(n - 1) + 1 } }
fn main() -> Int { down(100000) }",
    ),
];

#[test]
fn compiled_code_gives_what_the_interpreter_gives() {
    for (name, src) in PROGRAMS {
        let want = interpreted(src, 10_000_000);
        let got = compiled(src, 10_000_000);
        assert_eq!(got, want, "`{name}`");
    }
}

#[test]
fn a_loop_that_never_ends_stops_with_the_run_limit_both_ways() {
    let src = "module m
fn main() -> Int {
    var i = 0
    while true { i += 1 }
    i
}";
    let Outcome::Failed { code: want, .. } = interpreted(src, 100_000) else {
        panic!("the interpreter stops it");
    };
    let Outcome::Failed { code, message, .. } = compiled(src, 100_000) else {
        panic!("compiled code stops it");
    };
    assert_eq!(code, want);
    assert_eq!(
        message,
        EvalError::NativeStepLimit(100_000).to_string(),
        "and says what a compiled step is"
    );
}

#[test]
fn what_compiles_and_why_the_rest_does_not() {
    // Text, lists, and calls among them compile in the general mode (M20.5); so do
    // effects and function literals, which compiled code asks the run for (M20.6). A
    // handler, an expression to ask for that would leave itself, and a hole do not, each
    // with its reason.
    let src = "module m
fn greet(name: Str) -> Str { \"hi \" ++ name }
fn shout() -> Int uses { io.print } { io.print(\"!\")
    1 }
fn count(xs: List) -> Int { xs.len() }
fn helper(n: Int) -> Int { count([n]) }
fn doubled(xs: List) -> List { xs.map(fn(x) { x * 2 }) }
fn uses_doubled(xs: List) -> Int { doubled(xs).len() }
fn half(n: Int) -> Result { if n % 2 == 0 { Ok(n / 2) } else { Err(\"odd\") } }
fn noisy(n: Int) -> Result uses { io.print } {
    io.print(half(n)?)
    Ok(n)
}
fn guarded() -> Int uses { io.print } {
    handle shout() { io.print(line) -> resume(()) }
}
fn pending(n: Int) -> Int = ???
fn twice(n: Int) -> Int { n * 2 }
fn main() -> Int { twice(21) }";
    let parsed = parse(src);
    assert!(!parsed.has_errors(), "{:#?}", parsed.diagnostics);
    let native = compile(&parsed.module).expect("the machine can be targeted");
    let report: Vec<(&str, bool, usize, Option<&str>)> = native
        .report()
        .iter()
        .map(|f| (f.name.as_str(), f.native, f.asks, f.why_not.as_deref()))
        .collect();
    assert_eq!(
        report,
        [
            ("greet", true, 0, None),
            ("shout", true, 1, None),
            ("count", true, 0, None),
            ("helper", true, 0, None),
            ("doubled", true, 1, None),
            ("uses_doubled", true, 0, None),
            ("half", true, 0, None),
            (
                "noisy",
                false,
                0,
                Some(
                    "it has `?` in an expression it would ask the run for, which compiled \
                     code does not do yet"
                )
            ),
            (
                "guarded",
                false,
                0,
                Some("it uses a handler, which is not compiled yet")
            ),
            ("pending", false, 0, Some("it has no body yet")),
            ("twice", true, 0, None),
            ("main", true, 0, None),
        ]
    );
    assert!(native.holds_values("greet") && !native.holds_values("twice"));
    assert_eq!(
        native
            .run("main", Limits::default())
            .map(|run| run.value.to_string()),
        Ok("42".to_string())
    );
    // Compiled code alone has no run to ask: a function that asks, or calls one that
    // does, runs as compiled code only inside a run.
    assert!(native
        .why_not("shout")
        .is_some_and(|why| why.contains("--compiled")));
    assert!(native.why_not("uses_doubled").is_some());
    assert_eq!(native.why_not("main"), None);
}

#[test]
fn every_example_compiles_or_says_why() {
    // The examples and WyrdBench's programs: nothing in them makes compiling fail or
    // panic, and every function is either compiled or has a reason.
    let examples = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let mut seen = 0;
    for entry in std::fs::read_dir(examples).expect("the examples") {
        let path = entry.expect("an entry").path();
        if path.extension().and_then(|e| e.to_str()) != Some("wy") {
            continue;
        }
        let src = std::fs::read_to_string(&path).expect("readable");
        let parsed = parse(&src);
        let native = compile(&parsed.module).expect("compiles or reports");
        for function in native.report() {
            assert!(
                function.native || function.why_not.is_some(),
                "{}: {function:?}",
                path.display()
            );
        }
        seen += 1;
    }
    assert!(seen >= 10, "the examples were found");
}

/// The same program, run by the interpreter with its core compiled (M20): the run is
/// the interpreter's, and the functions in the core run as native code when it calls
/// them.
fn tiered(src: &str, steps: u64) -> Outcome {
    let parsed = parse(src);
    let config = RunConfig {
        step_limit: steps,
        compile: Some(wyrd_native::tiered),
        ..RunConfig::default()
    };
    match run_module(&parsed.module, "main", config) {
        Ok(run) => Outcome::Value(run.value.to_string()),
        Err(error) => failed(&error),
    }
}

#[test]
fn a_run_with_its_core_compiled_gives_what_the_interpreter_gives() {
    for (name, src) in PROGRAMS {
        assert_eq!(
            tiered(src, 10_000_000),
            interpreted(src, 10_000_000),
            "`{name}`"
        );
    }
}

#[test]
fn an_argument_that_is_not_what_a_compiled_function_declares_is_interpreted() {
    // Types are gradual: an untyped helper can hand `bump` text for its `Int`. Compiled
    // code is called only with what it declares; given anything else, the interpreter
    // runs the function and meets what it would have met, at the same place.
    let src = "module m
fn same(x) { x }
fn bump(n: Int) -> Int { n + 1 }
fn main() -> Int { bump(4) + bump(same(\"7\")) }";
    let want = interpreted(src, 10_000_000);
    assert!(
        matches!(&want, Outcome::Failed { code: "W3005", .. }),
        "{want:?}"
    );
    assert_eq!(tiered(src, 10_000_000), want);
}

//! Compiled code that asks the run for what it does not do itself (M20.6): effects,
//! handlers that resume and arms that abort, function literals and function values,
//! calls of functions that did not compile, and failures after any of these. Each program
//! runs on the interpreter and with its functions compiled, and gives the same value or
//! the same failure — code, message, place, and repair — prints the same lines, and
//! performs the same effects, each once.

use wyrd_eval::{run_module, RunConfig, RuntimeError};
use wyrd_native::compile;
use wyrd_syntax::parse;

/// What a run came to: its value or its failure, what it printed, and how many effect
/// performances reached a handler.
#[derive(Debug, PartialEq, Eq)]
struct Outcome {
    ended: Ended,
    output: Vec<String>,
    performances: Option<u64>,
}

#[derive(Debug, PartialEq, Eq)]
enum Ended {
    Value(String),
    Failed {
        code: &'static str,
        message: String,
        at: (u32, u32),
        repair: Option<(String, String)>,
    },
}

fn failed(error: &RuntimeError) -> Ended {
    Ended::Failed {
        code: error.error.code(),
        message: error.error.to_string(),
        at: (error.span.start, error.span.end),
        repair: error
            .repair
            .as_deref()
            .map(|r| (r.description.clone(), r.replacement.clone())),
    }
}

/// Run `src` one way, and how its compiled code went: native calls, calls back, and
/// calls handed back.
fn run(src: &str, compiled: bool, depth: usize) -> (Outcome, wyrd_eval::NativeStats) {
    let parsed = parse(src);
    assert!(!parsed.has_errors(), "{:#?}", parsed.diagnostics);
    let config = RunConfig {
        compile: compiled.then_some(wyrd_native::tiered as wyrd_eval::Compile),
        depth_limit: depth,
        ..RunConfig::default()
    };
    match run_module(&parsed.module, "main", config) {
        Ok(run) => (
            Outcome {
                ended: Ended::Value(run.value.to_string()),
                output: run.output,
                performances: Some(run.performances),
            },
            run.native,
        ),
        Err(error) => (
            Outcome {
                ended: failed(&error),
                output: error.output.clone(),
                performances: None,
            },
            wyrd_eval::NativeStats::default(),
        ),
    }
}

/// Every function of `src` compiles, but those named in `left`.
fn compiles_but(src: &str, left: &[&str]) {
    let parsed = parse(src);
    let native = compile(&parsed.module).expect("the machine can be targeted");
    let interpreted: Vec<&str> = native
        .report()
        .iter()
        .filter(|f| !f.native)
        .map(|f| f.name.as_str())
        .collect();
    assert_eq!(interpreted, left, "{:#?}", native.report());
}

/// `src` the same both ways; how its compiled code went.
fn same(name: &str, src: &str, depth: usize) -> (Outcome, wyrd_eval::NativeStats) {
    let (want, _) = run(src, false, depth);
    let (got, stats) = run(src, true, depth);
    assert_eq!(got, want, "`{name}`, with its functions compiled");
    (got, stats)
}

const DEPTH: usize = 10_000;

#[test]
fn effects_are_the_runs_and_happen_as_interpreted() {
    let src = r#"module m
fn tell(n: Int) -> Int uses { io.print } {
    io.print("n is " ++ n)
    n * 2
}
fn main() -> Int uses { io.print, random, clock } {
    var total = 0
    for i in range(0, 5) {
        total += tell(i)
    }
    let roll = random.next_int(6)
    clock.sleep(100)
    io.print("rolled " ++ roll ++ " at " ++ clock.now())
    total
}"#;
    compiles_but(src, &[]);
    let (outcome, stats) = same("effects", src, DEPTH);
    assert_eq!(outcome.output.len(), 6, "{outcome:?}");
    assert_eq!(
        stats.calls, 1,
        "`main` is one call of compiled code: {stats:?}"
    );
    assert!(stats.called_back >= 8, "{stats:?}");
    assert_eq!(stats.handed_back, 0, "{stats:?}");
}

#[test]
fn a_handler_outside_compiled_code_answers_what_it_performs() {
    // `fixed` installs a handler, so it is interpreted; `roll` is compiled, and its
    // performances reach that handler, which resumes them.
    let src = r"module m
fn roll() -> Int uses { random } { random.next_int(6) + random.next_int(6) }
fn fixed() -> Int uses { random } {
    handle roll() { random.next_int(n) -> resume(n - 1) }
}
fn main() -> Int uses { random } { fixed() * 100 + roll() }";
    compiles_but(src, &["fixed"]);
    let (outcome, stats) = same("a handler that resumes", src, DEPTH);
    assert!(
        matches!(&outcome.ended, Ended::Value(v) if v.starts_with("10")),
        "{outcome:?}"
    );
    assert!(stats.called_back > 0, "{stats:?}");
}

#[test]
fn an_arm_that_does_not_resume_unwinds_through_compiled_code() {
    // The performance is six calls deep in compiled code; the arm finishes without
    // resuming, so the `handle` is what it gave, and the compiled calls never return.
    let src = r#"module m
fn deep(n: Int) -> Int uses { io.print } {
    if n == 0 {
        io.print("bottom")
        0
    } else {
        deep(n - 1) + 1
    }
}
fn guarded() -> Int uses { io.print } {
    handle deep(5) { io.print(line) -> 99 }
}
fn main() -> Int uses { io.print } {
    io.print("starting")
    guarded() + 1
}"#;
    compiles_but(src, &["guarded"]);
    let (outcome, stats) = same("an arm that aborts", src, DEPTH);
    assert_eq!(outcome.ended, Ended::Value("100".to_string()));
    assert_eq!(outcome.output, ["starting"]);
    // `main`, and `deep` from the interpreted `guarded`: neither handed back.
    assert_eq!((stats.calls, stats.handed_back), (2, 0), "{stats:?}");
}

#[test]
fn function_literals_and_function_values_are_the_interpreters() {
    let src = r"module m
fn squares(xs: List) -> List { xs.map(fn(x) { x * x }) }
fn evens(xs: List) -> List { xs.filter(fn(x) { x % 2 == 0 }) }
fn scaled(xs: List, k: Int) -> List { xs.map(fn(x) { x * k }) }
fn twice(n: Int) -> Int { n * 2 }
fn main() -> List {
    let xs = range(0, 6)
    let f = fn(x) { x + 100 }
    [squares(xs), evens(xs), scaled(xs, 3), xs.map(twice), f(1), xs.sorted_by(fn(x) { 0 - x }), f]
}";
    compiles_but(src, &[]);
    let (outcome, stats) = same("function literals", src, DEPTH);
    // The closure value itself — which literal, and what it closed over — is the same.
    assert!(
        matches!(&outcome.ended, Ended::Value(v) if v.contains("fn")),
        "{outcome:?}"
    );
    assert!(stats.called_back >= 6, "{stats:?}");
}

#[test]
fn recursion_through_interpreted_code_keeps_the_depth_limit() {
    // `down` is compiled and `up` is not (it installs a handler): each call of one goes
    // through the other, and the run stops at the same call for the same limit.
    let src = r#"module m
fn up(n: Int) -> Int uses { io.print } {
    handle down(n) { io.print(line) -> resume(()) }
}
fn down(n: Int) -> Int uses { io.print } {
    if n == 0 {
        io.print("0")
        0
    } else {
        up(n - 1) + 1
    }
}
fn main() -> Int uses { io.print } { down(10) }"#;
    compiles_but(src, &["up"]);
    let (outcome, _) = same("recursion within the limit", src, DEPTH);
    assert_eq!(outcome.ended, Ended::Value("10".to_string()));
    let deep = src.replace("down(10)", "down(1000)");
    let (outcome, _) = same("recursion past the limit", &deep, 60);
    assert!(
        matches!(&outcome.ended, Ended::Failed { code: "W3009", .. }),
        "{outcome:?}"
    );
}

#[test]
fn a_failure_after_an_effect_is_reported_once_with_its_repair() {
    // The print is asked of the run; then compiled code meets an `Option` used as what is
    // inside it, and hands the call back. The interpreter runs it again, answering the
    // print from the record — so it is not printed again — and reports the failure in
    // full, with its repair, which only the interpreter makes.
    let src = r#"module m
fn main() -> Int uses { io.print } {
    io.print("before")
    let m = Map.from([["a", 1]])
    m.get("a") + 1
}"#;
    compiles_but(src, &[]);
    let (outcome, _) = same("a failure after a print", src, DEPTH);
    assert_eq!(outcome.output, ["before"]);
    let Ended::Failed { code, repair, .. } = &outcome.ended else {
        panic!("the `Option` stops the run: {outcome:?}");
    };
    assert_eq!(*code, "W3003");
    assert!(
        repair
            .as_ref()
            .is_some_and(|(_, replacement)| replacement == ".unwrap()"),
        "{outcome:?}"
    );
}

#[test]
fn a_failure_deep_in_a_loop_of_effects_is_reported_once() {
    let src = r#"module m
fn parse_all(texts: List) -> List uses { io.print } {
    var out = []
    for t in texts {
        io.print("parsing " ++ t)
        out.push(t.to_int().unwrap())
    }
    out
}
fn main() -> List uses { io.print } {
    io.print("start")
    parse_all(["1", "two", "3"])
}"#;
    compiles_but(src, &[]);
    // Two calls deep, after three prints: each line once.
    let (outcome, _) = same("a failure in a loop", src, DEPTH);
    assert_eq!(outcome.output, ["start", "parsing 1", "parsing two"]);
}

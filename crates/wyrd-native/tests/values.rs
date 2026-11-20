//! Values beyond numbers in compiled code (M20.5): text, floats, lists, maps, records,
//! enums, `Option` and `Result`, `match`, `for`, and `?`. Every program here runs three
//! ways — on the interpreter; on the interpreter with its core compiled; and as compiled
//! code alone — and gives the same value, or the same failure: its code, message, place,
//! and repair. Compiled code in the general mode leaves a failure to the interpreter,
//! which reports it in full, so the repair is the interpreter's own.

use wyrd_eval::{run_module, RunConfig, RuntimeError};
use wyrd_native::{compile, Limits, INTERPRETED};
use wyrd_syntax::parse;

/// What a run came to: its value as text, or its failure in full.
#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    Value(String),
    Failed {
        code: &'static str,
        message: String,
        at: (u32, u32),
        repair: Option<(String, String)>,
    },
}

fn failed(error: &RuntimeError) -> Outcome {
    Outcome::Failed {
        code: error.error.code(),
        message: error.error.to_string(),
        at: (error.span.start, error.span.end),
        repair: error
            .repair
            .as_deref()
            .map(|r| (r.description.clone(), r.replacement.clone())),
    }
}

fn interpreted(src: &str) -> Outcome {
    let parsed = parse(src);
    assert!(!parsed.has_errors(), "{:#?}", parsed.diagnostics);
    match run_module(&parsed.module, "main", RunConfig::default()) {
        Ok(run) => Outcome::Value(run.value.to_string()),
        Err(error) => failed(&error),
    }
}

fn tiered(src: &str) -> Outcome {
    let parsed = parse(src);
    let config = RunConfig {
        compile: Some(wyrd_native::tiered),
        ..RunConfig::default()
    };
    match run_module(&parsed.module, "main", config) {
        Ok(run) => Outcome::Value(run.value.to_string()),
        Err(error) => failed(&error),
    }
}

/// Compiled code alone: its value, or — where it leaves a failure to the interpreter —
/// what the interpreter reports, as `wyrd run --native` does.
fn native(src: &str) -> Outcome {
    let parsed = parse(src);
    let compiled = compile(&parsed.module).expect("the machine can be targeted");
    assert_eq!(compiled.why_not("main"), None, "{:#?}", compiled.report());
    match compiled.run("main", Limits::default()) {
        Ok(run) => Outcome::Value(run.value.to_string()),
        Err(error) if error.error.to_string() == INTERPRETED => tiered(src),
        Err(error) => failed(&error),
    }
}

/// Every function of `src` compiles.
fn all_compile(src: &str) {
    let parsed = parse(src);
    let compiled = compile(&parsed.module).expect("the machine can be targeted");
    let left: Vec<_> = compiled.report().iter().filter(|f| !f.native).collect();
    assert!(left.is_empty(), "{left:#?}");
}

const PROGRAMS: &[(&str, &str)] = &[
    (
        "text",
        r#"module m
fn shout(name: Str) -> Str { name.trim().upper() ++ "!" }
fn main() -> List {
    let words = "  the cat sat  ".trim().split(" ")
    [shout(" hi "), words.join("-"), words.len().to_str(), "abc".contains("b").to_str()]
}"#,
    ),
    (
        "floats",
        r"module m
fn area(r: Float) -> Float { 3.14159 * r * r }
fn main() -> List { [area(2.0), area(0.5) < 1.0, 7.5 / 2.5 - 1.0] }",
    ),
    (
        "a list built in a loop",
        r"module m
fn squares(n: Int) -> List {
    var out = []
    var i = 0
    while i < n {
        out.push(i * i)
        i += 1
    }
    out
}
fn main() -> List { let xs = squares(6)
    [xs, xs.sum(), xs.sorted().reversed(), xs.get(2).unwrap(), xs.contains(16)] }",
    ),
    (
        "a map counted over a for loop",
        r#"module m
fn counts(text: Str) -> Map {
    var seen = Map.new()
    for word in text.words() {
        seen.set(word, seen.get_or(word, 0) + 1)
    }
    seen
}
fn main() -> List {
    let c = counts("a b a c b a")
    var keys = ""
    for k in c {
        keys = keys ++ k
    }
    [c, keys, c.len(), c.get_or("z", 0)]
}"#,
    ),
    (
        "records",
        r"module m
struct Point { x: Int, y: Int }
fn moved(p: Point, dx: Int) -> Point { Point { y: p.y, x: p.x + dx } }
fn main() -> List {
    var p = Point { x: 1, y: 2 }
    p.x = 10
    p.y += 5
    let q = moved(p, 3)
    [p, q, q.x + q.y, p == Point { x: 10, y: 7 }]
}",
    ),
    (
        "enums matched with their payloads",
        r#"module m
enum Shape { Circle(Int), Square(Int), Dot }
fn area(s: Shape) -> Int {
    match s {
        Shape.Circle(r) -> 3 * r * r,
        Shape.Square(side) -> side * side,
        Shape.Dot -> 0,
    }
}
fn name(s: Shape) -> Str {
    match s {
        Shape.Circle(_) -> "circle",
        Dot -> "dot",
        _ -> "square",
    }
}
fn main() -> List {
    let shapes = [Shape.Circle(2), Shape.Square(3), Shape.Dot]
    var total = 0
    var names = []
    for s in shapes {
        total += area(s)
        names.push(name(s))
    }
    [total, names]
}"#,
    ),
    (
        "Option and Result, with ?",
        r#"module m
fn half(n: Int) -> Result { if n % 2 == 0 { Ok(n / 2) } else { Err("odd: " ++ n) } }
fn quarter(n: Int) -> Result { Ok(half(half(n)?)?) }
fn first_even(xs: List) -> Option {
    for x in xs {
        if x % 2 == 0 { return Some(x) }
    }
    None
}
fn main() -> List {
    [quarter(12), quarter(6), first_even([3, 5, 8, 9]), first_even([1]),
     first_even([1]).unwrap_or(-1), first_even([4]).is_some()]
}"#,
    ),
    (
        "json and range",
        r#"module m
fn total(text: Str) -> Int {
    var sum = 0
    for n in json.parse(text).unwrap() { sum += n }
    sum
}
fn main() -> List {
    var evens = []
    for i in range(0, 10) { if i % 2 == 0 { evens.push(i) } }
    [total("[1, 2, 3, 4]"), json.stringify(evens), range(3)]
}"#,
    ),
    (
        "the integer core, called with values",
        r"module m
fn fib(n: Int) -> Int { if n < 2 { n } else { fib(n - 1) + fib(n - 2) } }
fn even(n: Int) -> Bool { n % 2 == 0 }
fn report(ns: List) -> List {
    var out = []
    for n in ns { out.push([n, fib(n), even(fib(n))]) }
    out
}
fn main() -> List { report([5, 10, 15]) }",
    ),
    (
        "values are copied, not shared",
        r"module m
fn main() -> List {
    var xs = [1]
    let ys = xs
    xs.push(2)
    var zs = xs
    zs.push(3)
    [xs, ys, zs]
}",
    ),
    (
        "temporaries in a long loop",
        r#"module m
fn main() -> Int {
    var longest = 0
    var i = 0
    while i < 100000 {
        let line = "item " ++ i ++ ": " ++ (i * 7 % 13)
        if line.len() > longest { longest = line.len() }
        i += 1
    }
    longest
}"#,
    ),
    // Failures: each the interpreter's, at the same place, with its repair.
    (
        "a method the value does not have",
        r#"module m
fn main() -> Map {
    var stock = Map.new()
    stock.insert("figs", 7)
    stock
}"#,
    ),
    (
        "an Option used as its contents",
        r#"module m
fn main() -> Int {
    let m = Map.from([["a", 1]])
    m.get("a") + 1
}"#,
    ),
    (
        "a field a record does not have",
        r"module m
struct Point { x: Int, y: Int }
fn main() -> Int { let p = Point { x: 1, y: 2 }
    p.z }",
    ),
    (
        "no arm that matches",
        r"module m
enum Shape { Circle(Int), Square(Int) }
fn main() -> Int {
    match Shape.Square(2) {
        Shape.Circle(r) -> r,
    }
}",
    ),
    (
        "a failure deep inside a call",
        r#"module m
fn parse_all(texts: List) -> List {
    var out = []
    for t in texts { out.push(t.to_int().unwrap()) }
    out
}
fn main() -> List { parse_all(["1", "two", "3"]) }"#,
    ),
    (
        // Any value has `to_str`, so the operation would answer; the interpreter holds a
        // call to the method's arity first, and so does compiled code.
        "a method given more than it takes",
        r"module m
fn label(n: Int) -> Str { n.to_str(2) }
fn main() -> Str { label(5) }",
    ),
];

#[test]
fn every_value_program_gives_the_same_three_ways() {
    for (name, src) in PROGRAMS {
        all_compile(src);
        let want = interpreted(src);
        assert_eq!(tiered(src), want, "`{name}`, with its core compiled");
        assert_eq!(native(src), want, "`{name}`, as compiled code");
    }
}

#[test]
fn the_failures_are_the_interpreters_with_their_repairs() {
    // The corpus's failures are real ones: each stops, and the ones that name a repair
    // still do when the code that met them was compiled.
    let failures = PROGRAMS
        .iter()
        .filter(|(_, src)| matches!(interpreted(src), Outcome::Failed { .. }))
        .count();
    assert_eq!(failures, 6);
    let Outcome::Failed { code, repair, .. } = tiered(PROGRAMS[11].1) else {
        panic!("`insert` on a map stops the run");
    };
    assert_eq!(code, "W3001");
    assert!(repair.is_some_and(|(_, replacement)| replacement == "set"));
}

#[test]
fn a_principal_in_compiled_code_is_a_value_and_its_operations_are_the_interpreters() {
    // A pure function may be handed authority and pass it along, so compiled code can
    // hold a principal. It answers no call on one: `to_str`, which any other value has,
    // is not an operation of a principal's, and the interpreter's refusal is the run's
    // either way.
    let src = r"module m
fn label(me: Principal) -> Str { me.to_str() }
fn same(me: Principal) -> Principal { me }
fn main(me: Principal) -> Str { label(same(me)) }";
    all_compile(src);
    let want = interpreted(src);
    assert!(
        matches!(&want, Outcome::Failed { code: "W3000", .. }),
        "{want:?}"
    );
    assert_eq!(tiered(src), want);
}

#[test]
fn the_programs_that_succeed_succeed_as_compiled_code() {
    // Not by falling back: compiled code alone gives the value, with no hand-back to the
    // interpreter, for every program the interpreter finishes.
    for (name, src) in PROGRAMS {
        if !matches!(interpreted(src), Outcome::Value(_)) {
            continue;
        }
        let parsed = parse(src);
        let compiled = compile(&parsed.module).expect("the machine can be targeted");
        let run = compiled.run("main", Limits::default());
        assert!(run.is_ok(), "`{name}`: {run:?}");
    }
}

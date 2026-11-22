//! The codegen baseline (Phase 2's gate, §17): the same programs run on the interpreter
//! and as compiled code, timed. Run on demand, in a release build:
//!
//! `cargo test --release -p wyrd-native --test baseline -- --ignored --nocapture`
//!
//! Each program is checked to give the same value both ways before it is timed. Arms are
//! interleaved and the median of the rounds is reported, because this machine's speed
//! drifts between sittings: compare the two arms within one run of this test, not across
//! runs.

use std::time::{Duration, Instant};

use wyrd_eval::{run_module, RunConfig};
use wyrd_native::{compile, Limits};
use wyrd_syntax::parse;

const PROGRAMS: &[(&str, &str)] = &[
    (
        "fib(27), by recursion",
        "module m
fn fib(n: Int) -> Int { if n < 2 { n } else { fib(n - 1) + fib(n - 2) } }
fn main() -> Int { fib(27) }",
    ),
    (
        "longest Collatz run below 100,000",
        "module m
fn collatz(start: Int) -> Int {
    var n = start
    var steps = 0
    while n != 1 {
        n = if n % 2 == 0 { n / 2 } else { 3 * n + 1 }
        steps += 1
    }
    steps
}
fn main() -> Int {
    var longest = 0
    var i = 1
    while i < 100000 {
        let steps = collatz(i)
        if steps > longest { longest = steps }
        i += 1
    }
    longest
}",
    ),
    (
        "primes below 50,000, by trial division",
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
fn main() -> Int {
    var count = 0
    var n = 0
    while n < 50000 {
        if prime(n) { count += 1 }
        n += 1
    }
    count
}",
    ),
    // Values beyond numbers (M20.5): compiled code holds handles, and each operation is
    // the interpreter's own, so what compiling saves is the walk of the tree and the
    // lookups of names — not the work of the operations.
    (
        "100,000 lines of text, the longest found",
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
    (
        "20,000 words counted in a map",
        r#"module m
fn counts(words: List) -> Map {
    var seen = Map.new()
    for word in words {
        seen.set(word, seen.get_or(word, 0) + 1)
    }
    seen
}
fn main() -> Int {
    var words = []
    var i = 0
    while i < 20000 {
        words.push("w" ++ (i % 97))
        i += 1
    }
    counts(words).get_or("w5", 0)
}"#,
    ),
    (
        "a record moved 100,000 times",
        r"module m
struct Point { x: Int, y: Int }
fn moved(p: Point, dx: Int, dy: Int) -> Point { Point { x: p.x + dx, y: p.y + dy } }
fn main() -> Int {
    var p = Point { x: 0, y: 0 }
    var i = 0
    while i < 100000 {
        p = moved(p, i % 3, i % 5)
        i += 1
    }
    p.x + p.y
}",
    ),
    (
        "50,000 numbers listed, sorted, and summed",
        r"module m
fn scattered(n: Int) -> List {
    var out = []
    var i = 0
    while i < n {
        out.push(i * 7919 % 10007)
        i += 1
    }
    out
}
fn main() -> Int {
    let xs = scattered(50000).sorted()
    xs.get(25000).unwrap() + xs.sum()
}",
    ),
    (
        "100,000 shapes matched by kind",
        r"module m
enum Shape { Circle(Int), Square(Int), Dot }
fn area(s: Shape) -> Int {
    match s {
        Shape.Circle(r) -> 3 * r * r,
        Shape.Square(side) -> side * side,
        Shape.Dot -> 0,
    }
}
fn shape(i: Int) -> Shape {
    if i % 3 == 0 { Shape.Circle(i % 10) } else if i % 3 == 1 { Shape.Square(i % 7) } else { Shape.Dot }
}
fn main() -> Int {
    var total = 0
    var i = 0
    while i < 100000 {
        total += area(shape(i))
        i += 1
    }
    total
}",
    ),
];

const ROUNDS: usize = 5;

/// A run with no budget of steps to stop it, interpreted.
fn interpreted() -> RunConfig {
    RunConfig {
        step_limit: u64::MAX,
        ..RunConfig::default()
    }
}

/// The same, with the module's functions compiled.
fn tiered() -> RunConfig {
    RunConfig {
        compile: Some(wyrd_native::tiered),
        ..interpreted()
    }
}

/// Programs whose compiled code asks the run for its effects and literals (M20.6): timed
/// interpreted and with their functions compiled, since compiled code alone has no run to
/// ask.
const ASKING: &[(&str, &str)] = &[
    (
        "100,000 lines printed",
        r"module m
fn main() -> Int uses { io.print } {
    var i = 0
    while i < 100000 {
        io.print(i)
        i += 1
    }
    i
}",
    ),
    (
        "100,000 dice drawn and summed",
        r"module m
fn main() -> Int uses { random } {
    var total = 0
    var i = 0
    while i < 100000 {
        total += random.next_int(6)
        i += 1
    }
    total
}",
    ),
    (
        "a list of 100 mapped with a function literal, 1,000 times",
        r"module m
fn main() -> Int {
    let xs = range(0, 100)
    var total = 0
    var i = 0
    while i < 1000 {
        total += xs.map(fn(x) { x + 1 }).sum()
        i += 1
    }
    total
}",
    ),
];

#[test]
#[ignore = "a benchmark: run on demand, in a release build"]
fn the_cost_of_asking_the_run() {
    println!("| program | interpreted | functions compiled | interpreted / compiled |");
    println!("|---|---|---|---|");
    for (name, src) in ASKING {
        let parsed = parse(src);
        let (mut slow, mut fast) = (Vec::new(), Vec::new());
        for _ in 0..ROUNDS {
            let started = Instant::now();
            let one = run_module(&parsed.module, "main", interpreted()).expect("runs interpreted");
            slow.push(started.elapsed());
            let started = Instant::now();
            let other = run_module(&parsed.module, "main", tiered()).expect("runs compiled");
            fast.push(started.elapsed());
            assert_eq!(other.value, one.value, "`{name}`: the same value both ways");
            assert_eq!(other.output, one.output, "`{name}`: the same output");
            assert!(other.native.called_back > 0, "`{name}` asks the run");
        }
        let (slow, fast) = (median(slow), median(fast));
        let ratio = slow.as_secs_f64() / fast.as_secs_f64().max(1e-9);
        println!(
            "| {name} | {} ms | {} ms | {ratio:.1}x |",
            millis(slow),
            millis(fast)
        );
    }
}

fn median(mut times: Vec<Duration>) -> Duration {
    times.sort();
    times[times.len() / 2]
}

fn millis(d: Duration) -> String {
    format!("{:.2}", d.as_secs_f64() * 1000.0)
}

#[test]
#[ignore = "a benchmark: run on demand, in a release build"]
fn the_codegen_baseline() {
    let config = interpreted;
    let limits = Limits {
        steps: u64::MAX >> 1,
        ..Limits::default()
    };
    let tiered_config = tiered;
    println!(
        "| program | compile | compiled run | interpreted | interpreted / compiled | \
         interpreted, core compiled |"
    );
    println!("|---|---|---|---|---|---|");
    for (name, src) in PROGRAMS {
        let parsed = parse(src);
        let (mut compiles, mut runs, mut interpreted, mut tiered) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for _ in 0..ROUNDS {
            let started = Instant::now();
            let native = compile(&parsed.module).expect("compiles");
            compiles.push(started.elapsed());

            let started = Instant::now();
            let fast = native.run("main", limits).expect("runs compiled");
            runs.push(started.elapsed());

            let started = Instant::now();
            let slow = run_module(&parsed.module, "main", config()).expect("runs interpreted");
            interpreted.push(started.elapsed());

            let started = Instant::now();
            let both = run_module(&parsed.module, "main", tiered_config()).expect("runs tiered");
            tiered.push(started.elapsed());

            assert_eq!(fast.value, slow.value, "`{name}`: the same value both ways");
            assert_eq!(
                both.value, slow.value,
                "`{name}`: and with the core compiled"
            );
        }
        let (compile_time, run_time, interpreted_time) =
            (median(compiles), median(runs), median(interpreted));
        let ratio = interpreted_time.as_secs_f64() / run_time.as_secs_f64().max(1e-9);
        // A small ratio is shown to a tenth, so 2.3 and 3.5 do not both read as 3.
        let places = usize::from(ratio < 10.0);
        println!(
            "| {name} | {} ms | {} ms | {} ms | {ratio:.places$}x | {} ms |",
            millis(compile_time),
            millis(run_time),
            millis(interpreted_time),
            millis(median(tiered))
        );
    }
}

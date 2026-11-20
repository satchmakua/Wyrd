//! What the third G1 measurement's first programs meet now (M17.5): the program the
//! model wrote first for each authoring task, cold, as the run's journal
//! (`bench/results/learnability-3.public.wyj`) records it. Applying this toolchain's own
//! repairs, one a round — the checker's, then the runtime's — each reaches the value its
//! task expects, and six are right as written: in the third measurement every one of
//! the twelve was rejected, nine of them for a body written `= expr`, which is a body
//! since M17.5 (ADR-0014), and two for `=>`, an arrow since M18.5 (ADR-0016). This is what the toolchain does with those programs, not a
//! measurement: a model that is told less, or more, writes something else.

use wyrd_bench::{apply_repair, diagnose, run_main};
use wyrd_syntax::ast::{FnBody, Item};

/// Apply the first repair offered until none is needed or none is offered: the codes
/// met, in order, and what `main` returned at the end.
fn repaired(source: &str) -> (Vec<&'static str>, Result<String, String>) {
    let mut source = source.to_string();
    let mut codes = Vec::new();
    for _ in 0..8 {
        let found = diagnose(&source);
        let repair = match found.first() {
            Some(first) => {
                codes.push(first.code);
                found.iter().find_map(|d| d.repair.clone())
            }
            None => match run_main(&source) {
                Ok(value) => return (codes, Ok(value)),
                Err(failure) => {
                    codes.push(failure.error.code());
                    failure.repair.as_deref().cloned()
                }
            },
        };
        let Some(repair) = repair else {
            return (codes, Err(format!("no repair offered:\n{source}")));
        };
        source = apply_repair(&source, &repair);
    }
    (
        codes,
        Err(format!("still not done after eight repairs:\n{source}")),
    )
}

/// Each task, the program written for it first, the codes its repairs meet, and the
/// value its task expects.
const FIRST_PROGRAMS: &[(&str, &str, &[&str], &str)] = &[
    (
        "sum-of-squares",
        r"module task

fn sum_of_squares(n: Int) -> Int = if n < 1 { 0 } else { n * (n + 1) * (2 * n + 1) / 6 }

fn main() -> Int {
    sum_of_squares(10)
}",
        &[],
        r"385",
    ),
    (
        "word-counts",
        r#"module task

fn word_counts(text: Str) -> Map {
    let mut counts = Map.new()
    for word in text.lower().split_whitespace() {
        counts[word] = counts.get(word, 0) + 1
    }
    counts
}

fn main() -> Map {
    word_counts("the cat saw The dog")
}"#,
        &["W0104", "W0208", "W0104", "W0208"],
        r#"{"cat": 1, "dog": 1, "saw": 1, "the": 2}"#,
    ),
    (
        "safe-divide",
        r#"module task

fn divide(a: Int, b: Int) -> Result {
    if b == 0 {
        Err("division by zero")
    } else {
        Ok(a / b)
    }
}

fn divide_twice(a: Int, b: Int, c: Int) -> Result {
    match divide(a, b) {
        Ok(x) => divide(x, c),
        Err(e) => Err(e),
    }
}

fn main() -> List {
    [divide_twice(100, 5, 2), divide_twice(1, 0, 3), divide_twice(8, 2, 0)]
}"#,
        &[],
        r#"[Ok(10), Err("division by zero"), Err("division by zero")]"#,
    ),
    (
        "first-negative",
        r"module task

fn first_negative(xs: List) -> Option = match xs {
    [] => None,
    [x, ..rest] => if x < 0 { Some(x) } else { first_negative(rest) }
}

fn main() -> List {
    [first_negative([3, -1, -5]), first_negative([1, 2])]
}",
        &["W0104"],
        r"[Some(-1), None]",
    ),
    (
        "countdown",
        r#"module task

fn countdown(n: Int) -> Int uses { io.print } =
    if n <= 0 {
        io.print("liftoff")
        1
    } else {
        io.print(n.to_string())
        1 + countdown(n - 1)
    }

fn main() -> Int uses { io.print } {
    countdown(3)
}"#,
        &["W0208"],
        r"4",
    ),
    (
        "fixed-dice",
        r"module task

fn roll_total(n: Int) -> Int uses { random } {
    if n <= 0 {
        0
    } else {
        let face = random.next_int(6) + 1
        face + roll_total(n - 1)
    }
}

fn fixed() -> Int uses { random } {
    handle roll_total(4) with {
        random.next_int(_) => resume(2)
    }
}

fn main() -> Int uses { random } {
    fixed()
}",
        &["W0104"],
        r"12",
    ),
    (
        "freezing-sites",
        r#"module task

capability Weather {
    fn temperature(self, site: Str) -> Int uses { io.net }
}

fn freezing(weather: Weather, sites: List) -> List uses { io.net } =
    sites.filter(fn(site: Str) -> Bool uses { io.net } { weather.temperature(site) < 0 })

fn main(weather: Weather) -> List uses { io.net } {
    handle freezing(weather, ["PDX", "FAI", "ORD"]) {
        Weather.temperature(site) -> resume(if site == "FAI" { -12 } else { if site == "ORD" { -3 } else { 5 } })
    }
}"#,
        &[],
        r#"["FAI", "ORD"]"#,
    ),
    (
        "inventory",
        r#"module task

fn inventory(items: Map) -> Str =
    items.keys()
        .sort()
        .map(fn(name: Str) -> Str => name + " x " + items.get(name).to_str())
        .join("\n")

fn main() -> Str {
    inventory(Map.from([["pears", 3], ["apples", 10], ["figs", 7]]))
}"#,
        &["W0219", "W0213", "W0213", "W0211"],
        r"apples x 10
figs x 7
pears x 3",
    ),
    (
        "farthest-point",
        r"module task

struct Point { x: Int, y: Int }

fn abs(n: Int) -> Int = if n < 0 { 0 - n } else { n }

fn manhattan(p: Point) -> Int = abs(p.x) + abs(p.y)

fn farthest(points: List) -> Point = points.fold(points[0], |best, p| if manhattan(p) > manhattan(best) { p } else { best })

fn main() -> Point {
    farthest([Point { x: 1, y: 2 }, Point { x: -3, y: 1 }, Point { x: 0, y: 4 }])
}",
        &["W0208"],
        r"Point { x: -3, y: 1 }",
    ),
    (
        "shape-areas",
        r"module task

enum Shape { Circle(Int), Square(Int) }

fn area(shape: Shape) -> Int = match shape {
    Shape.Circle(r) => 3 * r * r,
    Shape.Square(s) => s * s,
}

fn areas(shapes: List) -> List = shapes.map(area)

fn main() -> List {
    areas([Shape.Circle(2), Shape.Square(3)])
}",
        &[],
        r"[12, 9]",
    ),
    (
        "collatz",
        r"module task

fn collatz(n: Int) -> List =
    if n == 1 {
        [1]
    } else if n % 2 == 0 {
        [n] ++ collatz(n / 2)
    } else {
        [n] ++ collatz(3 * n + 1)
    }

fn main() -> List {
    collatz(6)
}",
        &[],
        r"[6, 3, 10, 5, 16, 8, 4, 2, 1]",
    ),
    (
        "fizzbuzz",
        r#"module task

fn digit(d: Int) -> Str =
    if d == 0 { "0" }
    else if d == 1 { "1" }
    else if d == 2 { "2" }
    else if d == 3 { "3" }
    else if d == 4 { "4" }
    else if d == 5 { "5" }
    else if d == 6 { "6" }
    else if d == 7 { "7" }
    else if d == 8 { "8" }
    else { "9" }

fn show(i: Int) -> Str =
    if i < 10 { digit(i) } else { show(i / 10) ++ digit(i % 10) }

fn word(i: Int) -> Str =
    if i % 15 == 0 { "FizzBuzz" }
    else if i % 3 == 0 { "Fizz" }
    else if i % 5 == 0 { "Buzz" }
    else { show(i) }

fn go(i: Int, n: Int) -> Str =
    if i >= n { word(i) } else { word(i) ++ " " ++ go(i + 1, n) }

fn fizzbuzz(n: Int) -> Str =
    if n < 1 { "" } else { go(1, n) }

fn main() -> Str {
    fizzbuzz(15)
}"#,
        &[],
        r"1 2 Fizz 4 Buzz Fizz 7 8 Fizz Buzz 11 Fizz 13 14 FizzBuzz",
    ),
];

#[test]
fn every_first_program_reaches_its_tasks_value_by_the_compilers_own_repairs() {
    for (task, source, codes, expected) in FIRST_PROGRAMS {
        let (met, value) = repaired(source);
        assert_eq!(met, *codes, "`{task}`");
        assert_eq!(value.as_deref(), Ok(*expected), "`{task}`");
    }
}

#[test]
fn six_of_the_twelve_are_right_as_written() {
    let right: Vec<&str> = FIRST_PROGRAMS
        .iter()
        .filter(|(_, source, _, expected)| {
            diagnose(source).is_empty() && run_main(source).ok().as_deref() == Some(*expected)
        })
        .map(|(task, ..)| *task)
        .collect();
    // Four with M17.5's toolchain; `safe-divide` and `shape-areas` were wrong only for
    // `=>`, which is an arrow since M18.5 (ADR-0016).
    assert_eq!(
        right,
        [
            "sum-of-squares",
            "safe-divide",
            "freezing-sites",
            "shape-areas",
            "collatz",
            "fizzbuzz"
        ]
    );
    // Nine of the twelve wrote a body as `= expr`: a block that does not open with `{`.
    let expression_bodies: Vec<&str> = FIRST_PROGRAMS
        .iter()
        .filter(|(_, source, ..)| {
            wyrd_syntax::parse(source).module.items.iter().any(|item| {
                matches!(
                    item,
                    Item::Fn { body: FnBody::Block { block }, .. }
                        if !source[block.span.start as usize..].starts_with('{')
                )
            })
        })
        .map(|(task, ..)| *task)
        .collect();
    assert_eq!(expression_bodies.len(), 9, "{expression_bodies:?}");
}

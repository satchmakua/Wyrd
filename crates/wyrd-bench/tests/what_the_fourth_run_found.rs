//! What the fourth G1 measurement's first programs meet now (M18.5): the program the
//! model wrote first for each authoring task, cold, as the run's journal
//! (`bench/results/learnability-4.public.wyj`) records it. Applying this toolchain's own
//! repairs, one a round — the checker's, then the runtime's — each reaches the value its
//! task expects, and five are right as written, where the fourth measurement found three:
//! `safe-divide` and `shape-areas` were wrong only for `=>`, which is an arrow now
//! (ADR-0016), and `fixed-dice` and `fizzbuzz`, which cascaded, are one diagnostic each.
//! This is what the toolchain does with those programs, not a measurement: a model that is
//! told less, or more, writes something else.

use wyrd_bench::{apply_repair, diagnose, run_main};

/// Apply the first repair offered until none is needed or none is offered: the codes
/// met, in order, and what `main` returned at the end.
fn repaired(source: &str) -> (Vec<&'static str>, Result<String, String>) {
    let mut source = source.to_string();
    let mut codes = Vec::new();
    for _ in 0..16 {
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
        Err(format!("still not done after sixteen repairs:\n{source}")),
    )
}

/// Each task, the program written for it first, the codes its repairs meet, and the
/// value its task expects.
const FIRST_PROGRAMS: &[(&str, &str, &[&str], &str)] = &[
    (
        "sum-of-squares",
        r"module task

fn sum_of_squares(n: Int) -> Int = n * (n + 1) * (2 * n + 1) / 6

fn main() -> Int {
    sum_of_squares(10)
}",
        &[],
        r"385",
    ),
    (
        "word-counts",
        r#"module task

fn word_counts(text: Str) -> Map =
    text.lower()
        .split_whitespace()
        .fold(Map.empty(), fn(acc, w) { acc.insert(w, acc.get_or(w, 0) + 1) })

fn main() -> Map {
    word_counts("the cat saw The dog")
}"#,
        &["W0208", "W0208", "W0209", "W0210", "W0208"],
        r#"{"cat": 1, "dog": 1, "saw": 1, "the": 2}"#,
    ),
    (
        "safe-divide",
        r#"module task

fn divide(a: Int, b: Int) -> Result = if b == 0 { Err("division by zero") } else { Ok(a / b) }

fn divide_twice(a: Int, b: Int, c: Int) -> Result = match divide(a, b) {
    Ok(x) => divide(x, c),
    Err(e) => Err(e),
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
    [x, ..rest] => if x < 0 { Some(x) } else { first_negative(rest) },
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

fn countdown(n: Int) -> Int uses { io.print } {
    if n <= 0 {
        io.print("liftoff")
        1
    } else {
        io.print(Int.to_string(n))
        1 + countdown(n - 1)
    }
}

fn main() -> Int uses { io.print } {
    countdown(3)
}"#,
        &["W0207"],
        r"4",
    ),
    (
        "fixed-dice",
        r"module task

fn roll_total(n: Int) -> Int uses { random } {
    if n <= 0 {
        0
    } else {
        random.next_int(6) + 1 + roll_total(n - 1)
    }
}

fn fixed() -> Int uses { random } {
    handle {
        roll_total(4)
    } with random {
        next_int(bound) => resume(2)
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

fn freezing(weather: Weather, sites: List) -> List uses { io.net } {
    sites.filter(fn(site) { weather.temperature(site) < 0 })
}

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
        .map(fn(name) { name + " x " + Str.from(items.get(name)) })
        .join("\n")

fn main() -> Str {
    inventory(Map.from([["pears", 3], ["apples", 10], ["figs", 7]]))
}"#,
        &["W0219", "W0213", "W0213", "W0207", "W0211"],
        r"apples x 10
figs x 7
pears x 3",
    ),
    (
        "farthest-point",
        r"module task

struct Point { x: Int, y: Int }

fn abs_int(n: Int) -> Int = if n < 0 { 0 - n } else { n }

fn manhattan(p: Point) -> Int = abs_int(p.x) + abs_int(p.y)

fn farthest(points: List) -> Point = {
    let mut best = points[0];
    let mut best_d = manhattan(best);
    for p in points {
        let d = manhattan(p);
        if d > best_d {
            best = p;
            best_d = d;
        }
    }
    best
}

fn main() -> Point {
    farthest([Point { x: 1, y: 2 }, Point { x: -3, y: 1 }, Point { x: 0, y: 4 }])
}",
        &[
            "W0104", "W0104", "W0104", "W0104", "W0104", "W0104", "W0104", "W0104",
        ],
        r"Point { x: -3, y: 1 }",
    ),
    (
        "shape-areas",
        r"module task

enum Shape { Circle(Int), Square(Int) }

fn areas(shapes: List) -> List = shapes.map(fn(shape) => match shape {
    Shape.Circle(r) => 3 * r * r,
    Shape.Square(s) => s * s,
})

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

fn fizzbuzz(n: Int) -> Str =
    (1..=n)
        .map(fn(i: Int) -> Str {
            if i % 15 == 0 {
                "FizzBuzz"
            } else if i % 3 == 0 {
                "Fizz"
            } else if i % 5 == 0 {
                "Buzz"
            } else {
                i.to_str()
            }
        })
        .join(" ")

fn main() -> Str {
    fizzbuzz(15)
}"#,
        &["W0104"],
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
fn five_of_the_twelve_are_right_as_written() {
    let right: Vec<&str> = FIRST_PROGRAMS
        .iter()
        .filter(|(_, source, _, expected)| {
            diagnose(source).is_empty() && run_main(source).ok().as_deref() == Some(*expected)
        })
        .map(|(task, ..)| *task)
        .collect();
    assert_eq!(
        right,
        [
            "sum-of-squares",
            "safe-divide",
            "freezing-sites",
            "shape-areas",
            "collatz"
        ]
    );
}

#[test]
fn the_two_that_cascaded_are_one_diagnostic_each() {
    for task in ["fixed-dice", "fizzbuzz"] {
        let (_, source, ..) = FIRST_PROGRAMS
            .iter()
            .find(|(name, ..)| *name == task)
            .expect("the task is in the run");
        let found = diagnose(source);
        assert_eq!(found.len(), 1, "`{task}`: {found:#?}");
        assert_eq!(found[0].code, "W0104", "`{task}`");
    }
}

//! What the first G1 measurement found, fixed where it happened (M13.5, M13.6): the programs
//! the model actually wrote in the cold trials, as the run's journal
//! (`bench/results/learnability.public.wyj`) records them. Applying the toolchain's own
//! repairs — the checker's, then the runtime's — one per round, each reaches the value
//! its task expects. Two of them are the programs that never converged. Since M13.6
//! every repair here is the checker's: what M13.5 met at run time, types catch first.

use wyrd_bench::{apply_repair, diagnose, run_main};

/// Apply the first repair offered — a diagnostic's, or once the program checks, the
/// runtime's — until none is needed or none is offered. The codes met, in order, and
/// what `main` returned at the end.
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

/// `word-counts`, cold, round 5: never converged: `counts = counts.set(…)` left the map `()`.
#[test]
fn word_counts_round_5() {
    let source = r#"module task

fn word_counts(text: Str) -> Map {
    var counts = Map.new()
    for word in text.lower().words() {
        let current = counts.get_or(word, 0)
        counts = counts.set(word, current + 1)
    }
    counts
}

fn main() -> Map {
    word_counts("the cat saw The dog")
}"#;
    let (codes, value) = repaired(source);
    assert_eq!(codes, ["W0210"]);
    assert_eq!(
        value.as_deref(),
        Ok(r#"{"cat": 1, "dog": 1, "saw": 1, "the": 2}"#)
    );
}

/// `inventory`, cold, round 5: never converged: `items.get(k).to_str()` printed `Some(10)`.
#[test]
fn inventory_round_5() {
    let source = r#"module task

fn inventory(items: Map) -> Str {
    var keys = items.keys()
    keys.sort()
    var lines = []
    for k in keys {
        lines.push(k ++ " x " ++ items.get(k).to_str())
    }
    lines.join("\n")
}

fn main() -> Str {
    inventory(Map.from([["pears", 3], ["apples", 10], ["figs", 7]]))
}"#;
    let (codes, value) = repaired(source);
    assert_eq!(codes, ["W0211"]);
    assert_eq!(
        value.as_deref(),
        Ok(r"apples x 10
figs x 7
pears x 3")
    );
}

/// `word-counts`, cold, round 3: `counts = counts.insert(…)`: the assignment back, then a map's `insert`, both before it runs.
#[test]
fn word_counts_round_3() {
    let source = r#"module task

fn word_counts(text: Str) -> Map {
    var counts = Map.new()
    for word in text.lower().words() {
        let current = counts.get_or(word, 0)
        counts = counts.insert(word, current + 1)
    }
    counts
}

fn main() -> Map {
    word_counts("the cat saw The dog")
}"#;
    let (codes, value) = repaired(source);
    assert_eq!(codes, ["W0210", "W0208"]);
    assert_eq!(
        value.as_deref(),
        Ok(r#"{"cat": 1, "dog": 1, "saw": 1, "the": 2}"#)
    );
}

/// `word-counts`, cold, round 4: `counts[word] = …`, once repaired with `==`.
#[test]
fn word_counts_round_4() {
    let source = r#"module task

fn word_counts(text: Str) -> Map {
    var counts = Map.new()
    for word in text.lower().words() {
        let current = counts.get_or(word, 0)
        counts[word] = current + 1
    }
    counts
}

fn main() -> Map {
    word_counts("the cat saw The dog")
}"#;
    let (codes, value) = repaired(source);
    assert_eq!(codes, ["W0104"]);
    assert_eq!(
        value.as_deref(),
        Ok(r#"{"cat": 1, "dog": 1, "saw": 1, "the": 2}"#)
    );
}

/// `inventory`, cold, round 1: a body written `= expr` (a body since ADR-0014), `sort` on a
/// temporary, `Str.from`, an Option as text.
#[test]
fn inventory_round_1() {
    let source = r#"module task

fn inventory(items: Map) -> Str = items.keys().sort().map(fn(k) { k ++ " x " ++ Str.from(items.get(k)) }).join("\n")

fn main() -> Str {
    inventory(Map.from([["pears", 3], ["apples", 10], ["figs", 7]]))
}"#;
    let (codes, value) = repaired(source);
    assert_eq!(codes, ["W0219", "W0207", "W0211"]);
    assert_eq!(
        value.as_deref(),
        Ok(r"apples x 10
figs x 7
pears x 3")
    );
}

/// `farthest-point`, cold, round 1: `let mut`, `;`, and `points[0]`, which parsed as two statements.
#[test]
fn farthest_round_1() {
    let source = r"module task

struct Point { x: Int, y: Int }

fn abs_int(n: Int) -> Int {
    if n < 0 { 0 - n } else { n }
}

fn manhattan(p: Point) -> Int {
    abs_int(p.x) + abs_int(p.y)
}

fn farthest(points: List) -> Point {
    let mut best = points[0];
    for p in points {
        if manhattan(p) > manhattan(best) {
            best = p;
        }
    }
    best
}

fn main() -> Point {
    farthest([Point { x: 1, y: 2 }, Point { x: -3, y: 1 }, Point { x: 0, y: 4 }])
}";
    let (codes, value) = repaired(source);
    assert_eq!(codes, ["W0104", "W0104", "W0104", "W0104"]);
    assert_eq!(value.as_deref(), Ok(r"Point { x: -3, y: 1 }"));
}

/// `sum-of-squares`, cold, round 1: a body written `= expr`, once repaired by inserting
/// `???`, then to a block (M13.5), and a body as written since ADR-0014.
#[test]
fn sum_of_squares_round_1() {
    let source = r"module task

fn sum_of_squares(n: Int) -> Int = n * (n + 1) * (2 * n + 1) / 6

fn main() -> Int {
    sum_of_squares(10)
}";
    let (codes, value) = repaired(source);
    assert!(codes.is_empty(), "{codes:?}");
    assert_eq!(value.as_deref(), Ok(r"385"));
}

/// The calibration run's literal, `fn(site: Str) -> Bool uses { io.net } { … }`: the
/// form the model wrote first, which checks now, its row checked as a named function's.
#[test]
fn the_calibration_literal_checks_and_runs() {
    let source = r#"module task

capability Weather {
    fn temperature(self, site: Str) -> Int uses { io.net }
}

fn freezing(weather: Weather, sites: List) -> List uses { io.net } {
    sites.filter(fn(site: Str) -> Bool uses { io.net } {
        weather.temperature(site) < 0
    })
}

fn main(weather: Weather) -> List uses { io.net } {
    handle freezing(weather, ["PDX", "FAI", "ORD"]) {
        Weather.temperature(site) -> resume(if site == "FAI" { -12 } else { if site == "ORD" { -3 } else { 5 } })
    }
}"#;
    assert!(diagnose(source).is_empty(), "{:?}", diagnose(source));
    assert_eq!(run_main(source).ok().as_deref(), Some(r#"["FAI", "ORD"]"#));
    // Narrow the literal's row, and the checker holds it to the row it declares.
    let narrowed = source.replace("-> Bool uses { io.net }", "-> Bool uses {}");
    let found = diagnose(&narrowed);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].code, "W0201");
    let fixed = apply_repair(&narrowed, found[0].repair.as_ref().unwrap());
    assert!(diagnose(&fixed).is_empty(), "{fixed}");
}

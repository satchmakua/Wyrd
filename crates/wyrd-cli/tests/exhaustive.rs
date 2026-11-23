//! Exhaustiveness and typed `let` (M26, ADR-0027), against the built binary: a `match`
//! that misses a case is refused with the arms that cover it, each a hole; the repaired
//! program checks, `wyrd holes` lists the holes, and a run that reaches one stops there,
//! compiled or not. A pattern that never matches is refused with the case it meant. A
//! `match` whose cases the checker cannot list is reported as left to the run. And the
//! fifth G1 run's typed `let` is now a repair per habit, with the type kept.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("wyrd-exhaustive-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a scratch directory");
    dir
}

fn wyrd(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_wyrd"))
        .current_dir(dir)
        .args(args)
        .output()
        .expect("the binary runs")
}

fn json(out: &Output) -> Value {
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "JSON ({e}): {}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    })
}

/// The diagnostics `wyrd check --json` gives `file`.
fn diagnostics(dir: &Path, file: &str) -> Vec<Value> {
    json(&wyrd(dir, &["check", file, "--json"]))["diagnostics"]
        .as_array()
        .expect("a list")
        .clone()
}

/// `source` with every repair in `found` applied, the last first so the spans before it
/// stay where they were.
fn repaired(source: &str, found: &[Value]) -> String {
    let mut edits: Vec<(usize, usize, String)> = found
        .iter()
        .map(|d| {
            let repair = &d["repair"];
            assert!(repair.is_object(), "every diagnostic carries a repair: {d}");
            let at = |key: &str| usize::try_from(repair["span"][key].as_u64().unwrap()).unwrap();
            (
                at("start"),
                at("end"),
                repair["replacement"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    edits.sort_by_key(|(start, end, _)| std::cmp::Reverse((*start, *end)));
    let mut text = source.to_string();
    for (start, end, replacement) in edits {
        text.replace_range(start..end, &replacement);
    }
    text
}

const RISK: &str = "module m

enum Risk { Low, High, Severe }

fn label(r: Risk) -> Str {
    match r {
        Risk.Low -> \"low\",
        Risk.High -> \"high\",
    }
}

fn main() -> Str {
    label(Risk.Severe)
}
";

#[test]
fn a_missing_case_gets_its_arm_a_hole_that_the_run_stops_at() {
    let dir = scratch("missing");
    std::fs::write(dir.join("risk.wy"), RISK).unwrap();
    let found = diagnostics(&dir, "risk.wy");
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0]["code"], "W0221");
    assert_eq!(
        found[0]["message"],
        "this `match` has no arm for `Risk.Severe`"
    );
    // The arm goes after the last one, indented as they are, with the comma between.
    assert_eq!(
        found[0]["repair"]["replacement"],
        ",\n        Risk.Severe -> ???"
    );
    let fixed = repaired(RISK, &found);
    assert!(
        fixed.contains("        Risk.High -> \"high\",\n        Risk.Severe -> ???,\n    }"),
        "{fixed}"
    );
    std::fs::write(dir.join("risk.wy"), &fixed).unwrap();
    assert_eq!(diagnostics(&dir, "risk.wy"), Vec::<Value>::new());
    // `wyrd fmt` leaves the repaired program as it is: the repair wrote canonical text.
    let formatted = wyrd(&dir, &["fmt", "risk.wy"]);
    assert_eq!(
        String::from_utf8_lossy(&formatted.stdout).trim_end(),
        fixed.trim_end()
    );

    // `wyrd holes` lists it: the case it stands for, and what a fill gives back.
    let holes = json(&wyrd(&dir, &["holes", "risk.wy", "--json"]));
    assert_eq!(holes["schema"], "wyrd.holes.v0");
    assert_eq!(holes["holes"].as_array().unwrap().len(), 0, "{holes}");
    let inside = &holes["in_bodies"][0];
    assert_eq!(inside["function"], "label", "{holes}");
    assert_eq!(inside["case"], "Risk.Severe", "{holes}");
    assert_eq!(inside["wants"], "Str", "{holes}");
    assert_eq!(
        (inside["line"].as_u64(), inside["column"].as_u64()),
        (Some(9), Some(24))
    );
    let text = String::from_utf8_lossy(&wyrd(&dir, &["holes", "risk.wy"]).stdout).into_owned();
    assert!(
        text.contains("9:24  ??? in fn label, the arm for `Risk.Severe`, giving back `Str`"),
        "{text}"
    );

    // A run that reaches it stops there, interpreted or tiered.
    for extra in [None, Some("--compiled")] {
        let mut args = vec!["run", "risk.wy", "--json"];
        args.extend(extra);
        let report = json(&wyrd(&dir, &args));
        assert_eq!(report["status"], "error", "{report}");
        assert_eq!(report["code"], "W3011", "{report}");
        assert_eq!(
            (report["line"].as_u64(), report["column"].as_u64()),
            (Some(9), Some(24))
        );
    }
    // The obligation report holds the class total: every `match` covers every case.
    let verified = json(&wyrd(&dir, &["verify", "risk.wy", "--json"]));
    assert_eq!(verified["summary"]["unchecked_matches"], 0, "{verified}");
}

#[test]
fn a_pattern_that_never_matches_is_repaired_to_the_case_it_meant() {
    let dir = scratch("never");
    let source = "module m

enum Light { Red, Amber, Green }

fn name(light: Light) -> Str {
    match light {
        Light.Red -> \"red\"
        Light.Ambr -> \"amber\"
        Amber -> \"amber again\"
        Light.Green -> \"green\"
    }
}

fn shade(light: Light) -> Str {
    match light {
        Grean -> \"green\"
        _ -> \"other\"
    }
}

fn main() -> Str {
    name(Light.Amber) ++ shade(Light.Green)
}
";
    std::fs::write(dir.join("light.wy"), source).unwrap();
    let found = diagnostics(&dir, "light.wy");
    let codes: Vec<&str> = found.iter().map(|d| d["code"].as_str().unwrap()).collect();
    // A qualified case the enum lacks is `W0209`, as in an expression; an unqualified
    // one is `W0222`. One report a `match`: the first pattern that never matches.
    assert_eq!(codes, ["W0209", "W0222"], "{found:#?}");
    assert_eq!(found[0]["repair"]["replacement"], "Amber");
    assert_eq!(found[1]["repair"]["replacement"], "Green");
    let fixed = repaired(source, &found);
    std::fs::write(dir.join("light.wy"), &fixed).unwrap();
    assert_eq!(diagnostics(&dir, "light.wy"), Vec::<Value>::new());
    let report = json(&wyrd(&dir, &["run", "light.wy", "--json"]));
    assert_eq!(report["value"]["value"], "ambergreen", "{report}");
}

#[test]
fn a_match_whose_cases_the_checker_cannot_list_is_left_to_the_run() {
    let dir = scratch("undecided");
    let source = "module m

use core.{Level}

fn rank(level) -> Int {
    match level {
        Level.Low -> 1
        Level.High -> 2
    }
}
";
    std::fs::write(dir.join("rank.wy"), source).unwrap();
    assert_eq!(diagnostics(&dir, "rank.wy"), Vec::<Value>::new());
    let report = json(&wyrd(&dir, &["verify", "rank.wy", "--json"]));
    assert_eq!(report["summary"]["unchecked_matches"], 1, "{report}");
    let rank = &report["definitions"][0];
    let exhaustiveness = rank["classes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|class| class["class"] == "exhaustiveness")
        .expect("the class");
    assert_eq!(
        exhaustiveness["grade"], "left_to_run_time",
        "{exhaustiveness}"
    );
    let site = &exhaustiveness["sites"][0];
    assert!(
        site["what"].as_str().unwrap().contains("cannot list"),
        "{site}"
    );
    assert!(
        site["at_run_time"].as_str().unwrap().contains("W3008"),
        "{site}"
    );
    assert_eq!(
        (site["line"].as_u64(), site["column"].as_u64()),
        (Some(6), Some(5))
    );
}

#[test]
fn the_fifth_g1_runs_typed_let_is_a_repair_per_habit() {
    // `farthest-point`'s first line in the fifth G1 run: a `let mut` with a declared type,
    // indexed, ended by `;`. It cascaded (`W0100`, `W0101`) when a `let` could not
    // declare its type.
    let dir = scratch("typed");
    let source = "module m

struct Point { x: Int, y: Int }

fn farthest(points: List[Point]) -> Point {
    let mut best: Point = points[0];
    for p in points {
        if p.x * p.x + p.y * p.y > best.x * best.x + best.y * best.y {
            best = p
        }
    }
    best
}

fn main() -> Int {
    let n: Int = \"5\"
    farthest([Point { x: 1, y: 2 }, Point { x: 3, y: 4 }]).x + n
}
";
    std::fs::write(dir.join("far.wy"), source).unwrap();
    let found = diagnostics(&dir, "far.wy");
    let codes: Vec<&str> = found.iter().map(|d| d["code"].as_str().unwrap()).collect();
    assert_eq!(codes, ["W0104", "W0104", "W0104", "W0214"], "{found:#?}");
    let fixed = repaired(source, &found);
    assert!(
        fixed.contains("    var best: Point = points.get(0).unwrap()\n"),
        "{fixed}"
    );
    assert!(fixed.contains("    let n: Int = 5\n"), "{fixed}");
    std::fs::write(dir.join("far.wy"), &fixed).unwrap();
    assert_eq!(diagnostics(&dir, "far.wy"), Vec::<Value>::new());
    let report = json(&wyrd(&dir, &["run", "far.wy", "--json"]));
    assert_eq!(report["value"]["value"], 8, "{report}");
    // A declared type is held: a later assignment of another type is refused.
    std::fs::write(
        dir.join("held.wy"),
        "module m\nfn main() -> Int {\n    var total: Int = 0\n    total = \"many\"\n    total\n}\n",
    )
    .unwrap();
    let found = diagnostics(&dir, "held.wy");
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0]["code"], "W0214");
}

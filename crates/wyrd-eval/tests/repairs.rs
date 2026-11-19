//! Runtime errors as diagnostics (§6.3): every one carries a code, and the classes the
//! first learnability measurement met carry a repair the runtime names from the value
//! it was handed — which, applied, makes the program run.

use wyrd_eval::{run_in_world, NoWorld, RunConfig, RuntimeError};
use wyrd_syntax::parse;

fn run(src: &str) -> Result<String, RuntimeError> {
    let parsed = parse(src);
    assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
    run_in_world(&parsed.module, "main", RunConfig::default(), &mut NoWorld)
        .map(|run| run.value.to_string())
}

/// The failure `src` stops with, which must be `code` and carry a repair; the repair
/// applied, what `main` then returns.
fn repaired(src: &str, code: &str) -> (RuntimeError, String) {
    let failure = run(src).expect_err("the program stops");
    assert_eq!(failure.error.code(), code, "{failure:?}");
    let repair = failure.repair.clone().expect("a repair");
    let (start, end) = (repair.span.start as usize, repair.span.end as usize);
    let fixed = format!("{}{}{}", &src[..start], repair.replacement, &src[end..]);
    let value = run(&fixed).unwrap_or_else(|e| panic!("the repair must run:\n{fixed}\n{e:?}"));
    (failure, value)
}

#[test]
fn a_method_the_value_lacks_is_renamed_to_its_kinds_method() {
    // Another language's name on this kind: a map's `insert` is `set`.
    let src =
        "module m\nfn main() -> Map {\n    var m = Map.new()\n    m.insert(\"a\", 1)\n    m\n}";
    let (failure, value) = repaired(src, "W3001");
    assert_eq!(
        failure.error.to_string(),
        "`.insert` is not a method of Map"
    );
    assert_eq!(value, "{\"a\": 1}");
    // A close spelling of one of the kind's own.
    let src = "module m\nfn main() -> Int { \"abc\".lenn() }";
    assert_eq!(repaired(src, "W3001").1, "3");
    // Nothing nameable: a code, and no repair to guess at.
    let failure = run("module m\nfn main() -> Int { 5.frobnicate() }").unwrap_err();
    assert_eq!(failure.error.code(), "W3001");
    assert!(failure.repair.is_none());
}

#[test]
fn a_method_given_another_languages_arguments_is_renamed_to_the_one_that_takes_them() {
    // Python's `d.get(key, default)` on a value whose type the checker cannot see: the
    // third G1 measurement met it here, where it stopped with no repair.
    let src = "module m\nfn count(m) -> Int { m.get(\"b\", 0) + 1 }\nfn main() -> Int { count(Map.from([[\"a\", 1]])) }";
    let (failure, value) = repaired(src, "W3007");
    assert_eq!(value, "1");
    assert_eq!(failure.repair.expect("a repair").replacement, "get_or");
    // A list has no `get_or`: the count alone is reported.
    let failure =
        run("module m\nfn first(xs) -> Int { xs.get(0, 9) }\nfn main() -> Int { first([1]) }")
            .unwrap_err();
    assert_eq!(failure.error.code(), "W3007");
    assert!(failure.repair.is_none(), "{failure:?}");
}

#[test]
fn an_in_place_method_on_a_value_nothing_holds_is_repaired_to_its_copying_form() {
    let src = "module m\nfn main() -> List { [3, 1, 2].sort() }";
    let (failure, value) = repaired(src, "W3002");
    assert!(failure
        .error
        .to_string()
        .contains("`sort` modifies its receiver"));
    assert_eq!(value, "[1, 2, 3]");
    let src = "module m\nfn main() -> List { [1, 2].reverse() }";
    assert_eq!(repaired(src, "W3002").1, "[2, 1]");
}

#[test]
fn an_option_where_its_contents_were_meant_is_taken_apart() {
    // An operand: `.unwrap()` where there is a value.
    let src =
        "module m\nfn main() -> Int {\n    let m = Map.from([[\"a\", 1]])\n    m.get(\"a\") + 1\n}";
    let (failure, value) = repaired(src, "W3003");
    assert_eq!(
        failure.error.to_string(),
        "`Some(1)` is an `Option`, and `+` needs the value inside it"
    );
    assert_eq!(value, "2");
    // Where there is none, a default of the kind the other side is.
    let src = "module m\nfn main() -> Int {\n    let m = Map.new()\n    m.get(\"a\") * 2\n}";
    let (failure, value) = repaired(src, "W3003");
    assert!(failure.error.to_string().ends_with("and there is none"));
    assert_eq!(failure.repair.unwrap().replacement, ".unwrap_or(0)");
    assert_eq!(value, "0");
    // A method of its contents.
    let src = "module m\nfn main() -> Str { [\"ann\"].first().upper() }";
    assert_eq!(repaired(src, "W3003").1, "ANN");
    // A field of its contents.
    let src = "module m\nstruct P { x: Int }\nfn main() -> Int { [P { x: 3 }].first().x }";
    assert_eq!(repaired(src, "W3003").1, "3");
    // In a function that itself gives back an Option, `?` passes a missing one up.
    let src = "module m\nfn bump(m: Map) -> Option { Some(m.get(\"a\") + 1) }\nfn main() -> Option { bump(Map.new()) }";
    let (failure, value) = repaired(src, "W3003");
    assert_eq!(failure.repair.unwrap().replacement, "?");
    assert_eq!(value, "None");
}

#[test]
fn every_runtime_error_has_a_code() {
    let cases = [
        ("module m\nfn main() -> Int { 1 / 0 }", "W3006"),
        ("module m\nfn main() -> Int { \"a\" - 1 }", "W3005"),
        (
            "module m\nstruct P { x: Int }\nfn main() -> Int { P { x: 1 }.y }",
            "W3004",
        ),
        ("module m\nfn main() -> Int { match 3 { 1 -> 1 } }", "W3008"),
        (
            "module m\nfn main() -> Int { [1].get(5).unwrap() }",
            "W3000",
        ),
    ];
    for (src, code) in cases {
        let failure = run(src).expect_err(src);
        assert_eq!(failure.error.code(), code, "{src}: {failure:?}");
        let diagnostic = failure.diagnostic();
        assert_eq!(diagnostic.code, code);
        assert_eq!(diagnostic.span, failure.span);
    }
    let forever = "module m\nfn main() {\n    while true {}\n}";
    let parsed = parse(forever);
    let config = RunConfig {
        step_limit: 1_000,
        ..RunConfig::default()
    };
    let failure = run_in_world(&parsed.module, "main", config, &mut NoWorld).unwrap_err();
    assert_eq!(failure.error.code(), "W3009");
}

//! The standard prelude, exercised through the language: strings, lists, maps, JSON,
//! and the higher-order list methods.

use wyrd_eval::{run_module, Run, RunConfig, RuntimeError, Value};
use wyrd_syntax::parse;

fn try_run(src: &str) -> Result<Run, RuntimeError> {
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
    run_module(&parsed.module, "main", RunConfig::default())
}

fn value(src: &str) -> Value {
    try_run(src)
        .unwrap_or_else(|e| panic!("run should succeed, got: {e}"))
        .value
}

fn strs(items: &[&str]) -> Value {
    Value::list(items.iter().map(|s| Value::str(*s)).collect())
}

#[test]
fn string_methods() {
    let src = r#"module m
fn main() {
    let line = "  The quick brown fox  "
    let words = line.trim().lower().words()
    [words.join("-"), "a,b,,c".split(","), "x".repeat(3), "abc".slice(1).upper()]
}"#;
    assert_eq!(
        value(src),
        Value::list(vec![
            Value::str("the-quick-brown-fox"),
            strs(&["a", "b", "", "c"]),
            Value::str("xxx"),
            Value::str("BC"),
        ])
    );
}

#[test]
fn parsing_numbers_yields_options() {
    let src = r#"module m
fn main() { ["42".to_int(), "4x".to_int(), "2.5".to_float()] }"#;
    assert_eq!(
        value(src),
        Value::list(vec![
            Value::some(Value::int(42)),
            Value::none(),
            Value::some(Value::Float { value: 2.5 }),
        ])
    );
}

#[test]
fn list_mutation_through_var_bindings() {
    let src = "module m
fn main() {
    var xs = [3, 1, 2]
    xs.push(5)
    xs.insert(0, 9)
    let removed = xs.remove(1)
    xs.sort()
    let last = xs.pop()
    [xs, removed, last, xs.len()]
}";
    assert_eq!(
        value(src),
        Value::list(vec![
            Value::list(vec![Value::int(1), Value::int(2), Value::int(5)]),
            Value::int(3),
            Value::some(Value::int(9)),
            Value::int(3),
        ])
    );
}

#[test]
fn mutating_a_copy_leaves_the_original_alone() {
    let src = "module m
fn main() {
    let original = [1, 2]
    var copy = original
    copy.push(3)
    [original.len(), copy.len()]
}";
    assert_eq!(value(src), Value::list(vec![Value::int(2), Value::int(3)]));
}

#[test]
fn pushing_in_a_loop_is_linear_not_quadratic() {
    // Copy-on-write must update an unshared list in place: if every push copied the
    // list, 200,000 pushes would be 2e10 element copies and this test would not finish.
    let src = "module m
fn main() {
    var xs = []
    var i = 0
    while i < 200000 {
        xs.push(i)
        i += 1
    }
    xs.len()
}";
    assert_eq!(value(src), Value::int(200_000));
}

#[test]
fn maps_count_and_iterate_in_key_order() {
    let src = r#"module m
fn main() {
    var counts = Map.new()
    for w in "b a c a b a".words() {
        counts.set(w, counts.get_or(w, 0) + 1)
    }
    var order = []
    for k in counts { order.push(k) }
    [order, counts.get("a"), counts.get("z"), counts.entries().first()]
}"#;
    assert_eq!(
        value(src),
        Value::list(vec![
            strs(&["a", "b", "c"]),
            Value::some(Value::int(3)),
            Value::none(),
            Value::some(Value::list(vec![Value::str("a"), Value::int(3)])),
        ])
    );
}

#[test]
fn higher_order_methods_take_named_functions() {
    let src = "module m
fn double(x: Int) -> Int { x * 2 }
fn is_even(x: Int) -> Bool { x % 2 == 0 }
fn negate(x: Int) -> Int { -x }
fn main() {
    let xs = range(1, 6)
    [xs.map(double), xs.filter(is_even), xs.any(is_even), xs.all(is_even), xs.sorted_by(negate)]
}";
    let ints = |v: &[i64]| Value::list(v.iter().map(|&i| Value::int(i)).collect());
    assert_eq!(
        value(src),
        Value::list(vec![
            ints(&[2, 4, 6, 8, 10]),
            ints(&[2, 4]),
            Value::bool(true),
            Value::bool(false),
            ints(&[5, 4, 3, 2, 1]),
        ])
    );
}

#[test]
fn json_parses_into_values_and_stringifies_records() {
    let src = r#"module m
struct Obs { site: Str, temps: List }
fn main() {
    let parsed = json.parse("{\"site\": \"PDX\", \"temps\": [12, 14.5]}")
    let site = match parsed {
        Ok(doc) -> doc.get("site").unwrap_or("?"),
        Err(e) -> e,
    }
    let bad = json.parse("{oops").is_err()
    [site, bad, json.stringify(Obs { site: "SEA", temps: [1, 2] })]
}"#;
    assert_eq!(
        value(src),
        Value::list(vec![
            Value::str("PDX"),
            Value::bool(true),
            Value::str(r#"{"site":"SEA","temps":[1,2]}"#),
        ])
    );
}

#[test]
fn library_misuse_is_a_runtime_error_with_a_message() {
    let cases = [
        (
            "module m\nfn main() { None.unwrap() }",
            "called `unwrap` on None",
        ),
        (
            "module m\nfn main() { var xs = [1] xs.remove(5) }",
            "out of range",
        ),
        // Each of these the checker catches where it can see the receiver's type, so
        // the receiver reaches the method through a parameter that declares none — and,
        // for a method that changes its receiver, in a module that imports, where a
        // name may be something the prelude does not know.
        (
            "module m\nuse std.other.{Thing}\nfn make() { [1] }\nfn main() { make().push(2) }",
            "must be called on a variable",
        ),
        (
            "module m\nfn main() { [1, \"a\"].sorted() }",
            "cannot order",
        ),
        (
            "module m\nfn call(s) { s.nope() }\nfn main() { call(\"abc\") }",
            "not a method of Str",
        ),
        (
            "module m\nfn main() { \"abc\".split() }",
            "expects 1 argument",
        ),
    ];
    for (src, expected) in cases {
        let err = try_run(src).expect_err(src);
        assert!(
            err.to_string().contains(expected),
            "{src}\nexpected `{expected}` in: {err}"
        );
    }
}

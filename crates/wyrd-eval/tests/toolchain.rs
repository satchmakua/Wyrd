//! The toolchain as pure functions: `wyrd.check`, `wyrd.run`, and `wyrd.hash`, called
//! from Wyrd.

use wyrd_eval::{run_in_world, NoWorld, RunConfig, Value};
use wyrd_syntax::parse;

/// Run `main` of `src`, which receives `program` (the text under test) as a literal.
fn call(body: &str, program: &str) -> Value {
    let quoted = serde_json::to_string(program).unwrap();
    let src = format!("module harness\nfn main() {{\n    let program = {quoted}\n    {body}\n}}\n");
    let parsed = parse(&src);
    assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
    run_in_world(&parsed.module, "main", RunConfig::default(), &mut NoWorld)
        .expect("the harness runs")
        .value
}

#[test]
fn check_reports_each_diagnostic_with_its_place_and_repair() {
    let broken = "module m\nfn main() {\n    let total = 0\n    total = 1\n}\n";
    let report = call("wyrd.check(program)", broken);
    let json = serde_json::to_value(&report).unwrap();
    let text = json.to_string();
    assert!(text.contains("W0204"), "{text}");
    let first = call(
        "wyrd.check(program).get(\"diagnostics\").unwrap().first().unwrap()",
        broken,
    );
    let first = first.to_string();
    assert!(first.contains("\"line\": 4"), "{first}");
    assert!(first.contains("\"replacement\""), "{first}");
    assert_eq!(
        call("wyrd.check(program).get(\"definitions\").unwrap()", broken).to_string(),
        "[\"main\"]"
    );
}

#[test]
fn check_counts_holes_and_a_clean_program_has_no_diagnostics() {
    let holes = "module m\nfn f(x: Int) -> Int = ???\nfn g() -> Int = ???\nfn main() { 1 }\n";
    assert_eq!(
        call("wyrd.check(program).get(\"holes\").unwrap()", holes),
        Value::int(2)
    );
    let clean = "module m\nfn main() { 1 }\n";
    assert_eq!(
        call(
            "wyrd.check(program).get(\"diagnostics\").unwrap().len()",
            clean
        ),
        Value::int(0)
    );
    // Text that does not parse reports its parse diagnostics.
    let report = call("wyrd.check(program)", "module m\nfn main( {").to_string();
    assert!(report.contains("W0100"), "{report}");
}

#[test]
fn run_returns_the_value_and_output_in_a_world_that_grants_nothing() {
    let program = "module m\nfn main() uses { io.print } {\n    io.print(\"hi\")\n    [1, 2].map(fn(x) { x * 10 })\n}\n";
    let result = call("wyrd.run(program, \"main\")", program).to_string();
    assert_eq!(
        result,
        "Ok({\"output\": [\"hi\"], \"value\": \"[10, 20]\"})"
    );

    // A program that does not check does not run.
    let unchecked = call(
        "wyrd.run(program, \"main\")",
        "module m\nfn main() { nope() }\n",
    );
    assert!(
        unchecked.to_string().starts_with("Err(\"it does not check"),
        "{unchecked}"
    );

    // Nothing is granted: a program that asks for a filesystem does not start.
    let wants_files =
        "module m\nfn main(fs: Fs) uses { io.fs.read } { fs.read(\"/etc/passwd\") }\n";
    let refused = call("wyrd.run(program, \"main\")", wants_files).to_string();
    assert!(refused.contains("not granted"), "{refused}");

    // A program that never ends is stopped at its step budget.
    let forever = "module m\nfn main() {\n    var i = 0\n    while true { i += 1 }\n}\n";
    let stopped = call("wyrd.run(program, \"main\")", forever).to_string();
    assert!(stopped.contains("budget"), "{stopped}");
}

#[test]
fn the_toolchain_functions_perform_no_effect() {
    let src = "module harness\nfn main() {\n    wyrd.check(\"module m\").get(\"holes\")\n    wyrd.hash(\"m\")\n}\n";
    let parsed = parse(src);
    let checked = wyrd_check::check_module(&parsed.module);
    assert!(checked.diagnostics.is_empty(), "{:?}", checked.diagnostics);
    assert!(
        checked
            .effects_of("main")
            .is_some_and(|row| row.to_vec().is_empty()),
        "no effect in the row"
    );
}

#[test]
fn hash_names_a_text_as_the_journal_does() {
    // BLAKE3's published vector for "abc", and the store's own name for the same bytes.
    let abc = "6437b3ac38465133ffb63b75273a8db548c558465d79db03fd359c6cd5bd9d85";
    assert_eq!(call("wyrd.hash(program)", "abc"), Value::str(abc));
    assert_eq!(wyrd_store::ContentHash::of(b"abc").to_hex(), abc);
    // Any change to the text is a different name.
    assert_ne!(call("wyrd.hash(program)", "abd"), Value::str(abc));
}

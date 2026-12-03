//! Declassification as the checker sees it (§11.3, M32, ADR-0041): `declassify` from
//! `std.labels` is the operation of the `Declassify` it is given, so its effect, the
//! capability it needs, and its arguments are checked as every operation's are.

use wyrd_check::{check_module, elaborate, needs_elaborating};
use wyrd_syntax::diagnostic::codes;
use wyrd_syntax::{format_module, parse, Diagnostic};

const USE: &str = "module m\n\nuse std.labels.{declassify}\n\n";

fn check(source: &str) -> (wyrd_check::Checked, String) {
    let parsed = parse(source);
    assert!(
        parsed.diagnostics.is_empty(),
        "{source}\n{:#?}",
        parsed.diagnostics
    );
    let elaborated = format_module(&elaborate(&parsed.module));
    (check_module(&parsed.module), elaborated)
}

fn codes_of(diagnostics: &[Diagnostic]) -> Vec<&str> {
    diagnostics.iter().map(|d| d.code).collect()
}

/// `source` with every repair applied, a round at a time, until it checks.
fn converged(source: &str) -> String {
    let mut source = source.to_string();
    for _ in 0..8 {
        let parsed = parse(&source);
        assert!(
            parsed.diagnostics.is_empty(),
            "{source}\n{:#?}",
            parsed.diagnostics
        );
        let diagnostics = check_module(&parsed.module).diagnostics;
        let Some(first) = diagnostics.first() else {
            return source;
        };
        let repair = first
            .repair
            .as_ref()
            .unwrap_or_else(|| panic!("no repair: {first:#?}"));
        source.replace_range(
            repair.span.start as usize..repair.span.end as usize,
            &repair.replacement,
        );
    }
    panic!("the repairs did not converge:\n{source}");
}

#[test]
fn a_declassification_is_charged_as_the_operation_it_stands_for() {
    let source = format!(
        "{USE}fn release(summary: Str, governance: Declassify) -> Str {{\n    \
         declassify(summary, to: {{internal}}, using: governance, reason: \"aggregate, k>=50\")\n}}\n"
    );
    let (checked, elaborated) = check(&source);
    assert!(checked.diagnostics.is_empty(), "{:#?}", checked.diagnostics);
    let row = checked.effects_of("release").expect("a row");
    assert_eq!(row.to_vec(), ["declassify"]);
    assert!(
        elaborated.contains("governance.declassify(summary, {internal}, \"aggregate, k>=50\")"),
        "{elaborated}"
    );
    // The label is a label, not a name the function has to have in scope.
    assert!(!codes_of(&checked.diagnostics).contains(&codes::UNDEFINED_NAME));
    // The operation written out is the same call, with no import.
    let direct = "module m\n\nfn release(summary: Str, governance: Declassify) -> Str {\n    \
                  governance.declassify(summary, {internal}, \"aggregate, k>=50\")\n}\n";
    let (checked, _) = check(direct);
    assert!(checked.diagnostics.is_empty(), "{:#?}", checked.diagnostics);
    assert_eq!(
        checked.effects_of("release").expect("a row").to_vec(),
        ["declassify"]
    );
    assert!(!needs_elaborating(&parse(direct).module));
    assert!(needs_elaborating(&parse(&source).module));
}

#[test]
fn a_row_that_leaves_it_out_and_a_function_with_no_declassify_are_refused() {
    // A declared row is authoritative: it has to say the function declassifies.
    let source = format!(
        "{USE}fn release(summary: Str, d: Declassify) -> Str uses {{}} {{\n    \
         declassify(summary, to: {{}}, using: d, reason: \"public\")\n}}\n"
    );
    let (checked, _) = check(&source);
    assert_eq!(
        codes_of(&checked.diagnostics),
        [codes::EFFECT_NOT_IN_ROW],
        "{:#?}",
        checked.diagnostics
    );
    assert!(converged(&source).contains("uses { declassify }"));
    // Authority arrives as a value: a function that declassifies holds a `Declassify`.
    let source = format!(
        "{USE}fn release(summary: Str) -> Str {{\n    \
         declassify(summary, to: {{}}, reason: \"public\")\n}}\n"
    );
    let (checked, _) = check(&source);
    assert!(
        codes_of(&checked.diagnostics).contains(&codes::CAPABILITY_EXCEEDS_GRANT),
        "{:#?}",
        checked.diagnostics
    );
    assert!(codes_of(&checked.diagnostics).contains(&codes::DECLASSIFY_MALFORMED));
    let fixed = converged(&source);
    assert!(
        fixed.contains("fn release(summary: Str, declassifier: Declassify)"),
        "{fixed}"
    );
    assert!(
        fixed.contains("declassify(summary, to: {}, reason: \"public\", using: declassifier)"),
        "{fixed}"
    );
    // An untyped parameter given as the capability is one, with its type missing.
    let source = format!(
        "{USE}fn release(summary: Str, d) -> Str {{\n    \
         declassify(summary, to: {{}}, using: d, reason: \"public\")\n}}\n"
    );
    assert!(converged(&source).contains("fn release(summary: Str, d: Declassify)"));
}

#[test]
fn the_arguments_are_held_to_the_operations_types() {
    let source = format!(
        "{USE}fn release(summary: Str, d: Declassify) -> Str {{\n    \
         declassify(summary, to: {{internal}}, using: d, reason: 50)\n}}\n"
    );
    let (checked, _) = check(&source);
    assert_eq!(
        codes_of(&checked.diagnostics),
        [codes::MISMATCHED_TYPE],
        "{:#?}",
        checked.diagnostics
    );
    assert!(checked.diagnostics[0].message.contains("Str"));
}

#[test]
fn without_the_import_the_name_means_nothing_and_the_repair_is_the_import() {
    let source = "module m\n\nfn release(summary: Str, d: Declassify) -> Str {\n    \
                  declassify(summary, to: {}, using: d, reason: \"public\")\n}\n";
    let (checked, _) = check(source);
    assert_eq!(
        codes_of(&checked.diagnostics),
        [codes::UNDEFINED_NAME],
        "{:#?}",
        checked.diagnostics
    );
    let repair = checked.diagnostics[0].repair.as_ref().expect("a repair");
    assert_eq!(
        repair.description,
        "import it: `use std.labels.{declassify}`"
    );
    let fixed = converged(source);
    assert!(
        fixed.starts_with("module m\n\nuse std.labels.{declassify}\n\nfn release"),
        "{fixed}"
    );
    // After a `use` that is already there, it goes on the next line.
    let source =
        "module m\n\nuse std.time.{Hour}\n\nfn release(summary: Str, d: Declassify) -> Str {\n    \
                  declassify(summary, to: {}, using: d, reason: \"public\")\n}\n";
    assert!(
        converged(source)
            .starts_with("module m\n\nuse std.time.{Hour}\nuse std.labels.{declassify}\n\nfn"),
        "{}",
        converged(source)
    );
    // A standard module has only what it provides.
    let (checked, _) = check("module m\n\nuse std.labels.{declasify}\n\nfn f() -> Int { 1 }\n");
    assert_eq!(codes_of(&checked.diagnostics), [codes::UNKNOWN_MEMBER]);
    assert!(
        converged("module m\n\nuse std.labels.{declasify}\n\nfn f() -> Int { 1 }\n")
            .contains("use std.labels.{declassify}")
    );
}

#[test]
fn the_north_star_program_still_checks_and_imports_it() {
    let source = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/forecast.wy"
    ));
    let parsed = parse(source);
    assert!(parsed.diagnostics.is_empty(), "{:#?}", parsed.diagnostics);
    assert!(check_module(&parsed.module).diagnostics.is_empty());
    let imports = wyrd_check::imports::Imports::of(&parsed.module);
    let function = imports.get("declassify").expect("the import resolves");
    assert_eq!(function.module, "std.labels");
    assert_eq!(function.capability, "Declassify");
}

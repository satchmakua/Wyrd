//! `wyrd fmt` keeps comments (ADR-0030). They are not in the tree: `format_source` weaves
//! them back into the canonical form from the source, so the tree, every definition's
//! hash, and every diagnostic stay exactly what they were.

use std::fs;
use std::path::{Path, PathBuf};

use wyrd_syntax::{comments, definition_hash, format_module, format_source, parse};

/// Format `source` with its comments.
fn fmt(source: &str) -> String {
    let parsed = parse(source);
    assert!(!parsed.has_errors(), "{source}: {:#?}", parsed.diagnostics);
    format_source(&parsed.module, source)
}

fn texts(source: &str) -> Vec<String> {
    comments(source).into_iter().map(|c| c.text).collect()
}

/// Every Wyrd program in the repository.
fn corpus() -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut found = Vec::new();
    for dir in [
        "examples",
        "examples/flagship",
        "crates/reeve/wyrd",
        "crates/reeve/suites",
        "bench",
    ] {
        let Ok(entries) = fs::read_dir(root.join(dir)) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|e| e == "wy") {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

#[test]
fn every_program_in_the_repository_keeps_every_comment_and_its_tree() {
    let mut formatted = 0;
    let mut kept = 0;
    for path in corpus() {
        let source = fs::read_to_string(&path).unwrap();
        let parsed = parse(&source);
        if parsed.has_errors() {
            continue; // `wyrd fmt` formats only what parses
        }
        let out = format_source(&parsed.module, &source);
        let name = path.display();
        // Every comment, in order, as written.
        assert_eq!(texts(&out), texts(&source), "{name}");
        kept += texts(&source).len();
        // The same program: the same tree, so the same hash for every definition.
        let again = parse(&out);
        assert!(!again.has_errors(), "{name}: {:#?}", again.diagnostics);
        assert_eq!(
            format_module(&again.module),
            format_module(&parsed.module),
            "{name}"
        );
        let hashes = |items: &[wyrd_syntax::ast::Item]| -> Vec<String> {
            items
                .iter()
                .map(|i| definition_hash(i).to_string())
                .collect()
        };
        assert_eq!(
            hashes(&again.module.items),
            hashes(&parsed.module.items),
            "{name}"
        );
        // And canonical: formatting it again changes nothing.
        assert_eq!(format_source(&again.module, &out), out, "{name}");
        formatted += 1;
    }
    println!("{formatted} programs formatted, {kept} comments kept");
    assert!(formatted >= 15, "only {formatted} programs formatted");
    assert!(kept >= 100, "only {kept} comments seen");
}

#[test]
fn without_comments_it_is_the_canonical_form_it_always_was() {
    for path in corpus() {
        let source = fs::read_to_string(&path).unwrap();
        let parsed = parse(&source);
        if parsed.has_errors() {
            continue;
        }
        let bare = format_module(&parsed.module);
        assert!(texts(&bare).is_empty());
        assert_eq!(
            format_source(&parse(&bare).module, &bare),
            bare,
            "{}",
            path.display()
        );
    }
}

#[test]
fn a_comment_stays_where_it_was_written() {
    let source = "\
// A file's header comment, parted from the module line.

module m

// Above a function, directly.
fn f(x: Int) -> Int {
    // Before a statement.
    let y = x + 1 // after it, on its line
    match y {
        // Before an arm.
        0 -> 1, // after the arm
        _ -> y,
        // Before the match's closing brace.
    }
    // Before the block's closing brace.
}

// At the end of the file.
";
    let out = fmt(source);
    assert_eq!(
        out,
        "\
// A file's header comment, parted from the module line.

module m

// Above a function, directly.
fn f(x: Int) -> Int {
    // Before a statement.
    let y = x + 1 // after it, on its line
    match y {
        // Before an arm.
        0 -> 1, // after the arm
        _ -> y,
        // Before the match's closing brace.
    }
    // Before the block's closing brace.
}

// At the end of the file.
"
    );
    assert_eq!(fmt(&out), out);
}

#[test]
fn a_comment_with_no_stop_of_its_own_moves_and_is_not_lost() {
    // Inside a call's arguments: the printer has no stop there, so the comment goes to
    // the next one, before the next statement.
    let source = "\
module m
fn f(a: Int, b: Int) -> Int {
    let total = add(
        a, // the first
        b,
    )
    total
}
fn add(a: Int, b: Int) -> Int {
    a + b
}
";
    let out = fmt(source);
    assert!(
        out.contains("    let total = add(a, b)\n    // the first\n    total\n"),
        "{out}"
    );
    assert_eq!(fmt(&out), out);
}

#[test]
fn a_comment_inside_a_declaration_is_written_before_it() {
    let source = "\
module m
struct Site {
    id: Str, // the station's code
    temp: Float,
}
enum Risk {
    // From the bottom up.
    Low,
    High,
}
";
    let out = fmt(source);
    assert!(
        out.contains("// the station's code\nstruct Site { id: Str, temp: Float }\n"),
        "{out}"
    );
    assert!(
        out.contains("// From the bottom up.\nenum Risk { Low, High }\n"),
        "{out}"
    );
    assert_eq!(fmt(&out), out);
}

#[test]
fn a_comment_in_a_function_literal_keeps_its_body_a_block() {
    let source = "\
module m
fn doubled(xs: List) -> List {
    xs.map(fn(x) {
        // Each, twice.
        x * 2
    })
}
";
    let out = fmt(source);
    assert!(
        out.contains("xs.map(fn(x) {\n        // Each, twice.\n        x * 2\n    })"),
        "{out}"
    );
    assert_eq!(fmt(&out), out);
}

#[test]
fn a_comment_marker_inside_a_string_is_text() {
    let source = "module m\nfn url() -> Str {\n    \"https://example.com\" // the real one\n}\n";
    assert_eq!(texts(source), ["// the real one"]);
    let out = fmt(source);
    assert!(
        out.contains("\"https://example.com\" // the real one\n"),
        "{out}"
    );
}

#[test]
fn comments_between_grouped_uses_keep_the_group() {
    let source = "module m\nuse a.b\n// the second\nuse c.d\n\nfn f() {}\n";
    let out = fmt(source);
    assert_eq!(
        out,
        "module m\n\nuse a.b\n// the second\nuse c.d\n\nfn f() {}\n"
    );
}

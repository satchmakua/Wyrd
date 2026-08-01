//! Integration tests for canonical form (§6.1) and content-addressed definition
//! hashing (§6.2).

use wyrd_syntax::ast::Item;
use wyrd_syntax::{definition_hash, format_module, parse, ContentHash};

/// The canonical example, embedded at compile time.
const EXAMPLE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../examples/forecast.wy"
));

/// Format a source string, asserting it parses cleanly first.
fn fmt(src: &str) -> String {
    let parsed = parse(src);
    assert!(
        !parsed.has_errors(),
        "source should parse cleanly: {:#?}",
        parsed.diagnostics
    );
    format_module(&parsed.module)
}

/// The content hash of the first definition in `src`.
fn def_hash(src: &str) -> ContentHash {
    let parsed = parse(src);
    assert!(!parsed.has_errors(), "{:#?}", parsed.diagnostics);
    let item = parsed
        .module
        .items
        .iter()
        .find(|i| i.is_definition())
        .expect("a definition");
    definition_hash(item)
}

#[test]
fn fmt_is_idempotent_on_the_example() {
    let once = fmt(EXAMPLE);
    let twice = fmt(&once);
    assert_eq!(once, twice, "fmt(fmt(x)) must equal fmt(x)");
}

/// A diverse corpus probing the formatter's round-trip and idempotence across the
/// constructs an adversarial reviewer would attack: precedence and associativity,
/// unary vs postfix, string escapes, generics, clauses, holes, empty declarations,
/// width-driven block wrapping, and `match`.
#[test]
fn fmt_round_trips_and_is_idempotent_across_constructs() {
    let corpus = [
        "module m\nfn f() { a - b - c }",
        "module m\nfn f() { a - (b - c) }",
        "module m\nfn f() { a + b * c - d / e % g }",
        "module m\nfn f() { a == b + c }",
        "module m\nfn f() { (a == b) == c }",
        "module m\nfn f() { a ++ b ++ c }",
        "module m\nfn f() { -a.b().c }",
        "module m\nfn f() { !a == !b }",
        "module m\nfn f() { &mut x.y }",
        "module m\nfn f() { -(a + b) }",
        "module m\nfn f() { f(g(h(x)))? }",
        "module m\nfn f() { w.a.b.c.d }",
        "module m\nfn f() { g(a: 1, b: [1, 2, 3], c: -x) }",
        "module m\nfn f() { match r { Low -> 1, Elevated -> f(x), Err(e) -> g(e) } }",
        "module m\nfn f() { \"a\\tb\\nc\\\"d\\\\e\" }",
        "module m\nfn f() -> Result[A, B[C, D]] uses { io.net, clock } requires x > 0 ensures y == 1 { z }",
        "module m\nstruct S {}",
        "module m\nenum E {}",
        "module m\ntrait T {}",
        "module m\nfn hole() -> T uses { io.net } requires n > 0 = ???",
        "module m\nfn hole2() = ???",
        "module m\nfn empty() {}",
        "module m\nuse a.b\nuse c.d.{E, F}\n\nfn f() { x }",
        "module m\nfn f(a: &T, b: &mut U, self) -> V { a }",
        // Long field list forces the block (one-per-line) rendering.
        "module m\nstruct Big { aa: A, bb: B, cc: C, dd: D, ee: E, ff: F, gg: G, hh: H, ii: I, jj: J, kk: K, ll: L, mm: M, nn: N, oo: O, pp: P, qq: Q, rr: R, ss: S, tt: T }",
    ];
    for src in corpus {
        let once = fmt(src); // asserts clean parse
        let twice = fmt(&once); // asserts the formatted output re-parses cleanly too
        assert_eq!(
            once, twice,
            "not idempotent for: {src}\n--- once ---\n{once}"
        );
    }
}

#[test]
fn fmt_output_reparses_to_the_same_items() {
    let formatted = fmt(EXAMPLE);
    let reparsed = parse(&formatted);
    assert!(!reparsed.has_errors());
    let orig = parse(EXAMPLE).module;
    let kinds_a: Vec<_> = orig.items.iter().map(Item::kind).collect();
    let kinds_b: Vec<_> = reparsed.module.items.iter().map(Item::kind).collect();
    assert_eq!(
        kinds_a, kinds_b,
        "formatting must preserve the item structure"
    );
}

#[test]
fn precedence_is_preserved_with_minimal_parens() {
    // Natural precedence needs no *added* parens around the subexpression.
    let out = fmt("module m\nfn f() { a + b * c }");
    assert!(out.contains("a + b * c"), "got: {out}");
    assert!(!out.contains("(a"), "no parens should be added: {out}");

    // Structure that fights precedence must be parenthesized to round-trip.
    let out = fmt("module m\nfn f() { (a + b) * c }");
    assert!(out.contains("(a + b) * c"), "got: {out}");
}

#[test]
fn strings_are_re_escaped_canonically() {
    // Source contains g("line1\nline2\"q"); the lexer decodes the escapes, and fmt
    // must re-encode them.
    let out = fmt("module m\nfn f() { g(\"line1\\nline2\\\"q\") }");
    assert!(
        out.contains("\"line1\\nline2\\\"q\""),
        "escapes must be canonically re-emitted: {out}"
    );
}

#[test]
fn renaming_a_local_does_not_change_the_hash() {
    let a = def_hash("module m\nfn f(p: T) { let x = g(p)  h(x) }");
    let b = def_hash("module m\nfn f(p: T) { let y = g(p)  h(y) }");
    assert_eq!(a, b, "a local rename must not change the definition hash");
}

#[test]
fn renaming_a_parameter_does_not_change_the_hash() {
    let a = def_hash("module m\nfn f(a: T) -> T { g(a) }");
    let b = def_hash("module m\nfn f(z: T) -> T { g(z) }");
    assert_eq!(
        a, b,
        "a parameter rename must not change the definition hash"
    );
}

#[test]
fn whitespace_only_differences_share_a_hash() {
    let a = def_hash("module m\nfn f() { g(1) }");
    let b = def_hash("module m\nfn    f ( )   {   g( 1 )   }");
    assert_eq!(a, b, "canonicalization erases formatting differences");
}

#[test]
fn a_changed_body_changes_the_hash() {
    let a = def_hash("module m\nfn f(p: T) { h(p) }");
    let b = def_hash("module m\nfn f(p: T) { k(p) }");
    assert_ne!(a, b, "a different free reference is a different definition");
}

#[test]
fn field_selectors_are_not_erased() {
    let a = def_hash("module m\nfn f(p: T) { p.get() }");
    let b = def_hash("module m\nfn f(p: T) { p.put() }");
    assert_ne!(a, b, "`.get` vs `.put` are distinct definitions");
}

#[test]
fn a_free_underscore_name_cannot_collide_with_a_placeholder() {
    // These are DIFFERENT programs: the first uses its parameter, the second uses a
    // free name that happens to be spelled like a generated placeholder. They must
    // not share a hash.
    let uses_param = def_hash("module m\nfn f(a: T) { g(a) }");
    let uses_free = def_hash("module m\nfn f(a: T) { g(_0) }");
    assert_ne!(
        uses_param, uses_free,
        "a free `_0` must never collide with an erased placeholder"
    );
}

#[test]
fn distinct_match_patterns_do_not_collide() {
    // The soundness guarantee: keeping patterns verbatim means two genuinely
    // different programs never share a hash.
    let a = def_hash("module m\nfn f(r: Risk) { match r { Low -> 1, High -> 2 } }");
    let b = def_hash("module m\nfn f(r: Risk) { match r { High -> 1, Low -> 2 } }");
    assert_ne!(a, b, "swapped pattern arms are a different definition");
}

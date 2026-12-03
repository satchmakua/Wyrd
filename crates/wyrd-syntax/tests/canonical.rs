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
        // An explicitly empty effect row must survive formatting (it is authoritative).
        "module m\nfn f() uses {} { g() }",
        "module m\ntrait T { fn a() uses {} }",
        // 3+ chained `?` must not run together into the `???` hole token.
        "module m\nfn f(r: R) { (r??)? }",
        "module m\nfn f(r: R) { ((r??)?)? }",
        // A set of labels, as `declassify`'s `to:` and as its operation's (ADR-0041).
        "module m\nfn f(x: Str, d: Declassify) { declassify(x, to: {internal, pii}, using: d, reason: \"r\") }",
        "module m\nfn f(x: Str, d: Declassify) { d.declassify(x, {}, \"r\") }",
        // A bound on a parameter and on a result (ADR-0042), with a row after it, and
        // on an operation of a capability and a method of a trait.
        "module m\nfn f(a: Str @ {y, x}, b: Int @ {}) -> Str @ {x} uses { io.print } requires b > 0 { a }",
        "module m\nfn hole(a: Str @ {}) -> Str @ {} = ???",
        "module m\ncapability Ledger { fn post(self, entry: Str @ {internal}) -> Str @ {} uses { ledger } }",
        "module m\ntrait Show { fn show(self, text: Str @ {pii}) -> Str @ {pii} }",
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

/// Every M7 construct must survive `fmt` unchanged in meaning and be a fixed point
/// of it: control flow, assignment, records, `var` bindings, unit, and the
/// multi-arm `match` / `handle` layouts.
#[test]
fn fmt_round_trips_the_control_flow_and_data_constructs() {
    let corpus = [
        "module m\nfn f(n: Int) { if n > 0 { 1 } else if n < 0 { -1 } else { 0 } }",
        "module m\nfn f() { if a && b || !c { g() } }",
        "module m\nfn f() { var i = 0 while i < 10 { i += 1 if i == 3 { continue } if i == 7 { break } } i }",
        "module m\nfn f(xs: List) { var total = 0 for x in xs { total += x } total }",
        "module m\nfn f(var n: Int, xs: List) { for var x in xs { x -= 1 n = x } n }",
        "module m\nfn f(n: Int) { if n == 0 { return } return n * 2 }",
        "module m\nfn f() { let p = Point { x: 1, y: 2 } p.x = 3 p }",
        "module m\nfn f() { if (Point { x: 1 }) == p { 1 } }",
        "module m\nfn f() { let e = Empty {} e }",
        "module m\nfn f() { let v = { let a = 1 a + 1 } v }",
        "module m\nfn f() { Ok(()) }",
        "module m\nfn f(r: R) { match r { Ok(()) -> true, Err(e) -> false } }",
        "module m\nfn f(b: Bool) { match b { true -> 1, false -> 0 } }",
        "module m\nfn f() { handle g() { clock.now() -> resume(1), random.next_int(n) -> 4 } }",
        "module m\nfn f(xs: List) { for x in xs { match x { 0 -> break, _ -> continue } } }",
        // A block-like expression that is only a left operand keeps its parentheses.
        "module m
fn f(c: Bool) { (if c { 1 } else { 2 }) - 1 }",
        "module m
fn f(x: Int) { g() (match x { _ -> [1] }) ++ [2] }",
        "module m
fn f(x: Int) { match x { _ -> 1 } + 1 }",
    ];
    for src in corpus {
        let once = fmt(src);
        let twice = fmt(&once);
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
fn a_declared_type_is_part_of_the_definition_and_a_rename_still_is_not() {
    // ADR-0027: a `let` that states its type is a different definition from one that
    // does not; renaming the local keeps the hash, as it does without a type.
    let typed = def_hash("module m\nfn f(p: T) { let x: Int = g(p)  h(x) }");
    let renamed = def_hash("module m\nfn f(p: T) { let y: Int = g(p)  h(y) }");
    let untyped = def_hash("module m\nfn f(p: T) { let x = g(p)  h(x) }");
    assert_eq!(typed, renamed);
    assert_ne!(typed, untyped);
    // A hole in a body is part of what is hashed, like any expression.
    let hole = def_hash("module m\nfn f(p: T) -> Int { match p { Some(n) -> n, None -> ??? } }");
    let zero = def_hash("module m\nfn f(p: T) -> Int { match p { Some(n) -> n, None -> 0 } }");
    assert_ne!(hole, zero);
}

#[test]
fn a_bound_is_printed_after_its_type_and_is_part_of_the_definition() {
    // ADR-0042: written back as a field writes its labels, in the order written. An
    // empty one is kept: it says the value carries no label, which no bound does not.
    let out = fmt("module m\nfn f(a: Str@{y,x}, b: Int)->Str@{} { a }");
    assert_eq!(
        out,
        "module m\n\nfn f(a: Str @ {y, x}, b: Int) -> Str @ {} {\n    a\n}\n"
    );
    assert_eq!(fmt(&out), out, "the canonical form is a fixed point");
    let parsed = parse(&out);
    let Item::Fn { sig, .. } = &parsed.module.items[0] else {
        panic!("expected a fn");
    };
    assert!(sig.params[0].bound.is_some() && sig.params[1].bound.is_none());
    assert!(sig.gives.as_ref().is_some_and(|b| b.labels.is_empty()));

    // A bound is part of what a definition says: adding one, emptying one and changing
    // one make three definitions. Renaming the parameter it is on makes no new one.
    let none = def_hash("module m\nfn f(a: Str) -> Str { a }");
    let empty = def_hash("module m\nfn f(a: Str @ {}) -> Str { a }");
    let one = def_hash("module m\nfn f(a: Str @ {x}) -> Str { a }");
    let renamed = def_hash("module m\nfn f(z: Str @ {x}) -> Str { z }");
    let given = def_hash("module m\nfn f(a: Str) -> Str @ {x} { a }");
    assert_ne!(none, empty);
    assert_ne!(empty, one);
    assert_eq!(one, renamed);
    assert_ne!(none, given);
    assert_ne!(one, given);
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
fn an_explicit_empty_effect_row_survives_formatting() {
    // `uses {}` declares "performs nothing" and is authoritative to the checker.
    // Dropping it would silently turn a *declared* row into an *inferred* one.
    let out = fmt("module m\nfn f() uses {} { g() }");
    assert!(out.contains("uses {}"), "empty row must be emitted: {out}");

    let sig_is_annotated = |src: &str| {
        let parsed = parse(src);
        let Item::Fn { sig, .. } = &parsed.module.items[0] else {
            panic!("expected a fn");
        };
        sig.is_effect_annotated()
    };
    assert!(sig_is_annotated("module m\nfn f() uses {} { g() }"));
    assert!(
        sig_is_annotated(&out),
        "the formatted output must re-parse as still annotated"
    );
}

#[test]
fn an_explicit_empty_row_is_a_distinct_definition() {
    // The hash must distinguish a *declared-pure* function from an unannotated one:
    // they behave differently under the effect checker.
    let declared_pure = def_hash("module m\nfn f() uses {} { g() }");
    let unannotated = def_hash("module m\nfn f() { g() }");
    assert_ne!(
        declared_pure, unannotated,
        "`uses {{}}` is part of the definition's content"
    );
}

#[test]
fn chained_try_reparses() {
    // `x???` would lex as the hole token; the formatter must parenthesize instead.
    let out = fmt("module m\nfn f(r: R) { (r??)? }");
    assert!(!out.contains("???"), "must not emit a hole token: {out}");
    let reparsed = parse(&out);
    assert!(
        !reparsed.has_errors(),
        "formatted output must re-parse: {out}\n{:#?}",
        reparsed.diagnostics
    );
}

#[test]
fn match_arm_bindings_shadow_enclosing_locals() {
    // Two DIFFERENT programs: the first arm yields the payload bound by `Ok(x)`; the
    // second yields the parameter and discards the payload. They must not collide.
    let yields_payload = def_hash("module m\nfn f(x: Int) -> Int { match g() { Ok(x) -> x } }");
    let yields_param = def_hash("module m\nfn f(p: Int) -> Int { match g() { Ok(x) -> p } }");
    assert_ne!(
        yields_payload, yields_param,
        "an arm binding must shadow the enclosing parameter"
    );
}

#[test]
fn renaming_a_param_shadowed_by_a_pattern_keeps_the_hash() {
    // The dual symptom: a pure parameter rename must not change the hash, even when a
    // match arm's pattern shadows that parameter's name.
    let a = def_hash("module m\nfn f(v: Int) -> Int { match g() { Ok(v) -> v } }");
    let b = def_hash("module m\nfn f(q: Int) -> Int { match g() { Ok(v) -> v } }");
    assert_eq!(a, b, "a parameter rename must not change the hash");
}

#[test]
fn distinct_match_patterns_do_not_collide() {
    // The soundness guarantee: keeping patterns verbatim means two genuinely
    // different programs never share a hash.
    let a = def_hash("module m\nfn f(r: Risk) { match r { Low -> 1, High -> 2 } }");
    let b = def_hash("module m\nfn f(r: Risk) { match r { High -> 1, Low -> 2 } }");
    assert_ne!(a, b, "swapped pattern arms are a different definition");
}

/// Function literals: the one-expression body stays on its line, a longer body is a
/// block, and the result is a fixed point of `fmt`.
#[test]
fn fmt_round_trips_function_literals() {
    let corpus = [
        "module m\nfn f(xs: List) { xs.map(fn(x) { x * 2 }) }",
        "module m\nfn f() { let add = fn(a: Int, b: Int) -> Int { a + b } add(1, 2) }",
        "module m\nfn f() { fn(var x) { x += 1 x } }",
        "module m\nfn f() { fn() { 1 }() }",
        "module m\nfn f(xs: List) { xs.map(fn(x) { let y = x * 2 y + 1 }) }",
        "module m\nfn f(xs: List) { xs.filter(fn(x) { if x > 0 { true } else { false } }) }",
    ];
    for src in corpus {
        let once = fmt(src);
        let twice = fmt(&once);
        assert_eq!(
            once, twice,
            "not idempotent for: {src}\n--- once ---\n{once}"
        );
    }
    assert!(fmt(corpus[0]).contains("xs.map(fn(x) { x * 2 })"));
}

#[test]
fn renaming_a_function_literals_parameter_keeps_the_hash() {
    let a = def_hash("module m\nfn f(xs: List) { xs.map(fn(x) { x * 2 }) }");
    let b = def_hash("module m\nfn f(xs: List) { xs.map(fn(item) { item * 2 }) }");
    let c = def_hash("module m\nfn f(xs: List) { xs.map(fn(x) { x * 3 }) }");
    assert_eq!(a, b, "a parameter's name is not part of the definition");
    assert_ne!(a, c, "the body is");
}

#[test]
fn a_literal_keeps_its_row_through_fmt_and_its_hash_names_it() {
    let src = "module m\nfn f(xs: List) -> List uses { io.print } {\n    xs.map(fn(x: Int) -> Int uses { io.print } {\n        io.print(x.to_str())\n        x\n    })\n}\n";
    let once = fmt(src);
    assert!(
        once.contains("fn(x: Int) -> Int uses { io.print } {"),
        "{once}"
    );
    assert_eq!(fmt(&once), once, "idempotent");
    let empty = src.replace("-> Int uses { io.print } {", "-> Int uses {} {");
    assert!(fmt(&empty).contains("uses {} {"), "an empty row survives");
    // The row is part of the definition: a literal without one hashes differently.
    let bare = src.replace(" uses { io.print } {\n        io", " {\n        io");
    assert_ne!(def_hash(src), def_hash(&bare));
}

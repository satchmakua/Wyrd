//! Integration tests for the parser against real Wyrd surface syntax.

use wyrd_syntax::ast::{BinOp, Expr, FnBody, Item, Stmt, Type};
use wyrd_syntax::diagnostic::codes;
use wyrd_syntax::parse;

/// The canonical example, embedded at compile time (cwd-independent).
const EXAMPLE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../examples/forecast.wy"
));

/// Parse a source that must be clean, returning the tail expression of the first
/// function's block body — the harness for expression-shape tests.
fn body_tail(src: &str) -> Expr {
    let parsed = parse(src);
    assert!(
        !parsed.has_errors(),
        "unexpected diagnostics: {:#?}",
        parsed.diagnostics
    );
    let item = parsed.module.items.into_iter().next().expect("one item");
    let Item::Fn {
        body: FnBody::Block { block },
        ..
    } = item
    else {
        panic!("expected a fn with a block body");
    };
    *block.tail.expect("block should have a tail expression")
}

#[test]
fn parses_the_canonical_example_cleanly() {
    let parsed = parse(EXAMPLE);
    assert!(
        !parsed.has_errors(),
        "the canonical example must parse with no diagnostics: {:#?}",
        parsed.diagnostics
    );
    let m = parsed.module;
    assert_eq!(m.name.dotted(), "forecast.core");

    let kinds: Vec<_> = m.items.iter().map(Item::kind).collect();
    assert_eq!(
        kinds,
        ["use", "use", "use", "use", "use", "struct", "enum", "trait", "fn", "fn"]
    );
    let names: Vec<_> = m.items.iter().filter_map(Item::name).collect();
    assert_eq!(names, ["Site", "Risk", "Assess", "fetch_obs", "main"]);
}

#[test]
fn struct_field_carries_a_label_annotation() {
    let m = parse("module m\nstruct Site { id: SiteId, name: String @ {internal} }").module;
    let Item::Struct { fields, .. } = &m.items[0] else {
        panic!("expected a struct");
    };
    assert_eq!(fields.len(), 2);
    assert_eq!(fields[1].name.text, "name");
    let labels: Vec<_> = fields[1].labels.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(labels, ["internal"]);
}

/// The arguments of the call a function's body ends with.
fn tail_args(src: &str) -> Vec<wyrd_syntax::ast::Arg> {
    let Expr::Call { args, .. } = body_tail(src) else {
        panic!("expected a call");
    };
    args
}

/// The names in a set of labels, or `None` for any other expression.
fn label_names(expr: &Expr) -> Option<Vec<&str>> {
    match expr {
        Expr::Labels { labels, .. } => Some(labels.iter().map(|l| l.text.as_str()).collect()),
        _ => None,
    }
}

#[test]
fn a_set_of_labels_is_read_as_the_to_of_a_declassification() {
    // As §11.3 writes it: the labels the result keeps, as a field writes its own.
    let args = tail_args(
        "module m\nfn f(x: Str, d: Declassify) { \
         declassify(x, to: {internal, pii}, using: d, reason: \"aggregate, k>=50\") }",
    );
    assert_eq!(args.len(), 4);
    assert_eq!(label_names(&args[1].value), Some(vec!["internal", "pii"]));
    assert_eq!(args[1].name.as_ref().map(|n| n.text.as_str()), Some("to"));
    // One label, none, and a comma after the last.
    for (written, names) in [
        ("{internal}", vec!["internal"]),
        ("{}", vec![]),
        ("{internal, pii,}", vec!["internal", "pii"]),
    ] {
        let src = format!(
            "module m\nfn f(x: Str, d: Declassify) {{ \
             declassify(x, to: {written}, using: d, reason: \"r\") }}"
        );
        assert_eq!(
            label_names(&tail_args(&src)[1].value),
            Some(names),
            "{written}"
        );
    }
    // The operation it stands for takes the set in the same place, with no name.
    let args =
        tail_args("module m\nfn f(x: Str, d: Declassify) { d.declassify(x, {internal}, \"r\") }");
    assert_eq!(label_names(&args[1].value), Some(vec!["internal"]));
}

#[test]
fn braces_open_a_block_everywhere_else() {
    // The value declassified, and any argument of any other call.
    let args = tail_args(
        "module m\nfn f(x: Str, d: Declassify) { \
         declassify({ x }, to: {}, using: { d }, reason: \"r\") }",
    );
    assert!(matches!(args[0].value, Expr::Block { .. }));
    assert!(matches!(args[2].value, Expr::Block { .. }));
    let args = tail_args("module m\nfn f(x: Str) { send(x, to: { x }) }");
    assert!(matches!(args[1].value, Expr::Block { .. }));
    // A block that goes on is a block: only a set that is the whole argument is one.
    let args = tail_args(
        "module m\nfn f(x: Str, d: Declassify) { \
         declassify(x, to: { x }.len(), using: d, reason: \"r\") }",
    );
    assert!(label_names(&args[1].value).is_none());
    // Two names in braces are still not an expression anywhere else.
    let parsed = parse("module m\nfn f(a: Int, b: Int) { g(x: {a, b}) }");
    assert!(parsed
        .diagnostics
        .iter()
        .any(|d| d.code == codes::UNEXPECTED));
}

#[test]
fn fn_signature_captures_effects_generics_and_refs() {
    let src = "module m\n\
        fn fetch(site: Site, api: &Net) -> Result[Observation, NetError]\n\
        uses { io.net } requires site.id.valid() { Observation.parse(api) }";
    let m = parse(src).module;
    let Item::Fn { sig, .. } = &m.items[0] else {
        panic!("expected a fn");
    };
    // Effect row.
    assert_eq!(sig.uses.len(), 1);
    assert_eq!(sig.uses[0].dotted(), "io.net");
    // Precondition.
    assert_eq!(sig.requires.len(), 1);
    // Generic return type with two arguments.
    let Some(Type::Named { path, args, .. }) = &sig.ret else {
        panic!("expected a named return type");
    };
    assert_eq!(path.dotted(), "Result");
    assert_eq!(args.len(), 2);
    // `api: &Net` is a reference type.
    assert!(matches!(sig.params[1].ty, Some(Type::Ref { .. })));
}

#[test]
fn multi_effect_row_parses() {
    let m = parse("module m\nfn f() uses { io.net, clock } { x }").module;
    let Item::Fn { sig, .. } = &m.items[0] else {
        panic!();
    };
    let effects: Vec<_> = sig
        .uses
        .iter()
        .map(wyrd_syntax::ast::Path::dotted)
        .collect();
    assert_eq!(effects, ["io.net", "clock"]);
}

#[test]
fn a_let_may_declare_its_type() {
    // ADR-0027: `let` and `var` take a declared type; a `let` without one is the same
    // tree as before.
    let src = "module m\nfn f(points: List[Point]) -> Int {\n    var best: Point = first(points)\n    let n: List[Int] = [1]\n    let plain = 2\n    plain\n}";
    let parsed = parse(src);
    assert!(!parsed.has_errors(), "{:#?}", parsed.diagnostics);
    let Item::Fn {
        body: FnBody::Block { block },
        ..
    } = &parsed.module.items[0]
    else {
        panic!("a function");
    };
    let declared: Vec<Option<String>> = block
        .stmts
        .iter()
        .map(|stmt| match stmt {
            Stmt::Let { ty, .. } => ty.as_ref().map(|ty| match ty {
                Type::Named { path, args, .. } => format!("{}/{}", path.dotted(), args.len()),
                Type::Ref { .. } => "ref".to_string(),
            }),
            _ => panic!("a let"),
        })
        .collect();
    assert_eq!(
        declared,
        [
            Some("Point/0".to_string()),
            Some("List/1".to_string()),
            None
        ]
    );
    // The canonical form keeps the type, and reads back the same.
    let formatted = wyrd_syntax::format_module(&parsed.module);
    assert!(
        formatted.contains("    var best: Point = first(points)\n"),
        "{formatted}"
    );
    assert!(
        formatted.contains("    let n: List[Int] = [1]\n"),
        "{formatted}"
    );
    assert_eq!(
        wyrd_syntax::format_module(&parse(&formatted).module),
        formatted
    );
}

#[test]
fn rusts_let_mut_with_a_type_is_one_repair_to_var() {
    // The fifth G1 run's finding: this cascaded (`W0100`, `W0101`) before a `let` could
    // declare its type. Now each habit is one repair, and the type stays.
    let src = "module m\nfn f(points: List[Point]) -> Point {\n    let mut best: Point = points[0];\n    best\n}";
    let parsed = parse(src);
    let codes_found: Vec<&str> = parsed.diagnostics.iter().map(|d| d.code).collect();
    assert_eq!(
        codes_found,
        [
            codes::FOREIGN_SYNTAX,
            codes::FOREIGN_SYNTAX,
            codes::FOREIGN_SYNTAX
        ],
        "{:#?}",
        parsed.diagnostics
    );
    assert!(parsed.is_whole());
    let repair = parsed.diagnostics[0].repair.as_ref().expect("a repair");
    assert_eq!(repair.replacement, "var");
}

#[test]
fn a_hole_is_an_expression_too() {
    // `???` in a body (M26): an arm a repair adds for a case a `match` lacks.
    let tail = body_tail("module m\nfn f(o) -> Int { match o { Some(n) -> n, None -> ??? } }");
    let Expr::Match { arms, .. } = tail else {
        panic!("a match");
    };
    assert!(matches!(arms[1].body, Expr::Hole { .. }));
    // `= ???` is still a function declared a hole, not a body that is one.
    let m = parse("module m\nfn f() -> Int = ???").module;
    let Item::Fn { body, .. } = &m.items[0] else {
        panic!();
    };
    assert!(matches!(body, FnBody::Hole { .. }));
}

#[test]
fn hole_body_is_recognized() {
    let src = "module m\n\
        fn dedupe(batch: List[Customer]) -> Report uses { io.fs.read } \
        requires batch.len() > 0 = ???";
    let m = parse(src).module;
    let Item::Fn { body, .. } = &m.items[0] else {
        panic!();
    };
    assert!(matches!(body, FnBody::Hole { .. }));
}

#[test]
fn trait_method_is_a_bare_signature() {
    let m = parse("module m\ntrait Assess { fn assess(self, obs: Observation) -> Risk }").module;
    let Item::Trait { methods, .. } = &m.items[0] else {
        panic!();
    };
    assert_eq!(methods.len(), 1);
    assert_eq!(methods[0].name.text, "assess");
    assert_eq!(methods[0].params.len(), 2);
}

#[test]
fn multiplication_binds_tighter_than_addition() {
    let e = body_tail("module m\nfn f() { a + b * c }");
    let Expr::Binary {
        op: BinOp::Add,
        rhs,
        ..
    } = e
    else {
        panic!("expected `+` at the root");
    };
    assert!(
        matches!(*rhs, Expr::Binary { op: BinOp::Mul, .. }),
        "right side should be the `*` subtree"
    );
}

#[test]
fn postfix_call_field_and_try_chain() {
    // `api.get(url)?` → Try(Call(Field(api, get), [url]))
    let e = body_tail("module m\nfn f() { api.get(url)? }");
    let Expr::Try { expr, .. } = e else {
        panic!("expected a `?` at the root, got {e:?}");
    };
    let Expr::Call { callee, args, .. } = *expr else {
        panic!("expected a call under `?`");
    };
    assert_eq!(args.len(), 1);
    assert!(matches!(*callee, Expr::Field { .. }));
}

#[test]
fn named_and_positional_call_arguments() {
    let e = body_tail("module m\nfn f() { conf.narrow(hosts: [x], 3) }");
    let Expr::Call { args, .. } = e else {
        panic!("expected a call");
    };
    assert_eq!(args.len(), 2);
    assert_eq!(
        args[0].name.as_ref().map(|n| n.text.as_str()),
        Some("hosts")
    );
    assert!(args[1].name.is_none(), "second arg is positional");
}

#[test]
fn match_expression_arms() {
    let e = body_tail("module m\nfn f() { match g(x) { Ok(v) -> a(v) Err(e) -> b(e) } }");
    let Expr::Match { arms, .. } = e else {
        panic!("expected a match, got {e:?}");
    };
    assert_eq!(arms.len(), 2);
}

#[test]
fn missing_brace_reports_a_repair() {
    // A struct with no closing brace — the "truncated file" case.
    let parsed = parse("module m\nstruct Site { id: SiteId ");
    assert!(parsed.has_errors());
    let diag = parsed
        .diagnostics
        .iter()
        .find(|d| d.code == codes::EXPECTED)
        .expect("a W0100 expected-token diagnostic");
    let repair = diag.repair.as_ref().expect("repair law: must carry a fix");
    assert_eq!(repair.replacement, "}");
}

#[test]
fn recovers_from_a_bad_item_and_keeps_parsing() {
    // Garbage at item level, then a valid fn: the fn must still be parsed.
    let parsed = parse("module m\n@ @ @\nfn ok() { x }");
    assert!(parsed.has_errors());
    assert!(
        parsed.module.items.iter().any(|i| i.name() == Some("ok")),
        "parser should recover past the garbage and parse `ok`"
    );
}

#[test]
fn deeply_nested_input_terminates_without_a_stack_overflow() {
    // Pathological nesting must bail gracefully, never abort with a stack overflow
    // (a fatal, uncatchable crash). Covers the expression, list, prefix, and type
    // recursion cycles. 20_000 levels is far past the parser's depth limit.
    for opener in ["(", "[", "!", "&"] {
        let src = format!("module m\nfn f() {{ {} }}", opener.repeat(20_000));
        let parsed = parse(&src);
        assert!(
            parsed.diagnostics.iter().any(|d| d.code == codes::TOO_DEEP),
            "expected a W0102 too-deep diagnostic for `{opener}` * N"
        );
    }
    // A nested generic type hits the same guard via `type_`.
    let ty = format!("module m\nfn f(x: {}) {{ x }}", "R[".repeat(20_000));
    assert!(parse(&ty)
        .diagnostics
        .iter()
        .any(|d| d.code == codes::TOO_DEEP));
}

#[test]
fn non_tail_statement_span_covers_the_whole_expression() {
    // `alpha.beta` is a non-tail expression statement; `omega` is the tail. The
    // statement's span must cover the whole expression, not just its last token.
    let src = "module m\nfn f() { alpha.beta omega }";
    let parsed = parse(src);
    assert!(!parsed.has_errors(), "{:#?}", parsed.diagnostics);
    let Item::Fn {
        body: FnBody::Block { block },
        ..
    } = &parsed.module.items[0]
    else {
        panic!("expected a fn with a block body");
    };
    let Stmt::Expr { span, .. } = &block.stmts[0] else {
        panic!("first statement should be an expression statement");
    };
    assert_eq!(span.slice(src), "alpha.beta");
}

/// The statements of the first function's block body.
fn body_stmts(src: &str) -> (Vec<Stmt>, Option<Box<Expr>>) {
    let parsed = parse(src);
    assert!(!parsed.has_errors(), "{:#?}", parsed.diagnostics);
    let Some(Item::Fn {
        body: FnBody::Block { block },
        ..
    }) = parsed.module.items.into_iter().next()
    else {
        panic!("expected a fn with a block body");
    };
    (block.stmts, block.tail)
}

#[test]
fn a_paren_that_starts_a_line_starts_a_new_statement() {
    // Statements have no terminator, so without this rule the second line would be
    // read as a call on the first line's value: `log(x)(a).run()`.
    let (stmts, tail) = body_stmts("module m\nfn f() {\n    log(x)\n    (a).run()\n}");
    assert_eq!(stmts.len(), 1, "two statements, not one call: {stmts:#?}");
    let Some(tail) = tail else {
        panic!("the parenthesized line is the tail")
    };
    let Expr::Call { callee, .. } = *tail else {
        panic!("tail should be the `.run()` call")
    };
    assert!(matches!(*callee, Expr::Field { .. }));

    // On the same line, a `(` still calls.
    let tail = body_tail("module m\nfn f() { g (1) }");
    assert!(matches!(tail, Expr::Call { .. }), "{tail:#?}");
}

#[test]
fn var_marks_a_parameter_or_loop_variable_mutable() {
    let parsed = parse("module m\nfn f(var n: Int, m: Int) { for var x in xs { x } }");
    assert!(!parsed.has_errors(), "{:#?}", parsed.diagnostics);
    let Item::Fn { sig, body, .. } = &parsed.module.items[0] else {
        panic!("expected a fn");
    };
    assert!(sig.params[0].mutable && !sig.params[1].mutable);
    let FnBody::Block { block } = body else {
        panic!("expected a block body")
    };
    let Some(Expr::For { mutable, var, .. }) = block.tail.as_deref() else {
        panic!("expected a for loop")
    };
    assert!(*mutable);
    assert_eq!(var.text, "x");
}

#[test]
fn a_block_like_expression_ends_the_statement_it_begins() {
    // `-1` on the line after a loop is a new statement, not a subtraction.
    let (stmts, tail) =
        body_stmts("module m\nfn f(xs: List) {\n    for x in xs { g(x) }\n    -1\n}");
    assert_eq!(stmts.len(), 1, "{stmts:#?}");
    assert!(
        matches!(tail.as_deref(), Some(Expr::Unary { .. })),
        "{tail:#?}"
    );

    // An operator that cannot begin a statement still continues the expression.
    let tail = body_tail("module m\nfn f(x: Int) { match x { _ -> 1 } + 1 }");
    assert!(matches!(tail, Expr::Binary { .. }), "{tail:#?}");

    // In operand position the same tokens still combine.
    let tail = body_tail("module m\nfn f(c: Bool) { let x = if c { 1 } else { 2 } - 1  x }");
    assert!(matches!(tail, Expr::Name { .. }));
}

/// Parse `src`, expect exactly one foreign-syntax diagnostic, apply its repair, and
/// require the result to parse with no diagnostics at all.
fn repair_foreign(src: &str) -> String {
    let parsed = parse(src);
    assert_eq!(
        parsed.diagnostics.len(),
        1,
        "one habit, one diagnostic — no cascade: {:#?}",
        parsed.diagnostics
    );
    let diag = &parsed.diagnostics[0];
    assert_eq!(diag.code, "W0104", "{diag:#?}");
    let repair = diag.repair.as_ref().expect("repair law");
    let (start, end) = (repair.span.start as usize, repair.span.end as usize);
    let fixed = format!("{}{}{}", &src[..start], repair.replacement, &src[end..]);
    let again = parse(&fixed);
    assert!(
        !again.has_errors(),
        "the repaired source must parse cleanly:\n{fixed}\n{:#?}",
        again.diagnostics
    );
    fixed
}

#[test]
fn let_mut_is_read_as_var_and_repaired_to_it() {
    let fixed = repair_foreign("module m\nfn f() { let mut x = 0\n x += 1\n x }");
    assert!(fixed.contains("{ var x = 0"), "{fixed}");
    let fixed = repair_foreign("module m\nfn f() { var mut x = 0\n x }");
    assert!(fixed.contains("{ var x = 0"), "{fixed}");
    // Read as `var`: the binding the parser builds is mutable.
    let parsed = parse("module m\nfn f() { let mut x = 0\n x }");
    let Item::Fn {
        body: FnBody::Block { block },
        ..
    } = &parsed.module.items[0]
    else {
        panic!("expected a fn with a block body");
    };
    assert!(matches!(block.stmts[0], Stmt::Let { mutable: true, .. }));
}

#[test]
fn a_fat_arrow_is_an_arms_arrow() {
    // ADR-0016: `=>` and `->` are one arrow, in a `match` arm and a `handle` arm. The
    // two spellings are the same length, so even the spans agree.
    for (fat, thin) in [
        (
            "module m\nfn f(x) { match x { Some(v) => v, _ => 0 } }",
            "module m\nfn f(x) { match x { Some(v) -> v, _ -> 0 } }",
        ),
        (
            "module m\nfn f(g) { handle g() { random.next_int(n) => resume(4) } }",
            "module m\nfn f(g) { handle g() { random.next_int(n) -> resume(4) } }",
        ),
    ] {
        let parsed = parse(fat);
        assert!(!parsed.has_errors(), "{:#?}", parsed.diagnostics);
        assert_eq!(parsed.module, parse(thin).module);
        // The canonical form writes `->`.
        let formatted = wyrd_syntax::format_module(&parsed.module);
        assert!(!formatted.contains("=>"), "{formatted}");
    }
}

#[test]
fn a_double_colon_path_separator_is_read_as_a_dot() {
    let fixed = repair_foreign("module m\nfn f() { Map::new() }");
    assert!(fixed.contains("Map.new()"), "{fixed}");
    let fixed = repair_foreign("module m\nfn f(r) { match r { Risk::Low -> 1, _ -> 2 } }");
    assert!(fixed.contains("Risk.Low -> 1"), "{fixed}");
    let fixed = repair_foreign("module m\nuse std::net\nfn f() { 1 }");
    assert!(fixed.contains("use std.net"), "{fixed}");
}

#[test]
fn a_map_literal_is_rewritten_as_map_from() {
    let fixed = repair_foreign("module m\nfn f() { let m = {\"a\": 1, \"b\": 2}\n m }");
    assert!(
        fixed.contains(r#"let m = Map.from([["a", 1], ["b", 2]])"#),
        "{fixed}"
    );
    let fixed = repair_foreign("module m\nfn f() { {a: 1} }");
    assert!(fixed.contains(r#"Map.from([["a", 1]])"#), "{fixed}");
    // An empty `{}` is still the empty block.
    assert!(!parse("module m\nfn f() { {} }").has_errors());
}

#[test]
fn import_is_deleted_for_the_prelude_and_read_as_use_otherwise() {
    let fixed = repair_foreign("module m\nimport json\nfn f() { json.parse(\"1\") }");
    assert!(!fixed.contains("import"), "{fixed}");
    let fixed = repair_foreign("module m\nfrom std.net import Net, Url\nfn f() { 1 }");
    assert!(fixed.contains("use std.net.{Net, Url}"), "{fixed}");
    let fixed = repair_foreign("module m\nimport std.net\nfn f() { 1 }");
    assert!(fixed.contains("use std.net\n"), "{fixed}");
}

#[test]
fn other_languages_function_literals_are_read_as_wyrds() {
    let cases = [
        ("xs.map(|x| x * 2)", "xs.map(fn(x) { x * 2 })"),
        ("xs.map(|a, b| a + b)", "xs.map(fn(a, b) { a + b })"),
        ("f(|| 0)", "f(fn() { 0 })"),
        ("xs.map(x => x * 2)", "xs.map(fn(x) { x * 2 })"),
        ("xs.map((a, b) => a + b)", "xs.map(fn(a, b) { a + b })"),
        ("f(() => 1)", "f(fn() { 1 })"),
        ("xs.map(lambda x: x + 1)", "xs.map(fn(x) { x + 1 })"),
    ];
    for (written, meant) in cases {
        let src = format!("module m\nfn f(xs) {{ {written} }}");
        let fixed = repair_foreign(&src);
        assert!(fixed.contains(meant), "{written}:\n{fixed}");
    }
}

#[test]
fn a_nested_named_function_is_read_as_a_bound_literal() {
    let fixed = repair_foreign("module m\nfn f() {\n    fn double(x) { x * 2 }\n    double(4)\n}");
    assert!(fixed.contains("let double = fn(x) { x * 2 }"), "{fixed}");
}

#[test]
fn a_function_literal_is_an_ordinary_value_in_any_position() {
    let tail = body_tail("module m\nfn f() { fn(x: Int) -> Int { x + 1 }(2) }");
    let Expr::Call { callee, .. } = tail else {
        panic!("expected a call, got {tail:#?}");
    };
    assert!(matches!(*callee, Expr::Closure { .. }), "{callee:#?}");
}

#[test]
fn a_body_written_as_an_expression_is_that_block() {
    // ADR-0014: `= expr` is the block whose value is `expr` — the same tree, so the
    // same definition, hash, and canonical text.
    let pairs = [
        (
            "module m\nfn double(x: Int) -> Int = x * 2\nfn main() -> Int { double(2) }",
            "module m\nfn double(x: Int) -> Int { x * 2 }\nfn main() -> Int { double(2) }",
        ),
        // Several lines, a row, and the next item right after it.
        (
            "module m\nfn area(s: Shape) -> Int uses { clock } = match s {\n    Shape.Square(n) -> n * n,\n}\nfn main() -> Int { 1 }",
            "module m\nfn area(s: Shape) -> Int uses { clock } {\n    match s {\n        Shape.Square(n) -> n * n,\n    }\n}\nfn main() -> Int { 1 }",
        ),
        // `= { … }`: the block is the body.
        ("module m\nfn f() -> Int = { 1 }", "module m\nfn f() -> Int { 1 }"),
    ];
    for (written, braced) in pairs {
        let (a, b) = (parse(written), parse(braced));
        assert!(!a.has_errors(), "{written}\n{:#?}", a.diagnostics);
        assert!(!b.has_errors(), "{braced}\n{:#?}", b.diagnostics);
        assert_eq!(
            wyrd_syntax::format_module(&a.module),
            wyrd_syntax::format_module(&b.module),
            "the canonical form is the block"
        );
        for (x, y) in a.module.items.iter().zip(&b.module.items) {
            assert_eq!(
                wyrd_syntax::definition_hash(x),
                wyrd_syntax::definition_hash(y)
            );
        }
    }
    // A hole is still a hole, and still the only thing `= ???` means.
    let parsed = parse("module m\nfn f() -> Int = ???");
    assert!(!parsed.has_errors(), "{:#?}", parsed.diagnostics);
    assert!(matches!(
        &parsed.module.items[0],
        Item::Fn {
            body: FnBody::Hole { .. },
            ..
        }
    ));
    // An expression left unfinished is reported as any is — once, with the dangling
    // operator's removal as the repair — and the item after it parses as an item. (The
    // third G1 measurement found the old repair could run on into the next item.)
    for (src, fixed) in [
        (
            "module m\nfn f(x: Int) -> Int = x +\nfn g() -> Int { 2 }",
            "module m\nfn f(x: Int) -> Int = x\nfn g() -> Int { 2 }",
        ),
        (
            "module m\nfn f(x: Int) -> Int { x + }\nfn g() -> Int { 2 }",
            "module m\nfn f(x: Int) -> Int { x }\nfn g() -> Int { 2 }",
        ),
        (
            "module m\nfn f(x: Int) -> Int { g(x *, 2) }",
            "module m\nfn f(x: Int) -> Int { g(x, 2) }",
        ),
    ] {
        let parsed = parse(src);
        assert_eq!(
            parsed.diagnostics.len(),
            1,
            "{src}\n{:#?}",
            parsed.diagnostics
        );
        assert_eq!(parsed.diagnostics[0].code, codes::UNEXPECTED);
        assert_eq!(parsed.module.items.len(), fixed.matches("fn ").count());
        let repair = parsed.diagnostics[0].repair.as_ref().expect("repair law");
        let (start, end) = (repair.span.start as usize, repair.span.end as usize);
        let repaired = format!("{}{}{}", &src[..start], repair.replacement, &src[end..]);
        assert_eq!(repaired, fixed);
        assert!(!parse(&repaired).has_errors());
    }
}

#[test]
fn a_semicolon_is_reported_as_the_habit_it_is() {
    let fixed = repair_foreign("module m\nfn f() -> Int {\n    let x = 1;\n    x\n}");
    assert!(fixed.contains("let x = 1\n"), "{fixed}");
    let parsed = parse("module m\nfn f() {\n    g();\n    h();\n}");
    assert_eq!(
        parsed.diagnostics.len(),
        2,
        "one each: {:#?}",
        parsed.diagnostics
    );
    assert!(parsed.diagnostics[0].message.contains("there is no `;`"));
}

#[test]
fn indexing_is_read_as_get_and_unwrap_and_assigning_one_as_set() {
    let fixed = repair_foreign("module m\nfn first(xs: List) -> Int { xs[0] }");
    assert!(fixed.contains("{ xs.get(0).unwrap() }"), "{fixed}");
    // What `var best = points[0]` used to parse as, two statements, it no longer does.
    let parsed = parse("module m\nfn f(points: List) {\n    var best = points[0]\n    best\n}");
    assert_eq!(parsed.diagnostics.len(), 1, "{:#?}", parsed.diagnostics);
    let Item::Fn {
        body: FnBody::Block { block },
        ..
    } = &parsed.module.items[0]
    else {
        panic!("expected a fn with a block body");
    };
    assert_eq!(block.stmts.len(), 1, "one statement: {:#?}", block.stmts);
    assert!(
        matches!(
            &block.stmts[0],
            Stmt::Let {
                value: Expr::Call { .. },
                ..
            }
        ),
        "{:#?}",
        block.stmts[0]
    );
    let fixed =
        repair_foreign("module m\nfn f() {\n    var m = Map.new()\n    m[\"k\"] = 1\n    m\n}");
    assert!(fixed.contains("    m.set(\"k\", 1)\n"), "{fixed}");
    let fixed = repair_foreign("module m\nfn f(var m: Map) {\n    m[\"k\"] += 1\n}");
    assert!(
        fixed.contains("m.set(\"k\", m.get(\"k\").unwrap() + 1)"),
        "{fixed}"
    );
    // A `[` that starts a line is a list, as a `(` that starts one is a new statement.
    let (stmts, _) = body_stmts("module m\nfn f() {\n    g()\n    [1, 2]\n}");
    assert_eq!(stmts.len(), 1, "{stmts:#?}");
}

#[test]
fn a_function_literal_takes_types_a_return_and_a_row() {
    let src = "module m\nfn f(xs: List) uses { io.print } {\n    xs.map(fn(x: Int) -> Int uses { io.print } {\n        io.print(x.to_str())\n        x\n    })\n}";
    let parsed = parse(src);
    assert!(!parsed.has_errors(), "{:#?}", parsed.diagnostics);
    let Item::Fn {
        body: FnBody::Block { block },
        ..
    } = &parsed.module.items[0]
    else {
        panic!("expected a fn");
    };
    let Some(Expr::Call { args, .. }) = block.tail.as_deref() else {
        panic!("expected a call");
    };
    let Expr::Closure {
        uses,
        uses_span,
        ret,
        ..
    } = &args[0].value
    else {
        panic!("expected a literal");
    };
    assert_eq!(uses.len(), 1);
    assert!(uses_span.is_some() && ret.is_some());
}

#[test]
fn a_tree_with_only_habits_in_it_is_whole_and_one_with_a_gap_is_not() {
    // Read as the Wyrd forms they mean: the tree is the repaired program's.
    let habits = parse("module m\nfn f() -> Int {\n    let mut x = 1;\n    x\n}");
    assert_eq!(habits.diagnostics.len(), 2, "{:#?}", habits.diagnostics);
    assert!(habits.is_whole());
    // Recovery filled a gap: checking around it would report on code that is not there.
    let gap = parse("module m\nfn f() { g(1 }");
    assert!(gap.has_errors() && !gap.is_whole());
    assert!(parse("module m\nfn f() { 1 }").is_whole());
}

#[test]
fn a_signature_with_no_body_is_repaired_to_a_hole() {
    // Not to `{}`: an empty body would check, and give back nothing where the
    // signature says an `Int`.
    let src = "module m\nfn f(n: Int) -> Int\nfn g() -> Int { 1 }";
    let parsed = parse(src);
    assert_eq!(parsed.diagnostics.len(), 1, "{:#?}", parsed.diagnostics);
    let found = &parsed.diagnostics[0];
    assert_eq!(found.code, "W0100");
    assert!(found.message.contains("= ???"), "{found:#?}");
    let repair = found.repair.as_ref().expect("a repair");
    let (start, end) = (repair.span.start as usize, repair.span.end as usize);
    let fixed = format!("{}{}{}", &src[..start], repair.replacement, &src[end..]);
    assert_eq!(
        fixed,
        "module m\nfn f(n: Int) -> Int = ???\nfn g() -> Int { 1 }"
    );
    let reparsed = parse(&fixed);
    assert!(
        reparsed.diagnostics.is_empty(),
        "{:#?}",
        reparsed.diagnostics
    );
    assert!(matches!(
        &reparsed.module.items[0],
        Item::Fn {
            body: FnBody::Hole { .. },
            ..
        }
    ));
}

#[test]
fn a_hole_left_out_before_the_next_item_is_still_a_missing_hole() {
    // `=` and then a new line that starts the next function: not an expression body.
    let parsed = parse("module m\nfn f() -> Int =\nfn g() -> Int { 1 }");
    assert_eq!(parsed.diagnostics.len(), 1, "{:#?}", parsed.diagnostics);
    assert_eq!(parsed.diagnostics[0].code, "W0100");
    assert_eq!(parsed.module.items.len(), 2);
}

#[test]
fn a_semicolon_before_the_closing_brace_leaves_the_value_where_the_repair_puts_it() {
    let parsed = parse("module m\nfn f() -> Int {\n    let x = 1;\n    x;\n}");
    assert!(parsed.is_whole(), "{:#?}", parsed.diagnostics);
    let Item::Fn {
        body: FnBody::Block { block },
        ..
    } = &parsed.module.items[0]
    else {
        panic!("expected a fn with a block body");
    };
    assert_eq!(block.stmts.len(), 1, "{:#?}", block.stmts);
    assert!(
        matches!(block.tail.as_deref(), Some(Expr::Name { .. })),
        "{block:#?}"
    );
}

#[test]
fn a_literal_with_an_arrow_body_is_a_literal() {
    // ADR-0016: `fn(x) => e` is `fn(x) { e }` — the same definition, with one hash, and
    // the block is what `wyrd fmt` writes. What the literal declares is kept: its result
    // and its row (the third G1 measurement met the typed form).
    for (arrow, block) in [
        (
            "module m\nfn f(xs: List) -> List { xs.map(fn(x) => x * 2) }",
            "module m\nfn f(xs: List) -> List { xs.map(fn(x) { x * 2 }) }",
        ),
        (
            "module m\nfn f(xs: List) -> List { xs.map(fn(name: Str) -> Str => name ++ \"!\") }",
            "module m\nfn f(xs: List) -> List { xs.map(fn(name: Str) -> Str { name ++ \"!\" }) }",
        ),
        (
            "module m\nfn f(xs: List) -> List uses { clock } { xs.map(fn(x) uses { clock } => clock.now()) }",
            "module m\nfn f(xs: List) -> List uses { clock } { xs.map(fn(x) uses { clock } { clock.now() }) }",
        ),
        (
            "module m\nfn f(xs: List) -> List { xs.map(fn(x) => {\n    let y = x * 2\n    y\n}) }",
            "module m\nfn f(xs: List) -> List { xs.map(fn(x) {\n    let y = x * 2\n    y\n}) }",
        ),
    ] {
        let parsed = parse(arrow);
        assert!(!parsed.has_errors(), "{arrow}\n{:#?}", parsed.diagnostics);
        let canonical = parse(block);
        assert!(!canonical.has_errors(), "{:#?}", canonical.diagnostics);
        assert_eq!(
            wyrd_syntax::format_module(&parsed.module),
            wyrd_syntax::format_module(&canonical.module)
        );
        assert_eq!(
            wyrd_syntax::definition_hash(&parsed.module.items[0]),
            wyrd_syntax::definition_hash(&canonical.module.items[0])
        );
    }
    // Another language's literal, without `fn`, is still a habit, and repaired.
    let fixed = repair_foreign("module m\nfn f(xs: List) -> List { xs.map(x => x * 2) }");
    assert!(fixed.contains("xs.map(fn(x) { x * 2 })"), "{fixed}");
}

#[test]
fn a_koka_handler_naming_its_effect_once_is_read_as_wyrds() {
    // The fourth G1 measurement's `fixed-dice`, cold, round 1: eight diagnostics then.
    let src = "module task\n\nfn roll_total(n: Int) -> Int uses { random } {\n    if n <= 0 {\n        0\n    } else {\n        random.next_int(6) + 1 + roll_total(n - 1)\n    }\n}\n\nfn fixed() -> Int uses { random } {\n    handle {\n        roll_total(4)\n    } with random {\n        next_int(bound) => resume(2)\n    }\n}\n";
    let parsed = parse(src);
    assert!(parsed.is_whole(), "{:#?}", parsed.diagnostics);
    assert!(
        parsed.diagnostics[0]
            .message
            .contains("names the effect in each arm"),
        "{:#?}",
        parsed.diagnostics
    );
    let fixed = repair_foreign(src);
    assert!(
        fixed.contains("    } {\n        random.next_int(bound) => resume(2)\n    }"),
        "{fixed}"
    );
    // What was read is what the repair writes.
    assert_eq!(
        wyrd_syntax::format_module(&parsed.module),
        wyrd_syntax::format_module(&parse(&fixed).module)
    );
    // An arm that names its effect already keeps it; several arms each get theirs.
    let fixed = repair_foreign(
        "module m\nfn f() -> Int uses { random, clock } {\n    handle g() with random {\n        next_int(n) -> resume(1),\n        clock.now() -> resume(2),\n        next_u64() -> resume(3),\n    }\n}",
    );
    for arm in [
        "random.next_int(n) -> resume(1)",
        "\n        clock.now() -> resume(2)",
        "random.next_u64() -> resume(3)",
    ] {
        assert!(fixed.contains(arm), "wanted `{arm}` in:\n{fixed}");
    }
    assert!(!fixed.contains("with"), "{fixed}");
}

#[test]
fn rust_ranges_are_read_as_range() {
    // The fourth G1 measurement's `fizzbuzz` wrote `(1..=n).map(…)`, which cascaded.
    for (written, meant) in [
        ("0..n", "range(0, n)"),
        ("1..=n", "range(1, n + 1)"),
        ("1..=10", "range(1, 11)"),
        ("a + 1..b * 2", "range(a + 1, b * 2)"),
        ("0..=n - 1", "range(0, n - 1 + 1)"),
        ("0..xs.len()", "range(0, xs.len())"),
        ("(1..=n).map(f)", "(range(1, n + 1)).map(f)"),
    ] {
        let src =
            format!("module m\nfn f(a: Int, b: Int, n: Int, xs: List, f: Int) {{ {written} }}");
        let parsed = parse(&src);
        assert!(parsed.is_whole(), "{written}: {:#?}", parsed.diagnostics);
        let fixed = repair_foreign(&src);
        assert!(fixed.contains(meant), "{written}:\n{fixed}");
        assert_eq!(
            wyrd_syntax::format_module(&parsed.module),
            wyrd_syntax::format_module(&parse(&fixed).module),
            "{written}: what was read is what the repair writes"
        );
    }
    // In a `for`, the `{` after the range opens the loop's body.
    let fixed =
        repair_foreign("module m\nfn f(n: Int) {\n    for i in 1..=n {\n        g(i)\n    }\n}");
    assert!(fixed.contains("for i in range(1, n + 1) {"), "{fixed}");
    // An open range is not a range Wyrd can write: it is not read as one.
    let parsed = parse("module m\nfn f(n: Int) { (1..) }");
    assert!(parsed.has_errors());
    assert!(parsed
        .diagnostics
        .iter()
        .all(|d| d.code != codes::FOREIGN_SYNTAX));
}

#[test]
fn a_handle_written_with_with_is_read_without_it() {
    // OCaml's and Koka's `handle e with { … }`: the arms parse as arms, and the one
    // diagnostic removes the `with`.
    let fixed = repair_foreign(
        "module m\nfn f() -> Int uses { clock } {\n    handle g() with {\n        clock.now() -> resume(2)\n    }\n}\nfn g() -> Int uses { clock } { clock.now() }",
    );
    assert!(fixed.contains("    handle g() {\n"), "{fixed}");
    // With `=>` for the arm's arrow, which is an arrow (ADR-0016): still one.
    let parsed = parse(
        "module m\nfn f() -> Int uses { clock } {\n    handle g() with {\n        clock.now() => resume(2)\n    }\n}\nfn g() -> Int uses { clock } { clock.now() }",
    );
    assert_eq!(parsed.diagnostics.len(), 1, "{:#?}", parsed.diagnostics);
    assert!(parsed.is_whole(), "{:#?}", parsed.diagnostics);
    // `with` that is not before the arms is a name like any other.
    let parsed = parse("module m\nfn f(with: Int) -> Int { with + 1 }");
    assert!(!parsed.has_errors(), "{:#?}", parsed.diagnostics);
}

#[test]
fn nil_and_cons_against_a_list_are_read_as_the_tests_they_stand_for() {
    // ML's and Lisp's cons list, where the module declares no `Nil` or `Cons`.
    let src = "module m\nfn first_negative(xs: List) -> Option {\n    match xs {\n        Nil -> None,\n        Cons(x, rest) -> if x < 0 { Some(x) } else { first_negative(rest) },\n    }\n}";
    let fixed = repair_foreign(src);
    for expected in [
        "if xs.is_empty() {",
        "let x = xs.get(0).unwrap()",
        "let rest = xs.skip(1)",
    ] {
        assert!(fixed.contains(expected), "wanted `{expected}` in:\n{fixed}");
    }
    let parsed = parse(src);
    assert!(parsed.diagnostics[0].message.contains("`Nil` and `Cons`"));
    // With `=>` arms and a dropped head: still one diagnostic.
    let fixed = repair_foreign(
        "module m\nfn count(xs: List) -> Int {\n    match xs {\n        Nil => 0,\n        Cons(_, rest) => 1 + count(rest),\n    }\n}",
    );
    assert!(fixed.contains("1 + count(rest)"), "{fixed}");
    // A module that declares them means its own.
    let parsed = parse(
        "module m\nenum Chain { Nil, Cons(Int, Chain) }\nfn len(c: Chain) -> Int {\n    match c {\n        Nil -> 0,\n        Cons(_, rest) -> 1 + len(rest),\n    }\n}",
    );
    assert!(!parsed.has_errors(), "{:#?}", parsed.diagnostics);
}

#[test]
fn a_literal_of_several_lines_is_rewritten_at_the_depth_it_stands_at() {
    // JavaScript's arrow with a block for a body, two levels in.
    let fixed = repair_foreign(
        "module m\nfn f(xs: List) -> List {\n    if true {\n        xs.map(x => {\n            let y = x * 2\n            y\n        })\n    } else {\n        xs\n    }\n}",
    );
    assert!(
        fixed.contains(
            "        xs.map(fn(x) {\n            let y = x * 2\n            y\n        })\n"
        ),
        "{fixed}"
    );
}

#[test]
fn a_match_by_list_patterns_is_read_as_the_tests_it_stands_for() {
    // The form a model reaches for: the empty list, and a first item with the rest.
    let src = "module m\nfn first_negative(xs: List) -> Option {\n    match xs {\n        [] -> None,\n        [x, ..rest] -> if x < 0 { Some(x) } else { first_negative(rest) },\n    }\n}";
    let fixed = repair_foreign(src);
    for expected in [
        "if xs.is_empty() {",
        "let x = xs.get(0).unwrap()",
        "let rest = xs.skip(1)",
        "first_negative(rest)",
    ] {
        assert!(fixed.contains(expected), "wanted `{expected}` in:\n{fixed}");
    }
    assert!(parse(src).is_whole(), "one habit: the tree is whole");
    // The tests are written at the depth of the `match` they replace.
    assert!(
        fixed.contains(
            "{\n    if xs.is_empty() {\n        None\n    } else {\n        let x = xs.get(0).unwrap()\n        let rest = xs.skip(1)\n"
        ),
        "{fixed}"
    );
    // Whatever the source indents with: here, a tab.
    let tabbed = repair_foreign(
        "module m\nfn f(xs: List) -> Int {\n\tmatch xs {\n\t\t[] -> 0,\n\t\t[x, ..rest] -> x,\n\t}\n}",
    );
    assert!(
        tabbed.contains(
            "\tif xs.is_empty() {\n\t    0\n\t} else {\n\t    let x = xs.get(0).unwrap()\n"
        ),
        "{tabbed}"
    );
    // An exact length, other ways to write the rest, and a catch-all.
    let fixed = repair_foreign(
        "module m\nfn f(xs: List) -> Int {\n    match xs {\n        [a, b] -> a + b,\n        [first, ...others] -> first,\n        _ -> 0,\n    }\n}",
    );
    assert!(fixed.contains("if xs.len() == 2 {"), "{fixed}");
    assert!(fixed.contains("} else if xs.len() >= 1 {"), "{fixed}");
    assert!(fixed.contains("let others = xs.skip(1)"), "{fixed}");
    let fixed = repair_foreign(
        "module m\nfn f(xs: List) -> Int {\n    match xs {\n        [head | tail] -> head,\n        [] -> 0,\n    }\n}",
    );
    assert!(fixed.contains("if xs.len() >= 1 {"), "{fixed}");
    assert!(fixed.contains("let tail = xs.skip(1)"), "{fixed}");
    // The arrows of the arms are rewritten with them: still one diagnostic.
    repair_foreign(
        "module m\nfn f(xs: List) -> Int {\n    match xs {\n        [] => 0,\n        [x, ..rest] => x,\n    }\n}",
    );
}

#[test]
fn a_list_match_with_no_certain_rewrite_is_reported_without_one() {
    let cases = [
        // Lengths left uncovered: nothing says what an empty list gives.
        "module m\nfn f(xs: List) -> Int {\n    match xs {\n        [x, ..rest] -> x,\n    }\n}",
        // A pattern inside the list.
        "module m\nfn f(xs: List) -> Int {\n    match xs {\n        [Some(x), ..rest] -> x,\n        _ -> 0,\n    }\n}",
        // A scrutinee that is not a variable would be evaluated more than once.
        "module m\nfn f() -> Int {\n    match make() {\n        [] -> 0,\n        [x, ..rest] -> x,\n    }\n}",
    ];
    for src in cases {
        let parsed = parse(src);
        assert_eq!(
            parsed.diagnostics.len(),
            1,
            "{src}\n{:#?}",
            parsed.diagnostics
        );
        let found = &parsed.diagnostics[0];
        assert!(found.message.contains("no list patterns"), "{found:#?}");
        assert!(found.repair.is_none(), "no edit is certain: {found:#?}");
        assert!(!parsed.is_whole(), "the checker does not judge it");
    }
}

#[test]
fn a_durable_function_is_its_own_definition_and_durable_marks_nothing_else() {
    // `durable fn` (§13.5): parsed, written back the same way, and hashed apart from the
    // same function without it, since how a run is journaled is part of the definition.
    let src = "module m\ndurable fn main() -> Int uses { io.print } {\n    1\n}\n";
    let parsed = parse(src);
    assert!(!parsed.has_errors(), "{:#?}", parsed.diagnostics);
    let Item::Fn { sig, .. } = &parsed.module.items[0] else {
        panic!("a function");
    };
    assert!(sig.durable);
    let formatted = wyrd_syntax::format_module(&parsed.module);
    assert!(
        formatted.contains("durable fn main() -> Int"),
        "{formatted}"
    );
    assert_eq!(
        wyrd_syntax::format_module(&parse(&formatted).module),
        formatted,
        "the canonical form is a fixed point"
    );
    let plain = parse("module m\nfn main() -> Int uses { io.print } {\n    1\n}\n");
    assert_ne!(
        wyrd_syntax::definition_hash(&parsed.module.items[0]),
        wyrd_syntax::definition_hash(&plain.module.items[0])
    );
    // Before anything but `fn` it is reported, its removal the repair, and what follows
    // is still read.
    let misplaced = parse("module m\ndurable struct P { x: Int }\nfn main() -> Int { 1 }\n");
    let first = misplaced.diagnostics.first().expect("a diagnostic");
    assert_eq!(first.code, codes::EXPECTED);
    assert!(first
        .repair
        .as_ref()
        .is_some_and(|repair| repair.replacement.is_empty()));
    assert_eq!(
        misplaced.module.items.len(),
        2,
        "the struct and the function"
    );
}

/// The labels a bound admits, as written, or `None` where no bound is.
fn admitted(bound: Option<&wyrd_syntax::ast::Bound>) -> Option<Vec<&str>> {
    bound.map(|bound| bound.labels.iter().map(|l| l.text.as_str()).collect())
}

#[test]
fn a_bound_follows_the_type_of_a_parameter_or_of_a_result() {
    // ADR-0042: on a function, an operation of a capability, and a method of a trait.
    let src = "module m
fn publish(fs: Fs, text: Str @ {}, note: Str @ {internal, pii,}) -> Str @ {internal} uses { io.fs.write } { text }
capability Ledger { fn post(self, entry: Str @ {internal}) -> Str @ {} uses { ledger } }
trait Show { fn show(self, text: Str @ {pii}) -> Str @ {pii} }
";
    let parsed = parse(src);
    assert!(!parsed.has_errors(), "{:#?}", parsed.diagnostics);
    let [Item::Fn { sig, .. }, Item::Capability { operations, .. }, Item::Trait { methods, .. }] =
        parsed.module.items.as_slice()
    else {
        panic!("a function, a capability and a trait");
    };
    // No bound, one that admits nothing, and one that admits two labels: three things.
    assert_eq!(admitted(sig.params[0].bound.as_ref()), None);
    assert_eq!(admitted(sig.params[1].bound.as_ref()), Some(vec![]));
    assert_eq!(
        admitted(sig.params[2].bound.as_ref()),
        Some(vec!["internal", "pii"])
    );
    assert_eq!(admitted(sig.gives.as_ref()), Some(vec!["internal"]));
    // A bound's span is its braces, which a repair replaces; its parameter's span takes
    // the bound in.
    let none = sig.params[1].bound.as_ref().expect("a bound");
    assert_eq!(none.span.slice(src), "{}");
    assert_eq!(sig.params[1].span.slice(src), "text: Str @ {}");
    assert_eq!(
        sig.gives.as_ref().expect("a bound").span.slice(src),
        "{internal}"
    );
    // The row and the body are read after it, as they were.
    assert_eq!(sig.uses[0].dotted(), "io.fs.write");

    let post = &operations[0];
    assert_eq!(admitted(post.params[0].bound.as_ref()), None, "`self`");
    assert_eq!(
        admitted(post.params[1].bound.as_ref()),
        Some(vec!["internal"])
    );
    assert_eq!(admitted(post.gives.as_ref()), Some(vec![]));
    assert_eq!(post.uses[0].dotted(), "ledger");
    let show = &methods[0];
    assert_eq!(admitted(show.params[1].bound.as_ref()), Some(vec!["pii"]));
    assert_eq!(admitted(show.gives.as_ref()), Some(vec!["pii"]));
}

#[test]
fn a_bound_is_written_only_after_a_type_in_a_signature() {
    // Where there is no type, after a parameter list with no result, on a `let`, and in
    // a function literal (which is no boundary a module declares), `@` is the error it
    // was before there were bounds.
    for src in [
        "module m\nfn f(x @ {a}) { x }",
        "module m\nfn f(x: Str) @ {a} { x }",
        "module m\nfn f(x: Str) { let y: Str @ {a} = x  y }",
        "module m\nfn f(xs: List[Str]) { xs.map(fn(x: Str @ {a}) { x }) }",
    ] {
        assert!(parse(src).has_errors(), "{src}");
    }
    // What a bound holds is names, in braces: nothing dotted, and no name on its own.
    assert!(parse("module m\nfn f(x: Str @ {a.b}) { x }").has_errors());
    assert!(parse("module m\nfn f(x: Str @ a) { x }").has_errors());
    // A signature that writes none is the tree it always was.
    let parsed = parse("module m\nfn f(x: Str) -> Str { x }");
    let Item::Fn { sig, .. } = &parsed.module.items[0] else {
        panic!("a function");
    };
    assert!(sig.gives.is_none() && sig.params[0].bound.is_none());
}

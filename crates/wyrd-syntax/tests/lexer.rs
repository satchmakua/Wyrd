//! Integration tests for the lexer against real Wyrd surface syntax.

use wyrd_syntax::diagnostic::codes;
use wyrd_syntax::{lex, TokenKind};

/// The sequence of token labels, excluding the trailing EOF.
fn labels(source: &str) -> Vec<String> {
    lex(source)
        .tokens
        .iter()
        .filter(|t| t.kind != TokenKind::Eof)
        .map(|t| t.kind.label().to_string())
        .collect()
}

#[test]
fn lexes_a_function_signature() {
    // A slice of the canonical example (§9.9).
    let src = "fn fetch_obs(site: Site, api: &Net) -> Result[Observation, NetError]";
    let ls = labels(src);
    assert_eq!(ls.first().map(String::as_str), Some("fn"));
    assert!(
        ls.contains(&"arrow".to_string()),
        "`->` should lex as arrow"
    );
    assert!(ls.contains(&"lbracket".to_string()), "generics use `[`");
    // `&Net` — reference sigil then type name.
    assert!(ls.contains(&"amp".to_string()));
    // No lexical errors on valid input.
    assert!(!lex(src).has_errors());
}

#[test]
fn keywords_are_not_identifiers() {
    let ls = lex("let var uses requires ensures grant in").tokens;
    let kinds: Vec<_> = ls.iter().map(|t| t.kind.label()).collect();
    assert_eq!(
        kinds,
        vec!["let", "var", "uses", "requires", "ensures", "grant", "in", "eof"]
    );
}

#[test]
fn holes_and_arrows_are_distinct() {
    // `= ???` is the spec-first hole body (§6.6); `->` is a match arm / return type.
    let ls = labels("= ??? -> ++ ::");
    assert_eq!(ls, vec!["eq", "hole", "arrow", "plusplus", "coloncolon"]);
}

#[test]
fn numbers_versus_field_access() {
    // `1.00` is a float; `100.per` is int then dot then ident.
    assert_eq!(labels("1.00"), vec!["float"]);
    assert_eq!(labels("100.per"), vec!["int", "dot", "ident"]);
}

#[test]
fn strings_resolve_escapes() {
    let toks = lex(r#""api.weather.gov\n""#).tokens;
    match &toks[0].kind {
        TokenKind::Str(s) => assert_eq!(s, "api.weather.gov\n"),
        other => panic!("expected string literal, got {other:?}"),
    }
}

#[test]
fn line_comments_are_skipped() {
    assert_eq!(labels("fn // this is ignored\n main"), vec!["fn", "ident"]);
}

#[test]
fn unterminated_string_recovers_with_a_repair() {
    let lexed = lex("\"no closing quote");
    assert!(lexed.has_errors());
    let diag = &lexed.diagnostics[0];
    assert_eq!(diag.code, codes::UNTERMINATED_STRING);
    let repair = diag.repair.as_ref().expect("repair law: must carry a fix");
    assert_eq!(repair.replacement, "\"");
    // Still produced a token stream (recovery), ending in EOF.
    assert_eq!(lexed.tokens.last().unwrap().kind, TokenKind::Eof);
}

#[test]
fn unexpected_character_is_reported_and_recovered() {
    let lexed = lex("let x = `");
    assert!(lexed.has_errors());
    let diag = lexed
        .diagnostics
        .iter()
        .find(|d| d.code == codes::UNEXPECTED_CHAR)
        .expect("backtick should be unexpected");
    // The repair deletes the offending character.
    assert_eq!(diag.repair.as_ref().unwrap().replacement, "");
}

#[test]
fn spans_point_at_the_right_place() {
    let src = "  fn";
    let tok = &lex(src).tokens[0];
    assert_eq!(tok.span.slice(src), "fn");
    let at = tok.span.locate(src);
    assert_eq!((at.line, at.col), (1, 3));
}

#[test]
fn an_unterminated_string_ends_before_the_closers_it_never_opened() {
    // `g("oops) }`: the `)` and `}` are the code's, and the one mistake is one
    // diagnostic, whose repair puts the quote before them.
    let src = "module m\nfn f() { g(\"oops) }";
    let lexed = lex(src);
    assert_eq!(lexed.diagnostics.len(), 1, "{:#?}", lexed.diagnostics);
    let repair = lexed.diagnostics[0].repair.as_ref().unwrap();
    let at = repair.span.start as usize;
    let fixed = format!("{}{}{}", &src[..at], repair.replacement, &src[at..]);
    assert_eq!(fixed, "module m\nfn f() { g(\"oops\") }");
    assert!(lex(&fixed).diagnostics.is_empty());
    // A closer the string opened itself stays in it.
    let src = "module m\nfn f() { g(\"(see below)";
    let lexed = lex(src);
    let at = lexed.diagnostics[0].repair.as_ref().unwrap().span.start as usize;
    assert_eq!(at, src.len(), "the quote goes at the end of the line");
    // With nothing to close, the string runs to the end of its line, as before.
    let src = "let s = \"hello world";
    let lexed = lex(src);
    let at = lexed.diagnostics[0].repair.as_ref().unwrap().span.start as usize;
    assert_eq!(at, src.len());
}

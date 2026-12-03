//! The parser: tokens → a [`Module`] AST, with error-recovering diagnostics.
//!
//! Recursive descent for items and declarations; a Pratt (precedence-climbing) loop
//! for expressions. Like the lexer, the parser **recovers**: on an unexpected token
//! it emits a [`Diagnostic`] — carrying a machine-applicable repair wherever a fix is
//! obvious (the repair law, §6.3) — inserts an error node, and keeps going, so a
//! single mistake never blanks the rest of the tree.
//!
//! The surface it accepts is the module subset of the canonical example
//! (`examples/forecast.wy`, foundational design §9.9): `module` / `use` / `struct` /
//! `enum` / `trait` / `fn` with `uses` / `requires` / `ensures` clauses, holes, and
//! an expression grammar with calls, field access, `?`, `match`, and the operators
//! in [`BinOp`].

use std::mem::discriminant;

use crate::ast::{
    Arg, Arm, AssignOp, BinOp, Block, Bound, Expr, Field, FieldInit, FnBody, FnSig, HandlerArm,
    Ident, Item, Lit, Module, Param, Path, Pattern, Stmt, Type, UnOp, Variant,
};
use crate::diagnostic::{codes, Diagnostic};
use crate::lexer::lex;
use crate::token::{Span, Token, TokenKind};

/// The result of parsing: the module (present even when partial) plus all
/// diagnostics, lexical and syntactic.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parsed {
    /// The module, partial where the source did not parse.
    pub module: Module,
    /// Every diagnostic, lexical and syntactic.
    pub diagnostics: Vec<Diagnostic>,
}

impl Parsed {
    /// Whether any diagnostic was produced.
    #[must_use]
    pub fn has_errors(&self) -> bool {
        !self.diagnostics.is_empty()
    }

    /// Whether the tree is whole: nothing in it was patched around. A habit the parser
    /// read as the Wyrd form it means (`W0104`: `let mut`, `xs[i]`, `a..b`, a `;`, …) leaves
    /// the tree the repaired program would have, so the checker can judge it in the same
    /// pass — and whoever is repairing hears about everything at once, not one
    /// diagnostic a round. Any other parse diagnostic means recovery filled a gap, and
    /// checking around it would report on code that is not there.
    #[must_use]
    pub fn is_whole(&self) -> bool {
        self.diagnostics
            .iter()
            .all(|d| d.code == codes::FOREIGN_SYNTAX)
    }
}

/// Parse a source string into a [`Module`]. Never fails: problems surface as
/// diagnostics, and an incomplete tree is still returned.
#[must_use]
pub fn parse(source: &str) -> Parsed {
    let lexed = lex(source);
    let newline_before = newlines_before(source, &lexed.tokens);
    let cons = if declares_cons(&lexed.tokens) {
        ConsNames::Declared
    } else {
        ConsNames::Free
    };
    let mut parser = Parser {
        source,
        tokens: lexed.tokens,
        newline_before,
        cons,
        stmt_head: false,
        pos: 0,
        diagnostics: lexed.diagnostics,
        depth: 0,
        depth_tripped: false,
        no_struct: false,
    };
    let module = parser.module();
    Parsed {
        module,
        diagnostics: parser.diagnostics,
    }
}

/// The maximum expression / type / pattern nesting the parser will descend before
/// bailing. Real code nests a handful deep; this bound keeps the recursive-descent
/// parser stack-safe and terminating on pathological or hostile input (a stack
/// overflow would be a fatal, uncatchable abort). Comfortably above any plausible
/// hand- or model-written program, comfortably below the native stack limit.
const MAX_DEPTH: u32 = 256;

/// What `Nil` and `Cons` name in a source.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ConsNames {
    /// An enum in the source has a variant by one of the names: they are its own.
    Declared,
    /// None does: in a `match` arm they take a list apart, as ML and Lisp do.
    Free,
}

/// Whether an `enum` in the tokens names a variant `Nil` or `Cons`, at the top level
/// of its braces.
fn declares_cons(tokens: &[Token]) -> bool {
    let mut depth = 0usize;
    let mut in_enum = false;
    for token in tokens {
        match &token.kind {
            TokenKind::Enum if depth == 0 => in_enum = true,
            TokenKind::LBrace => depth += 1,
            TokenKind::RBrace => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    in_enum = false;
                }
            }
            TokenKind::Ident(text)
                if in_enum && depth == 1 && (text == "Nil" || text == "Cons") =>
            {
                return true;
            }
            _ => {}
        }
    }
    false
}

/// For each token, whether the source between it and the previous token holds a line
/// break (comments included — a `// …` comment ends its line).
fn newlines_before(source: &str, tokens: &[Token]) -> Vec<bool> {
    let mut prev_end = 0usize;
    tokens
        .iter()
        .map(|token| {
            let start = token.span.start as usize;
            let gap = source.get(prev_end..start).unwrap_or("");
            prev_end = token.span.end as usize;
            gap.contains('\n')
        })
        .collect()
}

struct Parser<'src> {
    /// The text being parsed, so a repair can carry the program's own words.
    source: &'src str,
    tokens: Vec<Token>,
    /// For each token, whether a line break separates it from the token before it.
    /// Statements need no terminator, so this is what keeps a `(` that starts a line
    /// from being read as a call on the line above.
    newline_before: Vec<bool>,
    /// Whether `Nil` and `Cons` are an enum's of this source, or a cons list's habit.
    cons: ConsNames,
    /// Set while parsing the expression that begins a statement: if it opens with a
    /// block-like expression, that expression is the whole statement.
    stmt_head: bool,
    pos: usize,
    diagnostics: Vec<Diagnostic>,
    /// Current recursion depth of the expression / type / pattern grammar.
    depth: u32,
    /// Set once [`MAX_DEPTH`] is hit; makes the parser unwind quietly to EOF.
    depth_tripped: bool,
    /// Whether a `Name {` may start a record literal here. Cleared while parsing the
    /// condition of `if` / `while`, the iterable of `for`, a `match` scrutinee, a
    /// `handle` body, and contract clauses — the positions where the `{` that follows
    /// opens a body. Restored inside any delimiter, where a record is unambiguous.
    no_struct: bool,
}

impl Parser<'_> {
    // --- Cursor -----------------------------------------------------------------

    fn peek(&self) -> &TokenKind {
        &self.tokens[self.pos.min(self.tokens.len() - 1)].kind
    }

    fn peek2(&self) -> &TokenKind {
        &self.tokens[(self.pos + 1).min(self.tokens.len() - 1)].kind
    }

    fn peek3(&self) -> &TokenKind {
        &self.tokens[(self.pos + 2).min(self.tokens.len() - 1)].kind
    }

    /// Run `f` with record literals allowed (`true`) or forbidden (`false`),
    /// restoring the previous setting afterwards.
    fn with_struct_literals<T>(&mut self, allowed: bool, f: impl FnOnce(&mut Self) -> T) -> T {
        let saved = self.no_struct;
        self.no_struct = !allowed;
        let out = f(self);
        self.no_struct = saved;
        out
    }

    /// An expression in a position where the next `{` opens a body.
    fn expr_no_struct(&mut self) -> Expr {
        self.with_struct_literals(false, Self::expr)
    }

    /// An expression inside a delimiter, where a record literal is unambiguous.
    fn expr_delimited(&mut self) -> Expr {
        self.with_struct_literals(true, Self::expr)
    }

    /// Whether the current token can begin an expression — used to decide whether a
    /// `return` carries a value.
    fn starts_expr(&self) -> bool {
        matches!(
            self.peek(),
            TokenKind::Ident(_)
                | TokenKind::Int(_)
                | TokenKind::Float(_)
                | TokenKind::Str(_)
                | TokenKind::True
                | TokenKind::False
                | TokenKind::LParen
                | TokenKind::LBracket
                | TokenKind::LBrace
                | TokenKind::Minus
                | TokenKind::Bang
                | TokenKind::Amp
                | TokenKind::AndAnd
                | TokenKind::If
                | TokenKind::Match
                | TokenKind::Handle
                | TokenKind::While
                | TokenKind::For
                | TokenKind::As
                | TokenKind::Grant
                | TokenKind::Return
                | TokenKind::Break
                | TokenKind::Continue
                | TokenKind::Resume
                | TokenKind::Fn
                | TokenKind::Pipe
                | TokenKind::OrOr
                | TokenKind::Hole
        )
    }

    fn cur_span(&self) -> Span {
        self.tokens[self.pos.min(self.tokens.len() - 1)].span
    }

    /// Whether a line break separates the current token from the one before it.
    fn at_line_start(&self) -> bool {
        self.newline_before.get(self.pos).copied().unwrap_or(false)
    }

    fn prev_span(&self) -> Span {
        let i = self.pos.saturating_sub(1).min(self.tokens.len() - 1);
        self.tokens[i].span
    }

    fn at_eof(&self) -> bool {
        matches!(self.peek(), TokenKind::Eof)
    }

    /// Compare the current token's *kind* (ignoring any payload) to `k`.
    fn at(&self, k: &TokenKind) -> bool {
        discriminant(self.peek()) == discriminant(k)
    }

    fn bump(&mut self) -> Token {
        let tok = self.tokens[self.pos.min(self.tokens.len() - 1)].clone();
        if self.pos < self.tokens.len() - 1 {
            self.pos += 1;
        }
        tok
    }

    fn eat(&mut self, k: &TokenKind) -> bool {
        if self.at(k) {
            self.bump();
            true
        } else {
            false
        }
    }

    /// Require token `k`; on mismatch emit a repair-carrying diagnostic and do not
    /// consume. Returns whether the token was present.
    fn expect(&mut self, k: &TokenKind) -> bool {
        if self.at(k) {
            self.bump();
            return true;
        }
        // After a depth bail the parser is unwinding to EOF; stay quiet so a single
        // "too deep" diagnostic is not buried under a cascade of expected-token ones.
        if self.depth_tripped {
            return false;
        }
        let glyph = k.glyph().unwrap_or(k.label());
        let point = Span::new(
            self.cur_span().start as usize,
            self.cur_span().start as usize,
        );
        self.diagnostics.push(
            Diagnostic::error(
                codes::EXPECTED,
                format!("expected `{glyph}`"),
                self.cur_span(),
            )
            .with_repair(format!("insert `{glyph}`"), point, glyph),
        );
        false
    }

    /// Bail out of runaway recursion: emit a single diagnostic and fast-forward to
    /// EOF so every open construct unwinds at once. Keeps `parse()` terminating and
    /// stack-safe on pathological nesting (a stack overflow is a fatal, uncatchable
    /// abort — worse than any diagnostic).
    fn trip_depth(&mut self) {
        if !self.depth_tripped {
            self.depth_tripped = true;
            self.diagnostics.push(Diagnostic::error(
                codes::TOO_DEEP,
                format!("nesting is deeper than the parser limit of {MAX_DEPTH}"),
                self.cur_span(),
            ));
        }
        self.pos = self.tokens.len() - 1; // jump to the EOF token
    }

    /// Consume a `.` — or Rust's `::`, reported once and read as the `.` Wyrd writes.
    fn path_separator(&mut self) {
        if self.at(&TokenKind::ColonColon) {
            let span = self.cur_span();
            self.diagnostics.push(
                Diagnostic::error(
                    codes::FOREIGN_SYNTAX,
                    "Wyrd separates path segments with `.`, not `::`",
                    span,
                )
                .with_repair("write `.`", span, "."),
            );
        }
        self.bump();
    }

    /// The arrow of a `match` or `handle` arm: `->`, or `=>`, which is the same arrow
    /// (ADR-0016). Both are read into the same tree, and `wyrd fmt` writes `->`.
    fn arm_arrow(&mut self) {
        if self.fat_arrow_at(0) {
            self.bump_fat_arrow();
            return;
        }
        self.expect(&TokenKind::Arrow);
    }

    /// Parse an identifier, or emit "expected identifier" and return a synthetic one.
    fn ident(&mut self) -> Ident {
        if let TokenKind::Ident(text) = self.peek() {
            let text = text.clone();
            let span = self.cur_span();
            self.bump();
            Ident { text, span }
        } else {
            let at = self.cur_span();
            let point = Span::new(at.start as usize, at.start as usize);
            self.diagnostics.push(
                Diagnostic::error(codes::EXPECTED, "expected an identifier", at).with_repair(
                    "insert a name here",
                    point,
                    "name",
                ),
            );
            Ident {
                text: String::new(),
                span: self.cur_span(),
            }
        }
    }

    // --- Module & items ---------------------------------------------------------

    fn module(&mut self) -> Module {
        let start = self.cur_span();
        self.expect(&TokenKind::Module);
        let name = self.dotted_path();
        let mut items = Vec::new();
        while !self.at_eof() {
            let before = self.pos;
            if matches!(self.peek(), TokenKind::Ident(word) if word == "import" || word == "from") {
                items.extend(self.import_item());
                continue; // the keyword was consumed, so this always progresses
            }
            if let Some(item) = self.item() {
                items.push(item);
            }
            if self.pos == before {
                // No progress (unexpected token at item level): report once and skip.
                let at = self.cur_span();
                self.diagnostics.push(
                    Diagnostic::error(
                        codes::UNEXPECTED,
                        "expected a top-level item (use / struct / enum / trait / fn)",
                        at,
                    )
                    .with_repair("remove the unexpected token", at, ""),
                );
                self.recover_to_item();
            }
        }
        Module {
            name,
            items,
            span: join(start, self.prev_span()),
        }
    }

    /// `import json`, `import a.b`, `from a.b import c, d` — Python's and JavaScript's
    /// imports. Wyrd's prelude needs none, and other names arrive with `use`. A bare
    /// `import x` is deleted; anything longer is read as the `use` it means.
    fn import_item(&mut self) -> Option<Item> {
        let start = self.cur_span();
        let from = matches!(self.peek(), TokenKind::Ident(word) if word == "from");
        self.bump(); // `import` / `from`
        let path = self.dotted_path();
        let mut group = Vec::new();
        if from {
            if matches!(self.peek(), TokenKind::Ident(word) if word == "import") {
                self.bump();
            }
            while matches!(self.peek(), TokenKind::Ident(_)) && !self.at_line_start() {
                group.push(self.ident());
                if !self.eat(&TokenKind::Comma) {
                    break;
                }
            }
        }
        // The rest of the line (`as alias`, a trailing `;`) has no Wyrd meaning.
        while !self.at_eof() && !self.at_line_start() {
            self.bump();
        }
        let span = join(start, self.prev_span());
        let (description, replacement, item) = if !from && path.segments.len() == 1 {
            (
                "delete it: the prelude (`json`, `io`, `Map`, …) needs no import".to_string(),
                String::new(),
                None,
            )
        } else {
            let text = if group.is_empty() {
                format!("use {}", path.dotted())
            } else {
                let names: Vec<&str> = group.iter().map(|i| i.text.as_str()).collect();
                format!("use {}.{{{}}}", path.dotted(), names.join(", "))
            };
            let description = format!("write it as `{text}`");
            (description, text, Some(Item::Use { path, group, span }))
        };
        self.diagnostics.push(
            Diagnostic::error(codes::FOREIGN_SYNTAX, "Wyrd has no `import`", span).with_repair(
                description,
                span,
                replacement,
            ),
        );
        item
    }

    /// Skip tokens until the next item-start keyword or EOF, always making progress.
    fn recover_to_item(&mut self) {
        self.bump();
        while !self.at_eof() && !self.at_item_start() {
            self.bump();
        }
    }

    fn at_item_start(&self) -> bool {
        matches!(
            self.peek(),
            TokenKind::Use
                | TokenKind::Struct
                | TokenKind::Enum
                | TokenKind::Trait
                | TokenKind::Capability
                | TokenKind::Fn
                | TokenKind::Durable
                | TokenKind::Pub
        )
    }

    fn item(&mut self) -> Option<Item> {
        self.eat(&TokenKind::Pub); // visibility is accepted and (for now) ignored
        match self.peek() {
            TokenKind::Use => Some(self.use_item()),
            TokenKind::Struct => Some(self.struct_item()),
            TokenKind::Enum => Some(self.enum_item()),
            TokenKind::Trait => Some(self.trait_item()),
            TokenKind::Capability => Some(self.capability_item()),
            TokenKind::Fn => Some(self.fn_item()),
            TokenKind::Durable => self.durable_item(),
            _ => None,
        }
    }

    /// `durable fn …` (§13.5): a function a run reaches only when it is durable.
    /// `durable` marks nothing else, so before anything but `fn` it is reported, with
    /// its removal as the repair, and what follows is read as if it were not there.
    fn durable_item(&mut self) -> Option<Item> {
        let start = self.cur_span();
        self.bump(); // `durable`
        if !self.at(&TokenKind::Fn) {
            self.diagnostics.push(
                Diagnostic::error(
                    codes::EXPECTED,
                    "expected `fn`: `durable` marks a function, and is written before its \
                     `fn`",
                    start,
                )
                .with_repair("remove `durable`", start, ""),
            );
            return self.item();
        }
        let mut item = self.fn_item();
        if let Item::Fn { sig, span, .. } = &mut item {
            sig.durable = true;
            *span = join(start, *span);
        }
        Some(item)
    }

    fn use_item(&mut self) -> Item {
        let start = self.cur_span();
        self.bump(); // `use`
        let path = self.dotted_path();
        let mut group = Vec::new();
        if self.eat(&TokenKind::Dot) {
            // `.{ Name, Name }`
            self.expect(&TokenKind::LBrace);
            group = self.ident_list(&TokenKind::RBrace);
            self.expect(&TokenKind::RBrace);
        }
        Item::Use {
            path,
            group,
            span: join(start, self.prev_span()),
        }
    }

    fn struct_item(&mut self) -> Item {
        let start = self.cur_span();
        self.bump(); // `struct`
        let name = self.ident();
        self.expect(&TokenKind::LBrace);
        let mut fields = Vec::new();
        while !self.at(&TokenKind::RBrace) && !self.at_eof() {
            fields.push(self.field());
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(&TokenKind::RBrace);
        Item::Struct {
            name,
            fields,
            span: join(start, self.prev_span()),
        }
    }

    fn field(&mut self) -> Field {
        let start = self.cur_span();
        let name = self.ident();
        self.expect(&TokenKind::Colon);
        let ty = self.type_();
        let mut labels = Vec::new();
        if self.eat(&TokenKind::At) {
            self.expect(&TokenKind::LBrace);
            labels = self.ident_list(&TokenKind::RBrace);
            self.expect(&TokenKind::RBrace);
        }
        Field {
            name,
            ty,
            labels,
            span: join(start, self.prev_span()),
        }
    }

    fn enum_item(&mut self) -> Item {
        let start = self.cur_span();
        self.bump(); // `enum`
        let name = self.ident();
        self.expect(&TokenKind::LBrace);
        let mut variants = Vec::new();
        while !self.at(&TokenKind::RBrace) && !self.at_eof() {
            let v_start = self.cur_span();
            let v_name = self.ident();
            let mut payload = Vec::new();
            if self.eat(&TokenKind::LParen) {
                while !self.at(&TokenKind::RParen) && !self.at_eof() {
                    payload.push(self.type_());
                    if !self.eat(&TokenKind::Comma) {
                        break;
                    }
                }
                self.expect(&TokenKind::RParen);
            }
            variants.push(Variant {
                name: v_name,
                payload,
                span: join(v_start, self.prev_span()),
            });
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(&TokenKind::RBrace);
        Item::Enum {
            name,
            variants,
            span: join(start, self.prev_span()),
        }
    }

    fn trait_item(&mut self) -> Item {
        let start = self.cur_span();
        self.bump(); // `trait`
        let name = self.ident();
        self.expect(&TokenKind::LBrace);
        let mut methods = Vec::new();
        while !self.at(&TokenKind::RBrace) && !self.at_eof() {
            if self.eat(&TokenKind::Fn) {
                methods.push(self.fn_sig());
            } else {
                break;
            }
        }
        self.expect(&TokenKind::RBrace);
        Item::Trait {
            name,
            methods,
            span: join(start, self.prev_span()),
        }
    }

    /// `capability Name { fn op(…) -> Ret uses { … } … }` (§9.4).
    fn capability_item(&mut self) -> Item {
        let start = self.cur_span();
        self.bump(); // `capability`
        let name = self.ident();
        self.expect(&TokenKind::LBrace);
        let mut operations = Vec::new();
        while !self.at(&TokenKind::RBrace) && !self.at_eof() {
            if self.eat(&TokenKind::Fn) {
                operations.push(self.fn_sig());
            } else {
                break;
            }
        }
        self.expect(&TokenKind::RBrace);
        Item::Capability {
            name,
            operations,
            span: join(start, self.prev_span()),
        }
    }

    fn fn_item(&mut self) -> Item {
        let start = self.cur_span();
        self.bump(); // `fn`
        let sig = self.fn_sig();
        let body = if self.at(&TokenKind::LBrace) {
            FnBody::Block {
                block: self.block(),
            }
        } else if self.at(&TokenKind::Eq) {
            self.bump();
            // A `fn` that starts a line is the next item, not a literal for a body.
            let next_item = self.at_line_start()
                && (self.at(&TokenKind::Fn)
                    || (self.at(&TokenKind::Durable) && matches!(self.peek2(), TokenKind::Fn)));
            if !self.at(&TokenKind::Hole) && self.starts_expr() && !next_item {
                self.expression_body()
            } else {
                let hole_span = self.cur_span();
                self.expect(&TokenKind::Hole);
                FnBody::Hole { span: hole_span }
            }
        } else {
            // A signature and nothing after it. Nothing says what the function does,
            // so the repair declares it not written yet — a hole — rather than giving
            // it an empty body, which would check and give back nothing.
            if !self.depth_tripped {
                let end = self.prev_span().end as usize;
                self.diagnostics.push(
                    Diagnostic::error(
                        codes::EXPECTED,
                        "expected a body: `{ … }`, or `= ???` for a function that is not \
                         written yet",
                        self.cur_span(),
                    )
                    .with_repair(
                        "declare it as a hole: `= ???`",
                        Span::new(end, end),
                        " = ???",
                    ),
                );
            }
            FnBody::Signature
        };
        Item::Fn {
            sig,
            body,
            span: join(start, self.prev_span()),
        }
    }

    /// `fn f(x: Int) -> Int = x * 2`: a body written as one expression after `=`, as
    /// Kotlin, Scala, and Haskell write it, and as a hole (`= ???`) suggests. It is the
    /// block whose value is that expression (ADR-0014): the same tree as
    /// `{ x * 2 }`, so the same definition, with the same hash, which the formatter
    /// writes as that block.
    fn expression_body(&mut self) -> FnBody {
        let block = match self.expr() {
            // `= { … }`: the block is the body.
            Expr::Block { block, .. } => block,
            expr => Block {
                stmts: Vec::new(),
                span: expr.span(),
                tail: Some(Box::new(expr)),
            },
        };
        FnBody::Block { block }
    }

    /// The source text under `span`, as written.
    fn text(&self, span: Span) -> &str {
        self.source
            .get(span.start as usize..span.end as usize)
            .unwrap_or_default()
    }

    /// A replacement of several lines, its later lines indented as the line `at` starts
    /// on — so a rewritten expression lands at the depth of what it replaces, whatever
    /// the source indents with.
    fn hanging(&self, at: Span, text: &str) -> String {
        if !text.contains('\n') {
            return text.to_string();
        }
        let before = self.source.get(..at.start as usize).unwrap_or_default();
        let line = before.rfind('\n').map_or(0, |newline| newline + 1);
        let indent: String = self.source[line..]
            .chars()
            .take_while(|c| *c == ' ' || *c == '\t')
            .collect();
        text.replace('\n', &format!("\n{indent}"))
    }

    /// A function signature after the `fn` keyword.
    fn fn_sig(&mut self) -> FnSig {
        let start = self.cur_span();
        let name = self.ident();
        self.expect(&TokenKind::LParen);
        let mut params = Vec::new();
        while !self.at(&TokenKind::RParen) && !self.at_eof() {
            let mut param = self.param();
            // A bound follows a type, as a field's labels do (ADR-0042). Only a
            // signature's parameter has one: a function literal's is read by `param`
            // alone, where `@` is the error it always was.
            if param.ty.is_some() {
                param.bound = self.bound();
                param.span = join(param.span, self.prev_span());
            }
            params.push(param);
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        let params_close = self.cur_span();
        self.expect(&TokenKind::RParen);
        let (ret, gives) = if self.eat(&TokenKind::Arrow) {
            let ret = self.type_();
            (Some(ret), self.bound())
        } else {
            (None, None)
        };
        let (uses, uses_span, requires, ensures) = self.clauses();
        FnSig {
            name,
            params,
            params_close,
            ret,
            gives,
            uses,
            uses_span,
            requires,
            ensures,
            durable: false,
            span: join(start, self.prev_span()),
        }
    }

    fn param(&mut self) -> Param {
        let start = self.cur_span();
        let mutable = self.eat(&TokenKind::Var);
        let name = self.ident();
        let ty = if self.eat(&TokenKind::Colon) {
            Some(self.type_())
        } else {
            None
        };
        Param {
            name,
            ty,
            bound: None,
            mutable,
            span: join(start, self.prev_span()),
        }
    }

    /// `@ {internal, pii}` after the type of a parameter or of a result, if it is
    /// written here: the bound on the labels the value may carry (§11.3, ADR-0042). Its
    /// span is the braces, which a repair that widens it replaces.
    fn bound(&mut self) -> Option<Bound> {
        if !self.eat(&TokenKind::At) {
            return None;
        }
        let start = self.cur_span();
        self.expect(&TokenKind::LBrace);
        let labels = self.ident_list(&TokenKind::RBrace);
        self.expect(&TokenKind::RBrace);
        Some(Bound {
            labels,
            span: join(start, self.prev_span()),
        })
    }

    /// `uses { a, b.c }`: an effect row, and the span of the whole clause.
    fn uses_clause(&mut self) -> (Vec<Path>, Span) {
        let start = self.cur_span();
        self.bump(); // `uses`
        let mut uses = Vec::new();
        self.expect(&TokenKind::LBrace);
        while !self.at(&TokenKind::RBrace) && !self.at_eof() {
            uses.push(self.dotted_path());
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(&TokenKind::RBrace);
        (uses, join(start, self.prev_span()))
    }

    /// The `uses` / `requires` / `ensures` clause block after a signature. Returns the
    /// effect row, the span of the `uses` clause (if written), and the pre/postconditions.
    fn clauses(&mut self) -> (Vec<Path>, Option<Span>, Vec<Expr>, Vec<Expr>) {
        let mut uses = Vec::new();
        let mut uses_span = None;
        let mut requires = Vec::new();
        let mut ensures = Vec::new();
        loop {
            match self.peek() {
                TokenKind::Uses => {
                    let (row, span) = self.uses_clause();
                    uses.extend(row);
                    uses_span = Some(span);
                }
                // A clause is followed by the body's `{`, so a record literal would be
                // ambiguous at its top level.
                TokenKind::Requires => {
                    self.bump();
                    requires.push(self.expr_no_struct());
                }
                TokenKind::Ensures => {
                    self.bump();
                    ensures.push(self.expr_no_struct());
                }
                _ => break,
            }
        }
        (uses, uses_span, requires, ensures)
    }

    // --- Types ------------------------------------------------------------------

    fn type_(&mut self) -> Type {
        if self.depth >= MAX_DEPTH {
            self.trip_depth();
            let span = self.cur_span();
            return Type::Named {
                path: Path {
                    segments: Vec::new(),
                    span,
                },
                args: Vec::new(),
                span,
            };
        }
        self.depth += 1;
        let ty = self.type_inner();
        self.depth -= 1;
        ty
    }

    fn type_inner(&mut self) -> Type {
        let start = self.cur_span();
        if self.eat(&TokenKind::Amp) {
            let mutable = self.eat(&TokenKind::Mut);
            let inner = Box::new(self.type_());
            return Type::Ref {
                mutable,
                inner,
                span: join(start, self.prev_span()),
            };
        }
        let path = self.dotted_path();
        let mut args = Vec::new();
        if self.eat(&TokenKind::LBracket) {
            while !self.at(&TokenKind::RBracket) && !self.at_eof() {
                args.push(self.type_());
                if !self.eat(&TokenKind::Comma) {
                    break;
                }
            }
            self.expect(&TokenKind::RBracket);
        }
        Type::Named {
            path,
            args,
            span: join(start, self.prev_span()),
        }
    }

    // --- Blocks & statements ----------------------------------------------------

    fn block(&mut self) -> Block {
        self.with_struct_literals(true, Self::block_inner)
    }

    fn block_inner(&mut self) -> Block {
        let start = self.cur_span();
        self.expect(&TokenKind::LBrace);
        let mut stmts = Vec::new();
        let mut tail = None;
        while !self.at(&TokenKind::RBrace) && !self.at_eof() {
            let before = self.pos;
            if self.at(&TokenKind::Semi) {
                // `x = 1;`: a statement ends at the end of its line. Reported as the
                // habit it is, rather than as a token that cannot begin an expression.
                let span = self.cur_span();
                self.diagnostics.push(
                    Diagnostic::error(
                        codes::FOREIGN_SYNTAX,
                        "a Wyrd statement ends at the end of its line: there is no `;`",
                        span,
                    )
                    .with_repair("remove the `;`", span, ""),
                );
                self.bump();
                continue;
            }
            if self.at(&TokenKind::Fn)
                && matches!(self.peek2(), TokenKind::Ident(_))
                && matches!(self.peek3(), TokenKind::LParen)
            {
                stmts.push(self.nested_fn());
            } else if matches!(self.peek(), TokenKind::Let | TokenKind::Var) {
                stmts.push(self.let_stmt());
            } else {
                let stmt_start = self.cur_span();
                self.stmt_head = true;
                let expr = self.expr();
                self.stmt_head = false;
                if let Some(op) = assign_op(self.peek()) {
                    stmts.push(self.assign_stmt(expr, op, stmt_start));
                } else if self.at(&TokenKind::RBrace) || self.at_eof() {
                    tail = Some(Box::new(expr));
                    break;
                } else if self.at(&TokenKind::Semi) && matches!(self.peek2(), TokenKind::RBrace) {
                    // `{ x; }`: the `;` is reported at the top of the loop, and the tree is
                    // the one its repair gives, where `x` is the block's value.
                    tail = Some(Box::new(expr));
                } else {
                    let span = join(stmt_start, self.prev_span());
                    stmts.push(Stmt::Expr { expr, span });
                }
            }
            if self.pos == before {
                self.bump(); // guarantee progress on a stuck statement
            }
        }
        self.expect(&TokenKind::RBrace);
        Block {
            stmts,
            tail,
            span: join(start, self.prev_span()),
        }
    }

    /// `target = value` / `+=` / `-=`, with the operator still to be consumed.
    ///
    /// Only a name or a field of one is a place that can be assigned. Anything else is
    /// reported here, with the repair that fixes the commonest cause: an `=` that was
    /// meant to be the comparison `==`.
    fn assign_stmt(&mut self, target: Expr, op: AssignOp, start: Span) -> Stmt {
        let op_span = self.cur_span();
        self.bump(); // the operator
        if let Some((base, index)) = indexed(&target) {
            return self.index_assign(base.clone(), index.clone(), op, start);
        }
        if !is_place(&target) {
            let mut diag = Diagnostic::error(
                codes::INVALID_ASSIGN_TARGET,
                "only a variable or one of its fields can be assigned",
                op_span,
            );
            if op == AssignOp::Set {
                diag = diag.with_repair("compare with `==` instead of assigning", op_span, "==");
            } else {
                diag = diag.with_repair("remove the assignment operator", op_span, "");
            }
            self.diagnostics.push(diag);
        }
        let value = self.expr();
        Stmt::Assign {
            target,
            op,
            value,
            span: join(start, self.prev_span()),
        }
    }

    /// `xs[i] = v` (or `+=`, `-=`), its operator consumed: the indexing was already
    /// reported, with a repair that reads it. Assigned to, the repair is `set` instead,
    /// which both a list and a map have: `xs.set(i, v)`.
    fn index_assign(&mut self, base: Expr, index: Expr, op: AssignOp, start: Span) -> Stmt {
        let value = self.expr();
        let span = join(start, self.prev_span());
        let (base_text, index_text) = (self.text(base.span()), self.text(index.span()));
        let new_value = match op {
            AssignOp::Set => self.text(value.span()).to_string(),
            AssignOp::Add | AssignOp::Sub => format!(
                "{base_text}.get({index_text}).unwrap() {} {}",
                if op == AssignOp::Add { "+" } else { "-" },
                self.text(value.span())
            ),
        };
        let text = format!("{base_text}.set({index_text}, {new_value})");
        if let Some(reported) = self
            .diagnostics
            .iter_mut()
            .rev()
            .find(|d| d.code == codes::FOREIGN_SYNTAX && d.span.start == start.start)
        {
            reported.message =
                "Wyrd has no indexing: `set` replaces the item at an index or the value for a key"
                    .to_string();
            reported.span = span;
            reported.repair = Some(crate::diagnostic::Repair {
                description: format!("write `{text}`"),
                span,
                replacement: text,
            });
        }
        let call = Expr::Call {
            callee: Box::new(Expr::Field {
                base: Box::new(base),
                field: Ident {
                    text: "set".to_string(),
                    span,
                },
                span,
            }),
            args: vec![
                Arg {
                    name: None,
                    span: index.span(),
                    value: index,
                },
                Arg {
                    name: None,
                    span: value.span(),
                    value,
                },
            ],
            span,
        };
        Stmt::Expr { expr: call, span }
    }

    fn let_stmt(&mut self) -> Stmt {
        let start = self.cur_span();
        let mut mutable = matches!(self.peek(), TokenKind::Var);
        self.bump(); // `let` or `var`
        if self.at(&TokenKind::Mut) {
            // Rust's `let mut x`, which Wyrd writes `var x`: reported once, and read as
            // the `var` it means.
            let mut_span = self.cur_span();
            self.bump();
            let (message, description, span, replacement) = if mutable {
                (
                    "`var` is already mutable; `mut` is not needed",
                    "delete `mut`",
                    Span::new(mut_span.start as usize, self.cur_span().start as usize),
                    "",
                )
            } else {
                (
                    "Wyrd writes a mutable binding as `var`, not `let mut`",
                    "write `var`",
                    join(start, mut_span),
                    "var",
                )
            };
            self.diagnostics.push(
                Diagnostic::error(codes::FOREIGN_SYNTAX, message, span).with_repair(
                    description,
                    span,
                    replacement,
                ),
            );
            mutable = true;
        }
        let name = self.ident();
        // `let best: Point = …`: a declared type (ADR-0027).
        let ty = if self.eat(&TokenKind::Colon) {
            Some(self.type_())
        } else {
            None
        };
        self.expect(&TokenKind::Eq);
        let value = self.expr();
        Stmt::Let {
            mutable,
            name,
            ty,
            value,
            span: join(start, self.prev_span()),
        }
    }

    // --- Expressions (Pratt) ----------------------------------------------------

    fn expr(&mut self) -> Expr {
        self.expr_bp(0)
    }

    fn expr_bp(&mut self, min_bp: u8) -> Expr {
        if self.depth >= MAX_DEPTH {
            self.trip_depth();
            return Expr::Error {
                span: self.cur_span(),
            };
        }
        self.depth += 1;
        let expr = self.expr_bp_inner(min_bp);
        self.depth -= 1;
        expr
    }

    fn expr_bp_inner(&mut self, min_bp: u8) -> Expr {
        let start = self.cur_span();
        // Taken before the operand is parsed, so nested expressions never see it.
        let statement_head = std::mem::take(&mut self.stmt_head);
        let mut lhs = self.prefix();
        if statement_head && lhs.is_block_like() && !only_continues(self.peek()) {
            return lhs;
        }
        loop {
            match self.peek() {
                // Rust's `a..b` and `a..=b`. Like Rust's, a range takes the whole of
                // what stands on either side of it, so it is read only where nothing
                // tighter is being parsed: an operand stops before it.
                TokenKind::Dot if self.range_follows() => {
                    if min_bp > 0 {
                        break;
                    }
                    lhs = self.range(lhs, start);
                }
                // Postfix operators bind tighter than any infix operator.
                TokenKind::Dot | TokenKind::ColonColon => {
                    self.path_separator();
                    let field = self.ident();
                    lhs = Expr::Field {
                        base: Box::new(lhs),
                        field,
                        span: join(start, self.prev_span()),
                    };
                }
                // A `(` at the start of a line opens a new statement. Without this,
                // `log(x)` followed by a line `(a).run()` would parse as
                // `log(x)(a).run()`, and inserting or deleting a statement — which is
                // what a repair does — could silently merge its neighbours.
                TokenKind::LParen if !self.at_line_start() => {
                    let args = self.call_args(declassifies(&lhs));
                    lhs = Expr::Call {
                        callee: Box::new(lhs),
                        args,
                        span: join(start, self.prev_span()),
                    };
                }
                TokenKind::Question => {
                    self.bump();
                    lhs = Expr::Try {
                        expr: Box::new(lhs),
                        span: join(start, self.prev_span()),
                    };
                }
                // `xs[i]` on the line of its base. A `[` that starts a line begins a
                // list, as a `(` that starts one begins a new statement.
                TokenKind::LBracket if !self.at_line_start() => {
                    lhs = self.index(lhs, start);
                }
                TokenKind::LBrace if self.record_follows(&lhs) => {
                    let Expr::Name { ident, .. } = lhs else {
                        unreachable!("record_follows only accepts a name");
                    };
                    lhs = self.record_literal(ident, start);
                }
                _ => {
                    let Some(op) = infix_op(self.peek()) else {
                        break;
                    };
                    let lbp = op.binding_power();
                    if lbp < min_bp {
                        break;
                    }
                    let at = self.cur_span();
                    self.bump();
                    if self.operand_missing() {
                        self.dangling_operator(&lhs, at);
                        break;
                    }
                    let rhs = self.expr_bp(lbp + 1);
                    lhs = Expr::Binary {
                        op,
                        lhs: Box::new(lhs),
                        rhs: Box::new(rhs),
                        span: join(start, self.prev_span()),
                    };
                }
            }
        }
        lhs
    }

    /// Whether nothing that could be an operand comes next: a closer, the end of the
    /// input, or a `fn` that starts a line and names a function — the next item.
    fn operand_missing(&self) -> bool {
        match self.peek() {
            TokenKind::RBrace | TokenKind::RParen | TokenKind::RBracket | TokenKind::Comma => true,
            TokenKind::Fn => self.at_line_start() && matches!(self.peek2(), TokenKind::Ident(_)),
            TokenKind::Durable => self.at_line_start() && matches!(self.peek2(), TokenKind::Fn),
            _ => self.at_eof(),
        }
    }

    /// `x +` with nothing after it. Reported once, with the operator's removal as the
    /// repair; what follows — a closer, the next item — is left to parse as itself
    /// rather than being taken for the missing operand.
    fn dangling_operator(&mut self, lhs: &Expr, at: Span) {
        let operator = self.text(at).to_string();
        let from = lhs.span().end as usize;
        self.diagnostics.push(
            Diagnostic::error(
                codes::UNEXPECTED,
                format!("expected an expression after `{operator}`"),
                at,
            )
            .with_repair(
                format!("remove the `{operator}` that has nothing after it"),
                Span::new(from, at.end as usize),
                "",
            ),
        );
    }

    /// Whether `..` or `..=` begins here, two dots against each other with something
    /// after them that could be the range's end. An open range, `a..`, is not read.
    fn range_follows(&self) -> bool {
        let at = |k: usize| &self.tokens[(self.pos + k).min(self.tokens.len() - 1)];
        let touching = |k: usize| at(k).span.end == at(k + 1).span.start;
        if !matches!(at(1).kind, TokenKind::Dot) || !touching(0) {
            return false;
        }
        let end = if matches!(at(2).kind, TokenKind::Eq) && touching(1) {
            3
        } else {
            2
        };
        !matches!(
            at(end).kind,
            TokenKind::Dot
                | TokenKind::RParen
                | TokenKind::RBracket
                | TokenKind::RBrace
                | TokenKind::Comma
                | TokenKind::Eof
        )
    }

    /// Rust's `a..b` and `a..=b`: Wyrd counts with `range(a, b)`, from `a` up to `b`
    /// and stopping before it. Read as that call — `a..=b` as `range(a, b + 1)` — and
    /// reported once, with the call as the repair.
    fn range(&mut self, low: Expr, start: Span) -> Expr {
        self.bump(); // `.`
        self.bump(); // `.`
        let inclusive = self.at(&TokenKind::Eq) && self.cur_span().start == self.prev_span().end;
        if inclusive {
            self.bump(); // `=`
        }
        let end = self.expr_bp(1);
        let span = join(start, self.prev_span());
        let (high, high_text) = if inclusive {
            self.one_past(end)
        } else {
            let text = self.text(end.span()).to_string();
            (end, text)
        };
        let text = format!("range({}, {high_text})", self.text(low.span()));
        let message = if inclusive {
            "Wyrd has no `..=` ranges: `range(a, b + 1)` counts from `a` through `b`"
        } else {
            "Wyrd has no `..` ranges: `range(a, b)` counts from `a` up to `b` and stops before it"
        };
        self.diagnostics.push(
            Diagnostic::error(codes::FOREIGN_SYNTAX, message, span).with_repair(
                format!("write `{text}`"),
                span,
                text,
            ),
        );
        let arg = |value: Expr| Arg {
            name: None,
            span: value.span(),
            value,
        };
        Expr::Call {
            callee: Box::new(Expr::Name {
                ident: Ident {
                    text: "range".to_string(),
                    span,
                },
                span,
            }),
            args: vec![arg(low), arg(high)],
            span,
        }
    }

    /// `end + 1`, as a tree and as the text a repair writes: a whole number written out
    /// is counted on (`10` → `11`), and anything looser than `+` is parenthesized.
    fn one_past(&self, end: Expr) -> (Expr, String) {
        let span = end.span();
        if let Expr::Lit {
            value: Lit::Int { text },
            ..
        } = &end
        {
            if let Some(next) = text.parse::<i64>().ok().and_then(|n| n.checked_add(1)) {
                let text = next.to_string();
                let lit = Expr::Lit {
                    value: Lit::Int { text: text.clone() },
                    span,
                };
                return (lit, text);
            }
        }
        let written = self.text(span);
        let loose = end.is_block_like()
            || matches!(&end, Expr::Binary { op, .. } if op.binding_power() < BinOp::Add.binding_power());
        let text = if loose {
            format!("({written}) + 1")
        } else {
            format!("{written} + 1")
        };
        let one = Expr::Lit {
            value: Lit::Int {
                text: "1".to_string(),
            },
            span: Span::new(span.end as usize, span.end as usize),
        };
        let sum = Expr::Binary {
            op: BinOp::Add,
            lhs: Box::new(end),
            rhs: Box::new(one),
            span,
        };
        (sum, text)
    }

    /// `xs[i]`: Wyrd has no indexing; `get` answers `Some(item)` or `None`. Read as
    /// `xs.get(i).unwrap()` — like indexing, it is an error when nothing is there — and
    /// reported once with that as the repair. An index that is assigned to is repaired
    /// again in [`Self::assign_stmt`], to `set`.
    fn index(&mut self, base: Expr, start: Span) -> Expr {
        self.bump(); // `[`
        let index = self.with_struct_literals(true, Self::expr);
        self.expect(&TokenKind::RBracket);
        let span = join(start, self.prev_span());
        let text = format!(
            "{}.get({}).unwrap()",
            self.text(base.span()),
            self.text(index.span())
        );
        self.diagnostics.push(
            Diagnostic::error(
                codes::FOREIGN_SYNTAX,
                "Wyrd has no indexing: `get` gives `Some(item)` or `None`, and `unwrap` takes \
                 the item out",
                span,
            )
            .with_repair(format!("write `{text}`"), span, text),
        );
        let method = |receiver: Expr, name: &str, args: Vec<Expr>| Expr::Call {
            callee: Box::new(Expr::Field {
                base: Box::new(receiver),
                field: Ident {
                    text: name.to_string(),
                    span,
                },
                span,
            }),
            args: args
                .into_iter()
                .map(|value| Arg {
                    name: None,
                    span: value.span(),
                    value,
                })
                .collect(),
            span,
        };
        let get = method(base, "get", vec![index]);
        method(get, "unwrap", Vec::new())
    }

    fn prefix(&mut self) -> Expr {
        let start = self.cur_span();
        let op = match self.peek() {
            TokenKind::Amp => {
                self.bump();
                if self.eat(&TokenKind::Mut) {
                    UnOp::RefMut
                } else {
                    UnOp::Ref
                }
            }
            // `&&` lexes as one token; in operand position it is two references.
            TokenKind::AndAnd => {
                self.bump();
                let inner = self.expr_bp(PREFIX_BP);
                let span = join(start, self.prev_span());
                return Expr::Unary {
                    op: UnOp::Ref,
                    expr: Box::new(Expr::Unary {
                        op: UnOp::Ref,
                        expr: Box::new(inner),
                        span,
                    }),
                    span,
                };
            }
            TokenKind::Minus => {
                self.bump();
                UnOp::Neg
            }
            TokenKind::Bang => {
                self.bump();
                UnOp::Not
            }
            _ => return self.primary(),
        };
        let expr = self.expr_bp(PREFIX_BP);
        Expr::Unary {
            op,
            expr: Box::new(expr),
            span: join(start, self.prev_span()),
        }
    }

    /// A function literal, in Wyrd's form or another language's, if one starts here.
    fn function_literal(&mut self) -> Option<Expr> {
        let span = self.cur_span();
        let literal = match self.peek() {
            TokenKind::Fn => {
                self.bump();
                self.closure_rest(span)
            }
            // Other languages' function literals, read as Wyrd's (see `foreign_closure`).
            TokenKind::Pipe | TokenKind::OrOr => self.rust_closure(),
            TokenKind::Ident(word)
                if word == "lambda"
                    && matches!(self.peek2(), TokenKind::Ident(_) | TokenKind::Colon) =>
            {
                self.python_lambda()
            }
            TokenKind::Ident(_) if self.fat_arrow_at(1) => {
                let param = self.param();
                self.bump_fat_arrow();
                self.foreign_closure(span, vec![param], "an arrow function")
            }
            TokenKind::LParen if self.arrow_params_follow() => {
                self.bump(); // `(`
                let mut params = Vec::new();
                while !self.at(&TokenKind::RParen) && !self.at_eof() {
                    params.push(self.param());
                    if !self.eat(&TokenKind::Comma) {
                        break;
                    }
                }
                self.expect(&TokenKind::RParen);
                self.bump_fat_arrow();
                self.foreign_closure(span, params, "an arrow function")
            }
            _ => return None,
        };
        Some(literal)
    }

    /// One dispatch over every token that can begin an operand, so it is as long as
    /// that list.
    #[allow(clippy::too_many_lines)]
    fn primary(&mut self) -> Expr {
        if let Some(literal) = self.function_literal() {
            return literal;
        }
        let span = self.cur_span();
        match self.peek() {
            TokenKind::Int(_) | TokenKind::Float(_) | TokenKind::Str(_) => {
                let lit = self.literal();
                Expr::Lit { value: lit, span }
            }
            TokenKind::True => {
                self.bump();
                Expr::Lit {
                    value: Lit::Bool { value: true },
                    span,
                }
            }
            TokenKind::False => {
                self.bump();
                Expr::Lit {
                    value: Lit::Bool { value: false },
                    span,
                }
            }
            TokenKind::Ident(_) => {
                let ident = self.ident();
                Expr::Name { ident, span }
            }
            // `???`: a hole in a body, an expression not written yet (§6.6).
            TokenKind::Hole => {
                self.bump();
                Expr::Hole { span }
            }
            // `resume` is a reserved word so it cannot be shadowed, but it is *used*
            // as an ordinary call target inside a handler arm (§9.3).
            TokenKind::Resume => {
                self.bump();
                Expr::Name {
                    ident: Ident {
                        text: "resume".to_string(),
                        span,
                    },
                    span,
                }
            }
            TokenKind::LParen if matches!(self.peek2(), TokenKind::RParen) => {
                self.bump();
                self.bump();
                Expr::Lit {
                    value: Lit::Unit,
                    span: join(span, self.prev_span()),
                }
            }
            TokenKind::LParen => {
                self.bump();
                let inner = self.expr_delimited();
                self.expect(&TokenKind::RParen);
                inner
            }
            TokenKind::LBracket => self.list_expr(),
            // `{"a": 1}`: no block can begin `key :`, so this is a map literal.
            TokenKind::LBrace
                if matches!(
                    self.peek2(),
                    TokenKind::Str(_) | TokenKind::Ident(_) | TokenKind::Int(_)
                ) && matches!(self.peek3(), TokenKind::Colon) =>
            {
                self.map_literal()
            }
            TokenKind::LBrace => {
                let block = self.block();
                Expr::Block {
                    span: block.span,
                    block,
                }
            }
            TokenKind::Match => self.match_expr(),
            TokenKind::Handle => self.handle_expr(),
            TokenKind::If => self.if_expr(),
            TokenKind::While => self.while_expr(),
            TokenKind::For => self.for_expr(),
            TokenKind::As => self.as_expr(),
            TokenKind::Grant => self.grant_expr(),
            TokenKind::Return => {
                self.bump();
                let value = self.starts_expr().then(|| Box::new(self.expr()));
                Expr::Return {
                    value,
                    span: join(span, self.prev_span()),
                }
            }
            TokenKind::Break => {
                self.bump();
                Expr::Break { span }
            }
            TokenKind::Continue => {
                self.bump();
                Expr::Continue { span }
            }
            _ => {
                self.diagnostics.push(
                    Diagnostic::error(codes::UNEXPECTED, "expected an expression", span)
                        .with_repair("remove the unexpected token", span, ""),
                );
                self.bump(); // consume so recovery makes progress
                Expr::Error { span }
            }
        }
    }

    fn literal(&mut self) -> Lit {
        let tok = self.bump();
        match tok.kind {
            TokenKind::Int(text) => Lit::Int { text },
            TokenKind::Float(text) => Lit::Float { text },
            TokenKind::Str(value) => Lit::Str { value },
            _ => unreachable!("literal() called on a non-literal token"),
        }
    }

    /// The rest of a function literal after `fn`: `(x, y) -> T { body }`.
    fn closure_rest(&mut self, start: Span) -> Expr {
        self.expect(&TokenKind::LParen);
        let mut params = Vec::new();
        while !self.at(&TokenKind::RParen) && !self.at_eof() {
            params.push(self.param());
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(&TokenKind::RParen);
        let ret = if self.eat(&TokenKind::Arrow) {
            Some(self.type_())
        } else {
            None
        };
        let (uses, uses_span) = if self.at(&TokenKind::Uses) {
            let (uses, uses_span) = self.uses_clause();
            (uses, Some(uses_span))
        } else {
            (Vec::new(), None)
        };
        // `fn(x) => x * 2`, `fn(x: Int) -> Int => x * 2`: `=>` and an expression is the
        // block `{ x * 2 }`, read into the same tree (ADR-0016). Another language's
        // literal without `fn` is still a habit (`foreign_closure`).
        let body = if self.fat_arrow_at(0) {
            self.bump_fat_arrow();
            self.arrow_body()
        } else {
            self.block()
        };
        Expr::Closure {
            params,
            ret,
            uses,
            uses_span,
            body,
            span: join(start, self.prev_span()),
        }
    }

    /// Whether the token `offset` places ahead begins `=>`: an `=` with a `>` right
    /// against it.
    fn fat_arrow_at(&self, offset: usize) -> bool {
        let at = |k: usize| &self.tokens[(self.pos + k).min(self.tokens.len() - 1)];
        matches!(at(offset).kind, TokenKind::Eq)
            && matches!(at(offset + 1).kind, TokenKind::Gt)
            && at(offset).span.end == at(offset + 1).span.start
    }

    fn bump_fat_arrow(&mut self) {
        self.bump(); // `=`
        self.bump(); // `>`
    }

    /// Whether `(` begins an arrow function's parameter list: `()`, `(x)`, or
    /// `(x, y)`, then `=>`.
    fn arrow_params_follow(&self) -> bool {
        let kind = |k: usize| &self.tokens[(self.pos + k).min(self.tokens.len() - 1)].kind;
        let mut k = 1;
        if !matches!(kind(k), TokenKind::RParen) {
            loop {
                if !matches!(kind(k), TokenKind::Ident(_)) {
                    return false;
                }
                k += 1;
                match kind(k) {
                    TokenKind::Comma => k += 1,
                    TokenKind::RParen => break,
                    _ => return false,
                }
            }
        }
        self.fat_arrow_at(k + 1)
    }

    /// Rust's `|x, y| body` and `|| body`.
    fn rust_closure(&mut self) -> Expr {
        let start = self.cur_span();
        let mut params = Vec::new();
        if self.eat(&TokenKind::Pipe) {
            while !self.at(&TokenKind::Pipe) && !self.at_eof() {
                params.push(self.param());
                if !self.eat(&TokenKind::Comma) {
                    break;
                }
            }
            self.expect(&TokenKind::Pipe);
        } else {
            self.bump(); // `||`: no parameters
        }
        self.foreign_closure(start, params, "a Rust closure")
    }

    /// Python's `lambda x, y: body`.
    fn python_lambda(&mut self) -> Expr {
        let start = self.cur_span();
        self.bump(); // `lambda`
        let mut params = Vec::new();
        while matches!(self.peek(), TokenKind::Ident(_)) {
            let name = self.ident();
            params.push(Param {
                span: name.span,
                name,
                ty: None,
                bound: None,
                mutable: false,
            });
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(&TokenKind::Colon);
        self.foreign_closure(start, params, "a Python lambda")
    }

    /// Another language's function literal, its parameters already read: read its body
    /// — a block, or a single expression — and build the Wyrd literal it means,
    /// `fn(x) { … }`. Reported once, with that canonical text as the repair, so nothing
    /// after it cascades.
    fn foreign_closure(&mut self, start: Span, params: Vec<Param>, form: &str) -> Expr {
        let body = self.arrow_body();
        let span = join(start, self.prev_span());
        let closure = Expr::Closure {
            params,
            ret: None,
            uses: Vec::new(),
            uses_span: None,
            body,
            span,
        };
        let text = crate::format::format_expression(&closure, 0);
        let description = if text.contains('\n') {
            "write it as a `fn` literal with a block for a body".to_string()
        } else {
            format!("write `{text}`")
        };
        let written = self.hanging(span, &text);
        self.diagnostics.push(
            Diagnostic::error(
                codes::FOREIGN_SYNTAX,
                format!("{form}: Wyrd writes a function literal as `fn(x) {{ … }}`"),
                span,
            )
            .with_repair(description, span, written),
        );
        closure
    }

    /// What follows a literal's arrow: a block, or one expression, which is the block
    /// whose value it is.
    fn arrow_body(&mut self) -> Block {
        if self.at(&TokenKind::LBrace) {
            return self.block();
        }
        let tail = self.expr();
        Block {
            stmts: Vec::new(),
            span: tail.span(),
            tail: Some(Box::new(tail)),
        }
    }

    /// `fn helper(x) { … }` inside a body. Wyrd has no nested named functions; the same
    /// thing is a function literal bound to the name, so it is read as one and
    /// repaired to `let helper = fn(x) { … }`.
    fn nested_fn(&mut self) -> Stmt {
        let start = self.cur_span();
        self.bump(); // `fn`
        let name = self.ident();
        let head = join(start, name.span);
        let value = self.closure_rest(start);
        self.diagnostics.push(
            Diagnostic::error(
                codes::FOREIGN_SYNTAX,
                "Wyrd has no nested named functions: bind a function literal to the name",
                head,
            )
            .with_repair(
                format!("write `let {} = fn(…)`", name.text),
                head,
                format!("let {} = fn", name.text),
            ),
        );
        Stmt::Let {
            mutable: false,
            name,
            ty: None,
            value,
            span: join(start, self.prev_span()),
        }
    }

    /// `{"a": 1, "b": 2}` — Python's or JavaScript's map literal. Wyrd has none (a `{`
    /// opens a block, and a map is built with `Map.from`), so the literal is reported
    /// once and read as the `Map.from` call it means. A bare key is a string, as in a
    /// JavaScript object literal.
    fn map_literal(&mut self) -> Expr {
        let start = self.cur_span();
        self.bump(); // `{`
        let mut pairs = Vec::new();
        while !self.at(&TokenKind::RBrace) && !self.at_eof() {
            let before = self.pos;
            let key = match self.peek().clone() {
                TokenKind::Ident(value) if matches!(self.peek2(), TokenKind::Colon) => {
                    let span = self.cur_span();
                    self.bump();
                    Expr::Lit {
                        value: Lit::Str { value },
                        span,
                    }
                }
                _ => self.expr_delimited(),
            };
            self.expect(&TokenKind::Colon);
            let value = self.expr_delimited();
            let span = join(key.span(), value.span());
            pairs.push(Expr::List {
                elems: vec![key, value],
                span,
            });
            if !self.eat(&TokenKind::Comma) || self.pos == before {
                break;
            }
        }
        self.expect(&TokenKind::RBrace);
        let span = join(start, self.prev_span());
        let name = |text: &str| Ident {
            text: text.to_string(),
            span,
        };
        let call = Expr::Call {
            callee: Box::new(Expr::Field {
                base: Box::new(Expr::Name {
                    ident: name("Map"),
                    span,
                }),
                field: name("from"),
                span,
            }),
            args: vec![Arg {
                name: None,
                value: Expr::List { elems: pairs, span },
                span,
            }],
            span,
        };
        let text = crate::format::format_expression(&call, 0);
        self.diagnostics.push(
            Diagnostic::error(
                codes::FOREIGN_SYNTAX,
                "Wyrd has no map literal: `{` opens a block",
                span,
            )
            .with_repair(format!("build the map with `{text}`"), span, text),
        );
        call
    }

    fn list_expr(&mut self) -> Expr {
        let start = self.cur_span();
        self.bump(); // `[`
        let mut elems = Vec::new();
        while !self.at(&TokenKind::RBracket) && !self.at_eof() {
            elems.push(self.expr_delimited());
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(&TokenKind::RBracket);
        Expr::List {
            elems,
            span: join(start, self.prev_span()),
        }
    }

    /// The arguments of a call. `labels` says the call is to `declassify`, where the
    /// labels a result keeps are written as a set (§11.3, ADR-0041).
    fn call_args(&mut self, labels: bool) -> Vec<Arg> {
        self.bump(); // `(`
        let mut args = Vec::new();
        while !self.at(&TokenKind::RParen) && !self.at_eof() {
            let start = self.cur_span();
            // Named argument: `ident: expr`.
            let name = if matches!(self.peek(), TokenKind::Ident(_))
                && matches!(self.peek2(), TokenKind::Colon)
            {
                let n = self.ident();
                self.bump(); // `:`
                Some(n)
            } else {
                None
            };
            // `to: {internal}`, or the same in the place of `to` (any argument after the
            // first with no name). The first is the value, where braces open a block.
            let to = match &name {
                Some(name) => name.text == "to",
                None => !args.is_empty(),
            };
            let value = if labels && to && self.label_set_ahead() {
                self.label_set()
            } else {
                self.expr_delimited()
            };
            args.push(Arg {
                name,
                value,
                span: join(start, self.prev_span()),
            });
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(&TokenKind::RParen);
        args
    }

    /// Whether a set of labels is next: `{`, names with commas between them, `}`, and
    /// then the end of the argument. A block holding one name reads the same up to its
    /// `}`; as `declassify`'s `to:` it is the label that is meant.
    fn label_set_ahead(&self) -> bool {
        let kind = |ahead: usize| &self.tokens[(self.pos + ahead).min(self.tokens.len() - 1)].kind;
        if !matches!(kind(0), TokenKind::LBrace) {
            return false;
        }
        let mut at = 1;
        loop {
            match kind(at) {
                TokenKind::RBrace => break,
                TokenKind::Ident(_) => match kind(at + 1) {
                    TokenKind::Comma => at += 2,
                    TokenKind::RBrace => {
                        at += 1;
                        break;
                    }
                    _ => return false,
                },
                _ => return false,
            }
        }
        matches!(kind(at + 1), TokenKind::Comma | TokenKind::RParen)
    }

    /// `{internal, pii}`: a set of labels, as a field writes its own after `@`.
    fn label_set(&mut self) -> Expr {
        let start = self.cur_span();
        self.bump(); // `{`
        let labels = self.ident_list(&TokenKind::RBrace);
        self.expect(&TokenKind::RBrace);
        Expr::Labels {
            labels,
            span: join(start, self.prev_span()),
        }
    }

    fn match_expr(&mut self) -> Expr {
        let start = self.cur_span();
        self.bump(); // `match`
        let scrutinee = Box::new(self.expr_no_struct());
        self.expect(&TokenKind::LBrace);
        let mut arms = Vec::new();
        // For each arm, the list pattern it was written with, if it was.
        let mut lists = Vec::new();
        let mut cons = false;
        while !self.at(&TokenKind::RBrace) && !self.at_eof() {
            let before = self.pos;
            let a_start = self.cur_span();
            let (pattern, list) = if self.at(&TokenKind::LBracket) {
                let list = self.list_pattern();
                (Pattern::Wildcard { span: list.span }, Some(list))
            } else {
                let pattern = self.pattern();
                match self.cons_pattern(&pattern) {
                    Some(list) => {
                        cons = true;
                        (Pattern::Wildcard { span: list.span }, Some(list))
                    }
                    None => (pattern, None),
                }
            };
            self.arm_arrow();
            let body = self.expr_delimited();
            arms.push(Arm {
                pattern,
                body,
                span: join(a_start, self.prev_span()),
            });
            lists.push(list);
            self.eat(&TokenKind::Comma); // optional separator
            if self.pos == before {
                self.bump(); // guarantee progress on a stuck arm
            }
        }
        self.expect(&TokenKind::RBrace);
        let span = join(start, self.prev_span());
        if lists.iter().any(Option::is_some) {
            let message = if cons {
                "Wyrd's lists have no `Nil` and `Cons`: a list is tested with `is_empty` and \
                 `len`, and taken apart with `get` and `skip`"
            } else {
                "Wyrd has no list patterns: a list is tested with `is_empty` and `len`, and \
                 taken apart with `get` and `skip`"
            };
            return self.list_match(*scrutinee, arms, &lists, span, message);
        }
        Expr::Match {
            scrutinee,
            arms,
            span,
        }
    }

    /// `[]`, `[x, y]`, `[first, ..rest]`: another language's list pattern, its opening
    /// `[` next. The rest of a list is written `..rest`, `...rest`, `*rest`, or
    /// `| rest`.
    fn list_pattern(&mut self) -> ListPattern {
        let start = self.cur_span();
        self.bump(); // `[`
        let mut list = ListPattern {
            items: Vec::new(),
            rest: Rest::None,
            simple: true,
            span: start,
        };
        while !self.at(&TokenKind::RBracket) && !self.at_eof() {
            let rest_follows = match self.peek() {
                TokenKind::Dot => {
                    while self.at(&TokenKind::Dot) {
                        self.bump();
                    }
                    true
                }
                TokenKind::Star | TokenKind::Pipe => {
                    self.bump();
                    true
                }
                _ => false,
            };
            match self.peek().clone() {
                _ if !matches!(list.rest, Rest::None) => {
                    list.simple = false; // something after the rest
                    self.bump();
                }
                TokenKind::Ident(text) if rest_follows => {
                    let ident = self.ident();
                    list.rest = if text == "_" {
                        Rest::Dropped
                    } else {
                        Rest::Named(ident)
                    };
                }
                _ if rest_follows => list.rest = Rest::Dropped,
                TokenKind::Ident(text) if text == "_" => {
                    self.bump();
                    list.items.push(None);
                }
                TokenKind::Ident(text) if text.starts_with(|c: char| c.is_ascii_lowercase()) => {
                    let ident = self.ident();
                    // `[head | tail]` has no comma before the rest.
                    list.items.push(Some(ident));
                }
                _ => {
                    // A pattern inside the list: not rewritten. Skip the whole of it.
                    list.simple = false;
                    self.skip_list_item();
                }
            }
            if !self.eat(&TokenKind::Comma) && !self.at(&TokenKind::Pipe) {
                break;
            }
        }
        self.expect(&TokenKind::RBracket);
        list.span = join(start, self.prev_span());
        list
    }

    /// `Nil` and `Cons(head, tail)`, a cons list's patterns, where no enum in the source
    /// declares them: they mean `[]` and `[head, ..tail]`, and are read as those list
    /// patterns. A `Cons` whose parts are not names is a list pattern too, but not a
    /// simple one, so it is reported without a rewrite.
    fn cons_pattern(&self, pattern: &Pattern) -> Option<ListPattern> {
        if self.cons == ConsNames::Declared {
            return None;
        }
        match pattern {
            Pattern::Ident { ident, span } if ident.text == "Nil" => Some(ListPattern {
                items: Vec::new(),
                rest: Rest::None,
                simple: true,
                span: *span,
            }),
            Pattern::Ctor { path, args, span } if matches!(path.segments.as_slice(), [only] if only.text == "Cons") =>
            {
                let name = |part: &Pattern| match part {
                    Pattern::Wildcard { .. } => Some(None),
                    Pattern::Ident { ident, .. }
                        if ident.text.starts_with(|c: char| c.is_ascii_lowercase()) =>
                    {
                        Some(Some(ident.clone()))
                    }
                    _ => None,
                };
                let (head, tail) = match args.as_slice() {
                    [head, tail] => (name(head), name(tail)),
                    _ => (None, None),
                };
                let simple = head.is_some() && tail.is_some();
                let rest = match tail.flatten() {
                    Some(ident) => Rest::Named(ident),
                    None => Rest::Dropped,
                };
                Some(ListPattern {
                    items: vec![head.flatten()],
                    rest,
                    simple,
                    span: *span,
                })
            }
            _ => None,
        }
    }

    /// Skip one item of a list pattern: to the `,` or `]` that ends it, past any
    /// brackets it opens itself.
    fn skip_list_item(&mut self) {
        let mut depth = 0usize;
        while !self.at_eof() {
            match self.peek() {
                TokenKind::LParen | TokenKind::LBracket | TokenKind::LBrace => depth += 1,
                TokenKind::RParen | TokenKind::RBrace | TokenKind::RBracket if depth > 0 => {
                    depth -= 1;
                }
                TokenKind::RBracket | TokenKind::Comma if depth == 0 => return,
                _ => {}
            }
            self.bump();
        }
    }

    /// A `match` whose arms take a list apart by pattern, which Wyrd does not have: it
    /// tests a list with `is_empty` and `len`, and takes it apart with `get` and `skip`.
    /// Where the arms are simple and cover every length, the `match` is read as those
    /// tests and repaired to them, so its arms do not cascade. Otherwise it is reported
    /// with no edit: no one rewrite of it is certain.
    fn list_match(
        &mut self,
        scrutinee: Expr,
        arms: Vec<Arm>,
        lists: &[Option<ListPattern>],
        span: Span,
        message: &'static str,
    ) -> Expr {
        let Some(tests) = list_tests(&scrutinee, &arms, lists, span) else {
            self.diagnostics
                .push(Diagnostic::error(codes::UNEXPECTED, message, span));
            return Expr::Match {
                scrutinee: Box::new(scrutinee),
                arms,
                span,
            };
        };
        // What was written inside is rewritten with the arms: one diagnostic.
        self.diagnostics.retain(|d| {
            d.code != codes::FOREIGN_SYNTAX || d.span.start < span.start || d.span.end > span.end
        });
        let written = self.hanging(span, &crate::format::format_expression(&tests, 0));
        self.diagnostics.push(
            Diagnostic::error(codes::FOREIGN_SYNTAX, message, span).with_repair(
                "write the tests the patterns stand for",
                span,
                written,
            ),
        );
        tests
    }

    /// `handle <expr> { effect.op(p, q) -> body … }` (§9.3).
    fn handle_expr(&mut self) -> Expr {
        let start = self.cur_span();
        self.bump(); // `handle`
        let body = Box::new(self.expr_no_struct());
        let named = self.handle_with();
        let open = self.cur_span();
        self.expect(&TokenKind::LBrace);
        let mut arms = Vec::new();
        // Where each arm that names no effect starts, for Koka's form.
        let mut unqualified = Vec::new();
        while !self.at(&TokenKind::RBrace) && !self.at_eof() {
            let before = self.pos;
            let a_start = self.cur_span();
            let mut operation = self.dotted_path();
            if let Some(effect) = named.as_ref().map(|named| &named.effect) {
                if operation.segments.len() == 1 {
                    unqualified.push(operation.span.start as usize);
                    operation.segments.insert(0, effect.clone());
                }
            }
            let mut params = Vec::new();
            if self.eat(&TokenKind::LParen) {
                params = self.ident_list(&TokenKind::RParen);
                self.expect(&TokenKind::RParen);
            }
            self.arm_arrow();
            let arm_body = self.expr_delimited();
            arms.push(HandlerArm {
                operation,
                params,
                body: arm_body,
                span: join(a_start, self.prev_span()),
            });
            self.eat(&TokenKind::Comma); // optional separator
            if self.pos == before {
                self.bump(); // guarantee progress on a stuck arm
            }
        }
        self.expect(&TokenKind::RBrace);
        if let Some(named) = named {
            self.effect_named_once(&named, open, &unqualified);
        }
        Expr::Handle {
            body,
            arms,
            span: join(start, self.prev_span()),
        }
    }

    /// `handle e with { … }`, as OCaml writes a handler, and `handle e with random { … }`,
    /// as Koka does: Wyrd's arms follow the expression handled directly. OCaml's `with`
    /// is reported here, its removal the repair, so the arms after it parse as arms
    /// rather than cascading. Koka's also names the effect, once, for arms that leave
    /// their operations unqualified: that is returned, and reported once the arms are
    /// read ([`Self::effect_named_once`]).
    fn handle_with(&mut self) -> Option<NamedEffect> {
        let is_with = matches!(self.peek(), TokenKind::Ident(text) if text == "with");
        if !is_with {
            return None;
        }
        let word = self.cur_span();
        let from = self.prev_span().end as usize;
        match (self.peek2(), self.peek3()) {
            (TokenKind::LBrace, _) => {
                self.bump(); // `with`
                self.diagnostics.push(
                    Diagnostic::error(
                        codes::FOREIGN_SYNTAX,
                        "a `handle` in Wyrd has no `with`: its arms follow the expression it \
                         handles",
                        word,
                    )
                    .with_repair(
                        "remove `with`",
                        Span::new(from, word.end as usize),
                        "",
                    ),
                );
                None
            }
            (TokenKind::Ident(_), TokenKind::LBrace) => {
                self.bump(); // `with`
                let effect = self.ident();
                Some(NamedEffect { effect, from })
            }
            _ => None,
        }
    }

    /// Koka's handler, `handle e with random { next_int(n) -> … }`, read as Wyrd's:
    /// each arm names its effect, `random.next_int(n) -> …`, and there is no `with`.
    /// One diagnostic, whose repair rewrites the arms with the effect named in each —
    /// the program's own text otherwise — so nothing in them cascades.
    fn effect_named_once(&mut self, named: &NamedEffect, open: Span, unqualified: &[usize]) {
        let close = self.prev_span().end as usize;
        let effect = &named.effect.text;
        let mut arms = String::from(" ");
        let mut at = open.start as usize;
        for &start in unqualified {
            arms.push_str(self.source.get(at..start).unwrap_or_default());
            arms.push_str(effect);
            arms.push('.');
            at = start;
        }
        arms.push_str(self.source.get(at..close).unwrap_or_default());
        let span = Span::new(named.from, close);
        let written = join(Span::new(named.from, named.from), named.effect.span);
        // The first arm that names no effect, as the example: `random.next_int(…)`.
        let op: String = unqualified
            .first()
            .and_then(|&start| self.source.get(start..))
            .map_or_else(
                || "op".to_string(),
                |rest| {
                    rest.chars()
                        .take_while(|c| c.is_alphanumeric() || *c == '_')
                        .collect()
                },
            );
        self.diagnostics.push(
            Diagnostic::error(
                codes::FOREIGN_SYNTAX,
                format!(
                    "a `handle` in Wyrd names the effect in each arm, `{effect}.{op}(…) -> …`, \
                     and has no `with`"
                ),
                written,
            )
            .with_repair(
                format!("remove `with {effect}` and name `{effect}` in each arm"),
                span,
                arms,
            ),
        );
    }

    /// `if cond { … }`, optionally `else { … }` or `else if …`.
    fn if_expr(&mut self) -> Expr {
        let start = self.cur_span();
        self.bump(); // `if`
        let cond = Box::new(self.expr_no_struct());
        let then_block = self.block();
        let else_branch = if self.eat(&TokenKind::Else) {
            if self.at(&TokenKind::If) {
                // An `else if` chain recurses here rather than through `expr_bp`, so
                // it needs its own depth guard to stay stack-safe on hostile input.
                if self.depth >= MAX_DEPTH {
                    self.trip_depth();
                    return Expr::Error {
                        span: self.cur_span(),
                    };
                }
                self.depth += 1;
                let nested = self.if_expr();
                self.depth -= 1;
                Some(Box::new(nested))
            } else {
                let block = self.block();
                Some(Box::new(Expr::Block {
                    span: block.span,
                    block,
                }))
            }
        } else {
            None
        };
        Expr::If {
            cond,
            then_block,
            else_branch,
            span: join(start, self.prev_span()),
        }
    }

    /// `while cond { … }`
    fn while_expr(&mut self) -> Expr {
        let start = self.cur_span();
        self.bump(); // `while`
        let cond = Box::new(self.expr_no_struct());
        let body = self.block();
        Expr::While {
            cond,
            body,
            span: join(start, self.prev_span()),
        }
    }

    /// `for name in iterable { … }`
    fn for_expr(&mut self) -> Expr {
        let start = self.cur_span();
        self.bump(); // `for`
        let mutable = self.eat(&TokenKind::Var);
        let var = self.ident();
        self.expect(&TokenKind::In);
        let iter = Box::new(self.expr_no_struct());
        let body = self.block();
        Expr::For {
            var,
            mutable,
            iter,
            body,
            span: join(start, self.prev_span()),
        }
    }

    /// `as principal { … }`
    fn as_expr(&mut self) -> Expr {
        let start = self.cur_span();
        self.bump(); // `as`
        let principal = Box::new(self.expr_no_struct());
        let body = self.block();
        Expr::As {
            principal,
            body,
            span: join(start, self.prev_span()),
        }
    }

    /// `grant { name: value, … } in { … }`
    fn grant_expr(&mut self) -> Expr {
        let start = self.cur_span();
        self.bump(); // `grant`
        self.expect(&TokenKind::LBrace);
        let mut grants = Vec::new();
        while !self.at(&TokenKind::RBrace) && !self.at_eof() {
            let g_start = self.cur_span();
            let name = self.ident();
            self.expect(&TokenKind::Colon);
            let value = self.expr_delimited();
            grants.push(FieldInit {
                name,
                value,
                span: join(g_start, self.prev_span()),
            });
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(&TokenKind::RBrace);
        self.expect(&TokenKind::In);
        let body = self.block();
        Expr::Grant {
            grants,
            body,
            span: join(start, self.prev_span()),
        }
    }

    /// Whether `lhs {` begins a record literal: the name must be capitalised (a type),
    /// and the brace must hold `field:` or be empty. Both checks keep a block that
    /// merely follows a name on the next line from being misread as a record.
    fn record_follows(&self, lhs: &Expr) -> bool {
        if self.no_struct {
            return false;
        }
        let Expr::Name { ident, .. } = lhs else {
            return false;
        };
        if !ident.text.starts_with(|c: char| c.is_ascii_uppercase()) {
            return false;
        }
        match self.peek2() {
            TokenKind::RBrace => true,
            TokenKind::Ident(_) => matches!(self.peek3(), TokenKind::Colon),
            _ => false,
        }
    }

    /// `Name { field: value, … }` — the name is already parsed.
    fn record_literal(&mut self, name: Ident, start: Span) -> Expr {
        self.bump(); // `{`
        let mut fields = Vec::new();
        while !self.at(&TokenKind::RBrace) && !self.at_eof() {
            let f_start = self.cur_span();
            let field = self.ident();
            self.expect(&TokenKind::Colon);
            let value = self.expr_delimited();
            fields.push(FieldInit {
                name: field,
                value,
                span: join(f_start, self.prev_span()),
            });
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        self.expect(&TokenKind::RBrace);
        Expr::Record {
            name,
            fields,
            span: join(start, self.prev_span()),
        }
    }

    // --- Patterns ---------------------------------------------------------------

    fn pattern(&mut self) -> Pattern {
        if self.depth >= MAX_DEPTH {
            self.trip_depth();
            return Pattern::Wildcard {
                span: self.cur_span(),
            };
        }
        self.depth += 1;
        let pat = self.pattern_inner();
        self.depth -= 1;
        pat
    }

    fn pattern_inner(&mut self) -> Pattern {
        let span = self.cur_span();
        match self.peek() {
            TokenKind::Int(_) | TokenKind::Float(_) | TokenKind::Str(_) => {
                let value = self.literal();
                Pattern::Lit { value, span }
            }
            TokenKind::True | TokenKind::False => {
                let value = matches!(self.peek(), TokenKind::True);
                self.bump();
                Pattern::Lit {
                    value: Lit::Bool { value },
                    span,
                }
            }
            TokenKind::LParen if matches!(self.peek2(), TokenKind::RParen) => {
                self.bump();
                self.bump();
                Pattern::Lit {
                    value: Lit::Unit,
                    span: join(span, self.prev_span()),
                }
            }
            TokenKind::Ident(text) if text == "_" => {
                self.bump();
                Pattern::Wildcard { span }
            }
            TokenKind::Ident(_) => {
                let path = self.dotted_path();
                if self.at(&TokenKind::LParen) {
                    self.bump();
                    let mut args = Vec::new();
                    while !self.at(&TokenKind::RParen) && !self.at_eof() {
                        args.push(self.pattern());
                        if !self.eat(&TokenKind::Comma) {
                            break;
                        }
                    }
                    self.expect(&TokenKind::RParen);
                    Pattern::Ctor {
                        path,
                        args,
                        span: join(span, self.prev_span()),
                    }
                } else if path.segments.len() == 1 {
                    Pattern::Ident {
                        ident: path.segments.into_iter().next().unwrap(),
                        span,
                    }
                } else {
                    Pattern::Ctor {
                        path,
                        args: Vec::new(),
                        span: join(span, self.prev_span()),
                    }
                }
            }
            _ => {
                self.diagnostics.push(
                    Diagnostic::error(codes::UNEXPECTED, "expected a pattern", span).with_repair(
                        "use the wildcard pattern `_`",
                        span,
                        "_",
                    ),
                );
                Pattern::Wildcard { span }
            }
        }
    }

    // --- Shared helpers ---------------------------------------------------------

    /// A dotted path `a.b.c`, stopping before a `.` that is not followed by an
    /// identifier (e.g. the `.{` of a `use` group).
    fn dotted_path(&mut self) -> Path {
        let start = self.cur_span();
        let mut segments = vec![self.ident()];
        while (self.at(&TokenKind::Dot) || self.at(&TokenKind::ColonColon))
            && matches!(self.peek2(), TokenKind::Ident(_))
        {
            self.path_separator();
            segments.push(self.ident());
        }
        Path {
            segments,
            span: join(start, self.prev_span()),
        }
    }

    /// A comma-separated list of identifiers up to (not including) `end`.
    fn ident_list(&mut self, end: &TokenKind) -> Vec<Ident> {
        let mut out = Vec::new();
        while !self.at(end) && !self.at_eof() {
            out.push(self.ident());
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        out
    }
}

/// Whether `callee` is `declassify`, by that name alone or as an operation
/// (`d.declassify`): the one call among whose arguments a set of labels is read
/// (§11.3, ADR-0041).
fn declassifies(callee: &Expr) -> bool {
    match callee {
        Expr::Name { ident, .. } => ident.text == "declassify",
        Expr::Field { field, .. } => field.text == "declassify",
        _ => false,
    }
}

/// Binding power of prefix operators — tighter than any infix operator.
const PREFIX_BP: u8 = 11;

/// The binary operator an infix token denotes, or `None` if it is not one. Its
/// precedence comes from [`BinOp::binding_power`], which the printer reads too.
/// Whether a token can only continue an expression, never begin one: `.`, `?`, and
/// the infix operators except `-` and `&&` (which also start a negation or a double
/// reference). After a block-like statement head these continue the expression,
/// because ending the statement there could never parse.
fn only_continues(kind: &TokenKind) -> bool {
    matches!(kind, TokenKind::Dot | TokenKind::Question)
        || (infix_op(kind).is_some() && !matches!(kind, TokenKind::Minus | TokenKind::AndAnd))
}

fn infix_op(kind: &TokenKind) -> Option<BinOp> {
    let op = match kind {
        TokenKind::OrOr => BinOp::Or,
        TokenKind::AndAnd => BinOp::And,
        TokenKind::EqEq => BinOp::Eq,
        TokenKind::NotEq => BinOp::Ne,
        TokenKind::Lt => BinOp::Lt,
        TokenKind::Gt => BinOp::Gt,
        TokenKind::LtEq => BinOp::Le,
        TokenKind::GtEq => BinOp::Ge,
        TokenKind::PlusPlus => BinOp::Concat,
        TokenKind::Plus => BinOp::Add,
        TokenKind::Minus => BinOp::Sub,
        TokenKind::Star => BinOp::Mul,
        TokenKind::Slash => BinOp::Div,
        TokenKind::Percent => BinOp::Rem,
        _ => return None,
    };
    Some(op)
}

/// The assignment operator a token denotes, if any.
fn assign_op(kind: &TokenKind) -> Option<AssignOp> {
    match kind {
        TokenKind::Eq => Some(AssignOp::Set),
        TokenKind::PlusEq => Some(AssignOp::Add),
        TokenKind::MinusEq => Some(AssignOp::Sub),
        _ => None,
    }
}

/// The effect a Koka handler names once, after its `with`, and where the text from the
/// handled expression's end to the arms begins.
struct NamedEffect {
    effect: Ident,
    from: usize,
}

/// Another language's list pattern: the names it binds to the first items (`None`
/// for `_`), and what it does with the rest.
struct ListPattern {
    items: Vec<Option<Ident>>,
    rest: Rest,
    /// Whether every item is a name or `_`: a pattern inside the list is not rewritten.
    simple: bool,
    span: Span,
}

/// What a list pattern does with the items after the ones it names.
enum Rest {
    /// There are none: the pattern matches a list of exactly its length.
    None,
    /// `..`, `.._`: any number more, not kept.
    Dropped,
    /// `..rest`: any number more, bound to a name.
    Named(Ident),
}

/// What a branch of a list `match` asks of the list's length.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Length {
    Exactly(usize),
    AtLeast(usize),
}

/// `receiver.name(args)`, built rather than parsed.
fn method_call(receiver: Expr, name: &str, args: Vec<Expr>, span: Span) -> Expr {
    Expr::Call {
        callee: Box::new(Expr::Field {
            base: Box::new(receiver),
            field: Ident {
                text: name.to_string(),
                span,
            },
            span,
        }),
        args: args
            .into_iter()
            .map(|value| Arg {
                name: None,
                span: value.span(),
                value,
            })
            .collect(),
        span,
    }
}

fn int_literal(n: usize, span: Span) -> Expr {
    Expr::Lit {
        value: Lit::Int {
            text: n.to_string(),
        },
        span,
    }
}

/// `let name = value`, built rather than parsed.
fn let_stmt(name: &Ident, value: Expr) -> Stmt {
    Stmt::Let {
        mutable: false,
        name: name.clone(),
        ty: None,
        span: name.span,
        value,
    }
}

/// What one arm of a list `match` asks of the list's length, and the names it takes
/// out of the list before its body runs — `None` if the arm is not one the rewrite
/// reads: a list pattern with a pattern inside it, or an arm that is neither a list
/// pattern nor a catch-all.
fn list_arm(
    scrutinee: &Expr,
    arm: &Arm,
    list: Option<&ListPattern>,
) -> Option<(Length, Vec<Stmt>)> {
    let Some(list) = list else {
        return match &arm.pattern {
            Pattern::Wildcard { .. } => Some((Length::AtLeast(0), Vec::new())),
            Pattern::Ident { ident, .. }
                if ident.text.starts_with(|c: char| c.is_ascii_lowercase()) =>
            {
                Some((Length::AtLeast(0), vec![let_stmt(ident, scrutinee.clone())]))
            }
            _ => None,
        };
    };
    if !list.simple {
        return None;
    }
    let mut taken = Vec::new();
    for (index, item) in list.items.iter().enumerate() {
        if let Some(name) = item {
            let got = method_call(
                scrutinee.clone(),
                "get",
                vec![int_literal(index, name.span)],
                name.span,
            );
            taken.push(let_stmt(
                name,
                method_call(got, "unwrap", Vec::new(), name.span),
            ));
        }
    }
    let count = list.items.len();
    let length = match &list.rest {
        Rest::None => Length::Exactly(count),
        Rest::Dropped => Length::AtLeast(count),
        Rest::Named(name) => {
            let skipped = method_call(
                scrutinee.clone(),
                "skip",
                vec![int_literal(count, name.span)],
                name.span,
            );
            taken.push(let_stmt(name, skipped));
            Length::AtLeast(count)
        }
    };
    Some((length, taken))
}

/// The tests a `match` by list patterns stands for, as an `if` chain — where the
/// scrutinee is a variable or a field (it is read more than once), every list pattern
/// is simple, any other arm is a catch-all, and the arms cover every length.
fn list_tests(
    scrutinee: &Expr,
    arms: &[Arm],
    lists: &[Option<ListPattern>],
    span: Span,
) -> Option<Expr> {
    if !is_place(scrutinee) {
        return None;
    }
    let mut branches: Vec<(Length, Block)> = Vec::new();
    for (arm, list) in arms.iter().zip(lists) {
        let (length, stmts) = list_arm(scrutinee, arm, list.as_ref())?;
        let body = Block {
            stmts,
            tail: Some(Box::new(arm.body.clone())),
            span: arm.span,
        };
        branches.push((length, body));
        if length == Length::AtLeast(0) {
            break; // nothing after a catch-all is reached
        }
    }
    // Every length has to reach some branch: the last one is then the `else`.
    let open_from = branches
        .iter()
        .filter_map(|(length, _)| match length {
            Length::AtLeast(n) => Some(*n),
            Length::Exactly(_) => None,
        })
        .min()?;
    let covered = (0..open_from).all(|n| {
        branches
            .iter()
            .any(|(length, _)| *length == Length::Exactly(n))
    });
    if !covered {
        return None;
    }
    let (_, otherwise) = branches.pop()?;
    let mut tests = Expr::Block {
        block: otherwise,
        span,
    };
    for (length, body) in branches.into_iter().rev() {
        let count = || method_call(scrutinee.clone(), "len", Vec::new(), span);
        let cond = match length {
            Length::Exactly(0) => method_call(scrutinee.clone(), "is_empty", Vec::new(), span),
            Length::Exactly(n) => Expr::Binary {
                op: BinOp::Eq,
                lhs: Box::new(count()),
                rhs: Box::new(int_literal(n, span)),
                span,
            },
            Length::AtLeast(n) => Expr::Binary {
                op: BinOp::Ge,
                lhs: Box::new(count()),
                rhs: Box::new(int_literal(n, span)),
                span,
            },
        };
        tests = Expr::If {
            cond: Box::new(cond),
            then_block: body,
            else_branch: Some(Box::new(tests)),
            span,
        };
    }
    // A single catch-all arm leaves a bare block: still the `match`'s value.
    Some(tests)
}

/// The base and index of an `xs[i]` the parser read as `xs.get(i).unwrap()`.
fn indexed(expr: &Expr) -> Option<(&Expr, &Expr)> {
    let Expr::Call { callee, args, .. } = expr else {
        return None;
    };
    let Expr::Field {
        base: get, field, ..
    } = &**callee
    else {
        return None;
    };
    if field.text != "unwrap" || !args.is_empty() || field.span != expr.span() {
        return None;
    }
    let Expr::Call { callee, args, .. } = &**get else {
        return None;
    };
    let Expr::Field { base, field, .. } = &**callee else {
        return None;
    };
    match args.as_slice() {
        [arg] if field.text == "get" && field.span == expr.span() => Some((base, &arg.value)),
        _ => None,
    }
}

/// Whether an expression names a place that can be assigned: a variable, or a field
/// of one (`site.name`, `a.b.c`).
fn is_place(expr: &Expr) -> bool {
    match expr {
        Expr::Name { .. } => true,
        Expr::Field { base, .. } => is_place(base),
        _ => false,
    }
}

/// The span covering from the start of `a` to the end of `b`.
fn join(a: Span, b: Span) -> Span {
    Span {
        start: a.start,
        end: b.end.max(a.end),
    }
}

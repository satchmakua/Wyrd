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
    Arg, Arm, BinOp, Block, Expr, Field, FnBody, FnSig, HandlerArm, Ident, Item, Lit, Module,
    Param, Path, Pattern, Stmt, Type, UnOp, Variant,
};
use crate::diagnostic::{codes, Diagnostic};
use crate::lexer::lex;
use crate::token::{Span, Token, TokenKind};

/// The result of parsing: the module (present even when partial) plus all
/// diagnostics, lexical and syntactic.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parsed {
    pub module: Module,
    pub diagnostics: Vec<Diagnostic>,
}

impl Parsed {
    /// Whether any diagnostic was produced.
    #[must_use]
    pub fn has_errors(&self) -> bool {
        !self.diagnostics.is_empty()
    }
}

/// Parse a source string into a [`Module`]. Never fails: problems surface as
/// diagnostics, and an incomplete tree is still returned.
#[must_use]
pub fn parse(source: &str) -> Parsed {
    let lexed = lex(source);
    let mut parser = Parser {
        tokens: lexed.tokens,
        pos: 0,
        diagnostics: lexed.diagnostics,
        depth: 0,
        depth_tripped: false,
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

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
    diagnostics: Vec<Diagnostic>,
    /// Current recursion depth of the expression / type / pattern grammar.
    depth: u32,
    /// Set once [`MAX_DEPTH`] is hit; makes the parser unwind quietly to EOF.
    depth_tripped: bool,
}

impl Parser {
    // --- Cursor -----------------------------------------------------------------

    fn peek(&self) -> &TokenKind {
        &self.tokens[self.pos.min(self.tokens.len() - 1)].kind
    }

    fn peek2(&self) -> &TokenKind {
        &self.tokens[(self.pos + 1).min(self.tokens.len() - 1)].kind
    }

    fn cur_span(&self) -> Span {
        self.tokens[self.pos.min(self.tokens.len() - 1)].span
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
            _ => None,
        }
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
        } else if self.eat(&TokenKind::Eq) {
            let hole_span = self.cur_span();
            self.expect(&TokenKind::Hole);
            FnBody::Hole { span: hole_span }
        } else {
            self.expect(&TokenKind::LBrace); // report the missing body
            FnBody::Signature
        };
        Item::Fn {
            sig,
            body,
            span: join(start, self.prev_span()),
        }
    }

    /// A function signature after the `fn` keyword.
    fn fn_sig(&mut self) -> FnSig {
        let start = self.cur_span();
        let name = self.ident();
        self.expect(&TokenKind::LParen);
        let mut params = Vec::new();
        while !self.at(&TokenKind::RParen) && !self.at_eof() {
            params.push(self.param());
            if !self.eat(&TokenKind::Comma) {
                break;
            }
        }
        let params_close = self.cur_span();
        self.expect(&TokenKind::RParen);
        let ret = if self.eat(&TokenKind::Arrow) {
            Some(self.type_())
        } else {
            None
        };
        let (uses, uses_span, requires, ensures) = self.clauses();
        FnSig {
            name,
            params,
            params_close,
            ret,
            uses,
            uses_span,
            requires,
            ensures,
            span: join(start, self.prev_span()),
        }
    }

    fn param(&mut self) -> Param {
        let start = self.cur_span();
        let name = self.ident();
        let ty = if self.eat(&TokenKind::Colon) {
            Some(self.type_())
        } else {
            None
        };
        Param {
            name,
            ty,
            span: join(start, self.prev_span()),
        }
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
                    let start = self.cur_span();
                    self.bump();
                    self.expect(&TokenKind::LBrace);
                    while !self.at(&TokenKind::RBrace) && !self.at_eof() {
                        uses.push(self.dotted_path());
                        if !self.eat(&TokenKind::Comma) {
                            break;
                        }
                    }
                    self.expect(&TokenKind::RBrace);
                    uses_span = Some(join(start, self.prev_span()));
                }
                TokenKind::Requires => {
                    self.bump();
                    requires.push(self.expr());
                }
                TokenKind::Ensures => {
                    self.bump();
                    ensures.push(self.expr());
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
        let start = self.cur_span();
        self.expect(&TokenKind::LBrace);
        let mut stmts = Vec::new();
        let mut tail = None;
        while !self.at(&TokenKind::RBrace) && !self.at_eof() {
            let before = self.pos;
            if matches!(self.peek(), TokenKind::Let | TokenKind::Var) {
                stmts.push(self.let_stmt());
            } else {
                let stmt_start = self.cur_span();
                let expr = self.expr();
                if self.at(&TokenKind::RBrace) || self.at_eof() {
                    tail = Some(Box::new(expr));
                    break;
                }
                let span = join(stmt_start, self.prev_span());
                stmts.push(Stmt::Expr { expr, span });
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

    fn let_stmt(&mut self) -> Stmt {
        let start = self.cur_span();
        let mutable = matches!(self.peek(), TokenKind::Var);
        self.bump(); // `let` or `var`
        let name = self.ident();
        self.expect(&TokenKind::Eq);
        let value = self.expr();
        Stmt::Let {
            mutable,
            name,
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
        let mut lhs = self.prefix();
        loop {
            match self.peek() {
                // Postfix operators bind tighter than any infix operator.
                TokenKind::Dot => {
                    self.bump();
                    let field = self.ident();
                    lhs = Expr::Field {
                        base: Box::new(lhs),
                        field,
                        span: join(start, self.prev_span()),
                    };
                }
                TokenKind::LParen => {
                    let args = self.call_args();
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
                _ => {
                    let Some((lbp, op)) = infix_op(self.peek()) else {
                        break;
                    };
                    if lbp < min_bp {
                        break;
                    }
                    self.bump();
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

    fn primary(&mut self) -> Expr {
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
            TokenKind::LParen => {
                self.bump();
                let inner = self.expr();
                self.expect(&TokenKind::RParen);
                inner
            }
            TokenKind::LBracket => self.list_expr(),
            TokenKind::Match => self.match_expr(),
            TokenKind::Handle => self.handle_expr(),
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

    fn list_expr(&mut self) -> Expr {
        let start = self.cur_span();
        self.bump(); // `[`
        let mut elems = Vec::new();
        while !self.at(&TokenKind::RBracket) && !self.at_eof() {
            elems.push(self.expr());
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

    fn call_args(&mut self) -> Vec<Arg> {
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
            let value = self.expr();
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

    fn match_expr(&mut self) -> Expr {
        let start = self.cur_span();
        self.bump(); // `match`
        let scrutinee = Box::new(self.expr());
        self.expect(&TokenKind::LBrace);
        let mut arms = Vec::new();
        while !self.at(&TokenKind::RBrace) && !self.at_eof() {
            let a_start = self.cur_span();
            let pattern = self.pattern();
            self.expect(&TokenKind::Arrow);
            let body = self.expr();
            arms.push(Arm {
                pattern,
                body,
                span: join(a_start, self.prev_span()),
            });
            self.eat(&TokenKind::Comma); // optional separator
        }
        self.expect(&TokenKind::RBrace);
        Expr::Match {
            scrutinee,
            arms,
            span: join(start, self.prev_span()),
        }
    }

    /// `handle <expr> { effect.op(p, q) -> body … }` (§9.3).
    fn handle_expr(&mut self) -> Expr {
        let start = self.cur_span();
        self.bump(); // `handle`
        let body = Box::new(self.expr());
        self.expect(&TokenKind::LBrace);
        let mut arms = Vec::new();
        while !self.at(&TokenKind::RBrace) && !self.at_eof() {
            let before = self.pos;
            let a_start = self.cur_span();
            let operation = self.dotted_path();
            let mut params = Vec::new();
            if self.eat(&TokenKind::LParen) {
                params = self.ident_list(&TokenKind::RParen);
                self.expect(&TokenKind::RParen);
            }
            self.expect(&TokenKind::Arrow);
            let arm_body = self.expr();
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
        Expr::Handle {
            body,
            arms,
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
        while self.at(&TokenKind::Dot) && matches!(self.peek2(), TokenKind::Ident(_)) {
            self.bump(); // `.`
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

/// Binding power of prefix operators — tighter than any infix operator.
const PREFIX_BP: u8 = 11;

/// The left binding power and operator for an infix token, or `None` if the token
/// is not an infix operator. Higher binds tighter.
fn infix_op(kind: &TokenKind) -> Option<(u8, BinOp)> {
    let pair = match kind {
        TokenKind::EqEq => (2, BinOp::Eq),
        TokenKind::NotEq => (2, BinOp::Ne),
        TokenKind::Lt => (2, BinOp::Lt),
        TokenKind::Gt => (2, BinOp::Gt),
        TokenKind::LtEq => (2, BinOp::Le),
        TokenKind::GtEq => (2, BinOp::Ge),
        TokenKind::PlusPlus => (4, BinOp::Concat),
        TokenKind::Plus => (6, BinOp::Add),
        TokenKind::Minus => (6, BinOp::Sub),
        TokenKind::Star => (8, BinOp::Mul),
        TokenKind::Slash => (8, BinOp::Div),
        TokenKind::Percent => (8, BinOp::Rem),
        _ => return None,
    };
    Some(pair)
}

/// The span covering from the start of `a` to the end of `b`.
fn join(a: Span, b: Span) -> Span {
    Span {
        start: a.start,
        end: b.end.max(a.end),
    }
}

//! Canonical form: the single permitted rendering of any construct (§6.1).
//!
//! `wyrd fmt` is not a style tool — it is the grammar's canonical projection, and it
//! is **identity on already-canonical code**. Two properties make that true:
//!
//! - **Determinism.** The rendering is a pure function of the AST. No configuration,
//!   no width negotiation beyond a single fixed column budget for inlining
//!   declarations.
//! - **Round-trip fidelity.** Formatting emits syntactically complete code that parses
//!   back to the same tree (modulo spans), so `fmt(fmt(x)) == fmt(x)` follows for free.
//!
//! Expressions are printed with **precedence-aware minimal parenthesization** so the
//! reparse reconstructs the same tree; strings are **re-escaped** (the lexer decodes
//! escapes, so the value must be re-encoded); declarations render inline when they fit
//! the column budget and as one-member-per-line blocks otherwise.
//!
//! Block-bearing expressions (`if`, `while`, `for`, `match`, `handle`, blocks) render
//! across lines at the surrounding indentation; everything else renders on one line.
//! Wrapping very long single-line expressions is a later refinement — it affects line
//! length, never determinism or round-tripping.
//!
//! Comments are not in the tree. [`format_source`], which `wyrd fmt` uses, weaves the
//! source's comments back in at the printer's stops (ADR-0030); everything else here,
//! the hash and every repair included, renders the tree alone, as it always has.

use std::cell::Cell;
use std::fmt::Write as _;

use crate::ast::{
    Arg, Arm, Block, Bound, Expr, Field, FieldInit, FnBody, FnSig, HandlerArm, Ident, Item, Lit,
    Module, Param, Pattern, Stmt, Type, UnOp, Variant,
};
use crate::lexer::Comment;
use crate::token::Span;

/// One indentation level.
const INDENT: &str = "    ";

/// The column budget above which a declaration's member list wraps to a block.
const MAX_WIDTH: usize = 100;

// Output precedences for expression printing. Higher binds tighter; a child is
// parenthesized when its precedence is below the threshold its parent renders it at.
// The binary levels mirror the parser's `infix_op` left binding powers exactly.
const PREC_ATOM: u8 = 100;
const PREC_POSTFIX: u8 = 90;
const PREC_PREFIX: u8 = 11;
/// `return value` takes everything to its right, so as an operand it needs parens.
const PREC_LOWEST: u8 = 0;

/// Rendering context: the indentation of the line being built, whether this position
/// forbids a bare record literal — the parser's rule, mirrored, so that a record in an
/// `if` condition comes back out parenthesized and still re-parses — and the comments
/// being woven back in, when the tree came with its source.
#[derive(Clone, Copy)]
struct Ctx<'w> {
    indent: usize,
    no_struct: bool,
    weave: Option<&'w Weave<'w>>,
}

impl Ctx<'_> {
    fn at(indent: usize) -> Self {
        Ctx {
            indent,
            no_struct: false,
            weave: None,
        }
    }

    /// One level deeper, where a record literal is unambiguous again: a block's lines,
    /// an arm's body.
    fn inner(self) -> Self {
        Ctx {
            indent: self.indent + 1,
            no_struct: false,
            ..self
        }
    }

    /// The same indentation, where a record literal is unambiguous again.
    fn plain(self) -> Self {
        Ctx {
            no_struct: false,
            ..self
        }
    }

    /// The same line, in a position where the next `{` opens a body.
    fn bodyless(self) -> Self {
        Ctx {
            no_struct: true,
            ..self
        }
    }

    /// Inside a delimiter, where a record literal is unambiguous again.
    fn delimited(self) -> Self {
        Ctx {
            no_struct: false,
            ..self
        }
    }
}

/// The comments of a module's source, being woven back into its canonical form by
/// [`format_source`], and how far through them the printer has got.
///
/// The printer walks the tree in source order and stops before each item, statement,
/// and arm, and at the end of each block. A comment is written at the first stop past
/// it: on its own line before what it precedes, before the closing brace of the block
/// it ends, or on the line of the statement it follows. A comment inside a declaration
/// is written before the declaration, and one in an expression the printer has no stop
/// inside, such as a call's arguments, moves to the next stop. None is dropped: the
/// cursor only moves forward, and whatever is left is written at the end.
struct Weave<'w> {
    source: &'w str,
    comments: &'w [Comment],
    next: Cell<usize>,
}

impl Weave<'_> {
    fn peek(&self) -> Option<&Comment> {
        self.comments.get(self.next.get())
    }

    fn advance(&self) {
        self.next.set(self.next.get() + 1);
    }

    /// Whether a comment not yet written starts before `at`.
    fn before(&self, at: u32) -> bool {
        self.peek().is_some_and(|comment| comment.span.start < at)
    }

    /// Whether a comment not yet written lies inside `span`.
    fn within(&self, span: Span) -> bool {
        self.comments[self.next.get()..]
            .iter()
            .take_while(|comment| comment.span.start < span.end)
            .any(|comment| comment.span.start >= span.start)
    }

    /// Write every comment not yet written that starts before `at`, each on its own
    /// line at `indent`. With `blanks`, a comment the source parted from what follows it
    /// by a blank line keeps one after it.
    fn lead(&self, out: &mut String, at: u32, indent: &str, blanks: bool) {
        while let Some(comment) = self.peek() {
            if comment.span.start >= at {
                break;
            }
            let _ = writeln!(out, "{indent}{}", comment.text);
            let end = comment.span.end as usize;
            self.advance();
            if blanks {
                let next = self
                    .peek()
                    .map_or(at, |following| following.span.start.min(at));
                let between = self.source.get(end..next as usize).unwrap_or("");
                if between.matches('\n').count() >= 2 {
                    out.push('\n');
                }
            }
        }
    }

    /// After something that ends at `end`: a comment that starts later on the same line
    /// is written on that line.
    fn trail(&self, out: &mut String, end: u32) {
        if let Some(comment) = self.peek() {
            let gap = self.source.get(end as usize..comment.span.start as usize);
            if comment.span.start >= end && gap.is_some_and(|gap| !gap.contains('\n')) {
                let _ = write!(out, " {}", comment.text);
                self.advance();
            }
        }
    }
}

/// Render a module in canonical form. The result ends with a newline.
#[must_use]
pub fn format_module(module: &Module) -> String {
    module_with(module, None)
}

/// Render a module in canonical form with the comments of `source`, the text it was
/// parsed from, woven back in: what `wyrd fmt` writes. With no comments it is exactly
/// [`format_module`]; with them, the same tree, so the same hashes (ADR-0030).
#[must_use]
pub fn format_source(module: &Module, source: &str) -> String {
    let comments = crate::lexer::comments(source);
    let weave = Weave {
        source,
        comments: &comments,
        next: Cell::new(0),
    };
    module_with(module, Some(&weave))
}

fn module_with(module: &Module, weave: Option<&Weave>) -> String {
    let mut out = String::new();
    if let Some(weave) = weave {
        weave.lead(&mut out, module.span.start, "", true);
    }
    let _ = write!(out, "module {}", module.name.dotted());
    if let Some(weave) = weave {
        weave.trail(&mut out, module.name.span.end);
    }
    out.push('\n');
    let ctx = Ctx {
        weave,
        ..Ctx::at(0)
    };
    for (i, item) in module.items.iter().enumerate() {
        if i == 0 {
            out.push('\n'); // blank line after the header
        } else {
            let grouped = module.items[i - 1].kind() == "use" && item.kind() == "use";
            out.push('\n');
            if !grouped {
                out.push('\n'); // blank line between non-grouped items
            }
        }
        if let Some(weave) = weave {
            // The comments above the item, then any inside its declaration: a
            // function's before its body, which has stops of its own.
            weave.lead(&mut out, item.span().start, "", true);
            let reach = match item {
                Item::Fn {
                    body: FnBody::Block { block },
                    ..
                } => block.span.start,
                _ => item.span().end,
            };
            weave.lead(&mut out, reach, "", false);
        }
        out.push_str(&item_in(item, ctx));
        if let Some(weave) = weave {
            weave.trail(&mut out, item.span().end);
        }
    }
    out.push('\n');
    if let Some(weave) = weave {
        if weave.before(u32::MAX) {
            out.push('\n');
            weave.lead(&mut out, u32::MAX, "", true);
        }
    }
    out
}

/// Render a single item at `indent` levels of nesting, without a trailing newline.
#[must_use]
pub fn format_item(item: &Item, indent: usize) -> String {
    item_in(item, Ctx::at(indent))
}

fn item_in(item: &Item, ctx: Ctx) -> String {
    let indent = ctx.indent;
    match item {
        Item::Use { path, group, .. } => {
            if group.is_empty() {
                format!("use {}", path.dotted())
            } else {
                format!("use {}.{{{}}}", path.dotted(), idents(group))
            }
        }
        Item::Struct { name, fields, .. } => {
            let members: Vec<_> = fields.iter().map(format_field).collect();
            braced_list(
                &format!("struct {}", name.text),
                &members,
                indent,
                ", ",
                true,
            )
        }
        Item::Enum { name, variants, .. } => {
            let members: Vec<_> = variants.iter().map(format_variant).collect();
            braced_list(&format!("enum {}", name.text), &members, indent, ", ", true)
        }
        Item::Trait { name, methods, .. } => {
            let members: Vec<_> = methods.iter().map(fn_sig_inline).collect();
            braced_list(
                &format!("trait {}", name.text),
                &members,
                indent,
                " ",
                false,
            )
        }
        Item::Capability {
            name, operations, ..
        } => {
            let members: Vec<_> = operations.iter().map(fn_sig_inline).collect();
            braced_list(
                &format!("capability {}", name.text),
                &members,
                indent,
                " ",
                false,
            )
        }
        Item::Fn { sig, body, .. } => format_fn(sig, body, ctx),
    }
}

/// Render `header { … }`: inline if it fits the column budget, else a block with one
/// member per line. `inline_sep` joins members inline; `block_comma` adds a trailing
/// comma to each block line (declarations that are comma-separated in source).
fn braced_list(
    header: &str,
    members: &[String],
    indent: usize,
    inline_sep: &str,
    block_comma: bool,
) -> String {
    if members.is_empty() {
        return format!("{header} {{}}");
    }
    let inline = format!("{header} {{ {} }}", members.join(inline_sep));
    if pad(indent).len() + inline.len() <= MAX_WIDTH && !inline.contains('\n') {
        return inline;
    }
    let inner = pad(indent + 1);
    let mut out = format!("{header} {{\n");
    for m in members {
        out.push_str(&inner);
        out.push_str(m);
        if block_comma {
            out.push(',');
        }
        out.push('\n');
    }
    let _ = write!(out, "{}}}", pad(indent));
    out
}

fn format_field(field: &Field) -> String {
    let mut s = format!("{}: {}", field.name.text, format_type(&field.ty));
    if !field.labels.is_empty() {
        let _ = write!(s, " @ {{{}}}", idents(&field.labels));
    }
    s
}

fn format_variant(variant: &Variant) -> String {
    if variant.payload.is_empty() {
        variant.name.text.clone()
    } else {
        let tys: Vec<_> = variant.payload.iter().map(format_type).collect();
        format!("{}({})", variant.name.text, tys.join(", "))
    }
}

fn format_fn(sig: &FnSig, body: &FnBody, ctx: Ctx) -> String {
    let indent = ctx.indent;
    let mut out = fn_sig_head(sig);
    let clause_ind = pad(indent + 1);
    let has_clauses =
        sig.is_effect_annotated() || !sig.requires.is_empty() || !sig.ensures.is_empty();

    // Keyed on `is_effect_annotated`, not on emptiness: an explicitly written empty
    // row (`uses {}`) declares "performs nothing" and is authoritative to the checker,
    // so dropping it would silently turn a declared row into an inferred one.
    if sig.is_effect_annotated() {
        let _ = write!(out, "\n{clause_ind}{}", uses_clause(sig));
    }
    let clause_ctx = ctx.inner().bodyless();
    for req in &sig.requires {
        let _ = write!(
            out,
            "\n{clause_ind}requires {}",
            format_expr(req, 0, clause_ctx)
        );
    }
    for ens in &sig.ensures {
        let _ = write!(
            out,
            "\n{clause_ind}ensures {}",
            format_expr(ens, 0, clause_ctx)
        );
    }

    match body {
        FnBody::Block { block } => {
            if has_clauses {
                let _ = write!(out, "\n{}{}", pad(indent), format_block(block, ctx.plain()));
            } else {
                let _ = write!(out, " {}", format_block(block, ctx.plain()));
            }
        }
        FnBody::Hole { .. } => {
            if has_clauses {
                let _ = write!(out, "\n{clause_ind}= ???");
            } else {
                out.push_str(" = ???");
            }
        }
        FnBody::Signature => {}
    }
    out
}

/// `fn name(params) -> Ret` — the signature head, no clauses, no body.
fn fn_sig_head(sig: &FnSig) -> String {
    let params: Vec<_> = sig.params.iter().map(format_param).collect();
    let durable = if sig.durable { "durable " } else { "" };
    let mut s = format!("{durable}fn {}({})", sig.name.text, params.join(", "));
    if let Some(ret) = &sig.ret {
        let _ = write!(s, " -> {}", format_type(ret));
        if let Some(bound) = &sig.gives {
            let _ = write!(s, " {}", format_bound(bound));
        }
    }
    s
}

/// `@ {internal, pii}`: a bound, as a field writes its labels (ADR-0042). An empty one
/// is written `@ {}`, which says the value carries no label.
fn format_bound(bound: &Bound) -> String {
    format!("@ {{{}}}", idents(&bound.labels))
}

/// The `uses { … }` clause, rendered canonically. An annotated-but-empty row renders
/// as `uses {}` so the annotation survives a round-trip.
fn uses_clause(sig: &FnSig) -> String {
    uses_row(&sig.uses)
}

/// `uses { a, b.c }`, or `uses {}`: a written row, for a signature or a literal.
fn uses_row(row: &[crate::ast::Path]) -> String {
    if row.is_empty() {
        return "uses {}".to_string();
    }
    let effects: Vec<_> = row.iter().map(crate::ast::Path::dotted).collect();
    format!("uses {{ {} }}", effects.join(", "))
}

/// A full signature rendered on one line (head + clauses) — for trait methods.
fn fn_sig_inline(sig: &FnSig) -> String {
    let mut s = fn_sig_head(sig);
    if sig.is_effect_annotated() {
        let _ = write!(s, " {}", uses_clause(sig));
    }
    let clause_ctx = Ctx::at(1).bodyless();
    for req in &sig.requires {
        let _ = write!(s, " requires {}", format_expr(req, 0, clause_ctx));
    }
    for ens in &sig.ensures {
        let _ = write!(s, " ensures {}", format_expr(ens, 0, clause_ctx));
    }
    s
}

fn format_param(param: &Param) -> String {
    let keyword = if param.mutable { "var " } else { "" };
    format!("{keyword}{}", format_param_binding(param))
}

fn format_param_binding(param: &Param) -> String {
    match (&param.ty, &param.bound) {
        (Some(ty), Some(bound)) => format!(
            "{}: {} {}",
            param.name.text,
            format_type(ty),
            format_bound(bound)
        ),
        (Some(ty), None) => format!("{}: {}", param.name.text, format_type(ty)),
        (None, _) => param.name.text.clone(),
    }
}

/// `{`, a line for each statement and the tail, `}`, with the block's brace at
/// `ctx.indent`.
fn format_block(block: &Block, ctx: Ctx) -> String {
    let weave = ctx.weave;
    let commented = weave.is_some_and(|weave| weave.before(block.span.end));
    if block.stmts.is_empty() && block.tail.is_none() && !commented {
        return "{}".to_string();
    }
    let inner = ctx.inner();
    let indent = pad(inner.indent);
    let mut out = String::from("{\n");
    for stmt in &block.stmts {
        line(&mut out, weave, &indent, stmt.span(), || {
            format_stmt(stmt, inner)
        });
    }
    if let Some(tail) = &block.tail {
        line(&mut out, weave, &indent, tail.span(), || {
            format_statement_expr(tail, inner)
        });
    }
    if let Some(weave) = weave {
        weave.lead(&mut out, block.span.end, &indent, false);
    }
    let _ = write!(out, "{}}}", pad(ctx.indent));
    out
}

/// One line of a block or of a list of arms: the comments before it, then the line,
/// rendered only once they are written so that the line's own inner stops cannot take
/// them, then a comment that followed it on its line.
fn line(
    out: &mut String,
    weave: Option<&Weave>,
    indent: &str,
    span: Span,
    render: impl FnOnce() -> String,
) {
    if let Some(weave) = weave {
        weave.lead(out, span.start, indent, false);
    }
    let text = render();
    let _ = write!(out, "{indent}{text}");
    if let Some(weave) = weave {
        weave.trail(out, span.end);
    }
    out.push('\n');
}

fn format_stmt(stmt: &Stmt, ctx: Ctx) -> String {
    match stmt {
        Stmt::Let {
            mutable,
            name,
            ty,
            value,
            ..
        } => {
            let kw = if *mutable { "var" } else { "let" };
            let declared = ty
                .as_ref()
                .map_or_else(String::new, |ty| format!(": {}", format_type(ty)));
            format!(
                "{kw} {}{declared} = {}",
                name.text,
                format_expr(value, 0, ctx)
            )
        }
        Stmt::Expr { expr, .. } => format_statement_expr(expr, ctx),
        Stmt::Assign {
            target, op, value, ..
        } => format!(
            "{} {} {}",
            format_expr(target, 0, ctx),
            op.symbol(),
            format_expr(value, 0, ctx)
        ),
    }
}

/// An expression standing as a statement or a block's tail. A block-like expression
/// at the head of a statement ends it, so one that is only the *left operand* —
/// `(if c { 1 } else { 2 }) - 1` — must keep its parentheses to mean the same thing.
fn format_statement_expr(expr: &Expr, ctx: Ctx) -> String {
    if !expr.is_block_like() && expr.leftmost().is_block_like() {
        format!("({})", format_expr(expr, 0, ctx.delimited()))
    } else {
        format_expr(expr, 0, ctx)
    }
}

// --- Types ----------------------------------------------------------------------

/// Render a type as it is written: what a report names a parameter's type with.
#[must_use]
pub fn format_type(ty: &Type) -> String {
    match ty {
        Type::Named { path, args, .. } => {
            if args.is_empty() {
                path.dotted()
            } else {
                let a: Vec<_> = args.iter().map(format_type).collect();
                format!("{}[{}]", path.dotted(), a.join(", "))
            }
        }
        Type::Ref { mutable, inner, .. } => {
            let m = if *mutable { "mut " } else { "" };
            format!("&{m}{}", format_type(inner))
        }
    }
}

// --- Expressions (precedence-aware) ---------------------------------------------

/// Render an expression, parenthesizing it if its precedence is below `min_prec`.
fn format_expr(expr: &Expr, min_prec: u8, ctx: Ctx) -> String {
    let (s, prec) = format_expr_prec(expr, ctx);
    if prec < min_prec {
        format!("({s})")
    } else {
        s
    }
}

/// Render an expression and report the precedence of its top node.
fn format_expr_prec(expr: &Expr, ctx: Ctx) -> (String, u8) {
    match expr {
        Expr::Lit { value, .. } => (format_lit(value), PREC_ATOM),
        Expr::Name { ident, .. } => (ident.text.clone(), PREC_ATOM),
        Expr::Field { base, field, .. } => (
            format!("{}.{}", format_expr(base, PREC_POSTFIX, ctx), field.text),
            PREC_POSTFIX,
        ),
        Expr::Call { callee, args, .. } => (format_call(callee, args, ctx), PREC_POSTFIX),
        Expr::Try { expr, .. } => {
            // A `Try` directly under a `Try` is parenthesized rather than juxtaposed:
            // three chained `?` would otherwise emit `x???`, and the lexer's
            // maximal munch reads `???` as the *hole* token, so the output would not
            // re-parse. `((x?)?)?` is unambiguous and idempotent.
            let operand = if matches!(**expr, Expr::Try { .. }) {
                format!("({})", format_expr(expr, 0, ctx.delimited()))
            } else {
                format_expr(expr, PREC_POSTFIX, ctx)
            };
            (format!("{operand}?"), PREC_POSTFIX)
        }
        Expr::Unary { op, expr, .. } => {
            let sym = match op {
                UnOp::Ref => "&",
                UnOp::RefMut => "&mut ",
                UnOp::Neg => "-",
                UnOp::Not => "!",
            };
            (
                format!("{sym}{}", format_expr(expr, PREC_PREFIX, ctx)),
                PREC_PREFIX,
            )
        }
        Expr::Binary { op, lhs, rhs, .. } => {
            let p = op.binding_power();
            (
                format!(
                    "{} {} {}",
                    format_expr(lhs, p, ctx),
                    op.symbol(),
                    format_expr(rhs, p + 1, ctx)
                ),
                p,
            )
        }
        Expr::List { elems, .. } => {
            let inner = ctx.delimited();
            let e: Vec<_> = elems.iter().map(|el| format_expr(el, 0, inner)).collect();
            (format!("[{}]", e.join(", ")), PREC_ATOM)
        }
        Expr::Record { name, fields, .. } => (format_record(name, fields, ctx), PREC_ATOM),
        Expr::If { .. } => (format_if(expr, ctx), PREC_ATOM),
        Expr::Block { block, .. } => (format_block(block, ctx.plain()), PREC_ATOM),
        Expr::While { cond, body, .. } => (
            format!(
                "while {} {}",
                format_expr(cond, 0, ctx.bodyless()),
                format_block(body, ctx.plain())
            ),
            PREC_ATOM,
        ),
        Expr::For {
            var,
            mutable,
            iter,
            body,
            ..
        } => (
            format!(
                "for {}{} in {} {}",
                if *mutable { "var " } else { "" },
                var.text,
                format_expr(iter, 0, ctx.bodyless()),
                format_block(body, ctx.plain())
            ),
            PREC_ATOM,
        ),
        Expr::Return { value, .. } => match value {
            Some(v) => (format!("return {}", format_expr(v, 0, ctx)), PREC_LOWEST),
            None => ("return".to_string(), PREC_LOWEST),
        },
        Expr::Break { .. } => ("break".to_string(), PREC_ATOM),
        Expr::Continue { .. } => ("continue".to_string(), PREC_ATOM),
        Expr::Match {
            scrutinee,
            arms,
            span,
        } => (format_match(scrutinee, arms, *span, ctx), PREC_ATOM),
        Expr::Handle { body, arms, span } => (format_handle(body, arms, *span, ctx), PREC_ATOM),
        Expr::As {
            principal, body, ..
        } => (format_as(principal, body, ctx), PREC_ATOM),
        Expr::Grant { grants, body, .. } => (format_grant(grants, body, ctx), PREC_ATOM),
        Expr::Closure { .. } => (format_closure(expr, ctx), PREC_ATOM),
        Expr::Hole { .. } => ("???".to_string(), PREC_ATOM),
        // As a field writes its labels after `@`.
        Expr::Labels { labels, .. } => (format!("{{{}}}", idents(labels)), PREC_ATOM),
        Expr::Error { .. } => ("/* parse error */".to_string(), PREC_ATOM),
    }
}

/// `as principal { body }`.
fn format_as(principal: &Expr, body: &Block, ctx: Ctx) -> String {
    format!(
        "as {} {}",
        format_expr(principal, 0, ctx.bodyless()),
        format_block(body, ctx.plain())
    )
}

/// `grant { net: api, fs: dir } in { body }`.
fn format_grant(grants: &[FieldInit], body: &Block, ctx: Ctx) -> String {
    let inner = ctx.delimited();
    let grants: Vec<String> = grants
        .iter()
        .map(|g| format!("{}: {}", g.name.text, format_expr(&g.value, 0, inner)))
        .collect();
    let grants = if grants.is_empty() {
        "{}".to_string()
    } else {
        format!("{{ {} }}", grants.join(", "))
    };
    format!("grant {grants} in {}", format_block(body, ctx.plain()))
}

/// `fn(x, y) -> T { body }`. A body that is one expression fitting on a line stays on
/// the line — `xs.map(fn(x) { x * 2 })` — and anything longer is a block like any
/// other, so the choice depends only on the tree and `fmt` stays idempotent.
fn format_closure(closure: &Expr, ctx: Ctx) -> String {
    let Expr::Closure {
        params,
        ret,
        uses,
        uses_span,
        body,
        ..
    } = closure
    else {
        unreachable!("format_closure is called on a function literal");
    };
    let params: Vec<String> = params.iter().map(format_param).collect();
    let mut ret = ret
        .as_ref()
        .map_or(String::new(), |ty| format!(" -> {}", format_type(ty)));
    if uses_span.is_some() {
        let _ = write!(ret, " {}", uses_row(uses));
    }
    // A comment inside the body keeps it a block, so the comment has a line to be on.
    let commented = ctx.weave.is_some_and(|weave| weave.within(body.span));
    let rendered = match (body.stmts.as_slice(), &body.tail) {
        ([], Some(tail)) if !commented => {
            let line = format_statement_expr(tail, ctx.inner());
            if line.contains('\n') {
                format_block(body, ctx.plain())
            } else {
                format!("{{ {line} }}")
            }
        }
        _ => format_block(body, ctx.plain()),
    };
    format!("fn({}){ret} {rendered}", params.join(", "))
}

/// `callee(arg, name: arg, …)`.
fn format_call(callee: &Expr, args: &[Arg], ctx: Ctx) -> String {
    let inner = ctx.delimited();
    let rendered: Vec<_> = args
        .iter()
        .map(|arg| match &arg.name {
            Some(n) => format!("{}: {}", n.text, format_expr(&arg.value, 0, inner)),
            None => format_expr(&arg.value, 0, inner),
        })
        .collect();
    format!(
        "{}({})",
        format_expr(callee, PREC_POSTFIX, ctx),
        rendered.join(", ")
    )
}

/// `Name { field: value, … }` — parenthesized where a `{` would open a body, since a
/// bare record there would not re-parse.
fn format_record(name: &Ident, fields: &[FieldInit], ctx: Ctx) -> String {
    let inner = ctx.delimited();
    let body = if fields.is_empty() {
        format!("{} {{}}", name.text)
    } else {
        let rendered: Vec<_> = fields
            .iter()
            .map(|f| format!("{}: {}", f.name.text, format_expr(&f.value, 0, inner)))
            .collect();
        format!("{} {{ {} }}", name.text, rendered.join(", "))
    };
    if ctx.no_struct {
        format!("({body})")
    } else {
        body
    }
}

/// `if c { … }`, with `else { … }` / `else if …` chains.
fn format_if(expr: &Expr, ctx: Ctx) -> String {
    let Expr::If {
        cond,
        then_block,
        else_branch,
        ..
    } = expr
    else {
        return String::new();
    };
    let mut out = format!(
        "if {} {}",
        format_expr(cond, 0, ctx.bodyless()),
        format_block(then_block, ctx.plain())
    );
    match else_branch.as_deref() {
        None => {}
        Some(nested @ Expr::If { .. }) => {
            let _ = write!(out, " else {}", format_if(nested, ctx));
        }
        Some(Expr::Block { block, .. }) => {
            let _ = write!(out, " else {}", format_block(block, ctx.plain()));
        }
        // The parser only builds a block or an `if` here; a tree assembled some other
        // way still gets a well-formed block around its else branch.
        Some(other) => {
            let _ = write!(
                out,
                " else {{\n{}{}\n{}}}",
                pad(ctx.indent + 1),
                format_expr(other, 0, ctx.inner()),
                pad(ctx.indent)
            );
        }
    }
    out
}

/// `match s {` with one `pattern -> body,` per line. The trailing comma keeps a reparse
/// from running one arm's body into the next arm's pattern.
fn format_match(scrutinee: &Expr, arms: &[Arm], span: Span, ctx: Ctx) -> String {
    let head = format!("match {}", format_expr(scrutinee, 0, ctx.bodyless()));
    let rows: Vec<(Span, Box<dyn FnOnce() -> String + '_>)> = arms
        .iter()
        .map(|arm| {
            let row: Box<dyn FnOnce() -> String> = Box::new(move || {
                format!(
                    "{} -> {},",
                    format_pattern(&arm.pattern),
                    format_expr(&arm.body, 0, ctx.inner())
                )
            });
            (arm.span, row)
        })
        .collect();
    arm_list(&head, rows, span, ctx)
}

/// `handle body {` with one `effect.op(p) -> arm,` per line.
fn format_handle(body: &Expr, arms: &[HandlerArm], span: Span, ctx: Ctx) -> String {
    let head = format!("handle {}", format_expr(body, 0, ctx.bodyless()));
    let rows: Vec<(Span, Box<dyn FnOnce() -> String + '_>)> = arms
        .iter()
        .map(|arm| {
            let row: Box<dyn FnOnce() -> String> = Box::new(move || {
                let params: Vec<_> = arm.params.iter().map(|p| p.text.as_str()).collect();
                format!(
                    "{}({}) -> {},",
                    arm.operation.dotted(),
                    params.join(", "),
                    format_expr(&arm.body, 0, ctx.inner())
                )
            });
            (arm.span, row)
        })
        .collect();
    arm_list(&head, rows, span, ctx)
}

/// `head {`, a line for each arm, `}`: the arms of a `match` or a `handle`, each with
/// the comments before it and after it, and those before the closing brace.
fn arm_list(
    head: &str,
    rows: Vec<(Span, Box<dyn FnOnce() -> String + '_>)>,
    span: Span,
    ctx: Ctx,
) -> String {
    let weave = ctx.weave;
    let commented = weave.is_some_and(|weave| weave.within(span));
    if rows.is_empty() && !commented {
        return format!("{head} {{}}");
    }
    let indent = pad(ctx.indent + 1);
    let mut out = format!("{head} {{\n");
    for (at, row) in rows {
        line(&mut out, weave, &indent, at, row);
    }
    if let Some(weave) = weave {
        weave.lead(&mut out, span.end, &indent, false);
    }
    let _ = write!(out, "{}}}", pad(ctx.indent));
    out
}

/// Render a pattern in canonical form: what a repair writes for one, and how a report
/// names the case an arm stands for.
#[must_use]
pub fn format_pattern(pat: &Pattern) -> String {
    match pat {
        Pattern::Wildcard { .. } => "_".to_string(),
        Pattern::Ident { ident, .. } => ident.text.clone(),
        Pattern::Ctor { path, args, .. } => {
            if args.is_empty() {
                path.dotted()
            } else {
                let a: Vec<_> = args.iter().map(format_pattern).collect();
                format!("{}({})", path.dotted(), a.join(", "))
            }
        }
        Pattern::Lit { value, .. } => format_lit(value),
    }
}

fn format_lit(lit: &Lit) -> String {
    match lit {
        Lit::Int { text } | Lit::Float { text } => text.clone(),
        Lit::Str { value } => format!("\"{}\"", escape_string(value)),
        Lit::Bool { value } => value.to_string(),
        Lit::Unit => "()".to_string(),
    }
}

/// Render a single expression in canonical form at the given indentation.
///
/// Exposed for diagnostics whose repair rewrites an expression — the replacement text
/// must itself be canonical, or applying the repair would leave `fmt` work behind.
#[must_use]
pub fn format_expression(expr: &Expr, indent: usize) -> String {
    format_expr(expr, 0, Ctx::at(indent))
}

// --- Helpers --------------------------------------------------------------------

fn idents(items: &[crate::ast::Ident]) -> String {
    items
        .iter()
        .map(|i| i.text.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

fn pad(levels: usize) -> String {
    INDENT.repeat(levels)
}

/// Re-encode a decoded string value into a canonical Wyrd string literal body.
fn escape_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            '\0' => out.push_str("\\0"),
            other => out.push(other),
        }
    }
    out
}

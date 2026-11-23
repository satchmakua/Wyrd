//! Rules local to a function body: mutability, loop control, and `return` inside a
//! handler arm (§9.2, §9.3).
//!
//! Each rule is decidable from the syntax tree alone, so each is a static check rather
//! than a runtime surprise (§2.2), and each rejection carries a one-edit repair (§6.3).
//! Without them the interpreter would have to guess what the author meant by an
//! assignment to a `let`, a `break` with no loop, or a `return` that would have to
//! unwind through the very computation a handler is answering.

use std::collections::BTreeSet;

use wyrd_syntax::ast::{
    Block, Expr, FnBody, HandlerArm, Ident, Item, Module, Param, Pattern, Stmt,
};
use wyrd_syntax::diagnostic::{codes, Diagnostic};
use wyrd_syntax::format::format_expression;
use wyrd_syntax::Span;

use crate::prelude;

/// How a name was bound — which decides whether it may be assigned, and how to fix an
/// assignment when it may not.
#[derive(Clone, Copy)]
enum Binding<'a> {
    /// `var x`, a `var` parameter, `for var x`: assignable.
    Mutable,
    /// `let x`: the repair turns the `let` keyword (this span) into `var`.
    Let { keyword: Span },
    /// A parameter or loop variable: the repair writes `var ` before its name.
    Declared { name: Span, what: &'static str },
    /// A match-pattern or handler-arm binding: the repair rebinds it with `var` at the
    /// top of the arm body.
    ArmLocal { body: &'a Expr },
}

/// Check every function body in the module.
pub(crate) fn check_bodies(module: &Module, diagnostics: &mut Vec<Diagnostic>) {
    // A capability operation that shares a name with a mutating prelude method
    // (`db.insert(row)`) is a brokered call, not a write to `db`.
    let capability_ops: BTreeSet<&str> = module
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Capability { operations, .. } => Some(operations),
            _ => None,
        })
        .flatten()
        .map(|op| op.name.text.as_str())
        .collect();
    for item in &module.items {
        let Item::Fn { sig, body, .. } = item else {
            continue;
        };
        let mut walker = Walker {
            scopes: vec![Vec::new()],
            blocks: 0,
            dropped: false,
            loops: 0,
            arms: 0,
            closures: Vec::new(),
            each: None,
            capability_ops: &capability_ops,
            diagnostics,
        };
        for param in &sig.params {
            let binding = if param.mutable {
                Binding::Mutable
            } else {
                Binding::Declared {
                    name: param.name.span,
                    what: "parameter",
                }
            };
            walker.bind(&param.name.text, binding);
        }
        for contract in sig.requires.iter().chain(&sig.ensures) {
            walker.expr(contract);
        }
        if let FnBody::Block { block } = body {
            walker.block(block);
        }
    }
}

/// A function literal around the point being walked: the number of scopes outside it
/// (bindings there are what it closed over), its body, and — for a literal handed to a
/// per-item call whose result is dropped — that call and the `for` loop it means.
type Literal<'a> = (usize, &'a Block, Option<(Span, String)>);

struct Walker<'a, 'd> {
    /// Lexical scopes, innermost last; later entries in a scope shadow earlier ones.
    scopes: Vec<Vec<(&'a str, Binding<'a>)>>,
    /// Blocks enclosing the current point: how deep a statement here is indented, in
    /// the canonical form, so a repair of several lines can be written at that depth.
    blocks: usize,
    /// Whether the value of the expression about to be walked is dropped: a statement,
    /// a loop's body, or the last expression of a block that is itself one of those.
    /// Read, and cleared, by the walk it is set for.
    dropped: bool,
    /// Loops enclosing the current point, counted only within the current handler arm:
    /// an arm runs where the effect was performed, not where the loop is.
    loops: usize,
    /// Handler arms enclosing the current point.
    arms: usize,
    /// Function literals enclosing the current point, innermost last.
    closures: Vec<Literal<'a>>,
    /// The statement being walked, if it is such a call: the literal's body and the
    /// loop.
    each: Option<(Span, Span, String)>,
    capability_ops: &'d BTreeSet<&'a str>,
    diagnostics: &'d mut Vec<Diagnostic>,
}

impl<'a> Walker<'a, '_> {
    fn bind(&mut self, name: &'a str, binding: Binding<'a>) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.push((name, binding));
        }
    }

    /// The innermost binding of `name`, with the index of the scope that holds it.
    fn lookup_at(&self, name: &str) -> Option<(usize, Binding<'a>)> {
        self.scopes
            .iter()
            .enumerate()
            .rev()
            .find_map(|(depth, scope)| {
                scope
                    .iter()
                    .rev()
                    .find(|(bound, _)| *bound == name)
                    .map(|(_, binding)| (depth, *binding))
            })
    }

    /// A function literal is a function of its own: its parameters bind like a
    /// function's, and `break` / `continue` and the handler-arm rules stop at its edge.
    fn closure(&mut self, params: &'a [Param], body: &'a Block) {
        let outside = self.scopes.len();
        self.scopes.push(Vec::new());
        for param in params {
            let binding = if param.mutable {
                Binding::Mutable
            } else {
                Binding::Declared {
                    name: param.name.span,
                    what: "parameter",
                }
            };
            self.bind(&param.name.text, binding);
        }
        let loops = std::mem::replace(&mut self.loops, 0);
        let arms = std::mem::replace(&mut self.arms, 0);
        let as_loop = match self.each.take() {
            Some((literal, statement, written)) if literal == body.span => {
                Some((statement, written))
            }
            other => {
                self.each = other;
                None
            }
        };
        self.closures.push((outside, body, as_loop));
        self.block(body);
        self.closures.pop();
        self.arms = arms;
        self.loops = loops;
        self.scopes.pop();
    }

    /// The names a pattern binds: lowercase identifiers, at any depth. A capitalised
    /// identifier names a variant (`None`, `Low`), not a binding.
    fn bind_pattern(&mut self, pattern: &'a Pattern, body: &'a Expr) {
        match pattern {
            Pattern::Ident { ident, .. } if is_binding_name(&ident.text) => {
                self.bind(&ident.text, Binding::ArmLocal { body });
            }
            Pattern::Ctor { args, .. } => {
                for arg in args {
                    self.bind_pattern(arg, body);
                }
            }
            _ => {}
        }
    }

    fn block(&mut self, block: &'a Block) {
        let tail_dropped = std::mem::take(&mut self.dropped);
        self.scopes.push(Vec::new());
        self.blocks += 1;
        for stmt in &block.stmts {
            match stmt {
                Stmt::Let {
                    mutable,
                    name,
                    value,
                    span,
                    ..
                } => {
                    // The initializer is evaluated before the name is in scope.
                    self.expr(value);
                    let binding = if *mutable {
                        Binding::Mutable
                    } else {
                        let start = span.start as usize;
                        Binding::Let {
                            keyword: Span::new(start, start + "let".len()),
                        }
                    };
                    self.bind(&name.text, binding);
                }
                Stmt::Expr { expr, span } => self.for_effect(expr, *span),
                Stmt::Assign { target, value, .. } => {
                    self.expr(target);
                    self.expr(value);
                    self.assignment(target, None);
                }
            }
        }
        if let Some(tail) = &block.tail {
            if tail_dropped {
                self.for_effect(tail, tail.span());
            } else {
                self.standalone(tail);
            }
        }
        self.blocks -= 1;
        self.scopes.pop();
    }

    /// An expression whose value is dropped: it is there for what it does.
    fn for_effect(&mut self, expr: &'a Expr, span: Span) {
        self.each = each_as_loop(expr, span, self.blocks);
        self.dropped = true;
        self.standalone(expr);
        self.dropped = false;
        self.each = None;
    }

    /// An expression standing alone as a statement or a block's tail. A stray `break`
    /// or `continue` here can simply be deleted; elsewhere it is holding a value's
    /// place, so the repair has to leave one behind.
    fn standalone(&mut self, expr: &'a Expr) {
        match expr {
            Expr::Break { span } | Expr::Continue { span } if self.loops == 0 => {
                self.loop_control(expr, *span, "");
            }
            _ => self.expr(expr),
        }
    }

    fn expr(&mut self, expr: &'a Expr) {
        // Whether this expression's value is dropped: its blocks' last expressions are
        // then dropped too, and nothing inside it otherwise inherits that.
        let dropped = std::mem::take(&mut self.dropped);
        match expr {
            Expr::Break { span } | Expr::Continue { span } if self.loops == 0 => {
                self.loop_control(expr, *span, "{}");
            }
            Expr::Return { value, span } if self.arms > 0 => {
                self.return_in_arm(value.as_deref(), *span, false);
                if let Some(value) = value {
                    self.expr(value);
                }
            }
            Expr::Try { expr: inner, span } if self.arms > 0 => {
                self.try_in_arm(inner, *span);
                self.expr(inner);
            }
            Expr::Block { block, .. } => {
                self.dropped = dropped;
                self.block(block);
            }
            Expr::If {
                cond,
                then_block,
                else_branch,
                ..
            } => {
                self.expr(cond);
                self.dropped = dropped;
                self.block(then_block);
                if let Some(other) = else_branch {
                    self.dropped = dropped;
                    self.expr(other);
                }
            }
            Expr::While { cond, body, .. } => {
                self.expr(cond);
                self.loops += 1;
                self.dropped = true; // a loop's body is run for what it does
                self.block(body);
                self.loops -= 1;
            }
            Expr::As {
                principal, body, ..
            } => {
                self.expr(principal);
                self.block(body);
            }
            Expr::Grant { grants, body, .. } => {
                for grant in grants {
                    self.expr(&grant.value);
                }
                self.block(body);
            }
            Expr::For {
                var,
                mutable,
                iter,
                body,
                ..
            } => self.for_loop(var, *mutable, iter, body),
            Expr::Match {
                scrutinee, arms, ..
            } => {
                self.expr(scrutinee);
                for arm in arms {
                    self.scopes.push(Vec::new());
                    self.bind_pattern(&arm.pattern, &arm.body);
                    self.expr(&arm.body);
                    self.scopes.pop();
                }
            }
            Expr::Handle { body, arms, .. } => {
                self.expr(body);
                for arm in arms {
                    self.handler_arm(arm);
                }
            }
            Expr::Closure { params, body, .. } => self.closure(params, body),
            Expr::Call { callee, .. } => {
                // `xs.push(x)` writes `xs`, so it needs a mutable binding as surely as
                // `xs = …` does.
                if let Expr::Field { base, field, .. } = callee.as_ref() {
                    if prelude::is_mutating_method(&field.text)
                        && !self.capability_ops.contains(field.text.as_str())
                    {
                        self.assignment(base, Some(&field.text));
                    }
                }
                expr.for_each_child(&mut |child| self.expr(child));
            }
            other => other.for_each_child(&mut |child| self.expr(child)),
        }
    }

    /// `for var in iter { body }`: the loop variable is bound for the body, which is
    /// run for what it does.
    fn for_loop(&mut self, var: &'a Ident, mutable: bool, iter: &'a Expr, body: &'a Block) {
        self.expr(iter);
        self.scopes.push(Vec::new());
        let binding = if mutable {
            Binding::Mutable
        } else {
            Binding::Declared {
                name: var.span,
                what: "loop variable",
            }
        };
        self.bind(&var.text, binding);
        self.loops += 1;
        self.dropped = true;
        self.block(body);
        self.loops -= 1;
        self.scopes.pop();
    }

    fn handler_arm(&mut self, arm: &'a HandlerArm) {
        self.scopes.push(Vec::new());
        for param in &arm.params {
            self.bind(&param.text, Binding::ArmLocal { body: &arm.body });
        }
        let loops = std::mem::replace(&mut self.loops, 0);
        self.arms += 1;
        match &arm.body {
            // The whole arm is a `return`: its value can stand in its place as is.
            Expr::Return { value, span } => {
                self.return_in_arm(value.as_deref(), *span, true);
                if let Some(value) = value {
                    self.expr(value);
                }
            }
            body => self.expr(body),
        }
        self.arms -= 1;
        self.loops = loops;
        self.scopes.pop();
    }

    /// Check a write to `target` — an assignment, or (`via`) a call of a mutating
    /// method on it.
    fn assignment(&mut self, target: &Expr, via: Option<&str>) {
        let Some(root) = place_root(target) else {
            return;
        };
        // An unknown name is the resolver's to report; only a binding this walk can see
        // is judged here.
        let Some((depth, binding)) = self.lookup_at(&root.text) else {
            return;
        };
        let name = &root.text;
        if let Some((outside, body, as_loop)) = self.closures.last().cloned() {
            if depth < outside {
                return self.captured_write(target, name, via, body, as_loop);
            }
        }
        let (message, description, span, replacement) = match binding {
            Binding::Mutable => return,
            Binding::Let { keyword } => (
                format!("`{name}` is immutable: it was bound with `let`"),
                "declare it with `var` instead of `let`".to_string(),
                keyword,
                "var".to_string(),
            ),
            Binding::Declared { name: at, what } => (
                format!("{what} `{name}` is immutable"),
                format!("declare it as `var {name}`"),
                Span::new(at.start as usize, at.start as usize),
                "var ".to_string(),
            ),
            Binding::ArmLocal { body } => {
                let rebind = format!("var {name} = {name}");
                // The rebinding goes on its own line: a statement that followed it on
                // the same line could otherwise be read as continuing it.
                let (span, replacement) = match body {
                    Expr::Block { block, .. } => {
                        let after_brace = block.span.start as usize + 1;
                        (Span::new(after_brace, after_brace), format!("\n{rebind}\n"))
                    }
                    other => (
                        other.span(),
                        format!("{{\n{rebind}\n{}\n}}", format_expression(other, 0)),
                    ),
                };
                (
                    format!("`{name}` is bound by a pattern and is immutable"),
                    format!("rebind it mutably at the top of the arm: `{rebind}`"),
                    span,
                    replacement,
                )
            }
        };
        let message = match via {
            Some(method) => format!("{message}, and `{method}` modifies it"),
            None => message,
        };
        self.diagnostics.push(
            Diagnostic::error(codes::ASSIGN_TO_IMMUTABLE, message, target.span()).with_repair(
                description,
                span,
                replacement,
            ),
        );
    }

    /// A write, inside a function literal, to a binding it closed over. The literal
    /// holds a snapshot of that value (§9.2), so the write could only ever change its
    /// own copy. Where the literal is handed to a per-item call that stands alone as a
    /// statement — `xs.map(fn(x) { sum += x })` — what was meant is a `for` loop, which
    /// can write `sum`, and the repair is that loop. Elsewhere the repair makes the
    /// copy explicit, at the top of the literal's body: it checks, and the write still
    /// reaches nothing outside.
    fn captured_write(
        &mut self,
        target: &Expr,
        name: &str,
        via: Option<&str>,
        body: &Block,
        as_loop: Option<(Span, String)>,
    ) {
        let rebind = format!("var {name} = {name}");
        let after_brace = body.span.start as usize + 1;
        // Where the repair is only the copy, the message says what does reach outside.
        let only_a_copy = if as_loop.is_some() {
            ""
        } else {
            ": it holds a copy, so give the new value back and assign it where the literal \
             is called"
        };
        let (description, span, replacement) = match as_loop {
            Some((statement, written)) => (
                format!("walk the items with `for`, which can change `{name}`"),
                statement,
                written,
            ),
            None => (
                format!(
                    "make the literal's copy explicit, `{rebind}`: the write still reaches \
                     nothing outside it"
                ),
                Span::new(after_brace, after_brace),
                format!("\n{rebind}\n"),
            ),
        };
        let message = match via {
            Some(method) => format!(
                "`{name}` is closed over by this function literal, and `{method}` would modify \
                 it; a function literal cannot change what it closes over"
            ),
            None => format!(
                "`{name}` is closed over by this function literal, which cannot change what it \
                 closes over"
            ),
        };
        let message = format!("{message}{only_a_copy}");
        self.diagnostics.push(
            Diagnostic::error(codes::ASSIGN_TO_IMMUTABLE, message, target.span()).with_repair(
                description,
                span,
                replacement,
            ),
        );
    }

    fn loop_control(&mut self, expr: &Expr, span: Span, replacement: &str) {
        let keyword = if matches!(expr, Expr::Break { .. }) {
            "break"
        } else {
            "continue"
        };
        let why = if self.arms > 0 {
            "a handler arm cannot leave a loop outside its `handle`"
        } else if !self.closures.is_empty() {
            "a function literal cannot leave a loop outside it"
        } else {
            "there is no enclosing loop"
        };
        let description = if replacement.is_empty() {
            format!("delete the `{keyword}`")
        } else {
            format!("replace the `{keyword}` with an empty block")
        };
        self.diagnostics.push(
            Diagnostic::error(
                codes::LOOP_CONTROL_OUTSIDE_LOOP,
                format!("`{keyword}` outside a loop: {why}"),
                span,
            )
            .with_repair(description, span, replacement),
        );
    }

    /// `return` inside an arm. The repair keeps the value but makes it the arm's own
    /// result — which is what the `handle` then evaluates to. Where the `return` is not
    /// the whole arm, the value is wrapped in a block so it cannot run into whatever
    /// precedes it.
    fn return_in_arm(&mut self, value: Option<&Expr>, span: Span, whole_arm: bool) {
        let replacement = match (value, whole_arm) {
            (Some(value), true) => format_expression(value, 0),
            (Some(value), false) => format!("{{ {} }}", format_expression(value, 0)),
            (None, true) => "()".to_string(),
            (None, false) => "{}".to_string(),
        };
        self.diagnostics.push(
            Diagnostic::error(
                codes::RETURN_IN_HANDLER_ARM,
                "`return` inside a handler arm: an arm cannot return from the function \
                 around its `handle`",
                span,
            )
            .with_repair(
                "make the value the arm's result, which the `handle` evaluates to",
                span,
                replacement,
            ),
        );
    }
}

impl Walker<'_, '_> {
    /// `?` inside an arm would return from the function around the `handle` — the same
    /// unwinding `return` is refused for. The repair keeps the `Result` / `Option` as
    /// a value; an arm that must branch on it can `match`.
    fn try_in_arm(&mut self, inner: &Expr, span: Span) {
        self.diagnostics.push(
            Diagnostic::error(
                codes::RETURN_IN_HANDLER_ARM,
                "`?` inside a handler arm: it would return from the function around its \
                 `handle`",
                span,
            )
            .with_repair(
                "use the value without `?` (match on it to branch)",
                span,
                format_expression(inner, 0),
            ),
        );
    }
}

/// `xs.map(fn(x) { … })` standing alone as a statement: the literal is run for each
/// item and what the call gives back is dropped, which is a `for` loop. Gives the
/// literal's body, the statement, and the loop, written for a statement `depth` blocks
/// deep — unless the literal `return`s, which in a loop would leave the function
/// around it.
fn each_as_loop(statement: &Expr, span: Span, depth: usize) -> Option<(Span, Span, String)> {
    let Expr::Call { callee, args, .. } = statement else {
        return None;
    };
    let Expr::Field { base, field, .. } = callee.as_ref() else {
        return None;
    };
    if !matches!(field.text.as_str(), "map" | "filter" | "any" | "all") {
        return None;
    }
    let [arg] = args.as_slice() else {
        return None;
    };
    let Expr::Closure { params, body, .. } = &arg.value else {
        return None;
    };
    let [param] = params.as_slice() else {
        return None;
    };
    if returns_early(body) {
        return None;
    }
    let walk = Expr::For {
        var: param.name.clone(),
        mutable: param.mutable,
        iter: base.clone(),
        body: body.clone(),
        span,
    };
    Some((body.span, span, format_expression(&walk, depth)))
}

/// Whether a function literal's body has a `return` of its own — one that, were the
/// body written out as a loop's, would leave the function around the loop instead. A
/// `return` inside a literal nested in it belongs to that literal.
pub(crate) fn returns_early(body: &Block) -> bool {
    fn returns(expr: &Expr) -> bool {
        match expr {
            Expr::Return { .. } => true,
            Expr::Closure { .. } => false,
            other => {
                let mut found = false;
                other.for_each_child(&mut |child| found |= returns(child));
                found
            }
        }
    }
    let mut leaves = false;
    body.for_each_expr(&mut |expr| leaves |= returns(expr));
    leaves
}

/// Whether a pattern identifier binds a name (lowercase or `_`-prefixed) rather than
/// naming a variant.
pub(crate) fn is_binding_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_lowercase() || c == '_')
}

/// The variable an assignment ultimately writes: `x` for `x`, `x.a`, and `x.a.b`.
fn place_root(target: &Expr) -> Option<&Ident> {
    match target {
        Expr::Name { ident, .. } => Some(ident),
        Expr::Field { base, .. } => place_root(base),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    /// The `for` a per-item call means is written at the depth of the call it replaces.
    #[test]
    fn the_loop_repair_is_indented_as_the_statement_it_replaces() {
        let src = "module m\nfn f(xs: List, on: Bool) -> Int {\n    var sum = 0\n    if on {\n        xs.map(fn(x) { sum += x })\n    }\n    sum\n}";
        let parsed = wyrd_syntax::parse(src);
        let found = crate::check_module(&parsed.module).diagnostics;
        assert_eq!(found.len(), 1, "{found:#?}");
        let repair = found[0].repair.as_ref().expect("a repair");
        assert_eq!(
            repair.replacement,
            "for x in xs {\n            sum += x\n        }"
        );
        let (start, end) = (repair.span.start as usize, repair.span.end as usize);
        let fixed = format!("{}{}{}", &src[..start], repair.replacement, &src[end..]);
        assert_eq!(
            fixed,
            "module m\nfn f(xs: List, on: Bool) -> Int {\n    var sum = 0\n    if on {\n        for x in xs {\n            sum += x\n        }\n    }\n    sum\n}"
        );
        // And it is the canonical form already.
        let reparsed = wyrd_syntax::parse(&fixed);
        assert!(
            reparsed.diagnostics.is_empty(),
            "{:#?}",
            reparsed.diagnostics
        );
        assert!(crate::check_module(&reparsed.module).diagnostics.is_empty());
    }

    use wyrd_syntax::diagnostic::codes;
    use wyrd_syntax::{parse, Diagnostic};

    use crate::check_module;

    fn diagnose(src: &str) -> Vec<Diagnostic> {
        let parsed = parse(src);
        assert!(
            !parsed.has_errors(),
            "parse errors: {:#?}",
            parsed.diagnostics
        );
        check_module(&parsed.module).diagnostics
    }

    fn only(src: &str, code: &str) -> Diagnostic {
        let diags = diagnose(src);
        let matching: Vec<_> = diags.iter().filter(|d| d.code == code).collect();
        assert_eq!(matching.len(), 1, "expected one {code}, got {diags:#?}");
        matching[0].clone()
    }

    /// Apply the diagnostic's repair, then check the result again: the repair law is
    /// only met if the fix actually clears the error.
    fn repaired(src: &str, diag: &Diagnostic) -> String {
        let repair = diag.repair.as_ref().expect("repair law: a fix is attached");
        let (start, end) = (repair.span.start as usize, repair.span.end as usize);
        let fixed = format!("{}{}{}", &src[..start], repair.replacement, &src[end..]);
        let after = diagnose(&fixed);
        assert!(
            after.is_empty(),
            "the repair must converge:\n{fixed}\n{after:#?}"
        );
        fixed
    }

    #[test]
    fn assigning_to_a_let_is_rejected_and_the_repair_makes_it_var() {
        let src = "module m\nfn f() {\n    let count = 0\n    count += 1\n    count\n}";
        let diag = only(src, codes::ASSIGN_TO_IMMUTABLE);
        let fixed = repaired(src, &diag);
        assert!(fixed.contains("var count = 0"), "{fixed}");
    }

    #[test]
    fn assigning_to_a_field_of_a_let_is_rejected_too() {
        let src = "module m\nfn f() {\n    let p = Point { x: 1 }\n    p.x = 2\n    p\n}";
        let diag = only(src, codes::ASSIGN_TO_IMMUTABLE);
        repaired(src, &diag);
    }

    #[test]
    fn parameters_and_loop_variables_take_var_in_place() {
        let src = "module m\nfn f(n: Int) {\n    n -= 1\n    n\n}";
        let fixed = repaired(src, &only(src, codes::ASSIGN_TO_IMMUTABLE));
        assert!(fixed.contains("fn f(var n: Int)"), "{fixed}");

        let src = "module m\nfn f(xs: List) {\n    for x in xs {\n        x += 1\n    }\n}";
        let fixed = repaired(src, &only(src, codes::ASSIGN_TO_IMMUTABLE));
        assert!(fixed.contains("for var x in xs"), "{fixed}");
    }

    #[test]
    fn pattern_bindings_are_rebound_at_the_top_of_the_arm() {
        let block_arm = "module m\nfn f(o: Option) {\n    match o {\n        Some(n) -> {\n            n += 1\n            n\n        },\n        None -> 0,\n    }\n}";
        let fixed = repaired(block_arm, &only(block_arm, codes::ASSIGN_TO_IMMUTABLE));
        assert!(fixed.contains("var n = n"), "{fixed}");

        let expr_arm =
            "module m\nfn f(o: Option) {\n    match o {\n        Some(n) -> if n > 0 { n -= 1 },\n        None -> (),\n    }\n}";
        repaired(expr_arm, &only(expr_arm, codes::ASSIGN_TO_IMMUTABLE));
    }

    #[test]
    fn a_mutating_method_on_a_let_is_rejected_like_an_assignment() {
        let src = "module m\nfn f() {\n    let xs = []\n    xs.push(1)\n    xs\n}";
        let diag = only(src, codes::ASSIGN_TO_IMMUTABLE);
        assert!(
            diag.message.contains("`push` modifies it"),
            "{}",
            diag.message
        );
        repaired(src, &diag);

        // Pure methods and capability operations that share a name do not count.
        let src = "module m\ncapability Db { fn insert(self, row: Row) uses { io.db } }\nfn f(db: Db) uses { io.db } {\n    let xs = [2, 1]\n    db.insert(xs.sorted())\n}";
        assert!(diagnose(src).is_empty(), "{:#?}", diagnose(src));
    }

    #[test]
    fn mutable_bindings_assign_freely() {
        let src = "module m\nfn f(var n: Int, xs: List) {\n    var total = 0\n    for var x in xs {\n        x += 1\n        total += x\n    }\n    n = total\n    var p = Point { x: 1 }\n    p.x = n\n    p\n}";
        assert!(diagnose(src).is_empty(), "{:#?}", diagnose(src));
    }

    #[test]
    fn a_shadowing_var_makes_the_name_assignable() {
        let src = "module m\nfn f() {\n    let x = 1\n    var x = x\n    x += 1\n    x\n}";
        assert!(diagnose(src).is_empty(), "{:#?}", diagnose(src));
    }

    #[test]
    fn break_outside_a_loop_is_rejected_and_removed() {
        let src = "module m\nfn f() {\n    g()\n    break\n}\nfn g() {}";
        let fixed = repaired(src, &only(src, codes::LOOP_CONTROL_OUTSIDE_LOOP));
        assert!(!fixed.contains("break"), "{fixed}");

        // In value position the repair leaves a unit block behind, not a hole.
        let src = "module m\nfn f() {\n    let x = continue\n    x\n}";
        let fixed = repaired(src, &only(src, codes::LOOP_CONTROL_OUTSIDE_LOOP));
        assert!(fixed.contains("let x = {}"), "{fixed}");
    }

    #[test]
    fn loop_control_inside_loops_is_accepted() {
        let src = "module m\nfn f(xs: List) {\n    var i = 0\n    while i < 10 {\n        i += 1\n        if i == 3 { continue }\n        if i == 5 { break }\n    }\n    for x in xs {\n        if x == 0 { break }\n    }\n    i\n}";
        assert!(diagnose(src).is_empty(), "{:#?}", diagnose(src));
    }

    #[test]
    fn a_handler_arm_cannot_break_a_loop_outside_its_handle() {
        let src = "module m\nfn tick() uses { clock } { clock.now() }\nfn f() {\n    while true {\n        handle tick() { clock.now() -> break }\n    }\n}";
        let diag = only(src, codes::LOOP_CONTROL_OUTSIDE_LOOP);
        assert!(diag.message.contains("handler arm"), "{}", diag.message);
        repaired(src, &diag);
    }

    #[test]
    fn return_inside_a_handler_arm_is_rejected_with_a_converging_repair() {
        let src = "module m\nfn tick() uses { clock } { clock.now() }\nfn f() {\n    handle tick() { clock.now() -> return 5 }\n}";
        let fixed = repaired(src, &only(src, codes::RETURN_IN_HANDLER_ARM));
        assert!(fixed.contains("clock.now() -> 5"), "{fixed}");

        let nested = "module m\nfn tick() uses { clock } { clock.now() }\nfn f(c: Bool) {\n    handle tick() {\n        clock.now() -> {\n            if c { return 1 }\n            resume(2)\n        },\n    }\n}";
        repaired(nested, &only(nested, codes::RETURN_IN_HANDLER_ARM));
    }

    #[test]
    fn a_question_mark_inside_a_handler_arm_is_rejected_like_return() {
        let src = "module m
fn tick() uses { clock } { clock.now() }
fn f(r: R) {
    handle tick() { clock.now() -> resume(r?) }
}";
        let fixed = repaired(src, &only(src, codes::RETURN_IN_HANDLER_ARM));
        assert!(fixed.contains("resume(r)"), "{fixed}");
    }

    #[test]
    fn return_outside_handler_arms_is_ordinary() {
        let src = "module m\nfn f(n: Int) {\n    if n > 0 { return n }\n    while true { return 0 }\n    -1\n}";
        assert!(diagnose(src).is_empty(), "{:#?}", diagnose(src));
    }
    // --- Function literals --------------------------------------------------------

    #[test]
    fn a_function_literal_cannot_change_what_it_closes_over() {
        // Run for each item and its result dropped: what was meant is a loop.
        let src = "module m
fn main() {
    var total = 0
    [1, 2].map(fn(x) { total += x })
    total
}";
        let diag = only(src, codes::ASSIGN_TO_IMMUTABLE);
        assert!(diag.message.contains("closed over"), "{diag:#?}");
        let fixed = repaired(src, &diag);
        assert!(
            fixed.contains("    for x in [1, 2] {\n        total += x\n    }\n    total"),
            "{fixed}"
        );

        // The same call as the last thing a loop's body does is dropped as well.
        let nested = "module m
fn main(rows: List) {
    var total = 0
    for row in rows {
        row.map(fn(x) { total += x })
    }
    total
}";
        let fixed = repaired(nested, &only(nested, codes::ASSIGN_TO_IMMUTABLE));
        assert!(
            fixed.contains("        for x in row {\n            total += x\n        }\n    }"),
            "{fixed}"
        );

        // A literal kept as a value is not a loop: the repair makes its copy explicit.
        let kept = "module m
fn main() {
    var total = 0
    let add = fn(x) { total += x }
    add(1)
    total
}";
        let fixed = repaired(kept, &only(kept, codes::ASSIGN_TO_IMMUTABLE));
        assert!(fixed.contains("var total = total"), "{fixed}");

        // Nor is one whose results the function gives back.
        let given = "module m
fn main() -> List {
    var total = 0
    [1, 2].map(fn(x) { total += x })
}";
        let fixed = repaired(given, &only(given, codes::ASSIGN_TO_IMMUTABLE));
        assert!(fixed.contains("var total = total"), "{fixed}");
    }

    #[test]
    fn a_mutating_method_on_a_captured_binding_is_a_write_too() {
        let src = "module m
fn main() {
    var seen = []
    [1].map(fn(x) { seen.push(x) })
    seen
}";
        let diag = only(src, codes::ASSIGN_TO_IMMUTABLE);
        assert!(diag.message.contains("`push`"), "{diag:#?}");
        repaired(src, &diag);
    }

    #[test]
    fn a_function_literal_may_change_its_own_parameters_and_locals() {
        let src = "module m
fn main() {
    [1].map(fn(var x) {
        var y = x
        y += 1
        x += y
        x
    })
}";
        assert!(diagnose(src).is_empty(), "{:#?}", diagnose(src));
    }

    #[test]
    fn break_cannot_leave_a_loop_from_inside_a_function_literal() {
        let src = "module m
fn main() {
    for x in [1] {
        [1].map(fn(y) { break })
    }
}";
        let diag = only(src, codes::LOOP_CONTROL_OUTSIDE_LOOP);
        assert!(diag.message.contains("function literal"), "{diag:#?}");
    }

    #[test]
    fn return_inside_a_literal_inside_a_handler_arm_returns_from_the_literal() {
        let src = "module m
fn now() uses { clock } { clock.now() }
fn main() {
    handle now() { clock.now() -> [1].map(fn(x) { return x }) }
}";
        assert!(
            !diagnose(src)
                .iter()
                .any(|d| d.code == codes::RETURN_IN_HANDLER_ARM),
            "{:#?}",
            diagnose(src)
        );
    }
}

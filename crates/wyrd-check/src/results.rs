//! What a call gives back, used as what it is not (§6.3).
//!
//! Two mistakes the first learnability measurement found a model making, each
//! decidable without types from what the prelude says a call gives back
//! ([`prelude::returns`]) and from the module's own signatures:
//!
//! - **`x = x.set(…)`** (`W0210`). A method that changes its receiver in place gives
//!   back nothing, so assigning its result back to the receiver replaces the value it
//!   has just changed with `()`. A persistent map in another language gives back the
//!   updated map, which is the habit. The repair drops the assignment and keeps the
//!   call.
//! - **An `Option` or a `Result` turned into text** (`W0211`) by `.to_str()` or `++`
//!   straight from the call that gives it. `m.get(k).to_str()` renders `Some(10)`, not
//!   `10`, and nothing fails: the program runs and prints the wrong thing. The repair
//!   takes the value out — `?` when the function itself gives back the same kind, so
//!   a missing value goes up to its caller, and `.unwrap()` otherwise, which keeps the
//!   program's own assumption that the value is there and stops the run if it is not.
//!   A default cannot be named without types, and a wrong one would fail as quietly
//!   as `Some(10)` did.
//!
//! The receiver's kind is read from what the tree says — a parameter's declared type,
//! a `let` of a list, a map, or a literal — and otherwise every built-in by the
//! method's name counts, so a name is judged only when all of them agree. A name a
//! module capability also uses is judged only when its operations agree too: a
//! capability's `set` may well give back a value. A result bound first
//! (`let found = m.get(k)`) is not judged here; the check is about the call, which is
//! all the tree says without types (M13.6 makes both a type rule).

use std::collections::{BTreeMap, BTreeSet};

use wyrd_syntax::ast::{
    AssignOp, BinOp, Block, Expr, FnBody, Item, Lit, Module, Param, Pattern, Stmt, Type,
};
use wyrd_syntax::diagnostic::{codes, Diagnostic};
use wyrd_syntax::format::format_expression;
use wyrd_syntax::Span;

use crate::body::is_binding_name;
use crate::prelude::{self, Receiver, Returns};

/// Check every function body in the module.
pub(crate) fn check_results(module: &Module, diagnostics: &mut Vec<Diagnostic>) {
    let calls = Calls::of(module);
    for item in &module.items {
        let Item::Fn { sig, body, .. } = item else {
            continue;
        };
        let mut walker = Walker {
            calls: &calls,
            scopes: vec![Vec::new()],
            gives: sig.ret.as_ref().and_then(wrapper),
            diagnostics,
        };
        walker.bind_params(&sig.params);
        for contract in sig.requires.iter().chain(&sig.ensures) {
            walker.expr(contract);
        }
        if let FnBody::Block { block } = body {
            walker.block(block);
        }
    }
}

/// What the module's own calls give back.
struct Calls<'m> {
    /// Module functions declared to give back an `Option` or a `Result`.
    functions: BTreeMap<&'m str, Returns>,
    /// Each module capability's operations, and what each gives back.
    capabilities: BTreeMap<&'m str, BTreeMap<&'m str, Returns>>,
}

impl<'m> Calls<'m> {
    fn of(module: &'m Module) -> Self {
        let mut calls = Calls {
            functions: BTreeMap::new(),
            capabilities: BTreeMap::new(),
        };
        for item in &module.items {
            match item {
                Item::Fn { sig, .. } => {
                    if let Some(gives) = sig.ret.as_ref().and_then(wrapper) {
                        calls.functions.entry(&sig.name.text).or_insert(gives);
                    }
                }
                Item::Capability {
                    name, operations, ..
                } => {
                    let ops = operations
                        .iter()
                        .map(|op| {
                            let gives = match &op.ret {
                                None => Returns::Nothing,
                                Some(ty) => wrapper(ty).unwrap_or(Returns::Value),
                            };
                            (op.name.text.as_str(), gives)
                        })
                        .collect();
                    calls.capabilities.entry(&name.text).or_insert(ops);
                }
                _ => {}
            }
        }
        calls
    }

    /// What `x.name(…)` with `arity` arguments may give back. On a receiver whose kind
    /// is known, what that kind's method gives; otherwise every built-in by the name
    /// and arity, and every module capability operation by the name.
    fn method(&self, name: &str, arity: usize, receiver: Option<&str>) -> BTreeSet<Returns> {
        if let Some(kind) = receiver {
            if let Some(ops) = self.capabilities.get(kind) {
                return ops.get(name).copied().into_iter().collect();
            }
            if let Some(capability) = prelude::capability(kind) {
                return capability
                    .operations
                    .iter()
                    .filter(|op| op.name == name && op.arity.contains(&arity))
                    .map(|op| op.returns)
                    .collect();
            }
            if let Some(kind) = receiver_kind(kind) {
                return prelude::METHODS
                    .iter()
                    .filter(|m| m.receiver == kind || m.receiver == Receiver::Any)
                    .filter(|m| m.name == name && m.arity.contains(&arity))
                    .map(|m| m.returns)
                    .collect();
            }
        }
        let mut gives = prelude::returns(name, arity);
        for ops in self.capabilities.values() {
            if let Some(op) = ops.get(name) {
                gives.insert(*op);
            }
        }
        gives
    }
}

/// The prelude receiver a declared type's name is.
fn receiver_kind(ty: &str) -> Option<Receiver> {
    Some(match ty {
        "Str" => Receiver::Str,
        "List" => Receiver::List,
        "Map" => Receiver::Map,
        "Int" => Receiver::Int,
        "Float" => Receiver::Float,
        "Option" => Receiver::Option,
        "Result" => Receiver::Result,
        "Principal" => Receiver::Principal,
        _ => return None,
    })
}

/// `Option` or `Result`, from a declared type's name.
fn wrapper(ty: &Type) -> Option<Returns> {
    match type_root(ty)?.as_str() {
        "Option" => Some(Returns::Option),
        "Result" => Some(Returns::Result),
        _ => None,
    }
}

/// The name a declared type is written with, without its arguments: `Result` for
/// `Result[Str, Err]`.
fn type_root(ty: &Type) -> Option<String> {
    match ty {
        Type::Named { path, .. } => Some(path.segments.last()?.text.clone()),
        Type::Ref { inner, .. } => type_root(inner),
    }
}

struct Walker<'c, 'd> {
    calls: &'c Calls<'c>,
    /// Lexical scopes, innermost last: each local, and its kind where the tree says.
    scopes: Vec<Vec<(String, Option<String>)>>,
    /// What the function being walked gives back, if it is an `Option` or a `Result`:
    /// where `?` can pass a missing value up instead of stopping the run.
    gives: Option<Returns>,
    diagnostics: &'d mut Vec<Diagnostic>,
}

impl Walker<'_, '_> {
    fn bind(&mut self, name: &str, kind: Option<String>) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.push((name.to_string(), kind));
        }
    }

    fn bind_params(&mut self, params: &[Param]) {
        for param in params {
            let kind = param.ty.as_ref().and_then(type_root);
            self.bind(&param.name.text, kind);
        }
    }

    fn bind_pattern(&mut self, pattern: &Pattern) {
        match pattern {
            Pattern::Ident { ident, .. } if is_binding_name(&ident.text) => {
                self.bind(&ident.text, None);
            }
            Pattern::Ctor { args, .. } => {
                for arg in args {
                    self.bind_pattern(arg);
                }
            }
            _ => {}
        }
    }

    /// The kind of value `expr` is, where the tree says.
    fn kind_of(&self, expr: &Expr) -> Option<String> {
        match expr {
            Expr::Name { ident, .. } => self
                .scopes
                .iter()
                .rev()
                .find_map(|scope| scope.iter().rev().find(|(name, _)| *name == ident.text))
                .and_then(|(_, kind)| kind.clone()),
            Expr::List { .. } => Some("List".to_string()),
            Expr::Lit {
                value: Lit::Str { .. },
                ..
            } => Some("Str".to_string()),
            Expr::Lit {
                value: Lit::Int { .. },
                ..
            } => Some("Int".to_string()),
            Expr::Lit {
                value: Lit::Float { .. },
                ..
            } => Some("Float".to_string()),
            Expr::Record { name, .. } => Some(name.text.clone()),
            Expr::Call { callee, .. } => match callee.as_ref() {
                Expr::Field { base, field, .. }
                    if matches!(base.as_ref(), Expr::Name { ident, .. } if ident.text == "Map")
                        && matches!(field.text.as_str(), "new" | "from") =>
                {
                    Some("Map".to_string())
                }
                _ => None,
            },
            _ => None,
        }
    }

    fn block(&mut self, block: &Block) {
        self.scopes.push(Vec::new());
        for stmt in &block.stmts {
            match stmt {
                Stmt::Let { name, value, .. } => {
                    self.expr(value);
                    let kind = self.kind_of(value);
                    self.bind(&name.text, kind);
                }
                Stmt::Expr { expr, .. } => self.expr(expr),
                Stmt::Assign {
                    target, op, value, ..
                } => {
                    if *op == AssignOp::Set {
                        self.assigned_back(target, value);
                    }
                    self.expr(target);
                    self.expr(value);
                }
            }
        }
        if let Some(tail) = &block.tail {
            self.expr(tail);
        }
        self.scopes.pop();
    }

    fn expr(&mut self, expr: &Expr) {
        self.as_text(expr);
        match expr {
            Expr::Block { block, .. } => self.block(block),
            Expr::If {
                cond,
                then_block,
                else_branch,
                ..
            } => {
                self.expr(cond);
                self.block(then_block);
                if let Some(other) = else_branch {
                    self.expr(other);
                }
            }
            Expr::While { cond, body, .. } => {
                self.expr(cond);
                self.block(body);
            }
            Expr::For {
                var, iter, body, ..
            } => {
                self.expr(iter);
                self.scopes.push(Vec::new());
                self.bind(&var.text, None);
                self.block(body);
                self.scopes.pop();
            }
            Expr::Match {
                scrutinee, arms, ..
            } => {
                self.expr(scrutinee);
                for arm in arms {
                    self.scopes.push(Vec::new());
                    self.bind_pattern(&arm.pattern);
                    self.expr(&arm.body);
                    self.scopes.pop();
                }
            }
            Expr::Handle { body, arms, .. } => {
                self.expr(body);
                for arm in arms {
                    self.scopes.push(Vec::new());
                    for param in &arm.params {
                        self.bind(&param.text, None);
                    }
                    self.expr(&arm.body);
                    self.scopes.pop();
                }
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
            // A literal is a function of its own: its parameters bind afresh, and its
            // `?` returns from it.
            Expr::Closure {
                params, ret, body, ..
            } => {
                let outer = std::mem::replace(&mut self.gives, ret.as_ref().and_then(wrapper));
                self.scopes.push(Vec::new());
                self.bind_params(params);
                self.block(body);
                self.scopes.pop();
                self.gives = outer;
            }
            other => other.for_each_child(&mut |child| self.expr(child)),
        }
    }

    /// `x = x.set(k, v)`: the nothing `set` gives back, assigned over `x`.
    fn assigned_back(&mut self, target: &Expr, value: &Expr) {
        let Expr::Call { callee, args, .. } = value else {
            return;
        };
        let Expr::Field { base, field, .. } = callee.as_ref() else {
            return;
        };
        if !is_place(target) || !is_place(base) {
            return;
        }
        let place = format_expression(target, 0);
        if place != format_expression(base, 0) {
            return;
        }
        let kind = self.kind_of(base);
        let gives = self.calls.method(&field.text, args.len(), kind.as_deref());
        if gives.is_empty() || gives.iter().any(|gives| *gives != Returns::Nothing) {
            return;
        }
        let assignment = Span::new(target.span().start as usize, value.span().start as usize);
        self.diagnostics.push(
            Diagnostic::error(
                codes::IN_PLACE_RESULT_ASSIGNED,
                format!(
                    "`{}` changes `{place}` in place and gives back nothing, so assigning \
                     its result would leave `{place}` as `()`",
                    field.text
                ),
                assignment,
            )
            .with_repair(
                format!(
                    "drop the assignment and keep the call: `{place}.{}(…)`",
                    field.text
                ),
                assignment,
                "",
            ),
        );
    }

    /// What a call gives back, if it is an `Option` or a `Result` whatever it is
    /// called on.
    fn wrapped(&self, expr: &Expr) -> Option<BTreeSet<Returns>> {
        let Expr::Call { callee, args, .. } = expr else {
            return None;
        };
        let gives = match callee.as_ref() {
            Expr::Name { ident, .. } if self.kind_of(callee).is_none() => self
                .calls
                .functions
                .get(ident.text.as_str())
                .map(|gives| BTreeSet::from([*gives]))?,
            Expr::Field { base, field, .. } => {
                let ambient = match base.as_ref() {
                    Expr::Name { ident, .. } if !self.is_local(&ident.text) => {
                        prelude::operation(&format!("{}.{}", ident.text, field.text))
                    }
                    _ => None,
                };
                if let Some(operation) = ambient {
                    BTreeSet::from([operation.returns])
                } else {
                    let kind = self.kind_of(base);
                    self.calls.method(&field.text, args.len(), kind.as_deref())
                }
            }
            _ => return None,
        };
        let wrapped = !gives.is_empty()
            && gives
                .iter()
                .all(|gives| matches!(gives, Returns::Option | Returns::Result));
        wrapped.then_some(gives)
    }

    fn is_local(&self, name: &str) -> bool {
        self.scopes
            .iter()
            .any(|scope| scope.iter().any(|(bound, _)| bound == name))
    }

    /// `w.to_str()` or `a ++ w`, where `w` is a call that gives back an `Option` or a
    /// `Result`.
    fn as_text(&mut self, expr: &Expr) {
        match expr {
            Expr::Call { callee, args, .. } if args.is_empty() => {
                if let Expr::Field { base, field, .. } = callee.as_ref() {
                    if field.text == "to_str" {
                        self.rendered(base, "`.to_str()`");
                    }
                }
            }
            Expr::Binary {
                op: BinOp::Concat,
                lhs,
                rhs,
                ..
            } => {
                self.rendered(lhs, "`++`");
                self.rendered(rhs, "`++`");
            }
            _ => {}
        }
    }

    fn rendered(&mut self, operand: &Expr, how: &str) {
        let Some(gives) = self.wrapped(operand) else {
            return;
        };
        let call = format_expression(operand, 0);
        let (kind, shown) = match (
            gives.contains(&Returns::Option),
            gives.contains(&Returns::Result),
        ) {
            (true, false) => ("an `Option`", "`Some(…)` or `None`"),
            (false, true) => ("a `Result`", "`Ok(…)` or `Err(…)`"),
            _ => ("an `Option` or a `Result`", "`Some(…)` or `Ok(…)`"),
        };
        let at = Span::new(operand.span().end as usize, operand.span().end as usize);
        let propagates = matches!(self.gives, Some(own) if gives == BTreeSet::from([own]));
        let (description, replacement) = if propagates {
            (
                format!("take the value out with `?`, passing a missing one up: `{call}?`"),
                "?",
            )
        } else {
            (
                format!(
                    "take the value out with `.unwrap()`, which stops the run if there is \
                     none (`.unwrap_or(default)` gives a default instead): `{call}.unwrap()`"
                ),
                ".unwrap()",
            )
        };
        self.diagnostics.push(
            Diagnostic::error(
                codes::WRAPPED_AS_TEXT,
                format!(
                    "`{call}` gives back {kind}, so {how} renders it as {shown}, not the \
                     value inside"
                ),
                operand.span(),
            )
            .with_repair(description, at, replacement),
        );
    }
}

/// A variable, or a field of one.
fn is_place(expr: &Expr) -> bool {
    match expr {
        Expr::Name { .. } => true,
        Expr::Field { base, .. } => is_place(base),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use wyrd_syntax::diagnostic::Diagnostic;
    use wyrd_syntax::parse;

    use crate::check_module;

    fn diagnostics(src: &str) -> Vec<Diagnostic> {
        let parsed = parse(src);
        assert!(!parsed.has_errors(), "{:#?}", parsed.diagnostics);
        check_module(&parsed.module).diagnostics
    }

    /// The one diagnostic `src` has, which must be `code`; its repair applied, the
    /// program checks clean.
    fn repaired(src: &str, code: &str) -> String {
        let found = diagnostics(src);
        assert_eq!(found.len(), 1, "expected one diagnostic: {found:#?}");
        assert_eq!(found[0].code, code, "{found:#?}");
        let repair = found[0].repair.as_ref().expect("repair law");
        let (start, end) = (repair.span.start as usize, repair.span.end as usize);
        let fixed = format!("{}{}{}", &src[..start], repair.replacement, &src[end..]);
        let after = diagnostics(&fixed);
        assert!(
            after.is_empty(),
            "the repair must converge:\n{fixed}\n{after:#?}"
        );
        fixed
    }

    #[test]
    fn assigning_back_what_an_in_place_method_gives_is_caught() {
        let src = "module m\nfn f(words: List) -> Map {\n    var counts = Map.new()\n    for w in words {\n        counts = counts.set(w, counts.get_or(w, 0) + 1)\n    }\n    counts\n}";
        let fixed = repaired(src, "W0210");
        assert!(
            fixed.contains("        counts.set(w, counts.get_or(w, 0) + 1)\n"),
            "{fixed}"
        );
        // A field of a variable, too.
        let src = "module m\nstruct S { xs: List }\nfn f() -> S {\n    var s = S { xs: [] }\n    s.xs = s.xs.push(1)\n    s\n}";
        assert!(repaired(src, "W0210").contains("    s.xs.push(1)\n"));
    }

    #[test]
    fn an_assignment_back_is_judged_only_where_nothing_could_give_a_value() {
        // Another variable: what it means is not one edit away.
        let other = "module m\nfn f() -> Map {\n    var a = Map.new()\n    var b = Map.new()\n    b = a.set(\"k\", 1)\n    b\n}";
        assert!(diagnostics(other).iter().all(|d| d.code != "W0210"));
        // `pop` gives back what it took out.
        let pops = "module m\nfn f() {\n    var xs = [1, 2]\n    var last = xs.pop()\n    last = xs.pop()\n}";
        assert!(diagnostics(pops).iter().all(|d| d.code != "W0210"));
        // A module capability's `set` may give back a value.
        let kv = "module m\ncapability Kv { fn set(self, k: Str, v: Int) -> Kv uses { io.kv } }\nfn f(kv: Kv) -> Kv uses { io.kv } {\n    var store = kv\n    store = store.set(\"k\", 1)\n    store\n}";
        assert!(
            diagnostics(kv).iter().all(|d| d.code != "W0210"),
            "{:#?}",
            diagnostics(kv)
        );
    }

    #[test]
    fn an_option_turned_into_text_is_caught_with_unwrap_or_question_mark() {
        let src = "module m\nfn line(stock: Map, item: Str) -> Str {\n    item ++ \": \" ++ stock.get(item).to_str()\n}";
        let found = diagnostics(src);
        assert_eq!(found[0].code, "W0211", "{found:#?}");
        assert!(
            found[0].message.contains("gives back an `Option`"),
            "{found:#?}"
        );
        let fixed = repaired(src, "W0211");
        assert!(
            fixed.contains("stock.get(item).unwrap().to_str()"),
            "{fixed}"
        );
        // Through `++`, and where the function itself gives back an Option, `?`.
        let src = "module m\nfn line(stock: Map, item: Str) -> Option {\n    Some(item ++ \": \" ++ stock.get(item))\n}";
        assert!(repaired(src, "W0211").contains("stock.get(item)?)"));
        // A module function declared to give back a Result, too.
        let src = "module m\nfn load(p: Str) -> Result { Ok(p) }\nfn f() -> Str { \"got \" ++ load(\"x\") }";
        assert!(repaired(src, "W0211").contains("load(\"x\").unwrap()"));
    }

    #[test]
    fn text_is_left_alone_where_the_call_gives_the_value_itself() {
        let fine = [
            "module m\nfn f(m: Map) -> Str { \"n: \" ++ m.get_or(\"n\", 0) }",
            "module m\nfn f(m: Map) -> Str { m.get(\"n\").unwrap().to_str() }",
            // Bound first: the check is about the call, not the value.
            "module m\nfn f(m: Map) -> Str {\n    let found = m.get(\"n\")\n    found.to_str()\n}",
            // `to_float` is a value on an Int and an Option on a Str.
            "module m\nfn f(x) -> Str { x.to_float().to_str() }",
            // A capability of the module's own whose `get` gives a value.
            "module m\ncapability Kv { fn get(self, k: Str) -> Int uses { io.kv } }\nfn f(kv: Kv) -> Str uses { io.kv } { \"v \" ++ kv.get(\"k\") }",
        ];
        for src in fine {
            let found = diagnostics(src);
            assert!(found.iter().all(|d| d.code != "W0211"), "{src}\n{found:#?}");
        }
    }
}

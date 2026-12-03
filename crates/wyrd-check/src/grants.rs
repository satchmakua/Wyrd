//! Grant contexts (§9.4): `grant { net: api, fs: dir } in { … }`.
//!
//! Threading capabilities through every layer of calls is the tax that tempts code
//! toward ambient authority. A grant context lifts it: inside the block, a call to a
//! module function that leaves off trailing capability parameters gets them from the
//! context, by the parameter's name — `fetch(url)` becomes `fetch(url, net: api)`.
//!
//! It is **surface syntax**, not a new kind of authority: [`elaborate`] rewrites each
//! grant into the explicit passing it stands for, and that is what runs, and what
//! `wyrd elaborate` prints. A grant's value is evaluated once, where the grant is: a
//! name is used as it is, and anything else is bound to a fresh local first.
//!
//! **It stops where trust changes hands.** Code inside `as other { … }` runs as another
//! principal, and inherits no grant context from outside the block: a call there that
//! would have taken a capability from one is rejected (`W2109`), with the argument
//! written out as the repair. Inside the block, a grant of its own works as anywhere.
//!
//! What it fills: only a direct call of a module function, by name, whose missing
//! parameters are typed as capabilities, in order, as far as the context has them. A
//! call through a function value, a method, and a parameter that is not a capability
//! are left as written, and so is a call to a name the function also binds locally.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use wyrd_syntax::ast::{
    Arg, Block, Expr, FieldInit, FnBody, FnSig, Ident, Item, Module, Pattern, Stmt,
};
use wyrd_syntax::diagnostic::{codes, Diagnostic, Repair, Severity};
use wyrd_syntax::format::format_expression;
use wyrd_syntax::Span;

use crate::collect::type_name;
use crate::prelude;

/// Rewrite every grant context in `module` into explicit arguments, and report each
/// call in an `as` block that relied on a context from outside it.
#[must_use]
pub fn elaborate(module: &Module) -> (Module, Vec<Diagnostic>) {
    let signatures = Signatures::of(module);
    let mut elaborated = module.clone();
    let mut diagnostics = Vec::new();
    for item in &mut elaborated.items {
        if let Item::Fn {
            sig,
            body: FnBody::Block { block },
            ..
        } = item
        {
            let mut pass = Elaboration {
                signatures: &signatures,
                bound: bound_names(sig, block),
                fresh: BTreeSet::new(),
                diagnostics: &mut diagnostics,
            };
            pass.block(block, &Context::default());
        }
    }
    (elaborated, diagnostics)
}

/// Whether `module` has a grant context anywhere, and so needs elaborating to run.
#[must_use]
pub fn has_grants(module: &Module) -> bool {
    fn visit(expr: &Expr, found: &mut bool) {
        if matches!(expr, Expr::Grant { .. }) {
            *found = true;
        }
        if !*found {
            expr.for_each_child(&mut |child| visit(child, found));
        }
    }
    let mut found = false;
    for item in &module.items {
        if let Item::Fn {
            body: FnBody::Block { block },
            ..
        } = item
        {
            block.for_each_expr(&mut |expr| visit(expr, &mut found));
        }
    }
    found
}

/// For each module function, its parameters: the name, and whether its type is a
/// capability's.
struct Signatures {
    fns: HashMap<String, Vec<(String, bool)>>,
}

impl Signatures {
    fn of(module: &Module) -> Self {
        let defined: BTreeSet<&str> = module.items.iter().filter_map(Item::name).collect();
        let mut capabilities: BTreeSet<String> = prelude::CAPABILITIES
            .iter()
            .filter(|c| !defined.contains(c.name))
            .map(|c| c.name.to_string())
            .collect();
        for item in &module.items {
            if let Item::Capability { name, .. } = item {
                capabilities.insert(name.text.clone());
            }
        }
        let mut fns = HashMap::new();
        for item in &module.items {
            if let Item::Fn { sig, .. } = item {
                let params = sig
                    .params
                    .iter()
                    .map(|p| {
                        let capability =
                            p.ty.as_ref()
                                .is_some_and(|ty| capabilities.contains(&type_name(ty)));
                        (p.name.text.clone(), capability)
                    })
                    .collect();
                fns.insert(sig.name.text.clone(), params);
            }
        }
        Signatures { fns }
    }
}

/// The grants in force: those the enclosing `grant` blocks give, and — inside an `as`
/// block — those from outside it, which no longer apply but which a call there may
/// have meant to use.
#[derive(Clone, Default)]
struct Context {
    active: BTreeMap<String, Granted>,
    suspended: BTreeMap<String, Granted>,
}

/// One grant: what a filled argument is (the value's name, or the fresh local bound to
/// it), and the value as the program wrote it, which is what a repair can write.
#[derive(Clone)]
struct Granted {
    value: Expr,
    written: String,
}

struct Elaboration<'s> {
    signatures: &'s Signatures,
    /// Every name the function binds itself. A call to one of them is a call to the
    /// local, not to the module function of that name, and is left alone.
    bound: BTreeSet<String>,
    /// Names this pass has introduced in the function, so no two collide.
    fresh: BTreeSet<String>,
    diagnostics: &'s mut Vec<Diagnostic>,
}

impl Elaboration<'_> {
    fn block(&mut self, block: &mut Block, context: &Context) {
        block.for_each_expr_mut(&mut |expr| self.expr(expr, context));
    }

    fn expr(&mut self, expr: &mut Expr, context: &Context) {
        match expr {
            Expr::Grant { .. } => {
                let span = expr.span();
                let Expr::Grant { grants, body, span } =
                    std::mem::replace(expr, Expr::Error { span })
                else {
                    unreachable!("matched as a grant")
                };
                *expr = self.grant(grants, body, span, context);
            }
            Expr::As {
                principal, body, ..
            } => {
                self.expr(principal, context);
                let mut inside = Context {
                    active: BTreeMap::new(),
                    suspended: context.suspended.clone(),
                };
                inside
                    .suspended
                    .extend(context.active.iter().map(|(k, v)| (k.clone(), v.clone())));
                self.block(body, &inside);
            }
            Expr::Call { .. } => {
                expr.for_each_child_mut(&mut |child| self.expr(child, context));
                self.fill(expr, context);
            }
            _ => expr.for_each_child_mut(&mut |child| self.expr(child, context)),
        }
    }

    /// `grant { k: v, … } in { body }` → `{ let fresh = v …; body }`, with the body's
    /// calls filled from the context the grant adds to.
    fn grant(
        &mut self,
        grants: Vec<FieldInit>,
        mut body: Block,
        span: Span,
        context: &Context,
    ) -> Expr {
        let mut inner = context.clone();
        let mut bindings = Vec::new();
        for grant in grants {
            let written = format_expression(&grant.value, 0);
            let mut value = grant.value;
            self.expr(&mut value, context);
            let name = if let Expr::Name { .. } = value {
                value
            } else {
                let fresh = self.fresh_name(&grant.name.text);
                let ident = Ident {
                    text: fresh,
                    span: grant.span,
                };
                bindings.push(Stmt::Let {
                    mutable: false,
                    name: ident.clone(),
                    ty: None,
                    value,
                    span: grant.span,
                });
                Expr::Name {
                    ident,
                    span: grant.span,
                }
            };
            inner.active.insert(
                grant.name.text,
                Granted {
                    value: name,
                    written,
                },
            );
        }
        self.block(&mut body, &inner);
        if bindings.is_empty() {
            return Expr::Block {
                span,
                block: Block { span, ..body },
            };
        }
        bindings.append(&mut body.stmts);
        Expr::Block {
            span,
            block: Block {
                stmts: bindings,
                tail: body.tail,
                span,
            },
        }
    }

    /// A name for a grant's value that nothing in the function uses.
    fn fresh_name(&mut self, key: &str) -> String {
        let mut candidate = format!("{key}_grant");
        let mut n = 2;
        while self.bound.contains(&candidate) || self.fresh.contains(&candidate) {
            candidate = format!("{key}_grant_{n}");
            n += 1;
        }
        self.fresh.insert(candidate.clone());
        candidate
    }

    /// Fill a call's missing trailing capability parameters from the context, or report
    /// the ones only a context outside an `as` block could have filled.
    fn fill(&mut self, expr: &mut Expr, context: &Context) {
        if context.active.is_empty() && context.suspended.is_empty() {
            return;
        }
        let Expr::Call {
            callee, args, span, ..
        } = expr
        else {
            return;
        };
        let Expr::Name { ident, .. } = callee.as_ref() else {
            return;
        };
        if self.bound.contains(&ident.text) {
            return;
        }
        let Some(params) = self.signatures.fns.get(&ident.text) else {
            return;
        };
        let mut crossing = Vec::new();
        for (name, capability) in params.iter().skip(args.len()) {
            if !capability {
                break;
            }
            if let Some(granted) = context.active.get(name) {
                args.push(Arg {
                    name: Some(Ident {
                        text: name.clone(),
                        span: *span,
                    }),
                    value: granted.value.clone(),
                    span: *span,
                });
            } else if let Some(granted) = context.suspended.get(name) {
                crossing.push((name.clone(), granted.written.clone()));
            } else {
                break;
            }
        }
        if !crossing.is_empty() {
            let callee = ident.text.clone();
            self.diagnostics
                .push(crossing_diagnostic(&callee, args, *span, &crossing));
        }
    }
}

/// `W2109`, for a call in an `as` block that would have taken `crossing` — each a
/// parameter, and the value the grant wrote for it — from a grant context outside it.
/// The repair passes them explicitly.
fn crossing_diagnostic(
    callee: &str,
    args: &[Arg],
    span: Span,
    crossing: &[(String, String)],
) -> Diagnostic {
    let written: Vec<String> = crossing
        .iter()
        .map(|(name, value)| format!("{name}: {value}"))
        .collect();
    let names: Vec<String> = crossing
        .iter()
        .map(|(name, _)| format!("`{name}`"))
        .collect();
    let separator = if args.is_empty() { "" } else { ", " };
    // The call ends with its closing parenthesis; the arguments go just before it.
    let close = span.end.saturating_sub(1);
    Diagnostic {
        code: codes::GRANT_CROSSES_PRINCIPAL,
        severity: Severity::Error,
        message: format!(
            "`{callee}` would take {} from a grant context outside this `as` block, and a \
             grant context does not cross into code running as another principal",
            names.join(", ")
        ),
        span,
        repair: Some(Repair {
            description: format!("pass it explicitly: {}", written.join(", ")),
            span: Span {
                start: close,
                end: close,
            },
            replacement: format!("{separator}{}", written.join(", ")),
        }),
    }
}

/// Every name a function binds: its parameters, and each `let`, `var`, loop variable,
/// function-literal parameter, pattern binding, and handler parameter in its body.
pub(crate) fn bound_names(sig: &FnSig, block: &Block) -> BTreeSet<String> {
    fn pattern(p: &Pattern, out: &mut BTreeSet<String>) {
        match p {
            Pattern::Ident { ident, .. } => {
                out.insert(ident.text.clone());
            }
            Pattern::Ctor { args, .. } => {
                for arg in args {
                    pattern(arg, out);
                }
            }
            Pattern::Wildcard { .. } | Pattern::Lit { .. } => {}
        }
    }
    fn stmts(block: &Block, out: &mut BTreeSet<String>) {
        for stmt in &block.stmts {
            if let Stmt::Let { name, .. } = stmt {
                out.insert(name.text.clone());
            }
        }
    }
    fn visit(expr: &Expr, out: &mut BTreeSet<String>) {
        match expr {
            Expr::For { var, body, .. } => {
                out.insert(var.text.clone());
                stmts(body, out);
            }
            Expr::Closure { params, body, .. } => {
                out.extend(params.iter().map(|p| p.name.text.clone()));
                stmts(body, out);
            }
            Expr::Match { arms, .. } => {
                for arm in arms {
                    pattern(&arm.pattern, out);
                }
            }
            Expr::Handle { arms, .. } => {
                for arm in arms {
                    out.extend(arm.params.iter().map(|p| p.text.clone()));
                }
            }
            Expr::Block { block, .. } | Expr::While { body: block, .. } => stmts(block, out),
            Expr::If { then_block, .. } => stmts(then_block, out),
            Expr::As { body, .. } | Expr::Grant { body, .. } => stmts(body, out),
            _ => {}
        }
        expr.for_each_child(&mut |child| visit(child, out));
    }
    let mut out: BTreeSet<String> = sig.params.iter().map(|p| p.name.text.clone()).collect();
    stmts(block, &mut out);
    block.for_each_expr(&mut |expr| visit(expr, &mut out));
    out
}

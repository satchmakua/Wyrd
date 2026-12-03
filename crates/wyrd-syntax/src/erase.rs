//! Name-erasure and content-addressed definition hashing (§6.2).
//!
//! A definition's *identity is its content*: it is hashed by its canonical,
//! **name-erased** syntax tree, so that renaming a local binding — which changes
//! nothing about what the code does — does not change the hash. Names live in a
//! separate namespace layer that maps names to hashes.
//!
//! ## What M2 erases, and why not more
//!
//! Erased (replaced by De Bruijn-style placeholders `#0`, `#1`, … in order of
//! introduction, with references rewritten consistently):
//!
//! - **`fn` / method parameters** and
//! - **`let` / `var` bindings.**
//!
//! The `#` prefix is deliberate: `#` cannot begin a source identifier, so a generated
//! placeholder can never coincide with a name the source actually contains. Without that,
//! `fn f(a) { g(a) }` (uses its parameter) and `fn f(a) { g(_0) }` (uses a *free* name
//! literally spelled `_0`) would erase to the same bytes — a false collision of two
//! genuinely different programs. The erased tree is only ever hashed, never re-parsed,
//! so the placeholder need not be a legal identifier.
//!
//! Kept verbatim: the definition's own name, field / variant / method names, type
//! references, effect paths, `use` targets, and every **free** reference (including
//! calls and field selectors like `.get`).
//!
//! **`match` pattern bindings are deliberately *not* erased.** A bare pattern
//! identifier (`Low`) is a binding *or* a nullary variant, and which one it is cannot
//! be decided without name resolution (that lands in M3). Erasing it could give two
//! *distinct* programs the same hash — a collision is far worse for a content-address
//! than merely missing an alpha-rename — so the sound choice is to keep patterns and
//! their in-arm references verbatim until resolution can disambiguate them.
//!
//! The result: the hash is **sound** (distinct programs never collide) and invariant
//! under `let`/parameter renaming, which is exactly what M2 promises.

use std::collections::HashMap;

use wyrd_store::ContentHash;

use crate::ast::{
    Arg, Arm, Block, Expr, FieldInit, FnBody, FnSig, HandlerArm, Ident, Item, Param, Pattern, Stmt,
};
use crate::format::format_item;
use crate::token::Span;

/// The content hash of a definition: BLAKE3 of its canonical, locally-name-erased
/// form. Two definitions with the same erased canonical form share this hash; a
/// `let`/parameter rename does not change it.
#[must_use]
pub fn definition_hash(item: &Item) -> ContentHash {
    let erased = erase_locals(item);
    ContentHash::of(format_item(&erased, 0).as_bytes())
}

/// Rewrite an item so its local value bindings (parameters, `let`/`var`) become
/// canonical placeholders. See the module docs for exactly what is and is not erased.
#[must_use]
pub fn erase_locals(item: &Item) -> Item {
    let mut eraser = Eraser::default();
    eraser.item(item)
}

#[derive(Default)]
struct Eraser {
    scopes: Vec<HashMap<String, String>>,
    counter: usize,
}

impl Eraser {
    fn push(&mut self) {
        self.scopes.push(HashMap::new());
    }

    fn pop(&mut self) {
        self.scopes.pop();
    }

    /// Introduce a local binding, returning its fresh placeholder name. The `#`
    /// prefix is not a legal identifier start, so placeholders can never collide with
    /// a name the source actually contains (see the module docs).
    fn bind(&mut self, name: &str) -> String {
        let placeholder = format!("#{}", self.counter);
        self.counter += 1;
        if let Some(frame) = self.scopes.last_mut() {
            frame.insert(name.to_string(), placeholder.clone());
        }
        placeholder
    }

    /// Resolve a name to its placeholder if it is a bound local, innermost first.
    fn lookup(&self, name: &str) -> Option<String> {
        self.scopes
            .iter()
            .rev()
            .find_map(|frame| frame.get(name).cloned())
    }

    fn item(&mut self, item: &Item) -> Item {
        match item {
            // No local value bindings: identity.
            Item::Use { .. } | Item::Struct { .. } | Item::Enum { .. } => item.clone(),
            Item::Trait {
                name,
                methods,
                span,
            } => {
                let methods = methods
                    .iter()
                    .map(|m| {
                        self.push();
                        let sig = self.sig(m);
                        self.pop();
                        sig
                    })
                    .collect();
                Item::Trait {
                    name: name.clone(),
                    methods,
                    span: *span,
                }
            }
            // Operation parameters are locals of each signature, like trait methods.
            Item::Capability {
                name,
                operations,
                span,
            } => {
                let operations = operations
                    .iter()
                    .map(|op| {
                        self.push();
                        let sig = self.sig(op);
                        self.pop();
                        sig
                    })
                    .collect();
                Item::Capability {
                    name: name.clone(),
                    operations,
                    span: *span,
                }
            }
            Item::Fn { sig, body, span } => {
                self.push();
                let sig = self.sig(sig);
                let body = match body {
                    FnBody::Block { block } => FnBody::Block {
                        block: self.block(block),
                    },
                    FnBody::Hole { .. } | FnBody::Signature => body.clone(),
                };
                self.pop();
                Item::Fn {
                    sig,
                    body,
                    span: *span,
                }
            }
        }
    }

    /// Erase a signature: parameters bind first, then `requires`/`ensures` (which may
    /// reference them) are erased in that scope. Runs inside an already-pushed scope.
    fn sig(&mut self, sig: &FnSig) -> FnSig {
        let params = sig.params.iter().map(|p| self.param(p)).collect();
        let requires = sig.requires.iter().map(|e| self.expr(e)).collect();
        let ensures = sig.ensures.iter().map(|e| self.expr(e)).collect();
        FnSig {
            name: sig.name.clone(),
            params,
            params_close: sig.params_close,
            ret: sig.ret.clone(),
            gives: sig.gives.clone(),
            uses: sig.uses.clone(),
            uses_span: sig.uses_span,
            requires,
            ensures,
            durable: sig.durable,
            span: sig.span,
        }
    }

    /// A record literal: its type name and field names are selectors, not locals, so
    /// only the field values erase.
    fn record(&mut self, name: &Ident, fields: &[FieldInit], span: Span) -> Expr {
        Expr::Record {
            name: name.clone(),
            fields: fields
                .iter()
                .map(|f| FieldInit {
                    name: f.name.clone(),
                    value: self.expr(&f.value),
                    span: f.span,
                })
                .collect(),
            span,
        }
    }

    /// Bind a parameter in the current scope, renamed to its placeholder.
    fn param(&mut self, p: &Param) -> Param {
        let placeholder = self.bind(&p.name.text);
        Param {
            name: renamed(&p.name, placeholder),
            ty: p.ty.clone(),
            bound: p.bound.clone(),
            mutable: p.mutable,
            span: p.span,
        }
    }

    /// A function literal's parameters bind in a scope of their own, so renaming one
    /// never changes the hash of the definition around it.
    fn closure(&mut self, closure: &Expr) -> Expr {
        let Expr::Closure {
            params,
            ret,
            uses,
            uses_span,
            body,
            span,
        } = closure
        else {
            return closure.clone();
        };
        self.push();
        let params = params.iter().map(|p| self.param(p)).collect();
        let body = self.block(body);
        self.pop();
        Expr::Closure {
            params,
            ret: ret.clone(),
            uses: uses.clone(),
            uses_span: *uses_span,
            body,
            span: *span,
        }
    }

    fn block(&mut self, block: &Block) -> Block {
        self.push();
        let stmts = block.stmts.iter().map(|s| self.stmt(s)).collect();
        let tail = block.tail.as_ref().map(|e| Box::new(self.expr(e)));
        self.pop();
        Block {
            stmts,
            tail,
            span: block.span,
        }
    }

    fn stmt(&mut self, stmt: &Stmt) -> Stmt {
        match stmt {
            Stmt::Let {
                mutable,
                name,
                ty,
                value,
                span,
            } => {
                // Erase the initializer *before* binding, so `let x = f(x)` reads the
                // outer `x` on the right and shadows it on the left.
                let value = self.expr(value);
                let placeholder = self.bind(&name.text);
                Stmt::Let {
                    mutable: *mutable,
                    name: renamed(name, placeholder),
                    // A type reference, kept verbatim like a parameter's.
                    ty: ty.clone(),
                    value,
                    span: *span,
                }
            }
            Stmt::Expr { expr, span } => Stmt::Expr {
                expr: self.expr(expr),
                span: *span,
            },
            // An assignment target is a *reference* to an existing binding, never a
            // new one: it erases to that binding's placeholder like any other use.
            Stmt::Assign {
                target,
                op,
                value,
                span,
            } => Stmt::Assign {
                target: self.expr(target),
                op: *op,
                value: self.expr(value),
                span: *span,
            },
        }
    }

    fn expr(&mut self, expr: &Expr) -> Expr {
        match expr {
            Expr::Name { ident, span } => match self.lookup(&ident.text) {
                Some(placeholder) => Expr::Name {
                    ident: renamed(ident, placeholder),
                    span: *span,
                },
                None => expr.clone(),
            },
            Expr::Field { base, field, span } => Expr::Field {
                base: Box::new(self.expr(base)),
                field: field.clone(), // a selector, not a local
                span: *span,
            },
            Expr::Call { callee, args, span } => Expr::Call {
                callee: Box::new(self.expr(callee)),
                args: args.iter().map(|a| self.arg(a)).collect(),
                span: *span,
            },
            Expr::Unary { op, expr, span } => Expr::Unary {
                op: *op,
                expr: Box::new(self.expr(expr)),
                span: *span,
            },
            Expr::Binary { op, lhs, rhs, span } => Expr::Binary {
                op: *op,
                lhs: Box::new(self.expr(lhs)),
                rhs: Box::new(self.expr(rhs)),
                span: *span,
            },
            Expr::Try { expr, span } => Expr::Try {
                expr: Box::new(self.expr(expr)),
                span: *span,
            },
            Expr::List { elems, span } => Expr::List {
                elems: elems.iter().map(|e| self.expr(e)).collect(),
                span: *span,
            },
            Expr::Match {
                scrutinee,
                arms,
                span,
            } => Expr::Match {
                scrutinee: Box::new(self.expr(scrutinee)),
                arms: arms.iter().map(|arm| self.match_arm(arm)).collect(),
                span: *span,
            },
            Expr::Handle { body, arms, span } => Expr::Handle {
                body: Box::new(self.expr(body)),
                arms: arms.iter().map(|arm| self.handler_arm(arm)).collect(),
                span: *span,
            },
            Expr::If {
                cond,
                then_block,
                else_branch,
                span,
            } => Expr::If {
                cond: Box::new(self.expr(cond)),
                then_block: self.block(then_block),
                else_branch: else_branch.as_ref().map(|e| Box::new(self.expr(e))),
                span: *span,
            },
            Expr::Block { block, span } => Expr::Block {
                block: self.block(block),
                span: *span,
            },
            Expr::While { cond, body, span } => Expr::While {
                cond: Box::new(self.expr(cond)),
                body: self.block(body),
                span: *span,
            },
            Expr::As {
                principal,
                body,
                span,
            } => self.acting(principal, body, *span),
            Expr::Grant { grants, body, span } => self.grant(grants, body, *span),
            Expr::For {
                var,
                mutable,
                iter,
                body,
                span,
            } => self.for_loop(var, *mutable, iter, body, *span),
            Expr::Closure { .. } => self.closure(expr),
            Expr::Return { value, span } => Expr::Return {
                value: value.as_ref().map(|v| Box::new(self.expr(v))),
                span: *span,
            },
            Expr::Record { name, fields, span } => self.record(name, fields, *span),
            Expr::Lit { .. }
            | Expr::Break { .. }
            | Expr::Continue { .. }
            | Expr::Hole { .. }
            // A label is a name of the program's, not a local: it is kept as written.
            | Expr::Labels { .. }
            | Expr::Error { .. } => expr.clone(),
        }
    }

    /// `as principal { … }`: both parts are ordinary expressions.
    fn acting(&mut self, principal: &Expr, body: &Block, span: Span) -> Expr {
        Expr::As {
            principal: Box::new(self.expr(principal)),
            body: self.block(body),
            span,
        }
    }

    /// A grant's names are the parameters it fills, which belong to the callees: they
    /// stay as written. Its values are expressions like any other.
    fn grant(&mut self, grants: &[FieldInit], body: &Block, span: Span) -> Expr {
        Expr::Grant {
            grants: grants
                .iter()
                .map(|g| FieldInit {
                    name: g.name.clone(),
                    value: self.expr(&g.value),
                    span: g.span,
                })
                .collect(),
            body: self.block(body),
            span,
        }
    }

    /// Patterns are kept verbatim (see module docs). An arm's body is erased in a scope
    /// where every name the pattern mentions **shadows** the enclosing locals — see
    /// `mask_pattern` for why that is load-bearing.
    fn match_arm(&mut self, arm: &Arm) -> Arm {
        self.push();
        self.mask_pattern(&arm.pattern);
        let body = self.expr(&arm.body);
        self.pop();
        Arm {
            pattern: arm.pattern.clone(),
            body,
            span: arm.span,
        }
    }

    /// A handler arm's parameters are ordinary local bindings, so they erase like `fn`
    /// parameters; the operation path is a free name and stays.
    fn handler_arm(&mut self, arm: &HandlerArm) -> HandlerArm {
        self.push();
        let params = arm
            .params
            .iter()
            .map(|p| {
                let placeholder = self.bind(&p.text);
                renamed(p, placeholder)
            })
            .collect();
        let body = self.expr(&arm.body);
        self.pop();
        HandlerArm {
            operation: arm.operation.clone(),
            params,
            body,
            span: arm.span,
        }
    }

    /// The loop variable is a local binding scoped to the body. The iterable is
    /// evaluated outside that scope, so it erases first.
    fn for_loop(
        &mut self,
        var: &Ident,
        mutable: bool,
        iter: &Expr,
        body: &Block,
        span: Span,
    ) -> Expr {
        let iter = Box::new(self.expr(iter));
        self.push();
        let placeholder = self.bind(&var.text);
        let body = self.block(body);
        self.pop();
        Expr::For {
            var: renamed(var, placeholder),
            mutable,
            iter,
            body,
            span,
        }
    }

    fn arg(&mut self, arg: &Arg) -> Arg {
        Arg {
            name: arg.name.clone(), // a parameter name of the callee, not a local
            value: self.expr(&arg.value),
            span: arg.span,
        }
    }

    /// Shadow every name a pattern mentions, mapping it to **itself** so the arm body
    /// renders it verbatim — exactly as the pattern is rendered.
    ///
    /// Without this, a body reference to a pattern binding would resolve against the
    /// enclosing scope and be rewritten to an outer local's placeholder. That is
    /// unsound in both directions: `fn f(x) { match g() { Ok(x) -> x } }` (arm yields
    /// the payload) and `fn f(p) { match g() { Ok(x) -> p } }` (arm yields the
    /// parameter) would erase identically and collide, while renaming a parameter that
    /// a pattern happens to shadow would *change* the hash.
    ///
    /// Identity rather than a fresh placeholder keeps this consistent with the
    /// deliberate decision to leave patterns verbatim (see the module docs), and is
    /// correct under both readings of a bare identifier pattern: if it binds, body and
    /// pattern agree; if it is really a nullary variant, the name was free anyway and
    /// keeping it verbatim is what would have happened regardless.
    fn mask_pattern(&mut self, pattern: &Pattern) {
        match pattern {
            Pattern::Ident { ident, .. } => {
                if let Some(frame) = self.scopes.last_mut() {
                    frame.insert(ident.text.clone(), ident.text.clone());
                }
            }
            Pattern::Ctor { args, .. } => {
                for arg in args {
                    self.mask_pattern(arg);
                }
            }
            Pattern::Wildcard { .. } | Pattern::Lit { .. } => {}
        }
    }
}

/// An identifier with its text replaced by a placeholder, keeping the original span.
fn renamed(ident: &Ident, placeholder: String) -> Ident {
    Ident {
        text: placeholder,
        span: ident.span,
    }
}

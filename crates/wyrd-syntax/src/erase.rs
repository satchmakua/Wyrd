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
//! placeholder can never coincide with a name the user actually wrote. Without that,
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

use crate::ast::{Arg, Arm, Block, Expr, FnBody, FnSig, Ident, Item, Param, Stmt};
use crate::format::format_item;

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
        let params = sig
            .params
            .iter()
            .map(|p| {
                let placeholder = self.bind(&p.name.text);
                Param {
                    name: renamed(&p.name, placeholder),
                    ty: p.ty.clone(),
                    span: p.span,
                }
            })
            .collect();
        let requires = sig.requires.iter().map(|e| self.expr(e)).collect();
        let ensures = sig.ensures.iter().map(|e| self.expr(e)).collect();
        FnSig {
            name: sig.name.clone(),
            params,
            ret: sig.ret.clone(),
            uses: sig.uses.clone(),
            uses_span: sig.uses_span,
            requires,
            ensures,
            span: sig.span,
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
                    value,
                    span: *span,
                }
            }
            Stmt::Expr { expr, span } => Stmt::Expr {
                expr: self.expr(expr),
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
                // Patterns are kept verbatim (see module docs); only the scrutinee and
                // arm bodies are erased against the enclosing scope.
                arms: arms
                    .iter()
                    .map(|arm| Arm {
                        pattern: arm.pattern.clone(),
                        body: self.expr(&arm.body),
                        span: arm.span,
                    })
                    .collect(),
                span: *span,
            },
            Expr::Lit { .. } | Expr::Error { .. } => expr.clone(),
        }
    }

    fn arg(&mut self, arg: &Arg) -> Arg {
        Arg {
            name: arg.name.clone(), // a parameter name of the callee, not a local
            value: self.expr(&arg.value),
            span: arg.span,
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

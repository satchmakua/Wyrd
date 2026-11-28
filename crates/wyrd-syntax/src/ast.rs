//! The abstract syntax tree.
//!
//! This is the "canonical AST (hashable form)" of the compiler pipeline
//! (foundational design §16.2) — the structured representation that name resolution
//! and the checkers work over. Every node carries a [`Span`] back to the source.
//!
//! Enums that appear in `--json` output are internally tagged with a `"kind"` (or
//! `"body"`) field so the tree is navigable by agents and stable across releases —
//! the parse face is `wyrd.parse.v0` (§16.5).
//!
//! **Scope note (M1).** Local-binding *name erasure* — so that renaming a local does
//! not change a definition's hash (§6.2) — is deferred to M2 (canonical form &
//! content-addressed definitions). This AST is structured and serializable; it is not
//! yet De Bruijn-indexed.

use serde::Serialize;

use crate::token::Span;

/// An identifier, with the source text preserved.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Ident {
    pub text: String,
    pub span: Span,
}

/// A dotted path: `forecast.core`, `std.net`, `io.net`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Path {
    pub segments: Vec<Ident>,
    pub span: Span,
}

impl Path {
    /// The `a.b.c` rendering, for human output.
    #[must_use]
    pub fn dotted(&self) -> String {
        self.segments
            .iter()
            .map(|s| s.text.as_str())
            .collect::<Vec<_>>()
            .join(".")
    }
}

/// A parsed source file: one module and its items.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Module {
    pub name: Path,
    pub items: Vec<Item>,
    pub span: Span,
}

/// A top-level declaration.
///
/// `Fn` is much larger than `Use`, which trips `clippy::large_enum_variant`. Boxing
/// would cost an allocation per function for nothing measurable: items live in one
/// `Vec` per module, built once per parse, so the padding is a rounding error next to
/// the strings and vectors every item already owns.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Item {
    /// `use std.net.{Net, Url}`
    Use {
        path: Path,
        group: Vec<Ident>,
        span: Span,
    },
    /// `struct Site { id: SiteId, name: String @ {internal} }`
    Struct {
        name: Ident,
        fields: Vec<Field>,
        span: Span,
    },
    /// `enum Risk { Low, Elevated, Severe }`
    Enum {
        name: Ident,
        variants: Vec<Variant>,
        span: Span,
    },
    /// `trait Assess { fn assess(self, obs: Observation) -> Risk }`
    Trait {
        name: Ident,
        methods: Vec<FnSig>,
        span: Span,
    },
    /// `capability Net { fn get(self, url: Url) -> Result[…] uses { io.net } }`
    ///
    /// Authority as a value (§9.4) — the wedge. A capability declares the operations
    /// it authorizes and, through their `uses` rows, which effects *holding* it
    /// permits. Effects say what code may attempt; capabilities bound what an
    /// execution may actually do.
    Capability {
        name: Ident,
        operations: Vec<FnSig>,
        span: Span,
    },
    /// A function — with a block body, a `= ???` hole, or (in a trait) no body.
    Fn {
        sig: FnSig,
        body: FnBody,
        span: Span,
    },
}

impl Item {
    /// A short kind tag (`use`, `struct`, …) for outlines and tests.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Item::Use { .. } => "use",
            Item::Struct { .. } => "struct",
            Item::Enum { .. } => "enum",
            Item::Trait { .. } => "trait",
            Item::Capability { .. } => "capability",
            Item::Fn { .. } => "fn",
        }
    }

    /// Whether this item is a *definition* (hashable, content-addressed) as opposed
    /// to a directive. `use` is a directive; everything else defines something.
    #[must_use]
    pub fn is_definition(&self) -> bool {
        !matches!(self, Item::Use { .. })
    }

    /// The source span covering this item.
    #[must_use]
    pub fn span(&self) -> Span {
        match self {
            Item::Use { span, .. }
            | Item::Struct { span, .. }
            | Item::Enum { span, .. }
            | Item::Trait { span, .. }
            | Item::Capability { span, .. }
            | Item::Fn { span, .. } => *span,
        }
    }

    /// The declared name, where the item has a single one (`use` has none).
    #[must_use]
    pub fn name(&self) -> Option<&str> {
        match self {
            Item::Use { .. } => None,
            Item::Struct { name, .. }
            | Item::Enum { name, .. }
            | Item::Trait { name, .. }
            | Item::Capability { name, .. } => Some(&name.text),
            Item::Fn { sig, .. } => Some(&sig.name.text),
        }
    }
}

/// A struct field: `name: String @ {internal}`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Field {
    pub name: Ident,
    pub ty: Type,
    /// Label annotations after `@ { … }` (§9.9); empty when absent.
    pub labels: Vec<Ident>,
    pub span: Span,
}

/// An enum variant, with an optional positional payload.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Variant {
    pub name: Ident,
    pub payload: Vec<Type>,
    pub span: Span,
}

/// A function signature: everything before the body.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FnSig {
    pub name: Ident,
    pub params: Vec<Param>,
    pub ret: Option<Type>,
    /// Declared effect row from `uses { … }` (§9.3). Empty when absent *or* when the
    /// clause is written empty (`uses {}`) — use [`FnSig::is_effect_annotated`] to
    /// tell those apart.
    pub uses: Vec<Path>,
    /// The span of the parameter list's closing `)`, so a repair that adds a
    /// parameter has an exact insertion point.
    pub params_close: Span,
    /// The span of the `uses { … }` clause, present iff one was written. Distinguishes
    /// an explicit empty annotation from no annotation, and gives the effect-widen
    /// repair (§6.3) a precise edit target.
    pub uses_span: Option<Span>,
    /// `requires` preconditions (§6.4). Empty when absent.
    pub requires: Vec<Expr>,
    /// `ensures` postconditions (§6.4). Empty when absent.
    pub ensures: Vec<Expr>,
    /// `durable fn` (§13.5): a run that reaches it is durable — journaled as it goes, so
    /// it can be resumed where it stopped. A runtime service's mark (§8.3, Stratum 2),
    /// not a construct of the kernel: it changes how a run is recorded, not what it
    /// computes.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub durable: bool,
    pub span: Span,
}

impl FnSig {
    /// Whether the signature carries an explicit `uses` clause (even an empty one).
    /// An annotated row is authoritative; an unannotated one is inferred (§9.3).
    #[must_use]
    pub fn is_effect_annotated(&self) -> bool {
        self.uses_span.is_some()
    }
}

/// A function parameter. `self` parses as a name with no type.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Param {
    pub name: Ident,
    pub ty: Option<Type>,
    /// `var n: Int` — the body may reassign `n`. Pure sugar for rebinding the
    /// parameter with `var` at the top of the body (§9.2); arguments are values, so the
    /// caller never sees the change.
    pub mutable: bool,
    pub span: Span,
}

/// What follows a function signature.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "body", rename_all = "snake_case")]
pub enum FnBody {
    /// A `{ … }` block.
    Block { block: Block },
    /// A `= ???` hole — declared but unimplemented (§6.6).
    Hole { span: Span },
    /// No body — a trait method signature.
    Signature,
}

/// A brace-delimited block: statements plus an optional trailing value expression.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Block {
    pub stmts: Vec<Stmt>,
    pub tail: Option<Box<Expr>>,
    pub span: Span,
}

impl Block {
    /// Call `f` on every expression that appears directly in this block: each
    /// statement's expressions (an assignment contributes its target and its value)
    /// and then the tail, in source order.
    pub fn for_each_expr<'a>(&'a self, f: &mut dyn FnMut(&'a Expr)) {
        for stmt in &self.stmts {
            stmt.for_each_expr(f);
        }
        if let Some(tail) = &self.tail {
            f(tail);
        }
    }
}

impl Block {
    /// [`Block::for_each_expr`], for a pass that rewrites what it visits.
    pub fn for_each_expr_mut(&mut self, f: &mut dyn FnMut(&mut Expr)) {
        for stmt in &mut self.stmts {
            stmt.for_each_expr_mut(f);
        }
        if let Some(tail) = &mut self.tail {
            f(tail);
        }
    }
}

impl Stmt {
    /// The source span covering this statement.
    #[must_use]
    pub fn span(&self) -> Span {
        match self {
            Stmt::Let { span, .. } | Stmt::Expr { span, .. } | Stmt::Assign { span, .. } => *span,
        }
    }

    /// Call `f` on each expression in this statement, in source order. An assignment
    /// contributes its target and then its value.
    pub fn for_each_expr<'a>(&'a self, f: &mut dyn FnMut(&'a Expr)) {
        match self {
            Stmt::Let { value, .. } => f(value),
            Stmt::Expr { expr, .. } => f(expr),
            Stmt::Assign { target, value, .. } => {
                f(target);
                f(value);
            }
        }
    }

    /// [`Stmt::for_each_expr`], for a pass that rewrites what it visits.
    pub fn for_each_expr_mut(&mut self, f: &mut dyn FnMut(&mut Expr)) {
        match self {
            Stmt::Let { value, .. } => f(value),
            Stmt::Expr { expr, .. } => f(expr),
            Stmt::Assign { target, value, .. } => {
                f(target);
                f(value);
            }
        }
    }
}

impl Expr {
    /// Call `f` on each immediate sub-expression, in source order.
    ///
    /// Walkers that only care about some node kinds can recurse through this instead
    /// of matching every variant, so adding an expression form means updating this
    /// one function rather than every analysis that traverses the tree. Arm bodies of
    /// `match` and `handle` are children; the statements of a nested block are
    /// flattened into it.
    pub fn for_each_child<'a>(&'a self, f: &mut dyn FnMut(&'a Expr)) {
        match self {
            Expr::Lit { .. }
            | Expr::Name { .. }
            | Expr::Break { .. }
            | Expr::Continue { .. }
            | Expr::Hole { .. }
            | Expr::Error { .. } => {}
            Expr::Field { base, .. } => f(base),
            Expr::Call { callee, args, .. } => {
                f(callee);
                for arg in args {
                    f(&arg.value);
                }
            }
            Expr::Unary { expr, .. } | Expr::Try { expr, .. } => f(expr),
            Expr::Binary { lhs, rhs, .. } => {
                f(lhs);
                f(rhs);
            }
            Expr::List { elems, .. } => {
                for elem in elems {
                    f(elem);
                }
            }
            Expr::Record { fields, .. } => {
                for field in fields {
                    f(&field.value);
                }
            }
            Expr::Match {
                scrutinee, arms, ..
            } => {
                f(scrutinee);
                for arm in arms {
                    f(&arm.body);
                }
            }
            Expr::Handle { body, arms, .. } => {
                f(body);
                for arm in arms {
                    f(&arm.body);
                }
            }
            Expr::If {
                cond,
                then_block,
                else_branch,
                ..
            } => {
                f(cond);
                then_block.for_each_expr(f);
                if let Some(other) = else_branch {
                    f(other);
                }
            }
            Expr::Block { block, .. } => block.for_each_expr(f),
            Expr::While { cond, body, .. } => {
                f(cond);
                body.for_each_expr(f);
            }
            Expr::For { iter, body, .. } => {
                f(iter);
                body.for_each_expr(f);
            }
            Expr::Return { value, .. } => {
                if let Some(value) = value {
                    f(value);
                }
            }
            Expr::As {
                principal, body, ..
            } => {
                f(principal);
                body.for_each_expr(f);
            }
            Expr::Grant { grants, body, .. } => {
                for grant in grants {
                    f(&grant.value);
                }
                body.for_each_expr(f);
            }
            Expr::Closure { body, .. } => body.for_each_expr(f),
        }
    }

    /// [`Expr::for_each_child`], for a pass that rewrites what it visits: the same
    /// children, in the same order.
    pub fn for_each_child_mut(&mut self, f: &mut dyn FnMut(&mut Expr)) {
        match self {
            Expr::Lit { .. }
            | Expr::Name { .. }
            | Expr::Break { .. }
            | Expr::Continue { .. }
            | Expr::Hole { .. }
            | Expr::Error { .. } => {}
            Expr::Field { base, .. } => f(base),
            Expr::Call { callee, args, .. } => {
                f(callee);
                for arg in args {
                    f(&mut arg.value);
                }
            }
            Expr::Unary { expr, .. } | Expr::Try { expr, .. } => f(expr),
            Expr::Binary { lhs, rhs, .. } => {
                f(lhs);
                f(rhs);
            }
            Expr::List { elems, .. } => {
                for elem in elems {
                    f(elem);
                }
            }
            Expr::Record { fields, .. } => {
                for field in fields {
                    f(&mut field.value);
                }
            }
            Expr::Match {
                scrutinee, arms, ..
            } => {
                f(scrutinee);
                for arm in arms {
                    f(&mut arm.body);
                }
            }
            Expr::Handle { body, arms, .. } => {
                f(body);
                for arm in arms {
                    f(&mut arm.body);
                }
            }
            Expr::If {
                cond,
                then_block,
                else_branch,
                ..
            } => {
                f(cond);
                then_block.for_each_expr_mut(f);
                if let Some(other) = else_branch {
                    f(other);
                }
            }
            Expr::Block { block, .. } => block.for_each_expr_mut(f),
            Expr::While { cond, body, .. } => {
                f(cond);
                body.for_each_expr_mut(f);
            }
            Expr::For { iter, body, .. } => {
                f(iter);
                body.for_each_expr_mut(f);
            }
            Expr::Return { value, .. } => {
                if let Some(value) = value {
                    f(value);
                }
            }
            Expr::As {
                principal, body, ..
            } => {
                f(principal);
                body.for_each_expr_mut(f);
            }
            Expr::Grant { grants, body, .. } => {
                for grant in grants {
                    f(&mut grant.value);
                }
                body.for_each_expr_mut(f);
            }
            Expr::Closure { body, .. } => body.for_each_expr_mut(f),
        }
    }

    /// Whether this is a block-like expression — `if`, `match`, `while`, `for`,
    /// `handle`, `as`, `grant`, or a bare block. One that begins a statement ends it, as
    /// in Rust, so `for x in xs { … }` followed by a line `-1` is two statements, not a
    /// subtraction.
    #[must_use]
    pub fn is_block_like(&self) -> bool {
        matches!(
            self,
            Expr::If { .. }
                | Expr::Match { .. }
                | Expr::While { .. }
                | Expr::For { .. }
                | Expr::Handle { .. }
                | Expr::As { .. }
                | Expr::Grant { .. }
                | Expr::Block { .. }
        )
    }

    /// The sub-expression whose first token is this expression's first token: the
    /// left operand of an infix operator, the receiver of a field or call, the operand
    /// of a postfix `?`.
    #[must_use]
    pub fn leftmost(&self) -> &Expr {
        match self {
            Expr::Binary { lhs, .. } => lhs.leftmost(),
            Expr::Field { base, .. } => base.leftmost(),
            Expr::Call { callee, .. } => callee.leftmost(),
            Expr::Try { expr, .. } => expr.leftmost(),
            other => other,
        }
    }

    /// The source span of this expression.
    #[must_use]
    pub fn span(&self) -> Span {
        match self {
            Expr::Lit { span, .. }
            | Expr::Name { span, .. }
            | Expr::Field { span, .. }
            | Expr::Call { span, .. }
            | Expr::Unary { span, .. }
            | Expr::Binary { span, .. }
            | Expr::Try { span, .. }
            | Expr::List { span, .. }
            | Expr::Match { span, .. }
            | Expr::If { span, .. }
            | Expr::Block { span, .. }
            | Expr::While { span, .. }
            | Expr::For { span, .. }
            | Expr::Return { span, .. }
            | Expr::Break { span }
            | Expr::Continue { span }
            | Expr::Record { span, .. }
            | Expr::Handle { span, .. }
            | Expr::As { span, .. }
            | Expr::Grant { span, .. }
            | Expr::Closure { span, .. }
            | Expr::Hole { span }
            | Expr::Error { span } => *span,
        }
    }
}

/// A statement inside a block.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Stmt {
    /// `let x = e` (immutable) or `var x = e` (mutable), with an optional declared type:
    /// `let best: Point = …` (ADR-0027). A declared type is held where the checker sees
    /// both sides, as a parameter's is (ADR-0010), and the name has that type from then
    /// on. A `let` written without one is the same tree as before, with the same hash.
    Let {
        mutable: bool,
        name: Ident,
        #[serde(skip_serializing_if = "Option::is_none")]
        ty: Option<Type>,
        value: Expr,
        span: Span,
    },
    /// An expression evaluated for its effects.
    Expr { expr: Expr, span: Span },
    /// `target = value`, `target += value`, `target -= value` — only to a `var`
    /// binding or a field of one (§9.2: `let` is immutable, `var` is mutable).
    Assign {
        target: Expr,
        op: AssignOp,
        value: Expr,
        span: Span,
    },
}

/// The operator of an assignment statement.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AssignOp {
    /// `=`
    Set,
    /// `+=`
    Add,
    /// `-=`
    Sub,
}

impl AssignOp {
    /// The operator as written.
    #[must_use]
    pub fn symbol(self) -> &'static str {
        match self {
            AssignOp::Set => "=",
            AssignOp::Add => "+=",
            AssignOp::Sub => "-=",
        }
    }
}

/// A type expression.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Type {
    /// `String`, `Site`, `Result[Observation, NetError]`.
    Named {
        path: Path,
        args: Vec<Type>,
        span: Span,
    },
    /// `&Net`, `&mut Ledger`.
    Ref {
        mutable: bool,
        inner: Box<Type>,
        span: Span,
    },
}

/// An expression.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Expr {
    Lit {
        value: Lit,
        span: Span,
    },
    /// A single identifier reference.
    Name {
        ident: Ident,
        span: Span,
    },
    /// `base.field`
    Field {
        base: Box<Expr>,
        field: Ident,
        span: Span,
    },
    /// `callee(args)`
    Call {
        callee: Box<Expr>,
        args: Vec<Arg>,
        span: Span,
    },
    /// A prefix operator: `&`, `&mut`, `-`, `!`.
    Unary {
        op: UnOp,
        expr: Box<Expr>,
        span: Span,
    },
    /// An infix operator.
    Binary {
        op: BinOp,
        lhs: Box<Expr>,
        rhs: Box<Expr>,
        span: Span,
    },
    /// Postfix `?` — error propagation.
    Try {
        expr: Box<Expr>,
        span: Span,
    },
    /// `[a, b, c]`
    List {
        elems: Vec<Expr>,
        span: Span,
    },
    /// `match scrutinee { pat -> body … }`
    Match {
        scrutinee: Box<Expr>,
        arms: Vec<Arm>,
        span: Span,
    },
    /// `if cond { … } else { … }` — an expression; without `else` it yields `()`.
    /// `else if` chains are an `If` in the else branch.
    If {
        cond: Box<Expr>,
        then_block: Block,
        else_branch: Option<Box<Expr>>,
        span: Span,
    },
    /// A block in expression position: `{ stmts… tail }`.
    Block {
        block: Block,
        span: Span,
    },
    /// `while cond { … }` — evaluates to `()`.
    While {
        cond: Box<Expr>,
        body: Block,
        span: Span,
    },
    /// `for x in xs { … }` — iterates a list (or a map's keys); evaluates to `()`.
    /// `for var x in xs` lets the body reassign `x`.
    For {
        var: Ident,
        mutable: bool,
        iter: Box<Expr>,
        body: Block,
        span: Span,
    },
    /// `return` / `return value` — leaves the enclosing function.
    Return {
        value: Option<Box<Expr>>,
        span: Span,
    },
    /// `break` — leaves the innermost loop.
    Break {
        span: Span,
    },
    /// `continue` — skips to the innermost loop's next iteration.
    Continue {
        span: Span,
    },
    /// `Site { id: "PDX", name: "Portland" }` — a record literal.
    Record {
        name: Ident,
        fields: Vec<FieldInit>,
        span: Span,
    },
    /// `handle body { effect.op(p) -> arm_body … }` — installs handlers for the
    /// duration of `body` (§9.3). Handlers are what give effects their meaning:
    /// mocking, seeding, tracing, and the journal's own record/replay are all
    /// handlers over the same mechanism.
    Handle {
        body: Box<Expr>,
        arms: Vec<HandlerArm>,
        span: Span,
    },
    /// `as principal { … }` — the block runs as `principal` (§9.5): everything it does is
    /// done as that principal, which has to be the one acting or one derived from it.
    /// Like a handler, it holds for the block's dynamic extent, calls included.
    As {
        principal: Box<Expr>,
        body: Block,
        span: Span,
    },
    /// `grant { net: api, fs: dir } in { … }` — capabilities made available to the
    /// calls in the block without threading them through each (§9.4). Surface syntax:
    /// it elaborates to explicit arguments, and it does not reach into an `as` block,
    /// where trust changes hands and the arguments have to be written out.
    Grant {
        grants: Vec<FieldInit>,
        body: Block,
        span: Span,
    },
    /// `fn(x) { x * 2 }` — a function literal: a function with no name, written the
    /// way its type is (`fn(T) -> U`, §9.3). It closes over the *values* of the locals
    /// it mentions, as they are when it is made (§9.2), and its effects are charged to
    /// the function that makes it. It takes what a named function's signature takes:
    /// parameter types, `-> T`, and a `uses` row, which is checked as a named
    /// function's is.
    Closure {
        params: Vec<Param>,
        ret: Option<Type>,
        /// The declared effect row; empty when absent or written `uses {}`.
        uses: Vec<Path>,
        /// The span of the `uses { … }` clause, present iff one was written.
        uses_span: Option<Span>,
        body: Block,
        span: Span,
    },
    /// `???` — a hole in a body: an expression not written yet (§6.6), such as the arm
    /// a repair adds for a case a `match` did not cover (ADR-0027). It checks against
    /// any type, `wyrd holes` lists it, and a run that reaches it stops (`W3011`).
    Hole {
        span: Span,
    },
    /// A subtree that failed to parse. The parser emitted a diagnostic and inserted
    /// this so recovery can continue and tooling sees the rest of the tree.
    Error {
        span: Span,
    },
}

/// One clause of a `handle`: which effect operation it answers, the names bound to
/// that operation's arguments, and the body that answers it.
///
/// The body resumes the suspended computation by calling `resume(value)`. Per §9.3
/// continuations are **one-shot** — `resume` runs at most once per performance — which
/// the checker enforces statically (see `wyrd-check`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct HandlerArm {
    /// The operation answered, e.g. `random.next_u64`.
    pub operation: Path,
    /// Names bound to the operation's arguments.
    pub params: Vec<Ident>,
    pub body: Expr,
    pub span: Span,
}

/// One `field: value` in a record literal.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FieldInit {
    pub name: Ident,
    pub value: Expr,
    pub span: Span,
}

/// A literal value.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Lit {
    Int {
        text: String,
    },
    Float {
        text: String,
    },
    Str {
        value: String,
    },
    Bool {
        value: bool,
    },
    /// `()` — the unit value, as in `Ok(())`.
    Unit,
}

/// A call argument, optionally named (`hosts: […]`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Arg {
    pub name: Option<Ident>,
    pub value: Expr,
    pub span: Span,
}

/// One arm of a `match`: `pattern -> body`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Arm {
    pub pattern: Pattern,
    pub body: Expr,
    pub span: Span,
}

/// A pattern in a match arm.
///
/// Without name resolution (arrives later), a bare single-segment name is recorded
/// as [`Pattern::Ident`]; whether it binds or names a nullary variant is decided
/// downstream.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Pattern {
    /// `_`
    Wildcard { span: Span },
    /// `obs`, `e` — a binding or a nullary variant, resolved later.
    Ident { ident: Ident, span: Span },
    /// `Ok(obs)`, `Err(e)`
    Ctor {
        path: Path,
        args: Vec<Pattern>,
        span: Span,
    },
    /// A literal pattern.
    Lit { value: Lit, span: Span },
}

impl Pattern {
    /// The source span of this pattern.
    #[must_use]
    pub fn span(&self) -> Span {
        match self {
            Pattern::Wildcard { span }
            | Pattern::Ident { span, .. }
            | Pattern::Ctor { span, .. }
            | Pattern::Lit { span, .. } => *span,
        }
    }
}

/// Prefix operators.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UnOp {
    Ref,
    RefMut,
    Neg,
    Not,
}

/// Infix operators.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BinOp {
    Eq,
    Ne,
    Lt,
    Gt,
    Le,
    Ge,
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    /// `++` — string concatenation.
    Concat,
    /// `&&` — short-circuit and.
    And,
    /// `||` — short-circuit or.
    Or,
}

impl BinOp {
    /// A short symbol for human rendering.
    #[must_use]
    pub fn symbol(self) -> &'static str {
        match self {
            BinOp::Eq => "==",
            BinOp::Ne => "!=",
            BinOp::Lt => "<",
            BinOp::Gt => ">",
            BinOp::Le => "<=",
            BinOp::Ge => ">=",
            BinOp::Add => "+",
            BinOp::Sub => "-",
            BinOp::Mul => "*",
            BinOp::Div => "/",
            BinOp::Rem => "%",
            BinOp::Concat => "++",
            BinOp::And => "&&",
            BinOp::Or => "||",
        }
    }

    /// The left binding power: higher binds tighter. Every operator is left-
    /// associative, so a right operand is parsed — and printed — one level tighter.
    ///
    /// This is the single source of truth for precedence. The parser and the
    /// canonical printer both read it; two tables that merely *had* to agree would be
    /// one edit away from a formatter that silently changes what a program means.
    #[must_use]
    pub fn binding_power(self) -> u8 {
        match self {
            BinOp::Or => 1,
            BinOp::And => 2,
            BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Gt | BinOp::Le | BinOp::Ge => 3,
            BinOp::Concat => 4,
            BinOp::Add | BinOp::Sub => 6,
            BinOp::Mul | BinOp::Div | BinOp::Rem => 8,
        }
    }
}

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

/// A statement inside a block.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Stmt {
    /// `let x = e` (immutable) or `var x = e` (mutable).
    Let {
        mutable: bool,
        name: Ident,
        value: Expr,
        span: Span,
    },
    /// An expression evaluated for its effects.
    Expr { expr: Expr, span: Span },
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
    /// `handle body { effect.op(p) -> arm_body … }` — installs handlers for the
    /// duration of `body` (§9.3). Handlers are what give effects their meaning:
    /// mocking, seeding, tracing, and the journal's own record/replay are all
    /// handlers over the same mechanism.
    Handle {
        body: Box<Expr>,
        arms: Vec<HandlerArm>,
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

/// A literal value.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Lit {
    Int { text: String },
    Float { text: String },
    Str { value: String },
    Bool { value: bool },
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
        }
    }
}

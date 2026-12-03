//! Static types, gradually (§9.1, §17).
//!
//! The checker types every expression it can from what the program states — a literal,
//! a declared parameter, what a prelude call or a declared function gives back — and
//! reports an operation only where those types make it certain to fail when it runs,
//! or where a value contradicts a type the program declares. Each report carries the
//! edit that fixes it wherever one can be named (§6.3): the conversion, the way to take
//! a value out of an `Option`, the method the value does have.
//!
//! The rules it keeps:
//!
//! - **Gradual.** What the program does not state is [`Ty::Unknown`], and an unknown
//!   type is never an error: the interpreter still checks every operation on it as it
//!   runs. No check is inserted where a value of unknown type meets a declared one, so
//!   a declared type is a contract the checker holds only where it can see both sides.
//! - **Modular.** A function's declared signature is all its callers know of it; a
//!   return type it does not declare is unknown to them. Inside a body, types are
//!   inferred.
//! - **A `var` has the type every assignment to it agrees on**, settled by walking the
//!   body until it stops changing, and only the kind of a collection it holds: a list
//!   written in place may hold anything.
//! - **A module that imports nothing has only the prelude's methods.** One that imports
//!   may get methods the prelude lacks from what it imports, so there a method the
//!   prelude does not know is left to the run.
//!
//! How much of a function was typed is counted and reported ([`Typed`], §11.1): a
//! coverage figure, not a proof.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;

use wyrd_syntax::ast::{
    Arg, Arm, AssignOp, BinOp, Block, Expr, Field, FnBody, FnSig, Ident, Item, Lit, Module, Param,
    Path, Pattern, Stmt, Type, UnOp, Variant,
};
use wyrd_syntax::diagnostic::{codes, Diagnostic};
use wyrd_syntax::format::{format_expression, format_pattern};
use wyrd_syntax::Span;

use crate::body::{is_binding_name, returns_early};
use crate::exhaustive::{self, Declared, NeverFix, Verdict};
use crate::habits;
use crate::obligations::{Class, Held};
use crate::prelude::{self, Receiver};
use crate::ty::{Signature, Ty};
use crate::Hole;

/// How much of a function the checker could type.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Typed {
    /// The function's name.
    pub name: String,
    /// The expressions in its body.
    pub expressions: usize,
    /// Those whose type the checker knows. The rest are checked as they run.
    pub typed: usize,
}

/// A `var`, by where it is declared.
type VarId = (u32, u32);

/// What typing a module found besides its diagnostics.
pub(crate) struct TypeFacts {
    /// How much of each function was typed.
    pub typed: Vec<Typed>,
    /// Where a stated type, or an argument count, is left to the run (M25).
    pub held: Vec<Held>,
    /// Method calls whose receiver's type is known and is not a capability: none of
    /// them can be a capability's operation.
    pub settled: BTreeSet<VarId>,
    /// The holes in bodies (`???`), in source order (M26).
    pub holes: Vec<Hole>,
    /// The type of each expression in the function bodies, where the caller asked for
    /// them: what the label check reads a value's declared labels from (M33). Empty
    /// otherwise, so a module that declares no label pays nothing for it.
    pub types: ExprTypes,
}

/// The type the walk gave each expression, by [`expr_key`].
pub(crate) type ExprTypes = HashMap<usize, Ty>;

/// What names an expression in [`ExprTypes`]: where it is in the tree that was walked.
/// It holds for as long as that tree is neither moved nor changed, which is the one
/// check that both walks it and reads the types back.
pub(crate) fn expr_key(expr: &Expr) -> usize {
    std::ptr::from_ref(expr).addr()
}

/// Type every function body in `module`, reporting what is certain to fail. With
/// `record`, the type of each expression is kept for the caller.
pub(crate) fn check_types(
    module: &Module,
    diagnostics: &mut Vec<Diagnostic>,
    record: bool,
) -> TypeFacts {
    let decls = Decls::of(module);
    // What another rule has already said of a call is said once: a method no type has
    // is the resolver's to report, where it can name the one meant, and a call short of
    // a capability a grant context could not carry into an `as` block is that rule's.
    let reported: BTreeSet<VarId> = diagnostics
        .iter()
        .filter(|d| {
            matches!(
                d.code,
                codes::UNKNOWN_METHOD | codes::GRANT_CROSSES_PRINCIPAL
            )
        })
        .map(|d| (d.span.start, d.span.end))
        .collect();
    let mut typed = Vec::new();
    let mut held = Vec::new();
    let mut settled = BTreeSet::new();
    let mut holes = Vec::new();
    let mut recorded = ExprTypes::new();
    for item in &module.items {
        let Item::Fn {
            sig,
            body: FnBody::Block { block },
            ..
        } = item
        else {
            continue;
        };
        // Settle what each `var` holds: its type is what every assignment agrees on,
        // and an assignment's type may depend on another `var`'s.
        let mut assigned: BTreeMap<VarId, Ty> = BTreeMap::new();
        for round in 0.. {
            let mut walker = Walker::new(&decls, &assigned, &reported, false);
            walker.function(sig, block);
            let mut next = assigned.clone();
            for (var, ty) in walker.assigned {
                let joined = next.get(&var).map_or(ty.clone(), |before| before.join(&ty));
                next.insert(var, joined);
            }
            if next == assigned {
                break;
            }
            assigned = next;
            if round >= 8 {
                // Types only move toward unknown, so this is never reached; if it
                // were, unknown is the safe answer.
                for ty in assigned.values_mut() {
                    *ty = Ty::Unknown;
                }
                break;
            }
        }
        let mut walker = Walker::new(&decls, &assigned, &reported, true);
        walker.definition.clone_from(&sig.name.text);
        walker.types = record.then(ExprTypes::new);
        walker.function(sig, block);
        diagnostics.append(&mut walker.found);
        held.append(&mut walker.held);
        settled.append(&mut walker.settled);
        holes.append(&mut walker.holes);
        recorded.extend(walker.types.take().unwrap_or_default());
        typed.push(Typed {
            name: sig.name.text.clone(),
            expressions: walker.expressions,
            typed: walker.typed,
        });
    }
    TypeFacts {
        typed,
        held,
        settled,
        holes,
        types: recorded,
    }
}

/// The module's declarations that types resolve against.
pub(crate) struct Decls<'m> {
    pub(crate) functions: BTreeMap<&'m str, &'m FnSig>,
    pub(crate) structs: BTreeMap<&'m str, &'m [Field]>,
    pub(crate) enums: BTreeMap<&'m str, &'m [Variant]>,
    pub(crate) capabilities: BTreeMap<&'m str, &'m [FnSig]>,
    /// Whether the module imports anything.
    imports: bool,
}

impl<'m> Decls<'m> {
    pub(crate) fn of(module: &'m Module) -> Self {
        let mut decls = Decls {
            functions: BTreeMap::new(),
            structs: BTreeMap::new(),
            enums: BTreeMap::new(),
            capabilities: BTreeMap::new(),
            imports: false,
        };
        for item in &module.items {
            match item {
                Item::Fn { sig, .. } => {
                    decls.functions.entry(&sig.name.text).or_insert(sig);
                }
                Item::Struct { name, fields, .. } => {
                    decls.structs.entry(&name.text).or_insert(fields);
                }
                Item::Enum { name, variants, .. } => {
                    decls.enums.entry(&name.text).or_insert(variants);
                }
                Item::Capability {
                    name, operations, ..
                } => {
                    decls.capabilities.entry(&name.text).or_insert(operations);
                }
                Item::Use { .. } => decls.imports = true,
                Item::Trait { .. } => {}
            }
        }
        decls
    }

    /// Whether the module itself declares something called `name`.
    pub(crate) fn defines(&self, name: &str) -> bool {
        self.functions.contains_key(name)
            || self.structs.contains_key(name)
            || self.enums.contains_key(name)
            || self.capabilities.contains_key(name)
    }

    /// The type a bare name is: the module's own declaration first, then the prelude's.
    /// A name neither declares — an import, a type not written yet — is unknown.
    fn named(&self, name: &str) -> Ty {
        if self.structs.contains_key(name) {
            return Ty::Record(name.to_string());
        }
        if self.enums.contains_key(name) {
            return Ty::Enum(name.to_string());
        }
        if self.capabilities.contains_key(name) {
            return Ty::Capability(name.to_string());
        }
        match name {
            "Int" => Ty::Int,
            "Float" => Ty::Float,
            "Bool" => Ty::Bool,
            "Str" => Ty::Str,
            "Unit" => Ty::Unit,
            "Principal" => Ty::Principal,
            "List" => Ty::list(Ty::Unknown),
            "Map" => Ty::map(Ty::Unknown, Ty::Unknown),
            "Option" => Ty::option(Ty::Unknown),
            "Result" => Ty::result(Ty::Unknown, Ty::Unknown),
            _ if prelude::record(name).is_some() => Ty::Record(name.to_string()),
            _ if prelude::capability(name).is_some() => Ty::Capability(name.to_string()),
            _ => Ty::Unknown,
        }
    }

    /// The type a written type is.
    pub(crate) fn ty(&self, written: &Type) -> Ty {
        match written {
            Type::Ref { inner, .. } => self.ty(inner),
            Type::Named { path, args, .. } => {
                let [name] = path.segments.as_slice() else {
                    return Ty::Unknown; // a path into another module
                };
                let arg = |index: usize| args.get(index).map_or(Ty::Unknown, |arg| self.ty(arg));
                match (self.named(&name.text), args.is_empty()) {
                    (Ty::List(_), false) => Ty::list(arg(0)),
                    (Ty::Option(_), false) => Ty::option(arg(0)),
                    (Ty::Map(..), false) => Ty::map(arg(0), arg(1)),
                    (Ty::Result(..), false) => Ty::result(arg(0), arg(1)),
                    (ty, _) => ty,
                }
            }
        }
    }

    /// A record's fields, with their types.
    fn fields(&self, record: &str) -> Vec<(String, Ty)> {
        if let Some(fields) = self.structs.get(record) {
            return fields
                .iter()
                .map(|field| (field.name.text.clone(), self.ty(&field.ty)))
                .collect();
        }
        prelude::record(record).map_or_else(Vec::new, |declared| {
            declared
                .fields
                .iter()
                .map(|(name, ty)| ((*name).to_string(), self.named(ty)))
                .collect()
        })
    }

    /// What an operation of a capability takes and gives back, where it has one that
    /// takes `arity` arguments.
    fn operation(&self, capability: &str, op: &str, arity: usize) -> Option<(Vec<Ty>, Ty)> {
        if let Some(operations) = self.capabilities.get(capability) {
            let sig = operations.iter().find(|sig| sig.name.text == op)?;
            let takes = sig
                .params
                .iter()
                .filter(|param| param.name.text != "self")
                .map(|param| param.ty.as_ref().map_or(Ty::Unknown, |ty| self.ty(ty)))
                .collect();
            let gives = sig.ret.as_ref().map_or(Ty::Unknown, |ty| self.ty(ty));
            return Some((takes, gives));
        }
        let declared = prelude::capability(capability)?
            .operations
            .iter()
            .find(|declared| declared.name == op && declared.arity.contains(&arity))?;
        let sig = Signature::parse(declared.sig)?;
        let takes = (0..sig.params.len()).map(|i| sig.wants(i)).collect();
        Some((
            takes,
            sig.returns(&Ty::Unknown, &[], &|name| self.named(name)),
        ))
    }

    /// The names of a capability's operations.
    fn operations(&self, capability: &str) -> Vec<&str> {
        if let Some(operations) = self.capabilities.get(capability) {
            return operations
                .iter()
                .map(|sig| sig.name.text.as_str())
                .collect();
        }
        prelude::capability(capability).map_or_else(Vec::new, |declared| {
            declared.operations.iter().map(|op| op.name).collect()
        })
    }
}

/// What a pattern can name, for the exhaustiveness check: the module's enums.
impl Declared for Decls<'_> {
    fn variants(&self, name: &str) -> Option<Vec<(String, Vec<Ty>)>> {
        self.enums.get(name).map(|variants| {
            variants
                .iter()
                .map(|variant| {
                    let holds = variant.payload.iter().map(|ty| self.ty(ty)).collect();
                    (variant.name.text.clone(), holds)
                })
                .collect()
        })
    }

    fn owners(&self, variant: &str) -> Vec<String> {
        self.enums
            .iter()
            .filter(|(_, variants)| variants.iter().any(|v| v.name.text == variant))
            .map(|(owner, _)| (*owner).to_string())
            .collect()
    }
}

/// A name in scope.
struct Local {
    name: String,
    ty: Ty,
    /// For a `var` whose type is inferred: where it is declared.
    var: Option<VarId>,
    /// Whether the program declares its type.
    declared: bool,
}

/// The function or literal being walked.
struct Returning {
    /// How a message names it: "`area`", "this function".
    name: String,
    /// What it is declared to give back.
    declared: Ty,
    /// What its `return`s have given.
    gave: Ty,
}

/// An `Option`, a `Result`, or one of the two — a call on a receiver of unknown type,
/// every candidate for which gives back one or the other.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Wrapping {
    Option,
    Result,
    Either,
}

impl Wrapping {
    fn of(ty: &Ty) -> Option<Wrapping> {
        match ty {
            Ty::Option(_) => Some(Wrapping::Option),
            Ty::Result(..) => Some(Wrapping::Result),
            _ => None,
        }
    }

    fn described(self) -> &'static str {
        match self {
            Wrapping::Option => "an `Option`",
            Wrapping::Result => "a `Result`",
            Wrapping::Either => "an `Option` or a `Result`",
        }
    }

    fn rendered(self) -> &'static str {
        match self {
            Wrapping::Option => "`Some(…)` or `None`",
            Wrapping::Result => "`Ok(…)` or `Err(…)`",
            Wrapping::Either => "`Some(…)` or `Ok(…)`",
        }
    }
}

/// A repair: what it does, where, and the text it writes.
struct Fix {
    description: String,
    span: Span,
    replacement: String,
}

struct Walker<'m, 'd> {
    decls: &'d Decls<'m>,
    scopes: Vec<Vec<Local>>,
    returning: Vec<Returning>,
    /// What `resume` takes in each handler arm around this point, innermost last.
    resuming: Vec<(String, Ty)>,
    /// The types assigned to each `var` in the walk before this one.
    before: &'d BTreeMap<VarId, Ty>,
    /// The types assigned to each `var` in this walk.
    assigned: BTreeMap<VarId, Ty>,
    /// Calls on a receiver of unknown type that give back an `Option` or a `Result`
    /// whichever built-in they reach.
    wrapped: BTreeMap<VarId, Wrapping>,
    reported: &'d BTreeSet<VarId>,
    /// Whether this walk reports: the walks that settle `var` types do not.
    emit: bool,
    found: Vec<Diagnostic>,
    expressions: usize,
    typed: usize,
    /// Blocks around this point: how deep a line here is indented, in the canonical
    /// form, so a repair of several lines can be written at that depth.
    blocks: usize,
    /// The function being walked, which a site left to the run is in.
    definition: String,
    /// What this walk leaves to the run: kept by the walk that reports, as `found` is.
    held: Vec<Held>,
    /// Method calls on a receiver of a known type that is not a capability.
    settled: BTreeSet<VarId>,
    /// `match` arms around this point: with `blocks`, how deep an arm a repair adds is
    /// indented.
    arms: usize,
    /// The pattern of the arm whose whole body is the hole about to be walked.
    case: Option<String>,
    /// The holes in bodies, where this walk reports.
    holes: Vec<Hole>,
    /// The type of each expression walked, where the caller asked for them.
    types: Option<ExprTypes>,
}

fn text(expr: &Expr) -> String {
    format_expression(expr, 0)
}

/// What a `match` that misses cases says: which, where they can be listed.
fn uncovered(cases: &[String], of: Option<&str>) -> String {
    let shown = |names: &[String]| -> String {
        names
            .iter()
            .map(|name| format!("`{name}`"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    match cases {
        [only] if only == "_" => match of {
            Some(of) => format!(
                "this `match` has no catch-all arm, and only one covers every value of {of}: \
                 a value its arms do not name has no arm"
            ),
            None => "this `match` has no catch-all arm: a value its arms do not name has no arm"
                .to_string(),
        },
        [only] => format!("this `match` has no arm for `{only}`"),
        _ if cases.len() > exhaustive::LISTED => format!(
            "this `match` has no arm for more than {} cases{}, among them {}",
            exhaustive::LISTED,
            of.map(|of| format!(" of {of}")).unwrap_or_default(),
            shown(&cases[..3])
        ),
        _ => format!("this `match` has no arm for {}", shown(cases)),
    }
}

/// The span a written type covers.
fn type_span(written: &Type) -> Span {
    match written {
        Type::Named { span, .. } | Type::Ref { span, .. } => *span,
    }
}

/// The repair of an arm whose pattern never matches and has no near case: the arm
/// deleted, with what separates it from the next (or the one before, for the last), so
/// the `match` still reads.
fn deleted_arm(arms: &[Arm], index: usize) -> Fix {
    let arm = &arms[index];
    let span = if let Some(next) = arms.get(index + 1) {
        Span::new(arm.span.start as usize, next.span.start as usize)
    } else if let Some(before) = index.checked_sub(1).and_then(|i| arms.get(i)) {
        Span::new(before.span.end as usize, arm.span.end as usize)
    } else {
        arm.span
    };
    Fix {
        description: "delete the arm: it never runs, so the program does what it did without it"
            .to_string(),
        span,
        replacement: String::new(),
    }
}

/// `xs.fold(init, fn(acc, x) { … })` — or `reduce`, with its arguments in either order
/// — as what Wyrd writes for it: a `var` that starts at `init`, a `for` over `xs` that
/// gives it each step's result, and the `var` as the value. The whole call is replaced
/// by that block, written for a line `depth` blocks deep. No rewrite where the literal
/// `return`s (in a loop that would leave the function around it), gives nothing back,
/// or names its total as something the receiver also names.
fn fold_as_loop(call: &Expr, base: &Expr, args: &[Arg], depth: usize) -> Option<Fix> {
    fn mentions(expr: &Expr, name: &str) -> bool {
        match expr {
            Expr::Name { ident, .. } => ident.text == name,
            other => {
                let mut found = false;
                other.for_each_child(&mut |child| found |= mentions(child, name));
                found
            }
        }
    }
    let [first, second] = args else {
        return None;
    };
    let ((init, literal @ Expr::Closure { .. }) | (literal @ Expr::Closure { .. }, init)) =
        (&first.value, &second.value)
    else {
        return None;
    };
    let Expr::Closure { params, body, .. } = literal else {
        return None;
    };
    let [total, item] = params.as_slice() else {
        return None;
    };
    let step = body.tail.as_deref()?;
    if returns_early(body) || mentions(base, &total.name.text) || total.name.text == item.name.text
    {
        return None;
    }
    let span = call.span();
    let held = Expr::Name {
        ident: total.name.clone(),
        span,
    };
    // Each step's result becomes the total — unless the step already is the total,
    // changed in place.
    let mut stmts = body.stmts.clone();
    if !matches!(step, Expr::Name { ident, .. } if ident.text == total.name.text) {
        stmts.push(Stmt::Assign {
            target: held.clone(),
            op: AssignOp::Set,
            value: step.clone(),
            span,
        });
    }
    let walk = Expr::For {
        var: item.name.clone(),
        mutable: item.mutable,
        iter: Box::new(base.clone()),
        body: Block {
            stmts,
            tail: None,
            span,
        },
        span,
    };
    let written = Expr::Block {
        block: Block {
            stmts: vec![
                Stmt::Let {
                    mutable: true,
                    name: total.name.clone(),
                    ty: None,
                    value: init.clone(),
                    span,
                },
                Stmt::Expr { expr: walk, span },
            ],
            tail: Some(Box::new(held)),
            span,
        },
        span,
    };
    Some(Fix {
        description: format!(
            "build it up in a `var` with a `for`, which is how Wyrd folds: `{}` takes each \
             step's result",
            total.name.text
        ),
        span,
        replacement: format_expression(&written, depth),
    })
}

/// Whether a method call or `?` can be written straight after `expr`.
fn binds_tightly(expr: &Expr) -> bool {
    matches!(
        expr,
        Expr::Name { .. }
            | Expr::Field { .. }
            | Expr::Call { .. }
            | Expr::Try { .. }
            | Expr::List { .. }
            | Expr::Record { .. }
            | Expr::Lit { .. }
    )
}

/// `suffix` written after `expr`: at its end where it binds as tightly as a call,
/// around parentheses otherwise.
fn after(expr: &Expr, suffix: &str, description: String) -> Fix {
    if binds_tightly(expr) {
        let at = expr.span().end as usize;
        Fix {
            description,
            span: Span::new(at, at),
            replacement: suffix.to_string(),
        }
    } else {
        Fix {
            description,
            span: expr.span(),
            replacement: format!("({}){suffix}", text(expr)),
        }
    }
}

/// `expr` written inside `before(…)`.
fn inside(expr: &Expr, before: &str, description: String) -> Fix {
    Fix {
        description,
        span: expr.span(),
        replacement: format!("{before}({})", text(expr)),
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

/// The name a chain of field accesses starts from.
pub(crate) fn root(expr: &Expr) -> Option<&Ident> {
    match expr {
        Expr::Name { ident, .. } => Some(ident),
        Expr::Field { base, .. } => root(base),
        _ => None,
    }
}

/// `a.b.c` for a chain of field accesses over a name.
pub(crate) fn dotted(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Name { ident, .. } => Some(ident.text.clone()),
        Expr::Field { base, field, .. } => Some(format!("{}.{}", dotted(base)?, field.text)),
        _ => None,
    }
}

/// The prelude's kind for a type, where its methods are keyed by one.
pub(crate) fn kind(ty: &Ty) -> Option<Receiver> {
    Some(match ty {
        Ty::Str => Receiver::Str,
        Ty::List(_) => Receiver::List,
        Ty::Map(..) => Receiver::Map,
        Ty::Int => Receiver::Int,
        Ty::Float => Receiver::Float,
        Ty::Option(_) => Receiver::Option,
        Ty::Result(..) => Receiver::Result,
        Ty::Principal => Receiver::Principal,
        _ => return None,
    })
}

/// A receiver of `kind`, with nothing known of what it holds.
fn of_kind(kind: Receiver) -> Ty {
    match kind {
        Receiver::Str => Ty::Str,
        Receiver::List => Ty::list(Ty::Unknown),
        Receiver::Map => Ty::map(Ty::Unknown, Ty::Unknown),
        Receiver::Int => Ty::Int,
        Receiver::Float => Ty::Float,
        Receiver::Option => Ty::option(Ty::Unknown),
        Receiver::Result => Ty::result(Ty::Unknown, Ty::Unknown),
        Receiver::Principal => Ty::Principal,
        Receiver::Any => Ty::Unknown,
    }
}

/// The prelude's method `name` on a receiver of this type.
pub(crate) fn method_of(receiver: &Ty, name: &str) -> Option<&'static prelude::Method> {
    let kind = kind(receiver);
    prelude::METHODS
        .iter()
        .find(|m| m.name == name && Some(m.receiver) == kind)
        .or_else(|| {
            prelude::METHODS
                .iter()
                .find(|m| m.name == name && m.receiver == Receiver::Any)
        })
}

impl<'m, 'd> Walker<'m, 'd> {
    fn new(
        decls: &'d Decls<'m>,
        before: &'d BTreeMap<VarId, Ty>,
        reported: &'d BTreeSet<VarId>,
        emit: bool,
    ) -> Self {
        Walker {
            decls,
            scopes: Vec::new(),
            returning: Vec::new(),
            resuming: Vec::new(),
            before,
            assigned: BTreeMap::new(),
            wrapped: BTreeMap::new(),
            reported,
            emit,
            found: Vec::new(),
            expressions: 0,
            typed: 0,
            blocks: 0,
            definition: String::new(),
            held: Vec::new(),
            settled: BTreeSet::new(),
            arms: 0,
            case: None,
            holes: Vec::new(),
            types: None,
        }
    }

    /// Leave a check to the run, where this walk is the one that reports.
    fn leave(&mut self, class: Class, span: Span, what: String, at_run_time: &str) {
        if self.emit {
            self.held.push(Held {
                definition: self.definition.clone(),
                class,
                span,
                what,
                at_run_time: at_run_time.to_string(),
            });
        }
    }

    // --- Scopes ---------------------------------------------------------------------

    fn bind(&mut self, name: &str, ty: Ty, var: Option<VarId>, declared: bool) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.push(Local {
                name: name.to_string(),
                ty,
                var,
                declared,
            });
        }
    }

    fn local(&self, name: &str) -> Option<&Local> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.iter().rev().find(|local| local.name == name))
    }

    /// A `var` whose type is inferred: what it is given first, and what every assignment
    /// to it gave in the walk before.
    fn bind_var(&mut self, name: &Ident, first: &Ty) {
        let id = (name.span.start, name.span.end);
        let first = if first.is_known() {
            first.shallow()
        } else {
            Ty::Unknown
        };
        let ty = self
            .before
            .get(&id)
            .map_or(first.clone(), |assigned| first.join(assigned));
        self.bind(&name.text, ty, Some(id), false);
    }

    fn bind_params(&mut self, params: &[Param], hints: Option<&[Ty]>) -> Vec<Ty> {
        let mut types = Vec::with_capacity(params.len());
        for (index, param) in params.iter().enumerate() {
            let ty = match &param.ty {
                Some(written) => self.decls.ty(written),
                // A `var` parameter can be assigned anything: only a declared type holds.
                None if param.mutable => Ty::Unknown,
                None => hints
                    .and_then(|hints| hints.get(index))
                    .cloned()
                    .unwrap_or(Ty::Unknown),
            };
            self.bind(&param.name.text, ty.clone(), None, param.ty.is_some());
            types.push(ty);
        }
        types
    }

    /// The names a pattern binds, typed by what it is matched against.
    fn bind_pattern(&mut self, pattern: &Pattern, against: &Ty) {
        match pattern {
            Pattern::Ident { ident, .. } if is_binding_name(&ident.text) => {
                self.bind(&ident.text, against.clone(), None, false);
            }
            Pattern::Ctor { path, args, .. } => {
                let payload = self.payload(path, against, args.len());
                for (index, arg) in args.iter().enumerate() {
                    let ty = payload.get(index).cloned().unwrap_or(Ty::Unknown);
                    self.bind_pattern(arg, &ty);
                }
            }
            _ => {}
        }
    }

    /// What a constructor pattern's arguments are matched against.
    fn payload(&self, path: &Path, against: &Ty, count: usize) -> Vec<Ty> {
        let Some(variant) = path.segments.last() else {
            return Vec::new();
        };
        match (variant.text.as_str(), against) {
            ("Some", Ty::Option(inner)) | ("Ok", Ty::Result(inner, _)) => vec![(**inner).clone()],
            ("Err", Ty::Result(_, err)) => vec![(**err).clone()],
            _ => {
                let owner = match (path.segments.as_slice(), against) {
                    ([owner, _], _) => Some(owner.text.as_str()),
                    (_, Ty::Enum(owner)) => Some(owner.as_str()),
                    _ => None,
                };
                owner
                    .and_then(|owner| self.decls.enums.get(owner))
                    .and_then(|variants| variants.iter().find(|v| v.name.text == variant.text))
                    .filter(|declared| declared.payload.len() == count)
                    .map_or_else(Vec::new, |declared| {
                        declared
                            .payload
                            .iter()
                            .map(|ty| self.decls.ty(ty))
                            .collect()
                    })
            }
        }
    }

    // --- Reporting ------------------------------------------------------------------

    fn report(&mut self, code: &'static str, message: String, span: Span, fix: Option<Fix>) {
        if !self.emit {
            return;
        }
        let diagnostic = Diagnostic::error(code, message, span);
        self.found.push(match fix {
            Some(fix) => diagnostic.with_repair(fix.description, fix.span, fix.replacement),
            None => diagnostic,
        });
    }

    fn count(&mut self, ty: &Ty) {
        self.expressions += 1;
        if *ty != Ty::Unknown {
            self.typed += 1;
        }
    }

    /// The way to take the value out of `expr`: `?` where the function being walked
    /// gives back the same kind, so a missing value goes up to its caller, and
    /// `.unwrap()` otherwise — which keeps the program's own assumption that the value
    /// is there, and stops the run if it is not. A default cannot be named for it.
    fn unwrapping(&self, expr: &Expr, wrapping: Wrapping) -> Fix {
        let written = text(expr);
        let declared = self.returning.last().map(|returning| &returning.declared);
        let passes_up = self.resuming.is_empty()
            && matches!(
                (declared, wrapping),
                (Some(Ty::Option(_)), Wrapping::Option) | (Some(Ty::Result(..)), Wrapping::Result)
            );
        if passes_up {
            after(
                expr,
                "?",
                format!("take the value out with `?`, passing a missing one up: `{written}?`"),
            )
        } else {
            after(
                expr,
                ".unwrap()",
                format!(
                    "take the value out with `.unwrap()`, which stops the run if there is \
                     none (`.unwrap_or(default)` gives a default instead): `{written}.unwrap()`"
                ),
            )
        }
    }

    /// Whether `expr`, of type `ty`, is an `Option` or a `Result`.
    fn wrapping(&self, expr: &Expr, ty: &Ty) -> Option<Wrapping> {
        Wrapping::of(ty).or_else(|| {
            let span = expr.span();
            self.wrapped.get(&(span.start, span.end)).copied()
        })
    }

    /// An `Option` or a `Result` where the value inside it was meant (`W0212`).
    fn wrapped_value(&mut self, expr: &Expr, wrapping: Wrapping, needs: &str) {
        let fix = self.unwrapping(expr, wrapping);
        self.report(
            codes::WRAPPED_VALUE,
            format!(
                "`{}` is {}, and {needs} needs the value inside it",
                text(expr),
                wrapping.described()
            ),
            expr.span(),
            Some(fix),
        );
    }

    /// An `Option` or a `Result` turned into text (`W0211`).
    fn as_text(&mut self, operand: &Expr, ty: &Ty, how: &str) {
        let Some(wrapping) = self.wrapping(operand, ty) else {
            return;
        };
        let is = if matches!(operand, Expr::Call { .. }) {
            "gives back"
        } else {
            "is"
        };
        let fix = self.unwrapping(operand, wrapping);
        self.report(
            codes::WRAPPED_AS_TEXT,
            format!(
                "`{}` {is} {}, so {how} renders it as {}, not the value inside",
                text(operand),
                wrapping.described(),
                wrapping.rendered()
            ),
            operand.span(),
            Some(fix),
        );
    }

    /// The edit that makes `expr`, of type `actual`, a `wanted`.
    fn conversion(&self, expr: &Expr, actual: &Ty, wanted: &Ty) -> Option<Fix> {
        let written = text(expr);
        if let (Some(inner), Some(wrapping)) = (actual.wrapped(), Wrapping::of(actual)) {
            if inner.fits(wanted) && Wrapping::of(wanted).is_none() {
                return Some(self.unwrapping(expr, wrapping));
            }
        }
        match (actual, wanted) {
            (_, Ty::Option(inner)) if Wrapping::of(actual).is_none() && actual.fits(inner) => {
                Some(inside(expr, "Some", format!("wrap it: `Some({written})`")))
            }
            (_, Ty::Result(ok, _)) if Wrapping::of(actual).is_none() && actual.fits(ok) => {
                Some(inside(expr, "Ok", format!("wrap it: `Ok({written})`")))
            }
            (Ty::Int, Ty::Float) => Some(after(
                expr,
                ".to_float()",
                "convert it with `.to_float()`".to_string(),
            )),
            (Ty::Str, Ty::Int) => match expr {
                // `"5"` where an `Int` is wanted: the number itself.
                Expr::Lit {
                    value: Lit::Str { value },
                    span,
                } if value.parse::<i64>().is_ok() => Some(Fix {
                    description: format!("write the number: `{value}`"),
                    span: *span,
                    replacement: value.clone(),
                }),
                // Text that is not a number: nothing converts it.
                Expr::Lit { .. } => None,
                _ => Some(after(
                    expr,
                    ".to_int().unwrap()",
                    "read the number with `.to_int()`, which gives an `Option`, and take it out"
                        .to_string(),
                )),
            },
            (Ty::Str, Ty::Float) if !matches!(expr, Expr::Lit { .. }) => Some(after(
                expr,
                ".to_float().unwrap()",
                "read the number with `.to_float()`, which gives an `Option`, and take it out"
                    .to_string(),
            )),
            (_, Ty::Str) if actual.is_known() && Wrapping::of(actual).is_none() => Some(after(
                expr,
                ".to_str()",
                "render it as text with `.to_str()`".to_string(),
            )),
            _ => None,
        }
    }

    /// `expr`, of type `actual`, where the program declares a `wanted` (`W0214`).
    fn must_fit(&mut self, expr: &Expr, actual: &Ty, wanted: &Ty, wants: &str) {
        if actual.fits(wanted) {
            return;
        }
        let fix = self.conversion(expr, actual, wanted);
        self.report(
            codes::MISMATCHED_TYPE,
            format!(
                "`{}` is {}, where {wants} {}",
                text(expr),
                actual.described(),
                wanted.described()
            ),
            expr.span(),
            fix,
        );
    }

    // --- Functions and blocks -------------------------------------------------------

    fn function(&mut self, sig: &FnSig, block: &Block) {
        self.scopes.push(Vec::new());
        self.bind_params(&sig.params, None);
        for contract in sig.requires.iter().chain(&sig.ensures) {
            self.expr(contract);
        }
        let name = format!("`{}`", sig.name.text);
        self.walk_body(name, sig.ret.as_ref(), block);
        self.scopes.pop();
    }

    /// Walk the body of a function or a literal, holding what it gives back to what it
    /// declares. Gives the type of what it gives back.
    fn walk_body(&mut self, name: String, declared: Option<&Type>, block: &Block) -> Ty {
        let declared = declared.map(|written| self.decls.ty(written));
        self.returning.push(Returning {
            name,
            declared: declared.clone().unwrap_or(Ty::Unknown),
            gave: Ty::Never,
        });
        let body = self.block(block);
        let returning = self.returning.pop();
        if let (Some(tail), Some(wanted)) = (&block.tail, &declared) {
            self.wants(tail, wanted);
        }
        if let (Some(tail), Some(wanted), Some(returning)) = (&block.tail, &declared, &returning) {
            let wants = format!("{} gives back", returning.name);
            self.must_fit(tail, &body, wanted, &wants);
        }
        // A body that can end with no last expression is not held to what it declares
        // (ADR-0010): the report says where.
        if let (None, Some(wanted), Some(returning)) = (&block.tail, &declared, &returning) {
            if body != Ty::Never && wanted.is_known() && *wanted != Ty::Unit {
                self.leave(
                    Class::Types,
                    block.span,
                    format!(
                        "{} declares that it gives back {}, and its body can end with no \
                         value to hold to it",
                        returning.name,
                        wanted.described()
                    ),
                    "nothing holds it: the body gives back `()`, and what is done with that \
                     is checked as it runs",
                );
            }
        }
        let gave = returning.map_or(Ty::Never, |returning| returning.gave);
        declared.unwrap_or_else(|| body.join(&gave))
    }

    fn block(&mut self, block: &Block) -> Ty {
        self.scopes.push(Vec::new());
        self.blocks += 1;
        let mut leaves = false;
        for stmt in &block.stmts {
            leaves |= self.stmt(stmt) == Ty::Never;
        }
        let ty = match &block.tail {
            Some(tail) => self.expr(tail),
            None if leaves => Ty::Never,
            None => Ty::Unit,
        };
        self.blocks -= 1;
        self.scopes.pop();
        ty
    }

    fn stmt(&mut self, stmt: &Stmt) -> Ty {
        match stmt {
            Stmt::Let {
                mutable,
                name,
                ty: written,
                value,
                ..
            } => {
                let ty = self.expr(value);
                if let Some(written) = written {
                    // `let best: Point = …` (ADR-0027): the value held to the type, and
                    // the name of that type from then on, `var` or not.
                    let declared = self.decls.ty(written);
                    self.declared_let(name, written, value, &ty, &declared);
                    self.wants(value, &declared);
                    self.bind(&name.text, declared, None, true);
                } else if *mutable {
                    self.bind_var(name, &ty);
                } else {
                    let ty = if ty == Ty::Never { Ty::Unknown } else { ty };
                    self.bind(&name.text, ty, None, false);
                }
                Ty::Unit
            }
            Stmt::Expr { expr, .. } => self.expr(expr),
            Stmt::Assign {
                target, op, value, ..
            } => {
                let held = self.expr(target);
                let given = self.expr(value);
                self.assignment(target, &held, *op, value, &given);
                Ty::Unit
            }
        }
    }

    fn assignment(&mut self, target: &Expr, held: &Ty, op: AssignOp, value: &Expr, given: &Ty) {
        if op != AssignOp::Set {
            self.compound(target, held, op, value, given);
            return;
        }
        if self.assigned_back(target, value, given) {
            return;
        }
        match target {
            Expr::Name { ident, .. } => {
                let Some(local) = self.local(&ident.text) else {
                    return;
                };
                if let Some(var) = local.var {
                    // What this `var` holds from now on: what both agree on.
                    let given = if *given == Ty::Never {
                        Ty::Unknown
                    } else {
                        given.clone()
                    };
                    let joined = self
                        .assigned
                        .get(&var)
                        .map_or(given.clone(), |ty| ty.join(&given));
                    self.assigned.insert(var, joined);
                } else if local.declared {
                    let wants = format!("`{}` is declared", ident.text);
                    self.must_fit(value, given, &held.clone(), &wants);
                }
            }
            // A field of a record: what the record declares for it.
            Expr::Field { base, field, .. } if held.is_known() && is_place(base) => {
                let wants = format!("the field `{}` is declared", field.text);
                self.must_fit(value, given, held, &wants);
            }
            _ => {}
        }
    }

    /// `x += v`, `x -= v`: `+=` also appends text to text and a list to a list.
    fn compound(&mut self, target: &Expr, held: &Ty, op: AssignOp, value: &Expr, given: &Ty) {
        let appends = op == AssignOp::Add
            && matches!(
                (held, given),
                (Ty::Str, Ty::Str) | (Ty::List(_), Ty::List(_))
            );
        if appends || !held.is_known() || !given.is_known() {
            return;
        }
        let symbol = if op == AssignOp::Add { "+=" } else { "-=" };
        if let Some(wrapping) = self.wrapping(value, given) {
            self.wrapped_value(value, wrapping, &format!("`{symbol}`"));
            return;
        }
        let numbers = matches!((held, given), (Ty::Int, Ty::Int) | (Ty::Float, Ty::Float));
        if numbers {
            return;
        }
        let fix = match (held, given) {
            (Ty::Str, _) if op == AssignOp::Add => Some(after(
                value,
                ".to_str()",
                "render it as text with `.to_str()`".to_string(),
            )),
            (Ty::Float, Ty::Int) => Some(after(
                value,
                ".to_float()",
                "convert it with `.to_float()`".to_string(),
            )),
            _ => None,
        };
        self.report(
            codes::MISMATCHED_OPERANDS,
            format!(
                "cannot apply `{symbol}` to {} and {}",
                held.described(),
                given.described()
            ),
            Span::new(target.span().start as usize, value.span().end as usize),
            fix,
        );
    }

    /// `x = x.set(k, v)`: the nothing a method gives back, assigned over the value it
    /// has just changed (`W0210`). Whether it was that.
    fn assigned_back(&mut self, target: &Expr, value: &Expr, given: &Ty) -> bool {
        let Expr::Call { callee, .. } = value else {
            return false;
        };
        let Expr::Field { base, field, .. } = callee.as_ref() else {
            return false;
        };
        if *given != Ty::Unit || !is_place(target) || !is_place(base) {
            return false;
        }
        let place = text(target);
        if place != text(base) {
            return false;
        }
        let assignment = Span::new(target.span().start as usize, value.span().start as usize);
        let does = if prelude::is_mutating_method(&field.text) {
            format!("changes `{place}` in place and gives back nothing")
        } else {
            "gives back nothing".to_string()
        };
        self.report(
            codes::IN_PLACE_RESULT_ASSIGNED,
            format!(
                "`{}` {does}, so assigning its result would leave `{place}` as `()`",
                field.text
            ),
            assignment,
            Some(Fix {
                description: format!(
                    "drop the assignment and keep the call: `{place}.{}(…)`",
                    field.text
                ),
                span: assignment,
                replacement: String::new(),
            }),
        );
        true
    }

    // --- Expressions ----------------------------------------------------------------

    fn expr(&mut self, expr: &Expr) -> Ty {
        let ty = self.infer(expr);
        self.count(&ty);
        if let Some(types) = &mut self.types {
            types.insert(expr_key(expr), ty.clone());
        }
        ty
    }

    #[allow(clippy::too_many_lines)]
    fn infer(&mut self, expr: &Expr) -> Ty {
        match expr {
            Expr::Lit { value, .. } => match value {
                Lit::Int { .. } => Ty::Int,
                Lit::Float { .. } => Ty::Float,
                Lit::Str { .. } => Ty::Str,
                Lit::Bool { .. } => Ty::Bool,
                Lit::Unit => Ty::Unit,
            },
            Expr::Name { ident, .. } => self.name(&ident.text),
            Expr::Field { base, field, .. } => self.field(base, field),
            Expr::Call { callee, args, .. } => self.call(expr, callee, args),
            Expr::Unary {
                op, expr: inner, ..
            } => {
                let ty = self.expr(inner);
                match op {
                    UnOp::Ref | UnOp::RefMut => ty,
                    UnOp::Not => Ty::Bool,
                    UnOp::Neg if matches!(ty, Ty::Int | Ty::Float) => ty,
                    UnOp::Neg => Ty::Unknown,
                }
            }
            Expr::Binary { op, lhs, rhs, .. } => self.binary(expr, *op, lhs, rhs),
            Expr::Try { expr: inner, .. } => {
                let ty = self.expr(inner);
                match &ty {
                    Ty::Option(value) | Ty::Result(value, _) => (**value).clone(),
                    Ty::Never => Ty::Never,
                    ty if self.wrapping(inner, ty).is_some() || !ty.is_known() => Ty::Unknown,
                    ty => {
                        let at = inner.span().end as usize;
                        let fix = Fix {
                            description: "drop the `?`: there is nothing to take out".to_string(),
                            span: Span::new(at, expr.span().end as usize),
                            replacement: String::new(),
                        };
                        self.report(
                            codes::MISMATCHED_TYPE,
                            format!(
                                "`?` takes the value out of an `Option` or a `Result`, and `{}` \
                                 is {}",
                                text(inner),
                                ty.described()
                            ),
                            expr.span(),
                            Some(fix),
                        );
                        ty.clone()
                    }
                }
            }
            Expr::List { elems, .. } => {
                let mut item = Ty::Never;
                for elem in elems {
                    let ty = self.expr(elem);
                    item = item.join(&ty);
                }
                Ty::list(if item == Ty::Never { Ty::Unknown } else { item })
            }
            // A set of labels is, as a value, the list of its names (ADR-0041).
            Expr::Labels { .. } => Ty::list(Ty::Str),
            Expr::Match {
                scrutinee,
                arms,
                span,
            } => {
                let against = self.expr(scrutinee);
                let mut ty = Ty::Never;
                for arm in arms {
                    self.scopes.push(Vec::new());
                    self.bind_pattern(&arm.pattern, &against);
                    if self.emit && matches!(arm.body, Expr::Hole { .. }) {
                        self.case = Some(format_pattern(&arm.pattern));
                    }
                    self.arms += 1;
                    let arm_ty = self.expr(&arm.body);
                    self.arms -= 1;
                    self.case = None;
                    self.scopes.pop();
                    ty = ty.join(&arm_ty);
                }
                // A hole that is a whole arm gives back what the other arms do.
                for arm in arms {
                    self.wants(&arm.body, &ty);
                }
                self.exhaustive(*span, scrutinee, arms, &against);
                ty
            }
            // A hole checks against anything (§6.6): it gives back nothing, because a run
            // that reaches it stops.
            Expr::Hole { span } => {
                if self.emit {
                    self.holes.push(Hole {
                        definition: self.definition.clone(),
                        span: *span,
                        case: self.case.take(),
                        wants: None,
                    });
                }
                Ty::Never
            }
            Expr::If {
                cond,
                then_block,
                else_branch,
                ..
            } => {
                let cond_ty = self.expr(cond);
                self.condition(cond, &cond_ty);
                let then = self.block(then_block);
                match else_branch {
                    Some(other) => then.join(&self.expr(other)),
                    // With no `else`, the value is the block's or `()`.
                    None if matches!(then, Ty::Unit | Ty::Never) => Ty::Unit,
                    None => Ty::Unknown,
                }
            }
            Expr::Block { block, .. } => self.block(block),
            Expr::While { cond, body, .. } => {
                let cond_ty = self.expr(cond);
                self.condition(cond, &cond_ty);
                self.block(body);
                Ty::Unit
            }
            Expr::For {
                var,
                mutable,
                iter,
                body,
                ..
            } => {
                let walked = self.expr(iter);
                let item = self.item_of(iter, &walked);
                self.scopes.push(Vec::new());
                if *mutable {
                    self.bind_var(var, &Ty::Unknown);
                } else {
                    self.bind(&var.text, item, None, false);
                }
                self.block(body);
                self.scopes.pop();
                Ty::Unit
            }
            Expr::Return { value, .. } => {
                let ty = value.as_ref().map_or(Ty::Unit, |value| self.expr(value));
                self.returns(value.as_deref(), &ty);
                Ty::Never
            }
            Expr::Break { .. } | Expr::Continue { .. } => Ty::Never,
            Expr::Record { name, fields, span } => {
                let declared = self.decls.fields(&name.text);
                for init in fields {
                    let ty = self.expr(&init.value);
                    if declared.is_empty() {
                        continue;
                    }
                    match declared.iter().find(|(field, _)| *field == init.name.text) {
                        Some((field, wanted)) => {
                            let wants = format!("`{}`'s field `{field}` is declared", name.text);
                            self.must_fit(&init.value, &ty, wanted, &wants);
                        }
                        None => self.no_such_field(&name.text, &init.name, &declared),
                    }
                }
                // A field the literal leaves out is the run's to report (ADR-0010).
                let left: Vec<String> = declared
                    .iter()
                    .filter(|(field, _)| !fields.iter().any(|init| init.name.text == *field))
                    .map(|(field, _)| format!("`{field}`"))
                    .collect();
                if !left.is_empty() {
                    self.leave(
                        Class::Types,
                        *span,
                        format!("`{} {{ … }}` leaves out {}", name.text, left.join(", ")),
                        "the run stops with `W3000` when the record is made",
                    );
                }
                self.decls.named(&name.text)
            }
            Expr::Handle { body, arms, .. } => {
                let mut ty = self.expr(body);
                for arm in arms {
                    let (takes, gives) = self.operation_of(&arm.operation, arm.params.len());
                    self.scopes.push(Vec::new());
                    for (index, param) in arm.params.iter().enumerate() {
                        let ty = takes.get(index).cloned().unwrap_or(Ty::Unknown);
                        self.bind(&param.text, ty, None, false);
                    }
                    self.resuming.push((arm.operation.dotted(), gives));
                    let arm_ty = self.expr(&arm.body);
                    self.resuming.pop();
                    self.scopes.pop();
                    ty = ty.join(&arm_ty);
                }
                ty
            }
            Expr::As {
                principal, body, ..
            } => {
                self.expr(principal);
                self.block(body)
            }
            Expr::Grant { grants, body, .. } => {
                for grant in grants {
                    self.expr(&grant.value);
                }
                self.block(body)
            }
            Expr::Closure { .. } => self.closure(expr, None),
            Expr::Error { .. } => Ty::Unknown,
        }
    }

    fn name(&mut self, name: &str) -> Ty {
        if let Some(local) = self.local(name) {
            return local.ty.clone();
        }
        if name == "None" {
            return Ty::option(Ty::Unknown);
        }
        // A module function, as a value.
        match self.decls.functions.get(name) {
            Some(sig) => {
                let takes = sig
                    .params
                    .iter()
                    .map(|param| {
                        param
                            .ty
                            .as_ref()
                            .map_or(Ty::Unknown, |ty| self.decls.ty(ty))
                    })
                    .collect();
                let gives = sig.ret.as_ref().map_or(Ty::Unknown, |ty| self.decls.ty(ty));
                Ty::Fn(takes, Box::new(gives))
            }
            None => Ty::Unknown,
        }
    }

    /// `return v`: held to what the function declares, and remembered for a literal
    /// that declares nothing.
    /// Where `expr` is a hole, the type a fill must give back: `wanted`, where known.
    fn wants(&mut self, expr: &Expr, wanted: &Ty) {
        let Expr::Hole { span } = expr else {
            return;
        };
        if !wanted.is_known() {
            return;
        }
        if let Some(hole) = self.holes.iter_mut().rev().find(|hole| hole.span == *span) {
            hole.wants = Some(wanted.to_string());
        }
    }

    /// `let x: T = value` (ADR-0027): the value held to the type the `let` declares
    /// (`W0214`). Where no conversion makes it one, the repair drops the declared type,
    /// so the name takes the type of its value, as a `let` without one does.
    fn declared_let(
        &mut self,
        name: &Ident,
        written: &Type,
        value: &Expr,
        given: &Ty,
        wanted: &Ty,
    ) {
        if given.fits(wanted) {
            return;
        }
        let fix = self
            .conversion(value, given, wanted)
            .unwrap_or_else(|| Fix {
                description: format!(
                    "drop the declared type, so `{}` has the type of what it is given",
                    name.text
                ),
                span: Span::new(name.span.end as usize, type_span(written).end as usize),
                replacement: String::new(),
            });
        self.report(
            codes::MISMATCHED_TYPE,
            format!(
                "`{}` is {}, where `{}` is declared {}",
                text(value),
                given.described(),
                name.text,
                wanted.described()
            ),
            value.span(),
            Some(fix),
        );
    }

    /// Whether a `match` covers every value it can be given, and whether each of its
    /// patterns can match (ADR-0027). A `match` whose cases the checker cannot list is
    /// left to the run, which stops with `W3008` when no arm matches.
    fn exhaustive(&mut self, span: Span, scrutinee: &Expr, arms: &[Arm], against: &Ty) {
        if !self.emit {
            return;
        }
        let head = Span::new(span.start as usize, scrutinee.span().end as usize);
        match exhaustive::check(against, arms, self.decls) {
            Verdict::Covered => {}
            Verdict::Missing { cases, of } => {
                let fix = self.missing_arms(span, arms, &cases);
                self.report(
                    codes::NON_EXHAUSTIVE_MATCH,
                    uncovered(&cases, of.as_deref()),
                    head,
                    Some(fix),
                );
            }
            Verdict::Never(never) => {
                let fix = match never.fix {
                    NeverFix::Replace {
                        description,
                        span,
                        to,
                    } => Fix {
                        description,
                        span,
                        replacement: to,
                    },
                    NeverFix::Delete => deleted_arm(arms, never.arm),
                };
                self.report(never.code, never.message, never.span, Some(fix));
            }
            Verdict::Undecided(why) => self.leave(
                Class::Exhaustiveness,
                head,
                format!("a `match` whose cases the checker cannot list: {why}"),
                "a value no arm covers stops the run (`W3008`)",
            ),
        }
    }

    /// The arms a `match` lacks, each a hole to fill: one per missing case, or one
    /// catch-all where there are more than a repair lists. They go after the last arm, a
    /// line each, indented as the canonical form indents an arm here, with the comma
    /// that ends an arm before each: the last arm's own comma, if it has one, then ends
    /// the last added, so a canonical `match` stays canonical.
    fn missing_arms(&self, span: Span, arms: &[Arm], cases: &[String]) -> Fix {
        let one_by_one = cases.len() <= exhaustive::LISTED;
        let added: Vec<&str> = if one_by_one {
            cases.iter().map(String::as_str).collect()
        } else {
            vec!["_"]
        };
        let depth = self.blocks + self.arms;
        let indent = "    ".repeat(depth + 1);
        let mut replacement = String::new();
        let at = if let Some(last) = arms.last() {
            for case in &added {
                let _ = write!(replacement, ",\n{indent}{case} -> ???");
            }
            last.span.end as usize
        } else {
            // No arm at all: before the closing brace, which keeps its line.
            for case in &added {
                let _ = write!(replacement, "\n{indent}{case} -> ???,");
            }
            let _ = write!(replacement, "\n{}", "    ".repeat(depth));
            span.end as usize - 1
        };
        let description = match added.as_slice() {
            ["_"] => "add a catch-all arm, its body a hole to fill: `_ -> ???`".to_string(),
            [one] => format!("add an arm for it, its body a hole to fill: `{one} -> ???`"),
            [first, ..] => format!(
                "add an arm for each, its body a hole to fill: `{first} -> ???`, and the rest"
            ),
            [] => String::new(),
        };
        Fix {
            description,
            span: Span::new(at, at),
            replacement,
        }
    }

    fn returns(&mut self, value: Option<&Expr>, ty: &Ty) {
        let Some(returning) = self.returning.last_mut() else {
            return;
        };
        returning.gave = returning.gave.join(ty);
        let (wanted, wants) = (
            returning.declared.clone(),
            format!("{} gives back", returning.name),
        );
        if let Some(value) = value {
            self.must_fit(value, ty, &wanted, &wants);
        }
    }

    /// A function literal: its parameters as declared, or as the call it is handed to
    /// will call it.
    fn closure(&mut self, closure: &Expr, hints: Option<&[Ty]>) -> Ty {
        let Expr::Closure {
            params, ret, body, ..
        } = closure
        else {
            return Ty::Unknown;
        };
        self.scopes.push(Vec::new());
        let takes = self.bind_params(params, hints);
        // A literal is a function of its own: no handler arm around it is its to resume.
        let resuming = std::mem::take(&mut self.resuming);
        let gives = self.walk_body("this function".to_string(), ret.as_ref(), body);
        self.resuming = resuming;
        self.scopes.pop();
        Ty::Fn(takes, Box::new(gives))
    }

    /// The arguments' types. A literal handed to a call that says what it calls it
    /// with is typed with that.
    fn args(&mut self, args: &[Arg], calls_with: &dyn Fn(usize) -> Option<Vec<Ty>>) -> Vec<Ty> {
        let mut types = Vec::with_capacity(args.len());
        for (index, arg) in args.iter().enumerate() {
            let ty = match (&arg.value, calls_with(index)) {
                (Expr::Closure { .. }, Some(hints)) => {
                    let ty = self.closure(&arg.value, Some(&hints));
                    self.count(&ty);
                    ty
                }
                _ => self.expr(&arg.value),
            };
            types.push(ty);
        }
        types
    }

    fn plain_args(&mut self, args: &[Arg]) -> Vec<Ty> {
        self.args(args, &|_| None)
    }

    // --- Fields ---------------------------------------------------------------------

    fn field(&mut self, base: &Expr, field: &Ident) -> Ty {
        // `Risk.Low`, `json.x`: a path from a name that is not a value here.
        if let Some(start) = root(base) {
            if self.local(&start.text).is_none()
                && !self.decls.functions.contains_key(start.text.as_str())
            {
                return match base {
                    Expr::Name { ident, .. }
                        if self.decls.enums.contains_key(ident.text.as_str()) =>
                    {
                        Ty::Enum(ident.text.clone())
                    }
                    _ => Ty::Unknown,
                };
            }
        }
        let owner = self.expr(base);
        if let Some(wrapping) = self.wrapping(base, &owner) {
            self.wrapped_value(base, wrapping, &format!("`.{}`", field.text));
            return match owner.wrapped() {
                Some(Ty::Record(record)) => self.field_of(record, &field.text),
                _ => Ty::Unknown,
            };
        }
        match &owner {
            Ty::Record(record) => {
                let declared = self.decls.fields(record);
                if let Some((_, ty)) = declared.iter().find(|(name, _)| *name == field.text) {
                    ty.clone()
                } else {
                    if !declared.is_empty() {
                        self.no_such_field(record, field, &declared);
                    }
                    Ty::Unknown
                }
            }
            ty if !ty.is_known() => Ty::Unknown,
            ty => {
                self.report(
                    codes::UNKNOWN_FIELD,
                    format!(
                        "`{}` is {}, which has no field `{}`",
                        text(base),
                        ty.described(),
                        field.text
                    ),
                    field.span,
                    None,
                );
                Ty::Unknown
            }
        }
    }

    fn field_of(&self, record: &str, field: &str) -> Ty {
        self.decls
            .fields(record)
            .into_iter()
            .find(|(name, _)| name == field)
            .map_or(Ty::Unknown, |(_, ty)| ty)
    }

    /// A field a record does not declare (`W0218`), repaired to the nearest it does.
    fn no_such_field(&mut self, record: &str, field: &Ident, declared: &[(String, Ty)]) {
        let near = crate::closest(&field.text, declared.iter().map(|(name, _)| name.as_str()));
        let fix = near.map(|near| Fix {
            description: format!("replace `{}` with `{near}`", field.text),
            span: field.span,
            replacement: near.to_string(),
        });
        let has: Vec<String> = declared
            .iter()
            .map(|(name, _)| format!("`{name}`"))
            .collect();
        self.report(
            codes::UNKNOWN_FIELD,
            format!(
                "`{record}` has no field `{}`; it has {}",
                field.text,
                has.join(", ")
            ),
            field.span,
            fix,
        );
    }

    // --- Operators, conditions, loops -----------------------------------------------

    fn binary(&mut self, whole: &Expr, op: BinOp, lhs: &Expr, rhs: &Expr) -> Ty {
        let left = self.expr(lhs);
        let right = self.expr(rhs);
        match op {
            BinOp::Eq | BinOp::Ne => Ty::Bool,
            BinOp::And | BinOp::Or => {
                self.condition(lhs, &left);
                self.condition(rhs, &right);
                Ty::Bool
            }
            BinOp::Concat => {
                self.as_text(lhs, &left, "`++`");
                self.as_text(rhs, &right, "`++`");
                match (&left, &right) {
                    (Ty::List(a), Ty::List(b)) => Ty::list(a.join(b)),
                    (Ty::List(_), other) | (other, Ty::List(_)) if !other.is_known() => Ty::Unknown,
                    _ => Ty::Str,
                }
            }
            BinOp::Lt | BinOp::Gt | BinOp::Le | BinOp::Ge => {
                self.operands(whole, op, (lhs, left), (rhs, right), true);
                Ty::Bool
            }
            BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Rem => {
                self.operands(whole, op, (lhs, left), (rhs, right), false)
            }
        }
    }

    /// An arithmetic or ordering operator: two `Int`s or two `Float`s, and for an
    /// ordering two `Str`s. Gives the type of the arithmetic.
    fn operands(
        &mut self,
        whole: &Expr,
        op: BinOp,
        (lhs, mut left): (&Expr, Ty),
        (rhs, mut right): (&Expr, Ty),
        ordering: bool,
    ) -> Ty {
        let symbol = format!("`{}`", op.symbol());
        for (side, ty) in [(lhs, &mut left), (rhs, &mut right)] {
            if let Some(wrapping) = self.wrapping(side, ty) {
                self.wrapped_value(side, wrapping, &symbol);
                *ty = ty.wrapped().cloned().unwrap_or(Ty::Unknown);
            }
        }
        let takes = |ty: &Ty| matches!(ty, Ty::Int | Ty::Float) || (ordering && *ty == Ty::Str);
        match (left.is_known(), right.is_known()) {
            (false, false) => return Ty::Unknown,
            (true, false) if takes(&left) => return left,
            (false, true) if takes(&right) => return right,
            (true, true) if left == right && takes(&left) => return left,
            _ => {}
        }
        // Certain to fail: say what would work instead, where something would.
        let text_meant = op == BinOp::Add
            && (left == Ty::Str
                || right == Ty::Str
                || matches!((&left, &right), (Ty::List(_), Ty::List(_))));
        let fix = if text_meant {
            Some(Fix {
                description: "join with `++`, which renders either side as text".to_string(),
                span: Span::new(lhs.span().end as usize, rhs.span().start as usize),
                replacement: " ++ ".to_string(),
            })
        } else {
            match (&left, &right) {
                (Ty::Int, Ty::Float) => Some(after(
                    lhs,
                    ".to_float()",
                    "convert the `Int` with `.to_float()`".to_string(),
                )),
                (Ty::Float, Ty::Int) => Some(after(
                    rhs,
                    ".to_float()",
                    "convert the `Int` with `.to_float()`".to_string(),
                )),
                _ => None,
            }
        };
        let side = |ty: &Ty| {
            if ty.is_known() {
                ty.described()
            } else {
                "a value".to_string()
            }
        };
        self.report(
            codes::MISMATCHED_OPERANDS,
            format!(
                "cannot apply {symbol} to {} and {}",
                side(&left),
                side(&right)
            ),
            whole.span(),
            fix,
        );
        if text_meant && !matches!(left, Ty::List(_)) {
            Ty::Str
        } else {
            Ty::Unknown
        }
    }

    /// A condition: a `Bool`. Another type is another language's truthiness, repaired
    /// to the test it stands for (`W0215`).
    fn condition(&mut self, cond: &Expr, ty: &Ty) {
        if !ty.is_known() || *ty == Ty::Bool {
            return;
        }
        let written = text(cond);
        let tight = if binds_tightly(cond) {
            written.clone()
        } else {
            format!("({written})")
        };
        let replace = |replacement: String| Fix {
            description: format!("test what was meant: `{replacement}`"),
            span: cond.span(),
            replacement,
        };
        let fix = match ty {
            Ty::Int => Some(replace(format!("{written} != 0"))),
            Ty::Option(_) => Some(replace(format!("{tight}.is_some()"))),
            Ty::Result(..) => Some(replace(format!("{tight}.is_ok()"))),
            Ty::Str | Ty::List(_) | Ty::Map(..) => Some(replace(format!("!{tight}.is_empty()"))),
            _ => None,
        };
        self.report(
            codes::NOT_A_CONDITION,
            format!(
                "a condition is a `Bool`, and `{written}` is {}",
                ty.described()
            ),
            cond.span(),
            fix,
        );
    }

    /// What a `for` over a value of this type walks: a list's items, a map's keys, a
    /// string's characters. Anything else cannot be walked (`W0216`).
    fn item_of(&mut self, iter: &Expr, walked: &Ty) -> Ty {
        if let Some(wrapping) = self.wrapping(iter, walked) {
            self.wrapped_value(iter, wrapping, "`for`");
            return Ty::Unknown;
        }
        match walked {
            Ty::List(item) => (**item).clone(),
            Ty::Map(key, _) => (**key).clone(),
            Ty::Str => Ty::Str,
            ty if !ty.is_known() => Ty::Unknown,
            ty => {
                let fix = (*ty == Ty::Int).then(|| {
                    inside(
                        iter,
                        "range",
                        format!("walk the numbers below it: `range({})`", text(iter)),
                    )
                });
                self.report(
                    codes::NOT_ITERABLE,
                    format!(
                        "`for` walks a list, a map's keys, or a string's characters, and `{}` \
                         is {}",
                        text(iter),
                        ty.described()
                    ),
                    iter.span(),
                    fix,
                );
                Ty::Unknown
            }
        }
    }

    // --- Calls ----------------------------------------------------------------------

    fn call(&mut self, call: &Expr, callee: &Expr, args: &[Arg]) -> Ty {
        match callee {
            Expr::Name { ident, .. } => self.named_call(call, ident, args),
            Expr::Field { base, field, .. } => self.dotted_call(call, callee, base, field, args),
            other => {
                let ty = self.expr(other);
                self.value_call(call, &ty, "this function", args)
            }
        }
    }

    fn named_call(&mut self, call: &Expr, ident: &Ident, args: &[Arg]) -> Ty {
        let name = ident.text.as_str();
        if let Some(local) = self.local(name) {
            let ty = local.ty.clone();
            return self.value_call(call, &ty, &format!("`{name}`"), args);
        }
        match name {
            "Some" | "Ok" | "Err" => {
                let inner = self
                    .plain_args(args)
                    .into_iter()
                    .next()
                    .unwrap_or(Ty::Unknown);
                match name {
                    "Some" => Ty::option(inner),
                    "Ok" => Ty::result(inner, Ty::Unknown),
                    _ => Ty::result(Ty::Unknown, inner),
                }
            }
            "resume" => {
                let types = self.plain_args(args);
                if let (Some((operation, gives)), Some(arg), Some(ty)) =
                    (self.resuming.last().cloned(), args.first(), types.first())
                {
                    let wants = format!("`{operation}` gives back");
                    self.must_fit(&arg.value, ty, &gives, &wants);
                }
                Ty::Never
            }
            _ => {
                if let Some(sig) = self.decls.functions.get(name).copied() {
                    return self.module_call(call, sig, args);
                }
                if let Some(function) = prelude::function(name) {
                    self.signature_call(function.sig, function.path, args)
                } else {
                    self.plain_args(args);
                    Ty::Unknown
                }
            }
        }
    }

    /// A call of a module function: its declared signature is the contract.
    fn module_call(&mut self, call: &Expr, sig: &FnSig, args: &[Arg]) -> Ty {
        let types = self.plain_args(args);
        let name = sig.name.text.as_str();
        if args.len() != sig.params.len() {
            let names: Vec<&Param> = sig.params.iter().collect();
            self.wrong_count(call, &format!("`{name}`"), &names, sig.params.len(), args);
        }
        for (param, (arg, ty)) in sig.params.iter().zip(args.iter().zip(&types)) {
            if let Some(written) = &param.ty {
                let wanted = self.decls.ty(written);
                let wants = format!("`{name}`'s parameter `{}` is declared", param.name.text);
                self.must_fit(&arg.value, ty, &wanted, &wants);
            }
        }
        sig.ret.as_ref().map_or(Ty::Unknown, |ty| self.decls.ty(ty))
    }

    /// A call of a value: a function literal's type says what it takes.
    fn value_call(&mut self, call: &Expr, callee: &Ty, name: &str, args: &[Arg]) -> Ty {
        let types = self.plain_args(args);
        let Ty::Fn(takes, gives) = callee else {
            return Ty::Unknown;
        };
        if takes.len() != args.len() {
            self.wrong_count(call, name, &[], takes.len(), args);
        }
        for (wanted, (arg, ty)) in takes.iter().zip(args.iter().zip(&types)) {
            let wants = format!("{name} takes");
            self.must_fit(&arg.value, ty, wanted, &wants);
        }
        (**gives).clone()
    }

    /// A call with the wrong number of arguments (`W0217`). Too many: the extra have
    /// nowhere to go. Too few: each missing one is passed where a local of its name is
    /// in scope, or the one capability of its kind.
    fn wrong_count(
        &mut self,
        call: &Expr,
        name: &str,
        params: &[&Param],
        takes: usize,
        args: &[Arg],
    ) {
        let given = args.len();
        if self
            .reported
            .contains(&(call.span().start, call.span().end))
        {
            return;
        }
        let fix = if given > takes {
            let from = if takes == 0 {
                args[0].span.start
            } else {
                args[takes - 1].span.end
            };
            Some(Fix {
                description: "drop what it does not take".to_string(),
                span: Span::new(from as usize, args[given - 1].span.end as usize),
                replacement: String::new(),
            })
        } else {
            let missing = params.get(given..).unwrap_or_default();
            let supplied: Option<Vec<String>> =
                missing.iter().map(|param| self.supply(param)).collect();
            match supplied.filter(|names| !names.is_empty()) {
                Some(names) => {
                    let (at, lead) = match args.last() {
                        Some(last) => (last.span.end as usize, ", "),
                        None => ((call.span().end as usize).saturating_sub(1), ""),
                    };
                    Some(Fix {
                        description: format!("pass `{}`", names.join("`, `")),
                        span: Span::new(at, at),
                        replacement: format!("{lead}{}", names.join(", ")),
                    })
                }
                // A capability nothing in scope can supply is the capability check's
                // to report (`W2107`): it says how the function comes to hold one. Where
                // that check does not, the run does, and the report says where.
                None if !missing.is_empty()
                    && missing.iter().all(|param| {
                        matches!(
                            param.ty.as_ref().map(|ty| self.decls.ty(ty)),
                            Some(Ty::Capability(_))
                        )
                    }) =>
                {
                    let left: Vec<String> = missing
                        .iter()
                        .map(|param| {
                            let ty = param
                                .ty
                                .as_ref()
                                .map_or_else(String::new, crate::collect::type_name);
                            format!("`{}: {ty}`", param.name.text)
                        })
                        .collect();
                    self.leave(
                        Class::Capabilities,
                        call.span(),
                        format!(
                            "this call of {name} leaves out {}, and nothing in scope can \
                             supply it",
                            left.join(", ")
                        ),
                        "the run stops with `W3007` when the call is made",
                    );
                    return;
                }
                None => None,
            }
        };
        self.report(
            codes::WRONG_ARGUMENT_COUNT,
            format!(
                "{name} takes {takes} argument{}, and this call gives it {given}",
                if takes == 1 { "" } else { "s" }
            ),
            call.span(),
            fix,
        );
    }

    /// What to pass for a missing parameter: a local of its name, or the one local
    /// holding a capability of its kind.
    fn supply(&self, param: &Param) -> Option<String> {
        if self.local(&param.name.text).is_some() {
            return Some(param.name.text.clone());
        }
        let Some(Ty::Capability(wanted)) = param.ty.as_ref().map(|ty| self.decls.ty(ty)) else {
            return None;
        };
        let mut holding = self
            .scopes
            .iter()
            .flatten()
            .filter(|local| local.ty == Ty::Capability(wanted.clone()));
        let first = holding.next()?;
        holding.next().is_none().then(|| first.name.clone())
    }

    /// A prelude function or an ambient operation, by its signature.
    fn signature_call(&mut self, sig: &str, name: &str, args: &[Arg]) -> Ty {
        let types = self.plain_args(args);
        let Some(sig) = Signature::parse(sig) else {
            return Ty::Unknown;
        };
        self.scalars(&sig, name, args, &types);
        let decls = self.decls;
        sig.returns(&Ty::Unknown, &types, &|named| decls.named(named))
    }

    /// The arguments a signature states the type of outright: the runtime insists on
    /// them (`split` needs a `Str`).
    fn scalars(&mut self, sig: &Signature, name: &str, args: &[Arg], types: &[Ty]) {
        for (index, (arg, ty)) in args.iter().zip(types).enumerate() {
            let wanted = sig.wants(index);
            if wanted.is_known() {
                let wants = format!("`{name}` takes");
                self.must_fit(&arg.value, ty, &wanted, &wants);
            }
        }
    }

    fn dotted_call(
        &mut self,
        call: &Expr,
        callee: &Expr,
        base: &Expr,
        field: &Ident,
        args: &[Arg],
    ) -> Ty {
        let start = root(base).filter(|start| self.local(&start.text).is_none());
        if let (Some(start), Some(path)) = (start, dotted(callee)) {
            // An ambient operation: `random.next_int(6)`.
            if let Some(operation) = prelude::operation(&path) {
                return self.signature_call(operation.sig, operation.path, args);
            }
            // A variant of a declared enum, with its payload.
            if let Expr::Name { ident, .. } = base {
                if self.decls.enums.contains_key(ident.text.as_str()) {
                    self.plain_args(args);
                    return Ty::Enum(ident.text.clone());
                }
            }
            // A prelude function: `json.parse(text)`.
            if !self.decls.defines(&start.text) {
                if let Some(function) = prelude::function(&path) {
                    return self.signature_call(function.sig, function.path, args);
                }
            }
            // A struct's own function, an import, a namespace: not a value to call a
            // method on, and nothing this module says the type of.
            if !self.decls.functions.contains_key(start.text.as_str()) {
                self.plain_args(args);
                return Ty::Unknown;
            }
        }
        self.method_call(call, base, field, args)
    }

    fn method_call(&mut self, call: &Expr, base: &Expr, method: &Ident, args: &[Arg]) -> Ty {
        let receiver = self.expr(base);
        let name = method.text.as_str();
        if name == "to_str" && args.is_empty() {
            self.as_text(base, &receiver, "`.to_str()`");
        }
        if let Ty::Capability(capability) = &receiver {
            return self.capability_call(capability, &receiver, method, args);
        }
        if !receiver.is_known() {
            let types = self.plain_args(args);
            return self.by_name(call, base, method, &types);
        }
        // Whatever this call is, it is not a capability's operation.
        self.settled.insert((call.span().start, call.span().end));
        let Some(row) = method_of(&receiver, name) else {
            self.plain_args(args);
            return self.no_such_method(call, base, &receiver, method, args);
        };
        let Some(sig) = Signature::parse(row.sig) else {
            self.plain_args(args);
            return Ty::Unknown;
        };
        let decls = self.decls;
        let named = |named: &str| decls.named(named);
        let types = self.args(args, &|index| sig.calls_with(index, &receiver, &named));
        if !row.arity.contains(&args.len()) {
            // Any other wrong count is the run's to report, and the report says where.
            if !self.by_arity(&receiver, method, row.arity, args.len()) {
                let counts: Vec<String> = row.arity.iter().map(ToString::to_string).collect();
                let noun = if row.arity == [1] {
                    "argument"
                } else {
                    "arguments"
                };
                self.leave(
                    Class::Types,
                    call.span(),
                    format!(
                        "`.{name}` of {receiver} takes {} {noun}, and this call gives it {}",
                        counts.join(" or "),
                        args.len()
                    ),
                    "the run stops with `W3007` when the call is made",
                );
            }
            return Ty::Unknown;
        }
        self.scalars(&sig, name, args, &types);
        if row.mutating && !is_place(base) {
            self.in_place_on_a_value(method);
            // Read as what it is repaired to, so the mistake is reported once: the
            // copy, where there is one, and otherwise nothing known.
            return match habits::copying(name) {
                Some(_) => receiver,
                None => Ty::Unknown,
            };
        }
        sig.returns(&receiver, &types, &named)
    }

    /// A method on a receiver whose type is not known: what every built-in by its name
    /// and count of arguments agrees on.
    fn by_name(&mut self, call: &Expr, base: &Expr, method: &Ident, types: &[Ty]) -> Ty {
        let name = method.text.as_str();
        if self.decls.imports {
            return Ty::Unknown; // what the module imports may have a method by this name
        }
        // `m.get(k, 0)` on a value whose type is not seen: `Net`'s `get` takes two, and
        // so does Python's on a dict. Which was meant is the run's to see, and the run's
        // repair names `get_or` where the value is a map.
        if habits::by_arity(name, types.len()).is_some() {
            return Ty::Unknown;
        }
        let decls = self.decls;
        let named = |named: &str| decls.named(named);
        let mut gives: Vec<Ty> = Vec::new();
        for row in prelude::METHODS {
            if row.name == name && row.arity.contains(&types.len()) {
                if let Some(sig) = Signature::parse(row.sig) {
                    gives.push(sig.returns(&of_kind(row.receiver), types, &named));
                }
            }
        }
        for capability in prelude::CAPABILITIES {
            if decls.defines(capability.name) {
                continue;
            }
            for op in capability.operations {
                if op.name == name && op.arity.contains(&types.len()) {
                    if let Some(sig) = Signature::parse(op.sig) {
                        gives.push(sig.returns(&Ty::Unknown, types, &named));
                    }
                }
            }
        }
        let mut declared_op = false;
        for capability in decls.capabilities.keys() {
            if let Some((_, ty)) = decls.operation(capability, name, types.len()) {
                declared_op = true;
                gives.push(ty);
            }
        }
        let Some(first) = gives.first().cloned() else {
            return Ty::Unknown;
        };
        if prelude::is_mutating_method(name) && !declared_op && !is_place(base) {
            self.in_place_on_a_value(method);
            return Ty::Unknown;
        }
        let all = |wrapping: fn(&Ty) -> bool| gives.iter().all(wrapping);
        let either = if all(|ty| matches!(ty, Ty::Option(_))) {
            Some(Wrapping::Option)
        } else if all(|ty| matches!(ty, Ty::Result(..))) {
            Some(Wrapping::Result)
        } else if all(|ty| Wrapping::of(ty).is_some()) {
            Some(Wrapping::Either)
        } else {
            None
        };
        if let Some(wrapping) = either {
            let span = call.span();
            self.wrapped.insert((span.start, span.end), wrapping);
        }
        gives.iter().skip(1).fold(first, |ty, other| ty.join(other))
    }

    /// An operation of a capability, or one of the methods every capability has.
    fn capability_call(
        &mut self,
        capability: &str,
        receiver: &Ty,
        method: &Ident,
        args: &[Arg],
    ) -> Ty {
        let types = self.plain_args(args);
        let name = method.text.as_str();
        match name {
            "narrow" => {
                self.narrowing(capability, args, &types);
                return receiver.clone();
            }
            "metered" | "read_only" => return receiver.clone(),
            "revoke" => return Ty::Unit,
            _ => {}
        }
        if let Some((takes, gives)) = self.decls.operation(capability, name, args.len()) {
            for (wanted, (arg, ty)) in takes.iter().zip(args.iter().zip(&types)) {
                let wants = format!("`{capability}.{name}` takes");
                self.must_fit(&arg.value, ty, wanted, &wants);
            }
            return gives;
        }
        let operations = self.decls.operations(capability);
        if !operations.contains(&name) && !operations.is_empty() {
            // Another language's name for one of its operations, or a close spelling.
            let near = habits::nearest_operation(capability, name, args.len())
                .filter(|wyrd| operations.contains(wyrd))
                .map(str::to_string)
                .or_else(|| crate::closest(name, operations.iter().copied()).map(str::to_string));
            let fix = near.map(|near| Fix {
                description: format!("call `{near}`, `{capability}`'s operation for it"),
                span: method.span,
                replacement: near,
            });
            let has: Vec<String> = operations.iter().map(|op| format!("`{op}`")).collect();
            self.report(
                codes::UNKNOWN_METHOD,
                format!(
                    "`{capability}` has no operation `{name}`; it has {}",
                    has.join(", ")
                ),
                method.span,
                fix,
            );
        }
        Ty::Unknown
    }

    /// The named arguments of a `narrow` (`W0220`): each has to be something the
    /// capability can be narrowed by. For one the module declares, that is a parameter
    /// of one of its operations (or `hosts`), and a value given for it has to be of the
    /// type the parameter takes, or no argument could ever equal it.
    fn narrowing(&mut self, capability: &str, args: &[Arg], types: &[Ty]) {
        let declared = self.decls.capabilities.get(capability).copied();
        let mut by: Vec<&str> = match declared {
            Some(operations) => operations
                .iter()
                .flat_map(|sig| &sig.params)
                .map(|param| param.name.text.as_str())
                .filter(|name| *name != "self")
                .chain(["hosts"])
                .collect(),
            None => match prelude::capability(capability) {
                Some(known) => known.narrow_by.to_vec(),
                None => return,
            },
        };
        by.sort_unstable();
        by.dedup();
        for (arg, ty) in args.iter().zip(types) {
            let Some(name) = &arg.name else { continue };
            if !by.contains(&name.text.as_str()) {
                // The nearest name, or the only one there is.
                let near = crate::closest(&name.text, by.iter().copied())
                    .or_else(|| (by.len() == 1).then(|| by[0]));
                let fix = near.map(|near| Fix {
                    description: format!("narrow by `{near}`"),
                    span: name.span,
                    replacement: near.to_string(),
                });
                let can: Vec<String> = by.iter().map(|known| format!("`{known}`")).collect();
                self.report(
                    codes::UNKNOWN_NARROWING,
                    format!(
                        "`{capability}` cannot be narrowed by `{}`; it can be narrowed by {}",
                        name.text,
                        can.join(", ")
                    ),
                    name.span,
                    fix,
                );
                continue;
            }
            // A value of another type than the parameter's is one no argument equals.
            let wanted = declared.and_then(|operations| {
                operations
                    .iter()
                    .flat_map(|sig| &sig.params)
                    .find(|param| param.name.text == name.text)
                    .and_then(|param| param.ty.as_ref())
                    .map(|ty| self.decls.ty(ty))
            });
            if let Some(wanted) = wanted {
                if !matches!(ty, Ty::List(_)) {
                    let wants = format!("`{capability}.narrow({}: …)` takes", name.text);
                    self.must_fit(&arg.value, ty, &wanted, &wants);
                }
            }
        }
    }

    /// A method of the receiver's type given what another language's method of that name
    /// takes (`W0208`): Python's `d.get(key, default)` is `get_or`. Whether one was named.
    fn by_arity(&mut self, receiver: &Ty, method: &Ident, takes: &[usize], given: usize) -> bool {
        let name = method.text.as_str();
        let Some(meant) =
            habits::by_arity(name, given).filter(|meant| method_of(receiver, meant).is_some())
        else {
            return false;
        };
        let counts: Vec<String> = takes.iter().map(ToString::to_string).collect();
        let noun = if takes == [1] {
            "argument"
        } else {
            "arguments"
        };
        self.report(
            codes::UNKNOWN_METHOD,
            format!(
                "`.{name}` of {receiver} takes {} {noun}; given {given}, the method is `{meant}`",
                counts.join(" or ")
            ),
            method.span,
            Some(Fix {
                description: format!("call `{meant}`"),
                span: method.span,
                replacement: meant.to_string(),
            }),
        );
        true
    }

    /// A method that changes its receiver in place, called on a value nothing holds
    /// (`W0219`): repaired to the method that gives back a changed copy, where there is
    /// one.
    fn in_place_on_a_value(&mut self, method: &Ident) {
        let name = method.text.as_str();
        let fix = habits::copying(name).map(|copy| Fix {
            description: format!(
                "call `{copy}`, which gives back a changed copy, since nothing holds this \
                 value for `{name}` to change"
            ),
            span: method.span,
            replacement: copy.to_string(),
        });
        self.report(
            codes::IN_PLACE_ON_A_VALUE_STATIC,
            format!(
                "`{name}` modifies its receiver, so it must be called on a variable or a field \
                 of one"
            ),
            method.span,
            fix,
        );
    }

    /// A method the receiver's type does not have: its contents', if it is an `Option`
    /// or a `Result` (`W0212`); otherwise the method of its type that was meant
    /// (`W0208`).
    fn no_such_method(
        &mut self,
        call: &Expr,
        base: &Expr,
        receiver: &Ty,
        method: &Ident,
        args: &[Arg],
    ) -> Ty {
        let name = method.text.as_str();
        let arity = args.len();
        if let (Some(inner), Some(wrapping)) = (receiver.wrapped(), Wrapping::of(receiver)) {
            let contents_have = if inner.is_known() {
                method_of(inner, name).is_some()
            } else {
                prelude::is_method(name)
            };
            if contents_have {
                self.wrapped_value(base, wrapping, &format!("`.{name}()`"));
                return method_of(inner, name)
                    .and_then(|row| Signature::parse(row.sig))
                    .map_or(Ty::Unknown, |sig| {
                        let decls = self.decls;
                        sig.returns(inner, &[], &|named| decls.named(named))
                    });
            }
        }
        // `n.unwrap()` on a value that is not wrapped: there is nothing to take out.
        if matches!(name, "unwrap" | "unwrap_or") {
            let fix = Fix {
                description: format!("drop `.{name}(…)`: the value is there already"),
                span: Span::new(base.span().end as usize, call.span().end as usize),
                replacement: String::new(),
            };
            self.report(
                codes::UNKNOWN_METHOD,
                format!(
                    "`{}` is {}: there is nothing for `.{name}` to take out",
                    text(base),
                    receiver.described()
                ),
                method.span,
                Some(fix),
            );
            return receiver.clone();
        }
        if self
            .reported
            .contains(&(method.span.start, method.span.end))
        {
            return Ty::Unknown;
        }
        // What the module imports may give this type a method the prelude lacks.
        if self.decls.imports && !prelude::is_method(name) {
            return Ty::Unknown;
        }
        let near = kind(receiver).and_then(|kind| habits::nearest_method(kind, name, arity));
        let fix = near
            .map(|near| Fix {
                description: format!("call `{near}`, {receiver}'s method for it"),
                span: method.span,
                replacement: near.to_string(),
            })
            .or_else(|| {
                // A fold by any of its names: Wyrd accumulates with a `var` and a `for`.
                let folds = kind(receiver) == Some(Receiver::List) && habits::FOLDS.contains(&name);
                folds
                    .then(|| fold_as_loop(call, base, args, self.blocks))
                    .flatten()
            });
        self.report(
            codes::UNKNOWN_METHOD,
            format!("`.{name}` is not a method of {receiver}"),
            method.span,
            fix,
        );
        Ty::Unknown
    }

    /// What a handler arm's operation takes and gives back.
    fn operation_of(&self, operation: &Path, arity: usize) -> (Vec<Ty>, Ty) {
        let path = operation.dotted();
        if let Some(ambient) = prelude::operation(&path) {
            if let Some(sig) = Signature::parse(ambient.sig) {
                let decls = self.decls;
                let takes = (0..sig.params.len()).map(|i| sig.wants(i)).collect();
                return (
                    takes,
                    sig.returns(&Ty::Unknown, &[], &|named| decls.named(named)),
                );
            }
        }
        match operation.segments.as_slice() {
            [capability, op] => self
                .decls
                .operation(&capability.text, &op.text, arity)
                .unwrap_or((Vec::new(), Ty::Unknown)),
            _ => (Vec::new(), Ty::Unknown),
        }
    }
}

#[cfg(test)]
mod tests {
    use wyrd_syntax::diagnostic::Diagnostic;
    use wyrd_syntax::parse;

    use crate::check_module;

    fn diagnostics(src: &str) -> Vec<Diagnostic> {
        let parsed = parse(src);
        assert!(!parsed.has_errors(), "{src}\n{:#?}", parsed.diagnostics);
        check_module(&parsed.module).diagnostics
    }

    /// The one diagnostic `src` has, which must be `code`; its repair applied, the
    /// program checks clean.
    fn repaired(src: &str, code: &str) -> String {
        let found = diagnostics(src);
        assert_eq!(
            found.len(),
            1,
            "expected one diagnostic:\n{src}\n{found:#?}"
        );
        assert_eq!(found[0].code, code, "{src}\n{found:#?}");
        let repair = found[0]
            .repair
            .as_ref()
            .unwrap_or_else(|| panic!("no repair:\n{src}\n{found:#?}"));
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
    fn a_method_given_another_languages_arguments_is_renamed_to_the_one_that_takes_them() {
        // Python's `d.get(key, default)`: the third G1 measurement met it at run time,
        // where it stopped with no repair.
        let src = "module m\nfn count(m: Map, k: Str) -> Int { m.get(k, 0) + 1 }";
        let fixed = repaired(src, "W0208");
        assert!(fixed.contains("m.get_or(k, 0)"), "{fixed}");
        assert!(diagnostics(src)[0].message.contains("takes 1 argument"));
        // A map the checker sees made, as the measurement's was.
        let src = "module m\nfn f(k: Str) -> Int {\n    var m = Map.new()\n    m.get(k, 0)\n}";
        assert!(repaired(src, "W0208").contains("m.get_or(k, 0)"));
        // At the count it takes, `get` is itself; a capability's own `get` is its own;
        // and on a value whose type is not seen, the count is the run's to judge.
        assert!(diagnostics("module m\nfn f(m: Map) -> Option { m.get(\"a\") }").is_empty());
        let own = "module m\ncapability Store { fn get(self, key: Str, fallback: Int) -> Int uses { io.net } }\nfn f(s: Store) -> Int uses { io.net } { s.get(\"a\", 0) }";
        assert!(diagnostics(own).is_empty(), "{:#?}", diagnostics(own));
        assert!(diagnostics("module m\nfn f(m) { m.get(\"a\", 0) }").is_empty());
    }

    /// Seeded type errors: each is caught, once, with a repair that, applied, checks.
    #[test]
    fn every_seeded_type_error_is_caught_with_a_repair_that_checks() {
        let corpus: &[(&str, &str, &str)] = &[
            // --- a method the receiver's type does not have ---
            ("W0208", "module m\nfn f() -> Map {\n    var counts = Map.new()\n    counts.insert(\"a\", 1)\n    counts\n}", "counts.set(\"a\", 1)"),
            ("W0208", "module m\nfn f(n: Int) -> Int { n.unwrap() }", "{ n }"),
            ("W0208", "module m\nfn f(n: Int) -> Int { n.unwrap_or(0) }", "{ n }"),
            ("W0208", "module m\nfn f(fs: Fs, path: Str) -> Result uses { io.fs.read } { fs.read_to_string(path) }", "fs.read(path)"),
            ("W0208", "module m\nfn f(net: Net, url: Str) -> Result uses { io.net } { net.fetch(url) }", "net.get(url)"),
            ("W0208", "module m\nfn f(fs: Fs, path: Str) -> Result uses { io.fs.read } { fs.raed(path) }", "fs.read(path)"),
            ("W0208", "module m\nfn f(net: Net, url: Str) -> Result uses { io.net } { net.http_delete(url) }", "net.delete(url)"),
            ("W0208", "module m\nfn f(net: Net, url: Str) -> Result uses { io.net } { net.put_json(url, Map.new()) }", "net.put(url, Map.new())"),
            ("W0208", "module m\nfn f(model: Model, text: Str) -> Result uses { io.model } { model.ask(text) }", "model.complete(text)"),
            ("W0208", "module m\nfn f(model: Model, text: Str) -> Result uses { io.model } { model.generate(text, max_tokens: 64) }", "model.complete(text, max_tokens: 64)"),
            ("W0208", "module m\nfn f(model: Model, text: Str, shape: Map) -> Result uses { io.model } { model.parse(text, shape) }", "model.extract(text, shape)"),
            ("W0208", "module m\nfn f(model: Model, text: Str) -> Result uses { io.model } { model.compelte(text) }", "model.complete(text)"),
            // --- a fold by another language's name ---
            ("W0208", "module m\nfn f(xs: List) -> Int {\n    xs.fold(0, fn(sum, x) { sum + x })\n}", "        var sum = 0\n        for x in xs {\n            sum = sum + x\n        }\n        sum\n    }"),
            ("W0208", "module m\nfn f(xs: List[Int]) -> Int {\n    xs.reduce(fn(sum, x) { sum + x }, 0)\n}", "var sum = 0"),
            ("W0208", "module m\nfn f(words: List[Str]) -> Map {\n    words.fold(Map.new(), fn(var counts, word) {\n        counts.set(word, counts.get_or(word, 0) + 1)\n        counts\n    })\n}", "        for word in words {\n            counts.set(word, counts.get_or(word, 0) + 1)\n        }\n        counts\n"),
            // --- an Option or a Result where its contents were meant ---
            ("W0212", "module m\nfn f() -> Int {\n    let stock = Map.from([[\"figs\", 7]])\n    stock.get(\"figs\") + 1\n}", "stock.get(\"figs\").unwrap() + 1"),
            ("W0212", "module m\nfn f(names: List) -> Str { names.first().upper() }", "names.first().unwrap().upper()"),
            ("W0212", "module m\nstruct P { x: Int }\nfn f(ps: List[P]) -> Int { ps.first().x }", "ps.first().unwrap().x"),
            ("W0212", "module m\nfn f(m: Map) -> Int {\n    var n = 0\n    for x in m.get(\"xs\") {\n        n += 1\n    }\n    n\n}", "in m.get(\"xs\").unwrap() {"),
            ("W0212", "module m\nfn f(m: Map[Str, Int]) -> Option {\n    Some(m.get(\"a\") + 1)\n}", "Some(m.get(\"a\")? + 1)"),
            ("W0212", "module m\nfn f(fs: Fs) -> Int uses { io.fs.read } { fs.read(\"a.txt\").len() }", "fs.read(\"a.txt\").unwrap().len()"),
            ("W0212", "module m\nfn f(model: Model) -> Str uses { io.model } { model.complete(\"hi\").upper() }", "model.complete(\"hi\").unwrap().upper()"),
            ("W0212", "module m\nfn f(model: Model, shape: Map) -> Option uses { io.model } { model.extract(\"text\", shape).get(\"title\") }", "model.extract(\"text\", shape).unwrap().get(\"title\")"),
            // --- an operator on types it does not take ---
            ("W0213", "module m\nfn f(name: Str) -> Str { \"hello \" + name }", "\"hello \" ++ name"),
            ("W0213", "module m\nfn f(n: Int) -> Float { n * 2.5 }", "n.to_float() * 2.5"),
            ("W0213", "module m\nfn f(x: Float) -> Float { x + 1 }", "x + 1.to_float()"),
            ("W0213", "module m\nfn f() -> Str {\n    var s = \"n: \"\n    s += 5\n    s\n}", "s += 5.to_str()"),
            // --- a value where the program declares another type ---
            ("W0214", "module m\nfn greet(name: Str) -> Str { \"hi \" ++ name }\nfn f(n: Int) -> Str { greet(n) }", "greet(n.to_str())"),
            ("W0214", "module m\nfn f(xs: List[Int]) -> Int { xs.first() }", "{ xs.first().unwrap() }"),
            ("W0214", "module m\nfn f(n: Int) -> Option { n }", "{ Some(n) }"),
            ("W0214", "module m\nfn f(n: Int) -> Result { n }", "{ Ok(n) }"),
            ("W0214", "module m\nfn area(w: Int, h: Int) -> Int { w * h }\nfn f() -> Int { area(\"3\", 4) }", "area(3, 4)"),
            ("W0214", "module m\nfn double(n: Int) -> Int { n * 2 }\nfn f(text: Str) -> Int { double(text) }", "double(text.to_int().unwrap())"),
            ("W0214", "module m\nfn half(x: Float) -> Float { x / 2.0 }\nfn f(n: Int) -> Float { half(n) }", "half(n.to_float())"),
            ("W0214", "module m\nfn f(n: Int) -> Option { Some(n?) }", "Some(n)"),
            ("W0214", "module m\nstruct P { x: Int, label: Str }\nfn f(n: Int) -> P { P { x: n, label: n } }", "label: n.to_str()"),
            ("W0214", "module m\nfn roll() -> Int uses { random } { random.next_int(6) }\nfn f() -> Int uses { random } { handle roll() { random.next_int(n) -> resume(\"4\") } }", "resume(4)"),
            ("W0214", "module m\nfn f(xs: List) -> Str { xs.join(1) }", "xs.join(1.to_str())"),
            ("W0214", "module m\nfn f(model: Model, n: Int) -> Result uses { io.model } { model.complete(n) }", "model.complete(n.to_str())"),
            ("W0214", "module m\nfn f(n: Int) -> Int {\n    if n > 0 {\n        return Some(n)\n    }\n    0\n}", "return Some(n).unwrap()"),
            // --- a condition that is not a Bool ---
            ("W0215", "module m\nfn f(xs: List) -> Int { if xs { 1 } else { 0 } }", "if !xs.is_empty() {"),
            ("W0215", "module m\nfn f(n: Int) -> Int { if n { 1 } else { 0 } }", "if n != 0 {"),
            ("W0215", "module m\nfn f(m: Map) -> Int { if m.get(\"a\") { 1 } else { 0 } }", "if m.get(\"a\").is_some() {"),
            ("W0215", "module m\nfn f(n: Int, s: Str) -> Bool { n > 0 && s }", "n > 0 && !s.is_empty()"),
            ("W0215", "module m\nfn f(a: Int, b: Int) -> Int {\n    var n = 0\n    while a + b {\n        n += 1\n    }\n    n\n}", "while a + b != 0 {"),
            // --- a `for` over what it cannot walk ---
            ("W0216", "module m\nfn f(n: Int) -> Int {\n    var total = 0\n    for i in n {\n        total += i\n    }\n    total\n}", "for i in range(n) {"),
            // --- the wrong number of arguments ---
            ("W0217", "module m\nfn area(w: Int, h: Int) -> Int { w * h }\nfn f(w: Int, h: Int) -> Int { area(w) }", "area(w, h)"),
            ("W0217", "module m\nfn double(n: Int) -> Int { n * 2 }\nfn f(n: Int) -> Int { double(n, 2) }", "double(n)"),
            ("W0217", "module m\nfn fetch(url: Str, net: Net) -> Result uses { io.net } { net.get(url) }\nfn f(api: Net) -> Result uses { io.net } { fetch(\"https://a.example\") }", "fetch(\"https://a.example\", api)"),
            ("W0217", "module m\nfn now() -> Int { 0 }\nfn f(n: Int) -> Int { now(n) }", "now()"),
            ("W0217", "module m\nfn f() -> Int {\n    let twice = fn(x: Int) -> Int { x * 2 }\n    twice(1, 2)\n}", "twice(1)"),
            // --- a field its owner does not have ---
            ("W0218", "module m\nstruct Point { left: Int, top: Int }\nfn f(p: Point) -> Int { p.lft }", "p.left"),
            ("W0218", "module m\nstruct Point { left: Int, top: Int }\nfn f() -> Point { Point { left: 1, tp: 2 } }", "top: 2"),
            // --- a narrowing by something the capability cannot be narrowed by ---
            ("W0220", "module m\nfn f(net: Net) -> Net { net.narrow(method: [\"GET\"]) }", "net.narrow(methods: [\"GET\"])"),
            ("W0220", "module m\nfn f(net: Net) -> Net { net.narrow(host: [\"a.example\"]) }", "net.narrow(hosts: [\"a.example\"])"),
            ("W0220", "module m\nfn f(fs: Fs) -> Fs { fs.narrow(path: \"out\") }", "fs.narrow(dir: \"out\")"),
            ("W0220", "module m\nfn f(model: Model) -> Model { model.narrow(model: [\"anthropic/claude-haiku-5-5\"]) }", "model.narrow(models: ["),
            ("W0220", "module m\ncapability Issues { fn list(self, repo: Str) -> Result uses { io.net } }\nfn f(issues: Issues) -> Issues { issues.narrow(rep: \"a/b\") }", "issues.narrow(repo: \"a/b\")"),
            ("W0214", "module m\ncapability Issues { fn list(self, repo: Str) -> Result uses { io.net } }\nfn f(issues: Issues, n: Int) -> Issues { issues.narrow(repo: n) }", "issues.narrow(repo: n.to_str())"),
            // --- an in-place method on a value nothing holds ---
            ("W0219", "module m\nfn f(items: Map) -> List { items.keys().sort() }", "items.keys().sorted()"),
            ("W0219", "module m\nfn f(xs) -> List { xs.skip(1).reverse() }", "xs.skip(1).reversed()"),
        ];
        for (code, src, expected) in corpus {
            let fixed = repaired(src, code);
            assert!(fixed.contains(expected), "wanted `{expected}` in:\n{fixed}");
        }
    }

    /// A fold is rewritten only where the loop means the same thing.
    #[test]
    fn a_fold_is_rewritten_only_where_the_loop_means_the_same() {
        let no_repair = [
            // A `return` in the literal would leave the function around the loop.
            "module m\nfn f(xs: List) -> Int {\n    xs.fold(0, fn(sum, x) {\n        if x < 0 {\n            return sum\n        }\n        sum + x\n    })\n}",
            // The literal gives nothing back to carry.
            "module m\nfn f(xs: List) -> Int { xs.fold(0, fn(sum, x) { }) }",
            // The total's name is one the receiver uses.
            "module m\nfn f(sum: List) -> Int { sum.fold(0, fn(sum, x) { sum + x }) }",
            // No starting value: there is no one loop for it.
            "module m\nfn f(xs: List) -> Int { xs.reduce(fn(sum, x) { sum + x }) }",
        ];
        for src in no_repair {
            let found = diagnostics(src);
            let fold: Vec<_> = found.iter().filter(|d| d.code == "W0208").collect();
            assert_eq!(fold.len(), 1, "{src}\n{found:#?}");
            assert!(fold[0].repair.is_none(), "{src}\n{found:#?}");
        }
        // A capability's operation with no near name still lists what it has.
        let found = diagnostics(
            "module m\nfn f(fs: Fs, path: Str) uses { io.fs.write } { fs.truncate(path) }",
        );
        assert_eq!(found.len(), 1, "{found:#?}");
        assert!(found[0].message.contains("it has `read`"), "{found:#?}");
    }

    /// What the program does not state is not an error: it is checked as it runs.
    #[test]
    fn what_is_not_stated_is_left_to_the_run() {
        let silent = [
            // A capability narrowed by what it can be narrowed by: hosts and methods, a
            // parameter of one of its operations, one value or a list of them.
            "module m\nfn f(net: Net) -> Net { net.narrow(hosts: [\"a.example\"], methods: [\"GET\"]) }",
            "module m\ncapability Issues { fn list(self, repo: Str) -> Result uses { io.net }\n fn comment(self, repo: Str, number: Int) -> Result uses { io.net } }\nfn f(issues: Issues) -> Issues { issues.narrow(repo: [\"a/b\", \"c/d\"], number: 7).narrow(hosts: [\"a.example\"]) }",
            // A narrowing given positionally names nothing to check.
            "module m\nfn f(net: Net, hosts: List) -> Net { net.narrow(hosts) }",
            // Parameters with no declared type.
            "module m\nfn f(x, y) { x + y }",
            "module m\nfn f(x) -> Int { x.len() + 1 }",
            "module m\nfn f(m) -> Str { \"n: \" ++ m.get_or(\"k\", 0) }",
            // A `var` assigned another type has no one type.
            "module m\nfn f() -> Str {\n    var x = 1\n    x = \"a\"\n    x.upper()\n}",
            // A `var` list is written in place: what it holds is not known.
            "module m\nfn f() -> Str {\n    var xs = [1, 2]\n    xs.push(\"a\")\n    xs.last().unwrap().upper()\n}",
            // A list of two types has no one item type.
            "module m\nfn f() -> Str { [\"a\", 1].first().unwrap().upper() }",
            // A default of another type: the result is one or the other.
            "module m\nfn f(xs: List[Int]) -> Str { xs.first().unwrap_or(\"none\").upper() }",
            // A declared type is not enforced on a value the checker cannot see.
            "module m\nfn double(n: Int) -> Int { n * 2 }\nfn f(x) -> Int { double(x) }",
            // A value of unknown type from a declared function.
            "module m\nfn load(p: Str) { p }\nfn f() -> Int { load(\"a\") + 1 }",
            // What a module imports may have methods the prelude lacks.
            "module m\nuse std.time.{Hour}\nfn f() { 100.per(Hour) }",
            // `==` compares any two values.
            "module m\nfn f(m: Map) -> Bool { m.get(\"a\") == 1 }",
            // A handler answers an operation with what it gives back.
            "module m\nfn roll() -> Int uses { random } { random.next_int(6) }\nfn f() -> Int uses { random } { handle roll() { random.next_int(n) -> resume(n - 1) } }",
            // `if` with no `else` may be the block's value or `()`.
            "module m\nfn f(c: Bool) -> Int { if c { 1 } }",
            // `+=` appends text to text and a list to a list.
            "module m\nfn f() -> Str {\n    var s = \"a\"\n    s += \"b\"\n    var xs = [1]\n    xs += [2]\n    s\n}",
            // An enum, its variants, and a match on them.
            "module m\nenum Shape { Circle(Int), Square(Int) }\nfn area(s: Shape) -> Int {\n    match s {\n        Shape.Circle(r) -> 3 * r * r,\n        Shape.Square(w) -> w * w,\n    }\n}\nfn f() -> Int { area(Shape.Circle(2)) }",
        ];
        for src in silent {
            let found = diagnostics(src);
            assert!(found.is_empty(), "{src}\n{found:#?}");
        }
    }

    #[test]
    fn what_a_call_gives_back_is_typed_from_its_receiver() {
        // The item type flows from a declared list through `map` and a literal.
        let src = "module m\nfn f(xs: List[Int]) -> List { xs.map(fn(x) { x.upper() }) }";
        let found = diagnostics(src);
        assert_eq!(found.len(), 1, "{found:#?}");
        assert_eq!(found[0].code, "W0208");
        assert_eq!(found[0].message, "`.upper` is not a method of Int");
        // A match binds what an Option wraps.
        let src = "module m\nfn f(names: List[Str]) -> Int {\n    match names.first() {\n        Some(name) -> name + 1,\n        None -> 0,\n    }\n}";
        assert_eq!(diagnostics(src)[0].code, "W0213");
        // `?` takes the value out.
        let src = "module m\nfn f(fs: Fs) -> Result uses { io.fs.read } {\n    let text = fs.read(\"a.txt\")?\n    Ok(text.len() + \"1\")\n}";
        assert_eq!(diagnostics(src)[0].code, "W0213");
        // A struct's field has its declared type.
        let src = "module m\nstruct P { name: Str }\nfn f(p: P) -> Int { p.name + 1 }";
        assert_eq!(diagnostics(src)[0].code, "W0213");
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
        // And a receiver whose type is not stated, where every built-in by the name
        // gives back nothing.
        let src = "module m\nfn f(var m) {\n    m = m.set(\"k\", 1)\n    m\n}";
        assert!(repaired(src, "W0210").contains("    m.set(\"k\", 1)\n"));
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
        // A value bound first is known by its type now.
        let src = "module m\nfn f(stock: Map) -> Str {\n    let found = stock.get(\"figs\")\n    \"n: \" ++ found\n}";
        assert!(repaired(src, "W0211").contains("\"n: \" ++ found.unwrap()"));
        // A receiver whose type is not stated: every `get` gives an Option or a Result.
        let src = "module m\nfn f(items, k) -> Str { \"n: \" ++ items.get(k) }";
        let found = diagnostics(src);
        assert_eq!(found[0].code, "W0211", "{found:#?}");
        assert!(found[0].message.contains("an `Option` or a `Result`"));
    }

    #[test]
    fn text_is_left_alone_where_the_value_is_not_wrapped() {
        let fine = [
            "module m\nfn f(m: Map) -> Str { \"n: \" ++ m.get_or(\"n\", 0) }",
            "module m\nfn f(m: Map) -> Str { m.get(\"n\").unwrap().to_str() }",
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

    #[test]
    fn how_much_was_typed_is_counted() {
        let parsed = parse("module m\nfn known() -> Int { 1 + 2 }\nfn unknown(x) { x }\nfn mixed(x) -> Int { x.len() + 1 }");
        let checked = check_module(&parsed.module);
        let of = |name: &str| {
            let typed = checked.typed.iter().find(|t| t.name == name).unwrap();
            (typed.typed, typed.expressions)
        };
        assert_eq!(of("known"), (3, 3), "two literals and their sum");
        assert_eq!(of("unknown"), (0, 1));
        // `x` is not known; `x.len()`, `1`, and the sum are.
        assert_eq!(of("mixed"), (3, 4));
    }
}

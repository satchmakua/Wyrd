//! Labels at declared boundaries (§11.3, M33, ADR-0042).
//!
//! A signature may bound the labels a parameter accepts and its result gives:
//! `fn publish(text: Str @ {}) -> Str @ {}`. This pass follows the labels a program
//! *declares* through each function body and reports a value that passes a bound, as
//! advice (`W8004`) with the edit that widens the bound.
//!
//! The rules it keeps:
//!
//! - **Advice, never a rejection.** What it reports is of warning severity and is kept
//!   apart from the diagnostics that reject a program. A run holds labels at its sinks
//!   (ADR-0036) whatever this pass says, and nothing here is a soundness claim.
//! - **Declared labels only.** A label is seen where the program writes one: on a
//!   field, in a bound, in the `to:` of a declassification. A label the operator puts on
//!   a source is on values this pass cannot follow.
//! - **Modular.** A signature is all a caller knows, as with types (ADR-0010). A
//!   function with no bound on its result gives back, for all a caller is told, what
//!   its type declares and nothing more.
//! - **As a run moves them.** Computing joins labels and moving keeps them, by the
//!   prelude's own table ([`prelude::MOVES`]), which the interpreter reads too.
//! - **Quiet when unsure.** A value of unknown type declares nothing. Advice that is
//!   wrong costs more than advice that is missing, since the run still holds the sink.
//!
//! The same walk notes, for `wyrd audit`, each call that sends data out of a run and
//! each declassification, with the labels it sees there.

use std::collections::{BTreeMap, BTreeSet};

use wyrd_syntax::ast::{
    Arg, AssignOp, BinOp, Block, Bound, Expr, FnBody, FnSig, Ident, Item, Module, Param, Pattern,
    Stmt, UnOp,
};
use wyrd_syntax::diagnostic::{codes, Diagnostic};
use wyrd_syntax::Span;

use crate::body::is_binding_name;
use crate::prelude::{self, Treats};
use crate::ty::{Signature, Ty};
use crate::types::{self, expr_key, Decls, ExprTypes};

/// A struct field that declares labels: what is stored in it carries them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LabeledField {
    /// The struct.
    pub record: String,
    /// The field.
    pub field: String,
    /// The labels it declares, in the order written.
    pub labels: Vec<String>,
    /// Where the field is.
    pub span: Span,
}

/// A bound a signature states.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatedBound {
    /// The function, or `Capability.operation` for an operation of a capability the
    /// module declares.
    pub definition: String,
    /// The parameter it bounds, or `None` for the result.
    pub parameter: Option<String>,
    /// The labels it admits, in the order written.
    pub labels: Vec<String>,
    /// Where the bound is.
    pub span: Span,
}

/// A place a module declassifies a value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Declassification {
    /// The function it is in.
    pub definition: String,
    /// The labels the value keeps, in name order, where the program writes them as a
    /// set. `None` where they are worked out as the program runs.
    pub to: Option<Vec<String>>,
    /// Where the call is.
    pub span: Span,
}

/// A call that sends data out of a run: an operation in [`prelude::SINKS`], on a
/// receiver the checker knows is that capability.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SinkSite {
    /// The function it is in.
    pub definition: String,
    /// The capability: `Fs`, `Net`, or `Model`.
    pub capability: String,
    /// The operation: `write`, `post`, `complete`.
    pub operation: String,
    /// The labels the checker sees on what the call is given, in name order: declared
    /// labels only.
    pub labels: Vec<String>,
    /// Where the call is.
    pub span: Span,
}

/// What a module says of labels, and what the checker can see of where they go
/// (ADR-0042): what `wyrd audit` reports. Everything in it rests on declared labels.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LabelSurvey {
    /// The fields that declare labels, in source order.
    pub fields: Vec<LabeledField>,
    /// The bounds signatures state, in source order.
    pub bounds: Vec<StatedBound>,
    /// The places a value is declassified, in source order.
    pub declassifications: Vec<Declassification>,
    /// The calls that send data out of a run, in source order.
    pub sinks: Vec<SinkSite>,
    /// The advice the checker gives (`W8004`), in source order.
    pub advisories: Vec<Diagnostic>,
}

/// Whether any signature in `module` states a bound. Only then can there be advice.
pub(crate) fn has_bounds(module: &Module) -> bool {
    signatures(module).any(|(_, sig)| sig.gives.is_some() || sig.params.iter().any(bounded))
}

fn bounded(param: &Param) -> bool {
    param.bound.is_some()
}

/// Every signature in `module`, with the name it goes by: a function's, or
/// `Capability.operation`.
fn signatures(module: &Module) -> impl Iterator<Item = (String, &FnSig)> {
    module.items.iter().flat_map(|item| match item {
        Item::Fn { sig, .. } => vec![(sig.name.text.clone(), sig)],
        Item::Capability {
            name, operations, ..
        } => named(&name.text, operations),
        Item::Trait { name, methods, .. } => named(&name.text, methods),
        _ => Vec::new(),
    })
}

fn named<'m>(owner: &str, sigs: &'m [FnSig]) -> Vec<(String, &'m FnSig)> {
    sigs.iter()
        .map(|sig| (format!("{owner}.{}", sig.name.text), sig))
        .collect()
}

/// The advice for `module`, which has been elaborated and typed with `types` kept.
pub(crate) fn check(module: &Module, types: &ExprTypes) -> Vec<Diagnostic> {
    let mut advisories = walk(module, types).advisories;
    advisories.sort_by_key(|advice| (advice.span.start, advice.span.end));
    advisories
}

/// What `module` says of labels, and the sinks and declassifications the walk found.
pub(crate) fn survey(module: &Module, types: &ExprTypes) -> LabelSurvey {
    let mut fields = Vec::new();
    for item in &module.items {
        let Item::Struct {
            name,
            fields: declared,
            ..
        } = item
        else {
            continue;
        };
        for field in declared.iter().filter(|field| !field.labels.is_empty()) {
            fields.push(LabeledField {
                record: name.text.clone(),
                field: field.name.text.clone(),
                labels: field.labels.iter().map(|l| l.text.clone()).collect(),
                span: field.span,
            });
        }
    }
    let mut bounds = Vec::new();
    for (definition, sig) in signatures(module) {
        let stated = |parameter: Option<&Param>, bound: &Bound| StatedBound {
            definition: definition.clone(),
            parameter: parameter.map(|param| param.name.text.clone()),
            labels: bound.labels.iter().map(|l| l.text.clone()).collect(),
            span: bound.span,
        };
        for param in &sig.params {
            if let Some(bound) = &param.bound {
                bounds.push(stated(Some(param), bound));
            }
        }
        if let Some(bound) = &sig.gives {
            bounds.push(stated(None, bound));
        }
    }
    let mut found = walk(module, types);
    found
        .advisories
        .sort_by_key(|advice| (advice.span.start, advice.span.end));
    LabelSurvey {
        fields,
        bounds,
        declassifications: found.declassifications,
        sinks: found.sinks,
        advisories: found.advisories,
    }
}

/// Walk every function body, each until what its `var`s carry stops changing, and then
/// once more to report.
fn walk(module: &Module, types: &ExprTypes) -> Found {
    let decls = Decls::of(module);
    let mut found = Found::default();
    for item in &module.items {
        let Item::Fn {
            sig,
            body: FnBody::Block { block },
            ..
        } = item
        else {
            continue;
        };
        let mut vars = BTreeMap::new();
        // What a `var` carries only grows, and there are finitely many labels, so this
        // settles. The bound on rounds is for a body no round settles: the walk then
        // reports with what it has, which is less advice, never wrong advice.
        for _ in 0..ROUNDS {
            let mut walker = Walker::new(&decls, types, sig, vars.clone(), false);
            walker.function(sig, block);
            if walker.vars == vars {
                break;
            }
            vars = walker.vars;
        }
        let mut walker = Walker::new(&decls, types, sig, vars, true);
        walker.function(sig, block);
        found.advisories.append(&mut walker.found.advisories);
        found.sinks.append(&mut walker.found.sinks);
        found
            .declassifications
            .append(&mut walker.found.declassifications);
    }
    found
}

/// The most walks a body gets before the one that reports.
const ROUNDS: usize = 8;

/// What the reporting walks found.
#[derive(Default)]
struct Found {
    advisories: Vec<Diagnostic>,
    sinks: Vec<SinkSite>,
    declassifications: Vec<Declassification>,
}

/// A set of label names.
type Names = BTreeSet<String>;

fn names(labels: &[Ident]) -> Names {
    labels.iter().map(|label| label.text.clone()).collect()
}

/// `{internal, pii}`, as a program writes a set of labels.
fn written<'n>(labels: impl IntoIterator<Item = &'n String>) -> String {
    let labels: Vec<&str> = labels.into_iter().map(String::as_str).collect();
    format!("{{{}}}", labels.join(", "))
}

/// What the checker takes a value to carry, from what the program declares.
///
/// The labels a value's *type* declares, through the fields of the records in it, are
/// not kept here: they are read from the type wherever the value is used, so that
/// `site.id` is clean where `site.name` is not. What is kept is everything else.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Flow {
    /// Labels on the value as a whole. Anything taken out of it carries them too.
    on: Names,
    /// Labels on values held inside it that its type does not account for: an item of
    /// a list written in place, the payload of a `Some`.
    held: Names,
    /// Which of the labels its type declares still apply: all of them (`None`), or
    /// only these, for a value a bound or a declassification says the rest were taken
    /// off.
    mask: Option<Names>,
}

impl Flow {
    /// A value nothing more is declared of: it carries what its type declares.
    fn plain() -> Flow {
        Flow {
            on: Names::new(),
            held: Names::new(),
            mask: None,
        }
    }

    /// A value that carries nothing at all: a literal, a capability, a function. Also
    /// where a join starts from.
    fn bare() -> Flow {
        Flow::computed(Names::new())
    }

    /// A value computed from others: it carries `on` as a whole, and nothing of its
    /// own inside, since it was made from values beneath their labels.
    fn computed(on: Names) -> Flow {
        Flow {
            on,
            held: Names::new(),
            mask: Some(Names::new()),
        }
    }

    /// Either of two values: what both carry.
    fn join(&mut self, other: &Flow) {
        self.on.extend(other.on.iter().cloned());
        self.held.extend(other.held.iter().cloned());
        self.mask = widened(self.mask.take(), other.mask.as_ref());
    }

    /// A holder built from `parts`: it has no labels of its own, and holds theirs.
    fn holding<'f>(parts: impl IntoIterator<Item = &'f Flow>) -> Flow {
        let mut built = Flow::bare();
        for part in parts {
            built.held.extend(part.on.iter().cloned());
            built.held.extend(part.held.iter().cloned());
            built.mask = widened(built.mask.take(), part.mask.as_ref());
        }
        built
    }
}

/// The labels a type declares that apply to either of two values.
fn widened(mine: Option<Names>, theirs: Option<&Names>) -> Option<Names> {
    let (mut mine, theirs) = (mine?, theirs?);
    mine.extend(theirs.iter().cloned());
    Some(mine)
}

/// A `var`, by where its name is declared.
type VarId = (u32, u32);

fn var_id(name: &Ident) -> VarId {
    (name.span.start, name.span.end)
}

/// A name in scope and what it carries.
struct Local {
    name: String,
    flow: Flow,
    /// Set for a `var`: what it carries is what any assignment to it does.
    var: Option<VarId>,
}

/// Which boundary a value is passing.
enum Passing<'p> {
    /// An argument, given to `param` of `callee`.
    Argument { callee: &'p str, param: &'p str },
    /// What the function being walked gives back.
    Result,
}

struct Walker<'m, 'a> {
    decls: &'a Decls<'m>,
    types: &'a ExprTypes,
    /// The function being walked.
    definition: &'m str,
    /// The bound on what it gives back, if its signature states one.
    gives: Option<&'m Bound>,
    /// The expressions that are what it gives back: the last expression of its body,
    /// branch by branch.
    tails: BTreeSet<usize>,
    /// One entry for each function literal around this point, innermost last: the
    /// labels of what a `return` or a `?` inside it gave back. Either leaves the
    /// literal, not the function, so the value is the literal's, which has no bound.
    early: Vec<Names>,
    scopes: Vec<Vec<Local>>,
    /// What each `var` carries: everything assigned to it, in the walks before this
    /// one and in this one so far.
    vars: BTreeMap<VarId, Flow>,
    /// Whether this walk reports: the walks that settle the `var`s do not.
    emit: bool,
    found: Found,
}

impl<'m, 'a> Walker<'m, 'a> {
    fn new(
        decls: &'a Decls<'m>,
        types: &'a ExprTypes,
        sig: &'m FnSig,
        vars: BTreeMap<VarId, Flow>,
        emit: bool,
    ) -> Self {
        Walker {
            decls,
            types,
            definition: &sig.name.text,
            gives: sig.gives.as_ref(),
            tails: BTreeSet::new(),
            early: Vec::new(),
            scopes: Vec::new(),
            vars,
            emit,
            found: Found::default(),
        }
    }

    // --- What the program declares --------------------------------------------------

    /// The type the type walk gave an expression.
    fn ty(&self, expr: &Expr) -> Ty {
        self.types
            .get(&expr_key(expr))
            .cloned()
            .unwrap_or(Ty::Unknown)
    }

    /// The labels a type declares: those of the fields of every record a value of it
    /// can hold.
    fn type_labels(&self, ty: &Ty) -> Names {
        let mut labels = Names::new();
        self.gather(ty, &mut BTreeSet::new(), &mut labels);
        labels
    }

    fn gather(&self, ty: &Ty, seen: &mut BTreeSet<String>, labels: &mut Names) {
        match ty {
            Ty::Record(name) => {
                let Some(fields) = self.decls.structs.get(name.as_str()) else {
                    return;
                };
                if !seen.insert(name.clone()) {
                    return;
                }
                for field in *fields {
                    labels.extend(names(&field.labels));
                    self.gather(&self.decls.ty(&field.ty), seen, labels);
                }
            }
            // An enum is read as any of its cases.
            Ty::Enum(name) => {
                let Some(variants) = self.decls.enums.get(name.as_str()) else {
                    return;
                };
                if !seen.insert(name.clone()) {
                    return;
                }
                for held in variants.iter().flat_map(|variant| &variant.payload) {
                    self.gather(&self.decls.ty(held), seen, labels);
                }
            }
            Ty::List(inner) | Ty::Option(inner) => self.gather(inner, seen, labels),
            Ty::Map(first, second) | Ty::Result(first, second) => {
                self.gather(first, seen, labels);
                self.gather(second, seen, labels);
            }
            _ => {}
        }
    }

    /// Every label a value is declared to carry, on it or inside it.
    fn deep(&self, flow: &Flow, ty: &Ty) -> Names {
        let mut all: Names = flow.on.union(&flow.held).cloned().collect();
        let placed = self.type_labels(ty);
        match &flow.mask {
            None => all.extend(placed),
            Some(mask) => all.extend(placed.intersection(mask).cloned()),
        }
        all
    }

    /// A value computed from `given`: every label they carry, on the whole of it.
    fn computed(&self, given: &[(Flow, Ty)]) -> Flow {
        let mut on = Names::new();
        for (flow, ty) in given {
            on.extend(self.deep(flow, ty));
        }
        Flow::computed(on)
    }

    /// What a bound says a value of type `ty` carries. A label the type places in a
    /// field is where the type places it; one the type does not place is on the whole
    /// value. Labels the bound leaves out apply nowhere in it.
    fn bounded(&self, bound: &Bound, ty: &Ty) -> Flow {
        let admits = names(&bound.labels);
        let placed = self.type_labels(ty);
        Flow {
            on: admits.difference(&placed).cloned().collect(),
            held: Names::new(),
            mask: Some(admits),
        }
    }

    /// What a parameter carries inside its function.
    fn param(&self, param: &Param) -> Flow {
        match (&param.bound, &param.ty) {
            (Some(bound), Some(ty)) => self.bounded(bound, &self.decls.ty(ty)),
            _ => Flow::plain(),
        }
    }

    /// What a call of `sig` gives back, for all a caller is told.
    fn result_of(&self, sig: &FnSig) -> Flow {
        match (&sig.gives, &sig.ret) {
            (Some(bound), Some(ty)) => self.bounded(bound, &self.decls.ty(ty)),
            _ => Flow::plain(),
        }
    }

    /// Whether some enum of the module has a case by this name.
    fn is_case(&self, name: &str) -> bool {
        self.decls
            .enums
            .values()
            .any(|variants| variants.iter().any(|variant| variant.name.text == name))
    }

    // --- Scopes ---------------------------------------------------------------------

    fn lookup(&self, name: &str) -> Option<&Local> {
        self.scopes
            .iter()
            .rev()
            .flat_map(|scope| scope.iter().rev())
            .find(|local| local.name == name)
    }

    fn bind(&mut self, name: &Ident, flow: Flow, var: bool) {
        let var = var.then(|| var_id(name));
        let flow = match var {
            // A `var` carries what any assignment to it carries.
            Some(id) => {
                let all = self.vars.entry(id).or_insert_with(Flow::bare);
                all.join(&flow);
                all.clone()
            }
            None => flow,
        };
        if let Some(scope) = self.scopes.last_mut() {
            scope.push(Local {
                name: name.text.clone(),
                flow,
                var,
            });
        }
    }

    /// `name` is assigned, or changed in place: it carries `flow` too from here on, and
    /// in the walk after this one, from where it is declared.
    fn assign(&mut self, name: &str, flow: &Flow) {
        let Some(local) = self
            .scopes
            .iter_mut()
            .rev()
            .flat_map(|scope| scope.iter_mut().rev())
            .find(|local| local.name == name)
        else {
            return;
        };
        local.flow.join(flow);
        if let Some(id) = local.var {
            self.vars
                .entry(id)
                .or_insert_with(Flow::bare)
                .join(&local.flow);
        }
    }

    // --- Reporting ------------------------------------------------------------------

    /// A value at a bound: advice where its declared labels pass it (`W8004`), with the
    /// edit that widens the bound to admit them.
    fn check(&mut self, at: &Expr, flow: &Flow, ty: &Ty, bound: &Bound, passing: &Passing<'_>) {
        if !self.emit {
            return;
        }
        let admits = names(&bound.labels);
        let carried = self.deep(flow, ty);
        let extra: Vec<&String> = carried.difference(&admits).collect();
        if extra.is_empty() {
            return;
        }
        // The bound as it is written, and then what it has to admit besides.
        let mut admitting: Vec<&String> = Vec::new();
        let stated_labels = bound.labels.iter().map(|label| &label.text);
        for label in stated_labels.chain(extra.iter().copied()) {
            if !admitting.contains(&label) {
                admitting.push(label);
            }
        }
        let replacement = written(admitting);
        let stated = written(bound.labels.iter().map(|label| &label.text));
        let (subject, whose, target) = match passing {
            Passing::Argument { callee, param } => (
                "this argument is".to_string(),
                format!("the bound of `{callee}`'s parameter `{param}`"),
                format!("`{param}`"),
            ),
            Passing::Result => (
                format!("what `{}` gives back here is", self.definition),
                "the bound of its result".to_string(),
                format!("`{}`'s result", self.definition),
            ),
        };
        let message = format!(
            "{subject} declared to carry `{}`, which {whose} does not admit (`@ {stated}`); \
             advice: a run holds labels at its sinks, not here",
            written(extra.iter().copied()),
        );
        self.found.advisories.push(
            Diagnostic::advice(codes::BOUND_PASSED, message, at.span()).with_repair(
                format!("widen the bound of {target} to `@ {replacement}`"),
                bound.span,
                replacement,
            ),
        );
    }

    /// A value the function being walked gives back, held to the bound on its result.
    /// Inside a function literal it is the literal that gives it back, as in a run: its
    /// labels are kept for what the literal gives, and no bound is held.
    fn given_back(&mut self, at: &Expr, flow: &Flow, ty: &Ty) {
        if !self.early.is_empty() {
            let carried = self.deep(flow, ty);
            if let Some(early) = self.early.last_mut() {
                early.extend(carried);
            }
            return;
        }
        if let Some(bound) = self.gives {
            self.check(at, flow, ty, bound, &Passing::Result);
        }
    }

    // --- The walk -------------------------------------------------------------------

    fn function(&mut self, sig: &'m FnSig, block: &'m Block) {
        self.scopes.push(Vec::new());
        for param in &sig.params {
            let flow = self.param(param);
            self.bind(&param.name, flow, param.mutable);
        }
        if self.gives.is_some() {
            tails_of(block, &mut self.tails);
        }
        self.block(block);
        self.scopes.pop();
    }

    fn block(&mut self, block: &'m Block) -> Flow {
        self.scopes.push(Vec::new());
        for stmt in &block.stmts {
            self.stmt(stmt);
        }
        let flow = block
            .tail
            .as_ref()
            .map_or_else(Flow::bare, |tail| self.flow(tail));
        self.scopes.pop();
        flow
    }

    fn stmt(&mut self, stmt: &'m Stmt) {
        match stmt {
            Stmt::Let {
                mutable,
                name,
                value,
                ..
            } => {
                let flow = self.flow(value);
                self.bind(name, flow, *mutable);
            }
            Stmt::Expr { expr, .. } => {
                self.flow(expr);
            }
            Stmt::Assign {
                target, op, value, ..
            } => self.assignment(target, *op, value),
        }
    }

    fn assignment(&mut self, target: &'m Expr, op: AssignOp, value: &'m Expr) {
        let given = self.flow(value);
        let Some(root) = types::root(target) else {
            self.flow(target);
            return;
        };
        let stored = match target {
            // `x = v`: the variable is what was assigned.
            Expr::Name { .. } if op == AssignOp::Set => given,
            // `x += v`: computed from both, or for two lists the items of both, as in
            // a run.
            Expr::Name { .. } => {
                let before = self.flow(target);
                let (ty, given_ty) = (self.ty(target), self.ty(value));
                if matches!(ty, Ty::List(_)) {
                    given
                } else {
                    self.computed(&[(before, ty), (given, given_ty)])
                }
            }
            // `x.f = v`: the record holds what was stored, and the labels the field
            // declares apply to it again, whatever was said of the record before.
            Expr::Field { base, field, .. } => {
                let mut stored = Flow::holding([&given]);
                let declared = self.field_labels(&self.ty(base), &field.text);
                stored.mask = widened(stored.mask.take(), Some(&declared));
                stored
            }
            _ => given,
        };
        self.assign(&root.text, &stored);
    }

    /// The labels a record's field declares, where the record is one of the module's.
    fn field_labels(&self, holder: &Ty, field: &str) -> Names {
        let Ty::Record(record) = holder else {
            return Names::new();
        };
        self.decls
            .structs
            .get(record.as_str())
            .and_then(|fields| fields.iter().find(|declared| declared.name.text == field))
            .map_or_else(Names::new, |declared| names(&declared.labels))
    }

    /// What an expression's value carries. Where the expression is what the function
    /// gives back, it is held to the bound on the result.
    fn flow(&mut self, expr: &'m Expr) -> Flow {
        let flow = self.infer(expr);
        if self.tails.contains(&expr_key(expr)) {
            let ty = self.ty(expr);
            self.given_back(expr, &flow, &ty);
        }
        flow
    }

    #[allow(clippy::too_many_lines)]
    fn infer(&mut self, expr: &'m Expr) -> Flow {
        match expr {
            Expr::Lit { .. }
            | Expr::Break { .. }
            | Expr::Continue { .. }
            | Expr::Hole { .. }
            | Expr::Labels { .. }
            | Expr::Error { .. } => Flow::bare(),
            // A name that is no local is a function, a case with no payload, or
            // something imported: none carries a label the module declares.
            Expr::Name { ident, .. } => self
                .lookup(&ident.text)
                .map_or_else(Flow::bare, |local| local.flow.clone()),
            Expr::Field { base, field, .. } => self.field(base, &field.text),
            Expr::Call { callee, args, .. } => self.call(expr, callee, args),
            Expr::Unary {
                op, expr: inner, ..
            } => {
                let flow = self.flow(inner);
                match op {
                    UnOp::Ref | UnOp::RefMut => flow,
                    UnOp::Neg | UnOp::Not => self.computed(&[(flow, self.ty(inner))]),
                }
            }
            Expr::Binary { op, lhs, rhs, .. } => self.binary(*op, lhs, rhs),
            Expr::Try { expr: inner, .. } => self.passed_up(inner),
            Expr::List { elems, .. } => {
                let parts: Vec<Flow> = elems.iter().map(|elem| self.flow(elem)).collect();
                Flow::holding(&parts)
            }
            // A record's own fields add the labels they declare to what is stored in
            // them, so the labels its type declares apply to it whatever its parts were.
            Expr::Record { fields, .. } => {
                let parts: Vec<Flow> = fields.iter().map(|field| self.flow(&field.value)).collect();
                Flow {
                    mask: None,
                    ..Flow::holding(&parts)
                }
            }
            Expr::Match {
                scrutinee, arms, ..
            } => {
                let matched = self.flow(scrutinee);
                let mut result = Flow::bare();
                for arm in arms {
                    self.scopes.push(Vec::new());
                    self.bind_pattern(&arm.pattern, &matched);
                    let flow = self.flow(&arm.body);
                    result.join(&flow);
                    self.scopes.pop();
                }
                result
            }
            // A branch taken on labeled data carries no label, as in a run (§11.3).
            Expr::If {
                cond,
                then_block,
                else_branch,
                ..
            } => {
                self.flow(cond);
                let mut result = self.block(then_block);
                if let Some(other) = else_branch {
                    let flow = self.flow(other);
                    result.join(&flow);
                }
                result
            }
            Expr::Block { block, .. } => self.block(block),
            Expr::While { cond, body, .. } => {
                self.flow(cond);
                self.block(body);
                Flow::bare()
            }
            // Each item is taken from the collection, so it carries the collection's
            // own labels too.
            Expr::For {
                var,
                mutable,
                iter,
                body,
                ..
            } => {
                let items = self.flow(iter);
                self.scopes.push(Vec::new());
                self.bind(var, items, *mutable);
                self.block(body);
                self.scopes.pop();
                Flow::bare()
            }
            Expr::Return { value, .. } => {
                if let Some(value) = value {
                    let flow = self.flow(value);
                    let ty = self.ty(value);
                    self.given_back(value, &flow, &ty);
                }
                Flow::bare()
            }
            // The value of a `handle` is its body's, or an arm's that does not resume.
            Expr::Handle { body, arms, .. } => {
                let mut result = self.flow(body);
                for arm in arms {
                    let taken = arm.params.iter().map(|param| Local {
                        name: param.text.clone(),
                        flow: Flow::plain(),
                        var: None,
                    });
                    self.scopes.push(taken.collect());
                    let flow = self.flow(&arm.body);
                    result.join(&flow);
                    self.scopes.pop();
                }
                result
            }
            Expr::As {
                principal, body, ..
            } => {
                self.flow(principal);
                self.block(body)
            }
            Expr::Grant { grants, body, .. } => {
                for grant in grants {
                    self.flow(&grant.value);
                }
                self.block(body)
            }
            Expr::Closure { .. } => {
                self.literal(expr, None);
                Flow::bare()
            }
        }
    }

    /// The names a pattern binds are taken out of what is matched.
    fn bind_pattern(&mut self, pattern: &Pattern, matched: &Flow) {
        match pattern {
            Pattern::Ident { ident, .. } if is_binding_name(&ident.text) => {
                self.bind(ident, matched.clone(), false);
            }
            Pattern::Ctor { args, .. } => {
                for arg in args {
                    self.bind_pattern(arg, matched);
                }
            }
            Pattern::Ident { .. } | Pattern::Wildcard { .. } | Pattern::Lit { .. } => {}
        }
    }

    /// `base.field`: what is taken from a record carries the record's own labels, and
    /// the labels the field declares, where they still apply.
    fn field(&mut self, base: &'m Expr, field: &str) -> Flow {
        // `Risk.Low`, `json.x`: a path from a name that is not a value here.
        if let Some(start) = types::root(base) {
            if self.lookup(&start.text).is_none()
                && !self.decls.functions.contains_key(start.text.as_str())
            {
                return Flow::bare();
            }
        }
        let mut taken = self.flow(base);
        let declared = self.field_labels(&self.ty(base), field);
        match &taken.mask {
            None => taken.on.extend(declared),
            Some(mask) => {
                let applying: Vec<String> = declared.intersection(mask).cloned().collect();
                taken.on.extend(applying);
            }
        }
        taken
    }

    fn binary(&mut self, op: BinOp, lhs: &'m Expr, rhs: &'m Expr) -> Flow {
        let (left, right) = (self.flow(lhs), self.flow(rhs));
        let (left_ty, right_ty) = (self.ty(lhs), self.ty(rhs));
        // Two lists joined keep each item's own labels, as in a run.
        if op == BinOp::Concat && matches!(left_ty, Ty::List(_)) && matches!(right_ty, Ty::List(_))
        {
            let mut both = left;
            both.join(&right);
            return both;
        }
        self.computed(&[(left, left_ty), (right, right_ty)])
    }

    /// `e?`: what it takes out carries the holder's labels. What it passes up is the
    /// value as it was, which the function then gives back: its own labels, and for a
    /// `Result` what it holds (the error may be what holds them) and what its error's
    /// type declares. A `None` holds nothing.
    fn passed_up(&mut self, inner: &'m Expr) -> Flow {
        let held = self.flow(inner);
        let (up, holds) = match self.ty(inner) {
            Ty::Result(_, error) => (Ty::result(Ty::Unknown, *error), held.held.clone()),
            _ => (Ty::Unknown, Names::new()),
        };
        let passed = Flow {
            held: holds,
            ..held.clone()
        };
        self.given_back(inner, &passed, &up);
        held
    }

    /// A function literal, walked where it is written. Its parameters carry `taking`,
    /// where the method it is handed to says what it is called with. What it gives
    /// back, and the type of that: its last expression, and on the whole of it the
    /// labels of whatever a `return` or a `?` inside it gave back instead.
    fn literal(&mut self, literal: &'m Expr, taking: Option<&Flow>) -> (Flow, Ty) {
        let Expr::Closure { params, body, .. } = literal else {
            return (Flow::bare(), Ty::Unknown);
        };
        self.scopes.push(Vec::new());
        for param in params {
            let flow = taking.cloned().unwrap_or_else(Flow::plain);
            self.bind(&param.name, flow, param.mutable);
        }
        self.early.push(Names::new());
        let mut gives = self.block(body);
        gives.on.extend(self.early.pop().unwrap_or_default());
        self.scopes.pop();
        let ty = body.tail.as_ref().map_or(Ty::Unit, |tail| self.ty(tail));
        (gives, ty)
    }

    // --- Calls ----------------------------------------------------------------------

    fn call(&mut self, call: &'m Expr, callee: &'m Expr, args: &'m [Arg]) -> Flow {
        match callee {
            Expr::Name { ident, .. } => self.named_call(&ident.text, args),
            Expr::Field { base, field, .. } => {
                self.dotted_call(call, callee, base, &field.text, args)
            }
            other => {
                self.flow(other);
                self.args(args);
                Flow::plain()
            }
        }
    }

    /// What each argument carries, with its type.
    fn args(&mut self, args: &'m [Arg]) -> Vec<(Flow, Ty)> {
        args.iter()
            .map(|arg| (self.flow(&arg.value), self.ty(&arg.value)))
            .collect()
    }

    fn named_call(&mut self, name: &str, args: &'m [Arg]) -> Flow {
        // A call of a value: nothing says what it gives back.
        if self.lookup(name).is_some() {
            self.args(args);
            return Flow::plain();
        }
        if let Some(sig) = self.decls.functions.get(name).copied() {
            return self.bounded_call(sig, name, args);
        }
        let given = self.args(args);
        if name == "resume" {
            return Flow::bare();
        }
        // `Some(x)`, or a case of one of the module's enums: it holds its payload.
        if matches!(name, "Some" | "Ok" | "Err") || self.is_case(name) {
            return Flow::holding(given.iter().map(|(flow, _)| flow));
        }
        // A prelude function computes from what it is given. Of anything else, an
        // import say, nothing is declared.
        if prelude::function(name).is_some() {
            self.computed(&given)
        } else {
            Flow::plain()
        }
    }

    /// A call of a function of the module, or of an operation of a capability it
    /// declares: each argument at the bound of the parameter it is given to, and what
    /// the result's bound says of what comes back.
    fn bounded_call(&mut self, sig: &'m FnSig, callee: &str, args: &'m [Arg]) -> Flow {
        let given = self.args(args);
        let params = sig.params.iter().filter(|param| param.name.text != "self");
        for (param, (arg, (flow, ty))) in params.zip(args.iter().zip(&given)) {
            if let Some(bound) = &param.bound {
                let passing = Passing::Argument {
                    callee,
                    param: &param.name.text,
                };
                self.check(&arg.value, flow, ty, bound, &passing);
            }
        }
        self.result_of(sig)
    }

    fn dotted_call(
        &mut self,
        call: &'m Expr,
        callee: &'m Expr,
        base: &'m Expr,
        method: &str,
        args: &'m [Arg],
    ) -> Flow {
        let start = types::root(base).filter(|start| self.lookup(&start.text).is_none());
        if let (Some(start), Some(path)) = (start, types::dotted(callee)) {
            // An ambient operation, or a prelude function: computed from what it is
            // given.
            let builtin = prelude::operation(&path).is_some()
                || (!self.decls.defines(&start.text) && prelude::function(&path).is_some());
            if builtin {
                let given = self.args(args);
                return self.computed(&given);
            }
            // A case of a declared enum, with its payload.
            if matches!(base, Expr::Name { ident, .. } if self.decls.enums.contains_key(ident.text.as_str()))
            {
                let given = self.args(args);
                return Flow::holding(given.iter().map(|(flow, _)| flow));
            }
            // A struct's own function, an import, a namespace: nothing this module
            // says anything of.
            if !self.decls.functions.contains_key(start.text.as_str()) {
                self.args(args);
                return Flow::plain();
            }
        }
        self.method_call(call, base, method, args)
    }

    fn method_call(
        &mut self,
        call: &'m Expr,
        base: &'m Expr,
        method: &str,
        args: &'m [Arg],
    ) -> Flow {
        let receiver = self.flow(base);
        let on = self.ty(base);
        if let Ty::Capability(capability) = &on {
            return self.capability_call(call, capability, method, args);
        }
        // A function literal handed to a method takes the items of what it is called
        // on.
        if args
            .iter()
            .any(|arg| matches!(arg.value, Expr::Closure { .. }))
        {
            return self.each(&receiver, &on, method, args);
        }
        let given = self.args(args);
        let row = types::method_of(&on, method);
        let contents = row
            .and_then(|row| Signature::parse(row.sig))
            .is_some_and(|sig| sig.gives_contents());
        let mutating = match row {
            Some(row) => row.mutating,
            None => !on.is_known() && prelude::is_mutating_method(method),
        };
        if mutating {
            // The variable carries what the method left in it, from here on. What the
            // method gives back, where it gives anything (`pop`), was inside, and
            // carries the collection's own labels with it.
            let stored = self.mutated(method, &receiver, &on, &given);
            if let Some(root) = types::root(base) {
                self.assign(&root.text, &stored);
            }
            if !contents {
                return Flow::bare();
            }
            let mut taken = receiver;
            taken.join(&stored);
            return taken;
        }
        let treats = types::kind(&on).map(|kind| prelude::treats(kind, method));
        if let Some(Treats::Moves { kept }) = treats {
            return self.moved(receiver, contents, kept, &given);
        }
        // A method that reads, or one on a value of a kind the checker does not know:
        // computed from all it is given.
        let mut all = vec![(receiver, on)];
        all.extend(given);
        self.computed(&all)
    }

    /// What a method that changes its receiver in place adds to what the receiver
    /// carries, as a run has it. What is stored keeps its own labels, inside. A
    /// position or a key adds its labels to the whole collection, since where a value
    /// went says something about it. `sort` reads every item, so the collection carries
    /// all of their labels.
    fn mutated(&self, method: &str, receiver: &Flow, on: &Ty, given: &[(Flow, Ty)]) -> Flow {
        match (method, given) {
            ("insert" | "set", [(at, at_ty), (item, _)]) => {
                let mut stored = Flow::holding([item]);
                stored.on.extend(self.deep(at, at_ty));
                stored
            }
            ("remove", [(at, at_ty)]) => Flow::computed(self.deep(at, at_ty)),
            ("sort", []) => Flow::computed(self.deep(receiver, on)),
            _ => Flow::holding(given.iter().map(|(flow, _)| flow)),
        }
    }

    /// A method that moves. One that takes something out of its receiver gives what
    /// was inside, with the receiver's own labels; one that only asks about the
    /// receiver gives the receiver's own. The argument at `kept` is moved as it is, and
    /// any other is read.
    fn moved(
        &self,
        receiver: Flow,
        contents: bool,
        kept: Option<usize>,
        given: &[(Flow, Ty)],
    ) -> Flow {
        let mut result = if contents {
            receiver
        } else {
            Flow::computed(receiver.on)
        };
        for (index, (flow, ty)) in given.iter().enumerate() {
            if Some(index) == kept {
                result.held.extend(flow.on.iter().cloned());
                result.held.extend(flow.held.iter().cloned());
                result.mask = widened(result.mask.take(), flow.mask.as_ref());
            } else {
                result.on.extend(self.deep(flow, ty));
            }
        }
        result
    }

    /// `map`, `filter`, `any`, `all`, `sorted_by`: each item is taken from the list, so
    /// the function is called with what the list carries, and what the function
    /// decided a result by is carried by that result, as in a run.
    fn each(&mut self, receiver: &Flow, on: &Ty, method: &str, args: &'m [Arg]) -> Flow {
        let mut made = Flow::bare();
        let mut decided = Names::new();
        let mut others = Vec::new();
        for arg in args {
            if matches!(arg.value, Expr::Closure { .. }) {
                let (gives, ty) = self.literal(&arg.value, Some(receiver));
                decided.extend(self.deep(&gives, &ty));
                made.join(&gives);
            } else {
                others.push((self.flow(&arg.value), self.ty(&arg.value)));
            }
        }
        let list = matches!(on, Ty::List(_)) || !on.is_known();
        match method {
            "map" if list => Flow {
                on: receiver.on.clone(),
                held: made.on.union(&made.held).cloned().collect(),
                mask: made.mask,
            },
            "filter" | "sorted_by" if list => {
                let mut kept = receiver.clone();
                kept.on.extend(decided);
                kept
            }
            "any" | "all" if list => {
                let mut on = receiver.on.clone();
                on.extend(decided);
                Flow::computed(on)
            }
            _ => {
                others.push((receiver.clone(), on.clone()));
                let mut all = self.computed(&others);
                all.on.extend(decided);
                all
            }
        }
    }

    fn capability_call(
        &mut self,
        call: &'m Expr,
        capability: &str,
        method: &str,
        args: &'m [Arg],
    ) -> Flow {
        // What every capability has: none gives back data.
        if matches!(method, "narrow" | "metered" | "read_only" | "revoke") {
            self.args(args);
            return Flow::bare();
        }
        // An operation of a capability the module declares: its signature is the
        // contract, as a function's is.
        if let Some(operations) = self.decls.capabilities.get(capability).copied() {
            if let Some(sig) = operations.iter().find(|sig| sig.name.text == method) {
                return self.bounded_call(sig, &format!("{capability}.{method}"), args);
            }
            self.args(args);
            return Flow::plain();
        }
        if capability == "Declassify" && method == "declassify" {
            return self.declassified(call, args);
        }
        let given = self.args(args);
        if self.emit && prelude::is_sink(capability, method) {
            let mut labels = Names::new();
            for (flow, ty) in &given {
                labels.extend(self.deep(flow, ty));
            }
            self.found.sinks.push(SinkSite {
                definition: self.definition.to_string(),
                capability: capability.to_string(),
                operation: method.to_string(),
                labels: labels.into_iter().collect(),
                span: call.span(),
            });
        }
        // What a write answers carries nothing. Any other answer can hold what was
        // sent, so it carries those labels, as in a run.
        if (capability, method) == ("Fs", "write") {
            Flow::bare()
        } else {
            self.computed(&given)
        }
    }

    /// `d.declassify(value, {…}, reason)`: the value with exactly the labels it keeps
    /// (ADR-0041). Where they are worked out as the program runs, nothing is declared
    /// of the result.
    fn declassified(&mut self, call: &'m Expr, args: &'m [Arg]) -> Flow {
        self.args(args);
        let to = args
            .iter()
            .find(|arg| arg.name.as_ref().is_some_and(|name| name.text == "to"))
            .or(args.get(1))
            .and_then(|arg| match &arg.value {
                Expr::Labels { labels, .. } => Some(names(labels)),
                _ => None,
            });
        if self.emit {
            self.found.declassifications.push(Declassification {
                definition: self.definition.to_string(),
                to: to.as_ref().map(|to| to.iter().cloned().collect()),
                span: call.span(),
            });
        }
        Flow::computed(to.unwrap_or_default())
    }
}

/// The expressions a block gives back: its last expression, or where that is an `if`,
/// a `match`, or a block, the last of each branch.
fn tails_of(block: &Block, tails: &mut BTreeSet<usize>) {
    if let Some(tail) = &block.tail {
        tail_of(tail, tails);
    }
}

fn tail_of(expr: &Expr, tails: &mut BTreeSet<usize>) {
    match expr {
        Expr::If {
            then_block,
            else_branch,
            ..
        } => {
            tails_of(then_block, tails);
            if let Some(other) = else_branch {
                tail_of(other, tails);
            }
        }
        Expr::Match { arms, .. } => {
            for arm in arms {
                tail_of(&arm.body, tails);
            }
        }
        Expr::Block { block, .. } => tails_of(block, tails),
        Expr::As { body, .. } | Expr::Grant { body, .. } => tails_of(body, tails),
        Expr::Handle { body, arms, .. } => {
            tail_of(body, tails);
            for arm in arms {
                tail_of(&arm.body, tails);
            }
        }
        other => {
            tails.insert(expr_key(other));
        }
    }
}

//! The checker: minimal name resolution and effect inference (§9.3).
//!
//! Effects lead the trust model (§2.4): a function's type says *what it may attempt*.
//! This crate infers that row from a function's body and checks it against any
//! declared `uses` annotation. Per §9.3 effects are **inferred everywhere** and
//! annotations are authoritative only where written (public boundaries, holes).
//!
//! ## What it does, and its honest boundaries
//!
//! - **Name resolution** covers the module's own definitions: a symbol table enough to
//!   resolve intra-module calls and to flag a duplicate definition. Imports and
//!   cross-module resolution come later.
//! - **Effect inference** charges a body with three things (see `collect`): the effects
//!   it performs directly — ambient operations such as `io.print(…)` and operations on
//!   a capability such as `api.get(url)` — the rows of the module functions it calls,
//!   and the rows of the module functions it refers to as values (`xs.map(f)`). An
//!   annotated function's declared row is authoritative for its callers; an unannotated
//!   function's row is computed to a least fixpoint, so mutual recursion converges.
//! - **Function values are charged where they are made.** Every function value starts
//!   as a reference to a named function, so charging the reference makes the entry
//!   point's row an upper bound on everything a run performs, without row variables
//!   (§9.3). The interpreter enforces that bound for ambient effects as a backstop.
//! - **One blind spot remains**: an operation on a capability whose type the tree does
//!   not reveal, when a built-in method shares the operation's name (`get`). The broker
//!   still enforces that operation's authority at runtime (§9.4), and the obligation
//!   report lists each such call ([`obligations`], M25).
//! - **Type inference/checking** proper is deferred: it needs a type environment the
//!   prelude does not provide yet. This crate delivers the *effect* half of
//!   "types & effects", which is the mechanism that leads (§2.4).
//! - **Body rules** (see `body`): assignment only to mutable bindings, `break` /
//!   `continue` only inside a loop, and no `return` from inside a handler arm — each
//!   decidable from the tree alone, each with a repair.
//! - **Labels at declared boundaries** (see `bounds`, §11.3): where a signature bounds
//!   the labels a parameter accepts or its result gives, a value whose *declared* labels
//!   pass the bound is reported as advice. Advice rejects nothing, and is kept apart
//!   from the diagnostics that do ([`Checked::advisories`]).

mod body;
mod bounds;
pub use bounds::{Declassification, LabelSurvey, LabeledField, SinkSite, StatedBound};
mod collect;
mod exhaustive;
pub mod grants;
pub mod habits;
pub mod imports;
mod names;
pub use names::closest;
pub mod obligations;
pub mod place;
pub mod policy;
pub use obligations::{Class, Held};
pub mod prelude;
pub mod ty;
mod types;
pub use types::Typed;

use std::collections::{BTreeSet, HashMap};

use serde::Serialize;
use wyrd_syntax::ast::{Block, Expr, FnBody, FnSig, HandlerArm, Item, Module, Path};
use wyrd_syntax::diagnostic::{codes, Diagnostic};
use wyrd_syntax::format::format_expression;
use wyrd_syntax::Span;

/// An effect row: a set of effect paths (`io.net`, `clock`, …), kept sorted so it is
/// deterministic and serializes as a stable array.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct EffectRow(BTreeSet<String>);

impl EffectRow {
    /// The empty row — a pure computation.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Build a row from declared `uses` paths.
    #[must_use]
    pub fn from_paths(paths: &[Path]) -> Self {
        EffectRow(paths.iter().map(Path::dotted).collect())
    }

    /// Add every effect from `other`.
    pub fn union_with(&mut self, other: &EffectRow) {
        self.0.extend(other.0.iter().cloned());
    }

    /// Whether `effect` is in the row.
    #[must_use]
    pub fn contains(&self, effect: &str) -> bool {
        self.0.contains(effect)
    }

    /// Whether the row is empty (a pure function).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The effects, sorted.
    #[must_use]
    pub fn to_vec(&self) -> Vec<String> {
        self.0.iter().cloned().collect()
    }

    /// The effects in `self` that are absent from `covered`, sorted.
    #[must_use]
    pub fn missing_from(&self, covered: &EffectRow) -> Vec<String> {
        self.0.difference(&covered.0).cloned().collect()
    }
}

/// Whether a function's row was written by hand or inferred from its body.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum EffectSource {
    /// Written by hand in a `uses` row, which is then authoritative.
    Declared,
    /// Inferred from the body.
    Inferred,
}

/// A function's name and its effect row.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FnEffects {
    /// The function's name.
    pub name: String,
    /// Its effect row.
    pub row: EffectRow,
    /// Whether the row was written or inferred.
    pub source: EffectSource,
}

/// The result of checking a module: each function's effect row, in source order,
/// plus every diagnostic produced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checked {
    /// Each function's effect row, in source order.
    pub functions: Vec<FnEffects>,
    /// Every diagnostic the check produced.
    pub diagnostics: Vec<Diagnostic>,
    /// How much of each function the checker could type (§11.1): the rest is checked
    /// as it runs.
    pub typed: Vec<Typed>,
    /// Where the checker left a check to the run (M25), in source order: what the
    /// obligation report lists, class by class. None of them is a diagnostic.
    pub held: Vec<Held>,
    /// The holes in bodies (`???`, §6.6), in source order: what `wyrd holes` lists
    /// beside the functions declared `= ???` (M26).
    pub holes: Vec<Hole>,
    /// Advice, in source order: where a value's declared labels pass a bound a
    /// signature states (`W8004`, §11.3, ADR-0042). Each is of warning severity and
    /// carries a repair. None of it rejects the program, so none of it is in
    /// `diagnostics`, and [`Checked::has_errors`] does not count it. Empty for a module
    /// that states no bound.
    pub advisories: Vec<Diagnostic>,
}

/// A hole in a body (`???`, §6.6): an expression not written yet, such as the arm a
/// repair adds for a case a `match` did not cover. It checks against anything, and a run
/// that reaches it stops (`W3011`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Hole {
    /// The function it is in.
    pub definition: String,
    /// Where it is.
    pub span: Span,
    /// The pattern of the arm it is the whole body of, if it is one.
    pub case: Option<String>,
    /// The type a fill must give back, where the checker knows it.
    pub wants: Option<String>,
}

impl Checked {
    /// Whether any diagnostic was produced: whether the program is rejected. Advice
    /// (`advisories`) is not counted.
    #[must_use]
    pub fn has_errors(&self) -> bool {
        !self.diagnostics.is_empty()
    }

    /// The effect row inferred/declared for a named function, if present.
    #[must_use]
    pub fn effects_of(&self, name: &str) -> Option<&EffectRow> {
        self.functions
            .iter()
            .find(|f| f.name == name)
            .map(|f| &f.row)
    }
}

/// A function under analysis: its signature, declared row (if annotated), and what its
/// body does that the row must cover.
struct FnInfo<'a> {
    name: String,
    sig: &'a FnSig,
    declared: Option<EffectRow>,
    /// Module functions the body calls, or refers to as values (charged alike).
    reaches: Vec<String>,
    /// Effects the body performs itself.
    direct: EffectRow,
    /// Untyped parameters a capability operation is called on, with that capability.
    untyped_holders: Vec<(String, String)>,
    /// The function literals in the body that declare a `uses` row.
    literals: Vec<LiteralRow>,
    /// Calls the row does not count that may be capability operations.
    uncounted: Vec<collect::Uncounted>,
}

/// A function literal that declares its row: checked as a named function's is.
struct LiteralRow {
    declared: EffectRow,
    /// The `uses { … }` clause, where the widen repair goes.
    span: Span,
    reaches: Vec<String>,
    direct: EffectRow,
}

/// Check a module: resolve top-level names, infer effect rows, and verify each
/// declared row covers its body.
#[must_use]
pub fn check_module(module: &Module) -> Checked {
    let mut diagnostics = Vec::new();
    let decls = collect::Declarations::of(module);
    let (fns, by_name) = build_symbols(module, &decls, &mut diagnostics);
    let inferred = infer_fixpoint(&fns, &by_name);
    check_declared_rows(&fns, &by_name, &inferred, &mut diagnostics);
    check_continuation_affinity(module, &mut diagnostics);
    check_capability_grants(&decls, &fns, &inferred, &mut diagnostics);
    body::check_bodies(module, &mut diagnostics);
    let mut held = Vec::new();
    names::check_names(module, &mut diagnostics, &mut held);
    // A standard module has only what it provides, and a call of one of its functions
    // is the capability operation it stands for, where it is written as one (ADR-0041).
    imports::check_imports(module, &mut diagnostics);
    let (written, malformed) = imports::elaborate(module);
    diagnostics.extend(malformed);
    // A grant context elaborates to explicit arguments; a call that would take one
    // across into code running as another principal is the one thing it refuses.
    let (elaborated, refused) = grants::elaborate(&written);
    diagnostics.extend(refused);
    // Types are checked on the program as it runs: with every grant written out, a
    // call has the arguments it will be made with.
    let bounded = bounds::has_bounds(module);
    let typing = types::check_types(&elaborated, &mut diagnostics, bounded);
    // Labels at declared boundaries (§11.3, ADR-0042): advice, where a signature states
    // a bound, on the same tree and with the types just worked out. A module that
    // states none is not walked.
    let advisories = if bounded {
        bounds::check(&elaborated, &typing.types)
    } else {
        Vec::new()
    };
    held.extend(typing.held);
    held.extend(uncounted(&fns, &typing.settled));
    held.sort_by_key(|site| (site.span.start, site.span.end, site.class));
    // Two rules can report one mistake from two sides (`fs` is not defined; the
    // function holds no `Fs`), and then they propose the same edit. One report of it
    // is enough, and two would have a reader apply the edit twice.
    let mut edits: Vec<(Span, String)> = Vec::new();
    diagnostics.retain(|diagnostic| {
        let Some(repair) = &diagnostic.repair else {
            return true;
        };
        let edit = (repair.span, repair.replacement.clone());
        let new = !edits.contains(&edit);
        if new {
            edits.push(edit);
        }
        new
    });
    let functions = collect_effects(&fns, &inferred);
    Checked {
        functions,
        diagnostics,
        typed: typing.typed,
        held,
        holes: typing.holes,
        advisories,
    }
}

/// What a module says of labels, and what the checker can see of where they go
/// (§11.3, ADR-0042): the fields that declare labels, the bounds signatures state, each
/// declassification, each call that sends data out of a run with the labels seen on
/// what it is given, and the advice [`check_module`] gives. `wyrd audit` reports it.
///
/// It rests on declared labels alone. A label the operator puts on a source is on
/// values the checker cannot follow, and a run holds every sink whatever this says.
#[must_use]
pub fn label_survey(module: &Module) -> LabelSurvey {
    let elaborated = elaborate(module);
    // The types are all this needs of the walk: what it reports is `check_module`'s to
    // say.
    let typing = types::check_types(&elaborated, &mut Vec::new(), true);
    bounds::survey(&elaborated, &typing.types)
}

/// The program as it runs: everything that is surface syntax rewritten into what it
/// stands for (§8.1). A call of a standard function becomes the capability operation it
/// names (ADR-0041), and a grant context the explicit arguments it fills (§9.4). This is
/// the tree `wyrd elaborate` prints.
#[must_use]
pub fn elaborate(module: &Module) -> Module {
    grants::elaborate(&imports::elaborate(module).0).0
}

/// Whether `module` holds anything [`elaborate`] rewrites, and so has to be elaborated
/// to run.
#[must_use]
pub fn needs_elaborating(module: &Module) -> bool {
    imports::uses_std(module) || grants::has_grants(module)
}

/// The calls a row does not count that may be capability operations, as sites left to
/// the run: each but those on a receiver the type walker knows is not a capability.
fn uncounted(fns: &[FnInfo], settled: &BTreeSet<(u32, u32)>) -> Vec<Held> {
    let mut held = Vec::new();
    for info in fns {
        for site in &info.uncounted {
            if settled.contains(&(site.span.start, site.span.end)) {
                continue;
            }
            let capabilities: Vec<String> = site
                .capabilities
                .iter()
                .map(|capability| format!("`{capability}`"))
                .collect();
            held.push(Held {
                definition: info.name.clone(),
                class: Class::Effects,
                span: site.span,
                what: format!(
                    "`.{}` here may be an operation of {}: the receiver's type is not known, \
                     and a built-in method has the name, so the row does not count it",
                    site.op,
                    capabilities.join(" or ")
                ),
                at_run_time: "the entry point's row and the broker hold it when the call is made"
                    .to_string(),
            });
        }
    }
    held
}

// --- One-shot continuations (§9.3) ----------------------------------------------
//
// A handler resumes its captured continuation **at most once**. One-shot is permanent
// and load-bearing: multi-shot resumption is both expensive and unsound-by-default in
// the presence of mutable references, so continuations are affinely typed from the
// outset rather than retrofitted.
//
// M4 enforces that syntactically, which is decidable and needs no type machinery:
// `resume` must appear in **tail position** of a handler arm, and no path may reach it
// twice. Anything else — `resume(a) resume(b)`, or work sequenced after a `resume` —
// is rejected with a repair. The restriction also makes the tree-walking interpreter's
// job trivial: a tail `resume(v)` is exactly "the performance evaluates to `v`".

/// Walk every handler arm in the module and enforce the one-shot discipline.
fn check_continuation_affinity(module: &Module, diagnostics: &mut Vec<Diagnostic>) {
    let mut handlers: Vec<&HandlerArm> = Vec::new();
    for item in &module.items {
        if let Item::Fn { sig, body, .. } = item {
            if let FnBody::Block { block } = body {
                collect_block_handlers(block, &mut handlers);
            }
            for contract in sig.requires.iter().chain(&sig.ensures) {
                collect_handlers(contract, &mut handlers);
            }
        }
    }
    for arm in handlers {
        check_arm_affinity(&arm.body, diagnostics);
    }
}

/// Check one handler arm body: every `resume` must be in tail position, and there must
/// be at most one on any path.
fn check_arm_affinity(body: &Expr, diagnostics: &mut Vec<Diagnostic>) {
    // Any `resume` reachable from a non-tail sub-expression is a violation. Walk the
    // body's *non-tail* parts looking for one, then recurse into the tail.
    let mut offenders = Vec::new();
    collect_non_tail_resumes(body, &mut offenders);
    for offender in offenders {
        let span = offender.span();
        // If a tail `resume` also exists, the arm resumes twice: this one gives way,
        // leaving the value it would have resumed with. Otherwise the work after it
        // could never run, and the arm becomes the `resume` alone.
        let diagnostic = if tail_resume_span(body).is_some() {
            let value = match offender {
                Expr::Call { args, .. } => args.first().map(|arg| &arg.value),
                _ => None,
            };
            let value = value.map_or_else(|| "()".to_string(), |v| format_expression(v, 0));
            Diagnostic::error(
                codes::CONTINUATION_NOT_AFFINE,
                "a continuation may be resumed at most once (§9.3)",
                span,
            )
            .with_repair(
                format!("keep the one `resume` in tail position: here, just `{value}`"),
                span,
                value,
            )
        } else {
            let resume = format_expression(offender, 0);
            Diagnostic::error(
                codes::RESUME_NOT_IN_TAIL_POSITION,
                "`resume` must be the last thing a handler arm does: what the arm would do \
                 with its result belongs around the `handle`, which gives that result back",
                span,
            )
            .with_repair(
                format!("make `{resume}` the whole arm"),
                body.span(),
                resume,
            )
        };
        diagnostics.push(diagnostic);
    }
}

/// Whether a call's callee is the bare name `resume`.
fn is_resume(callee: &Expr) -> bool {
    matches!(callee, Expr::Name { ident, .. } if ident.text == "resume")
}

/// The span of a tail-position `resume(…)` call, if the expression ends in one.
///
/// Tail positions are the value positions an arm's result flows out of: each `match`
/// arm, both branches of an `if`, a block's trailing expression, and the body of a
/// nested `handle`.
fn tail_resume_span(expr: &Expr) -> Option<Span> {
    match expr {
        Expr::Call { callee, span, .. } if is_resume(callee) => Some(*span),
        Expr::Match { arms, .. } => arms.iter().find_map(|a| tail_resume_span(&a.body)),
        Expr::Handle { body, .. } => tail_resume_span(body),
        Expr::If {
            then_block,
            else_branch,
            ..
        } => then_block
            .tail
            .as_deref()
            .and_then(tail_resume_span)
            .or_else(|| else_branch.as_deref().and_then(tail_resume_span)),
        Expr::Block { block, .. } => block.tail.as_deref().and_then(tail_resume_span),
        _ => None,
    }
}

/// Collect every `resume` call that is *not* in tail position.
fn collect_non_tail_resumes<'a>(expr: &'a Expr, out: &mut Vec<&'a Expr>) {
    match expr {
        // In a call, the arguments are non-tail; the callee position is the tail only
        // when it is the `resume` itself (handled by `tail_resume_span`).
        Expr::Call { callee, args, .. } => {
            if !is_resume(callee) {
                collect_resumes_anywhere(callee, out);
            }
            for arg in args {
                collect_resumes_anywhere(&arg.value, out);
            }
        }
        // Every arm body is a tail position; the scrutinee is not.
        Expr::Match {
            scrutinee, arms, ..
        } => {
            collect_resumes_anywhere(scrutinee, out);
            for arm in arms {
                collect_non_tail_resumes(&arm.body, out);
            }
        }
        // A nested handler's arms are checked in their own right.
        Expr::Handle { body, .. } => collect_non_tail_resumes(body, out),
        // Both branches are tail positions; the condition is not.
        Expr::If {
            cond,
            then_block,
            else_branch,
            ..
        } => {
            collect_resumes_anywhere(cond, out);
            collect_non_tail_block(then_block, out);
            if let Some(other) = else_branch {
                collect_non_tail_resumes(other, out);
            }
        }
        Expr::Block { block, .. } => collect_non_tail_block(block, out),
        // Anything else has no tail position of its own: a `resume` inside it is
        // consumed as a value, or (in a loop body) could run more than once — neither
        // of which one-shot semantics can express.
        other => collect_resumes_anywhere(other, out),
    }
}

/// A block's statements are never tail positions; its trailing expression is.
fn collect_non_tail_block<'a>(block: &'a Block, out: &mut Vec<&'a Expr>) {
    for stmt in &block.stmts {
        stmt.for_each_expr(&mut |expr| collect_resumes_anywhere(expr, out));
    }
    if let Some(tail) = &block.tail {
        collect_non_tail_resumes(tail, out);
    }
}

/// Collect every `resume` call anywhere in an expression.
fn collect_resumes_anywhere<'a>(expr: &'a Expr, out: &mut Vec<&'a Expr>) {
    match expr {
        Expr::Call { callee, args, .. } if is_resume(callee) => {
            out.push(expr);
            for arg in args {
                collect_resumes_anywhere(&arg.value, out);
            }
        }
        // Only a nested handler's body runs under this arm's continuation; its own
        // arms resume a different one and are checked separately.
        Expr::Handle { body, .. } => collect_resumes_anywhere(body, out),
        other => other.for_each_child(&mut |child| collect_resumes_anywhere(child, out)),
    }
}

/// Gather every handler arm appearing in a block.
fn collect_block_handlers<'a>(block: &'a Block, out: &mut Vec<&'a HandlerArm>) {
    block.for_each_expr(&mut |expr| collect_handlers(expr, out));
}

/// Gather every handler arm appearing in an expression (including nested handlers).
fn collect_handlers<'a>(expr: &'a Expr, out: &mut Vec<&'a HandlerArm>) {
    if let Expr::Handle { arms, .. } = expr {
        out.extend(arms.iter());
    }
    expr.for_each_child(&mut |child| collect_handlers(child, out));
}

// --- Capabilities: authority as a value (§9.4) ------------------------------------
//
// Effects say what code *may attempt*; capabilities bound what an execution *may
// actually do*. The static half of that interlock is decidable and cheap: a function
// that performs an authority-governed effect must **hold** a capability authorizing
// it, and a capability is held only by being passed in as an argument — directly, or
// as a field of a record that is. There is no ambient authority to fall back on, so
// "reaching past your grant" is visible in the signature.
//
// The governed effects are the ones some capability in scope authorizes: the
// prelude's `Fs` and `Net` in every module, plus any capability the module declares.
//
// Scope, stated plainly: this checks *possession*, not attenuation. Whether a held
// `Net` is narrow enough for a particular host is a property of the runtime value, and
// is enforced by the broker at the operation (see `wyrd-eval`). Deciding that
// statically would need the capability's narrowing to be tracked in its type, which
// is not attempted.

/// Reject any function performing an authority-governed effect it holds no capability
/// for — the flagship's first beat (`W2107`). The repair gives it one: by typing the
/// parameter the operation is already called on, or else by adding a parameter.
fn check_capability_grants(
    decls: &collect::Declarations,
    fns: &[FnInfo],
    inferred: &[EffectRow],
    diagnostics: &mut Vec<Diagnostic>,
) {
    let caps = decls.authority();
    // An effect is governed if some capability in scope authorizes it.
    let governed: BTreeSet<&String> = caps.values().flatten().collect();

    for (i, info) in fns.iter().enumerate() {
        // Capabilities this function holds, and the effects they authorize.
        let mut held_names: Vec<&str> = Vec::new();
        let mut authorized: BTreeSet<&String> = BTreeSet::new();
        for param in &info.sig.params {
            let Some(ty) = &param.ty else { continue };
            for cap in decls.capabilities_held_by(&collect::type_name(ty)) {
                if let Some(effects) = caps.get(cap) {
                    authorized.extend(effects);
                }
                if !held_names.contains(&cap) {
                    held_names.push(cap);
                }
            }
        }

        let row = row_of(fns, inferred, i);
        let missing: Vec<String> = row
            .to_vec()
            .into_iter()
            .filter(|e| governed.contains(e) && !authorized.contains(e))
            .collect();
        let Some(needed) = missing.first() else {
            continue;
        };

        // Name a capability that would authorize the first missing effect, so the
        // repair is a concrete edit rather than an instruction to go read the docs:
        // the one an untyped parameter is already being used as, if there is one.
        let covers = |cap: &str| caps.get(cap).is_some_and(|e| e.contains(needed));
        let used_as = info
            .untyped_holders
            .iter()
            .find(|(_, cap)| covers(cap))
            .map(|(param, cap)| (param.as_str(), cap.as_str()));
        let Some(cap_name) = used_as
            .map(|(_, cap)| cap)
            .or_else(|| caps.keys().copied().find(|cap| covers(cap)))
        else {
            continue;
        };
        // The name a value of it goes by: a prelude capability's own, or a declared
        // one's name in snake case.
        let conventional = prelude::capability(cap_name).map_or_else(
            || collect::snake_case(cap_name),
            |capability| capability.holder.to_string(),
        );
        let untyped = info.sig.params.iter().find(|p| {
            p.ty.is_none()
                && used_as.map_or(p.name.text == conventional, |(param, _)| {
                    p.name.text == param
                })
        });
        let (description, span, replacement) = if let Some(param) = untyped {
            let at = param.name.span.end as usize;
            (
                format!("say what `{0}` is: `{0}: {cap_name}`", param.name.text),
                Span::new(at, at),
                format!(": {cap_name}"),
            )
        } else {
            let param = format!("{conventional}: {cap_name}");
            let at = info.sig.params_close.start as usize;
            let replacement = if info.sig.params.is_empty() {
                param.clone()
            } else {
                format!(", {param}")
            };
            (
                format!("grant the authority explicitly: add `{param}` as a parameter"),
                Span::new(at, at),
                replacement,
            )
        };
        let held = if held_names.is_empty() {
            "no capability".to_string()
        } else {
            format!("only {}", held_names.join(", "))
        };

        diagnostics.push(
            Diagnostic::error(
                codes::CAPABILITY_EXCEEDS_GRANT,
                format!(
                    "`{}` performs {} but holds {} authorizing it",
                    info.name,
                    missing.join(", "),
                    held
                ),
                info.sig.span,
            )
            .with_repair(description, span, replacement),
        );
    }
}

/// Build the top-level symbol table, flagging duplicate definitions (first wins).
fn build_symbols<'a>(
    module: &'a Module,
    decls: &collect::Declarations,
    diagnostics: &mut Vec<Diagnostic>,
) -> (Vec<FnInfo<'a>>, HashMap<String, usize>) {
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut fns: Vec<FnInfo<'a>> = Vec::new();
    let mut by_name: HashMap<String, usize> = HashMap::new();

    for item in &module.items {
        let Some(name) = item.name() else { continue };
        if !seen.insert(name) {
            diagnostics.push(
                Diagnostic::error(
                    codes::DUPLICATE_DEF,
                    format!("`{name}` is already defined in this module"),
                    item.span(),
                )
                .with_repair(
                    format!("remove the duplicate definition of `{name}`"),
                    item.span(),
                    "",
                ),
            );
            continue; // first definition wins
        }
        if let Item::Fn { sig, body, .. } = item {
            let declared = sig
                .is_effect_annotated()
                .then(|| EffectRow::from_paths(&sig.uses));
            // Contract clauses are walked with the body: they are *evaluated* when
            // checked, and an effect that escapes the row is exactly what W0201 exists
            // to catch (§6.4).
            let facts = collect::facts(sig, body, decls);
            let mut reaches = facts.calls;
            reaches.extend(facts.references);
            by_name.insert(name.to_string(), fns.len());
            let literals = facts
                .literals
                .into_iter()
                .map(|literal| {
                    let mut reaches = literal.calls;
                    reaches.extend(literal.references);
                    LiteralRow {
                        declared: EffectRow::from_paths(&literal.uses),
                        span: literal.span,
                        reaches,
                        direct: EffectRow(literal.direct),
                    }
                })
                .collect();
            fns.push(FnInfo {
                name: name.to_string(),
                sig,
                declared,
                reaches,
                direct: EffectRow(facts.direct),
                untyped_holders: facts.untyped_holders,
                literals,
                uncounted: facts.uncounted,
            });
        }
    }
    (fns, by_name)
}

/// The effect row of function `idx`: its declared row if annotated, else the current
/// inferred row.
fn row_of(fns: &[FnInfo], inferred: &[EffectRow], idx: usize) -> EffectRow {
    match &fns[idx].declared {
        Some(declared) => declared.clone(),
        None => inferred[idx].clone(),
    }
}

/// What a body performs: its own effects, plus the rows of the module functions it
/// calls or refers to as values.
fn body_effects(
    fns: &[FnInfo],
    by_name: &HashMap<String, usize>,
    inferred: &[EffectRow],
    i: usize,
) -> EffectRow {
    let mut row = fns[i].direct.clone();
    for callee in &fns[i].reaches {
        if let Some(&j) = by_name.get(callee) {
            row.union_with(&row_of(fns, inferred, j));
        }
    }
    row
}

/// Least-fixpoint inference of unannotated functions' rows. Rows only grow and the
/// effect vocabulary is finite, so this converges.
fn infer_fixpoint(fns: &[FnInfo], by_name: &HashMap<String, usize>) -> Vec<EffectRow> {
    let mut inferred = vec![EffectRow::new(); fns.len()];
    loop {
        let mut changed = false;
        for i in 0..fns.len() {
            if fns[i].declared.is_some() {
                continue; // annotated rows are fixed
            }
            let next = body_effects(fns, by_name, &inferred, i);
            if next != inferred[i] {
                inferred[i] = next;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    inferred
}

/// Verify each annotated function's declared row covers what its body performs.
fn check_declared_rows(
    fns: &[FnInfo],
    by_name: &HashMap<String, usize>,
    inferred: &[EffectRow],
    diagnostics: &mut Vec<Diagnostic>,
) {
    for i in 0..fns.len() {
        check_literal_rows(fns, by_name, inferred, i, diagnostics);
        let Some(declared) = &fns[i].declared else {
            continue;
        };
        let body = body_effects(fns, by_name, inferred, i);
        let missing = body.missing_from(declared);
        if missing.is_empty() {
            continue;
        }
        // The clause span is present because the function is annotated.
        let Some(span) = fns[i].sig.uses_span else {
            continue;
        };
        let mut widened = declared.clone();
        widened.union_with(&body);
        let replacement = format!("uses {{ {} }}", widened.to_vec().join(", "));
        diagnostics.push(
            Diagnostic::error(
                codes::EFFECT_NOT_IN_ROW,
                format!(
                    "body of `{}` performs {} not covered by its declared `uses` row",
                    fns[i].name,
                    missing.join(", ")
                ),
                span,
            )
            .with_repair(
                format!("widen the `uses` row to include {}", missing.join(", ")),
                span,
                replacement,
            ),
        );
    }
}

/// The literals in function `i` that declare a row: each body against its row, as a
/// named function's is (W0201, with the widen repair on the literal's own clause).
fn check_literal_rows(
    fns: &[FnInfo],
    by_name: &HashMap<String, usize>,
    inferred: &[EffectRow],
    i: usize,
    diagnostics: &mut Vec<Diagnostic>,
) {
    for literal in &fns[i].literals {
        let mut body = literal.direct.clone();
        for callee in &literal.reaches {
            if let Some(&j) = by_name.get(callee) {
                body.union_with(&row_of(fns, inferred, j));
            }
        }
        let missing = body.missing_from(&literal.declared);
        if missing.is_empty() {
            continue;
        }
        let mut widened = literal.declared.clone();
        widened.union_with(&body);
        diagnostics.push(
            Diagnostic::error(
                codes::EFFECT_NOT_IN_ROW,
                format!(
                    "a function literal in `{}` performs {} not covered by its declared \
                     `uses` row",
                    fns[i].name,
                    missing.join(", ")
                ),
                literal.span,
            )
            .with_repair(
                format!("widen the `uses` row to include {}", missing.join(", ")),
                literal.span,
                format!("uses {{ {} }}", widened.to_vec().join(", ")),
            ),
        );
    }
}

/// The final per-function effect rows, in source order.
fn collect_effects(fns: &[FnInfo], inferred: &[EffectRow]) -> Vec<FnEffects> {
    fns.iter()
        .enumerate()
        .map(|(i, f)| {
            let (row, source) = match &f.declared {
                Some(declared) => (declared.clone(), EffectSource::Declared),
                None => (inferred[i].clone(), EffectSource::Inferred),
            };
            FnEffects {
                name: f.name.clone(),
                row,
                source,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use wyrd_syntax::parse;

    fn check(src: &str) -> Checked {
        let parsed = parse(src);
        assert!(
            !parsed.has_errors(),
            "parse errors: {:#?}",
            parsed.diagnostics
        );
        check_module(&parsed.module)
    }

    #[test]
    fn a_literal_s_declared_row_is_checked_as_a_named_function_s_is() {
        let src = "module m\nfn f(xs: List) -> List uses { io.print } {\n    xs.map(fn(x: Int) -> Int uses {} {\n        io.print(x.to_str())\n        x\n    })\n}";
        let checked = check(src);
        assert_eq!(checked.diagnostics.len(), 1, "{:#?}", checked.diagnostics);
        let found = &checked.diagnostics[0];
        assert_eq!(found.code, "W0201");
        assert!(
            found.message.contains("a function literal in `f`"),
            "{found:#?}"
        );
        let repair = found.repair.as_ref().unwrap();
        assert_eq!(repair.replacement, "uses { io.print }");
        // A helper the literal calls counts toward its row.
        let src = "module m\nfn say(x: Int) uses { io.print } { io.print(x.to_str()) }\nfn f(xs: List) uses { io.print } {\n    xs.map(fn(x: Int) uses {} { say(x) })\n}";
        assert_eq!(check(src).diagnostics[0].code, "W0201");
        // Its declared row is what its maker is charged, as a named function's is.
        let src = "module m\nfn f(xs: List) uses {} {\n    xs.map(fn(x: Int) -> Int uses { io.print } { x })\n}";
        let found = check(src).diagnostics;
        assert_eq!(found.len(), 1, "{found:#?}");
        assert!(found[0].message.contains("io.print"), "{found:#?}");
    }

    #[test]
    fn pure_helper_infers_the_empty_row() {
        let checked = check("module m\nfn double(x: I) -> I { x + x }");
        let row = checked.effects_of("double").unwrap();
        assert!(row.is_empty(), "a pure function has no effects: {row:?}");
        assert_eq!(checked.functions[0].source, EffectSource::Inferred);
    }

    #[test]
    fn effects_propagate_through_intra_module_calls() {
        // `caller` is unannotated; it calls annotated `net_op`, so it inherits io.net.
        let checked = check(
            "module m\n\
             fn net_op() uses { io.net } = ???\n\
             fn caller() { net_op() }",
        );
        let row = checked.effects_of("caller").unwrap();
        assert!(
            row.contains("io.net"),
            "inferred row should include io.net: {row:?}"
        );
    }

    #[test]
    fn declared_row_is_reported_as_declared() {
        let checked = check("module m\nfn f() uses { io.net, clock } { g() }");
        let f = &checked.functions[0];
        assert_eq!(f.source, EffectSource::Declared);
        assert!(f.row.contains("io.net") && f.row.contains("clock"));
    }

    #[test]
    fn body_exceeding_declared_row_is_rejected_with_a_widen_repair() {
        let checked = check(
            "module m\n\
             fn net_op() uses { io.net } = ???\n\
             fn f() uses {} { net_op() }",
        );
        let diag = checked
            .diagnostics
            .iter()
            .find(|d| d.code == codes::EFFECT_NOT_IN_ROW)
            .expect("an effect-row violation");
        let repair = diag.repair.as_ref().expect("repair law: must carry a fix");
        assert_eq!(repair.replacement, "uses { io.net }");
    }

    #[test]
    fn a_declared_row_covering_its_body_is_accepted() {
        let checked = check(
            "module m\n\
             fn draw() uses { random } = ???\n\
             fn f() uses { random, clock } { draw() }",
        );
        assert!(!checked.has_errors(), "{:#?}", checked.diagnostics);
    }

    #[test]
    fn duplicate_definitions_are_flagged_with_a_delete_repair() {
        let checked = check("module m\nfn a() { x }\nfn a() { y }");
        let diag = checked
            .diagnostics
            .iter()
            .find(|d| d.code == codes::DUPLICATE_DEF)
            .expect("a duplicate-definition diagnostic");
        let repair = diag.repair.as_ref().expect("repair law");
        assert_eq!(repair.replacement, "", "the repair deletes the duplicate");
    }

    #[test]
    fn effects_in_contract_clauses_count_toward_the_row() {
        // A call in `requires`/`ensures` is evaluated when the contract is checked, so
        // its effects must not escape the declared row.
        let checked = check(
            "module m\n\
             fn net_op() uses { io.net } = ???\n\
             fn f() uses {} requires net_op() { 1 }",
        );
        assert!(
            checked
                .diagnostics
                .iter()
                .any(|d| d.code == codes::EFFECT_NOT_IN_ROW),
            "an effect performed by a contract must be caught: {:#?}",
            checked.diagnostics
        );

        // And an unannotated function infers them.
        let checked = check(
            "module m\n\
             fn net_op() uses { io.net } = ???\n\
             fn g() ensures net_op() { 1 }",
        );
        assert!(checked.effects_of("g").unwrap().contains("io.net"));
    }

    #[test]
    fn resuming_twice_is_rejected() {
        let checked = check(
            "module m
             fn g() uses { clock } { clock.now() }
             fn f() { handle g() { clock.now() -> resume(resume(1)) } }",
        );
        let diag = checked
            .diagnostics
            .iter()
            .find(|d| d.code == codes::CONTINUATION_NOT_AFFINE)
            .expect("a one-shot violation");
        assert!(diag.repair.is_some(), "repair law");
    }

    #[test]
    fn a_non_tail_resume_is_rejected() {
        let checked = check(
            "module m
             fn g() uses { clock } { clock.now() }
             fn f() { handle g() { clock.now() -> g(resume(1)) } }",
        );
        assert!(checked
            .diagnostics
            .iter()
            .any(|d| d.code == codes::RESUME_NOT_IN_TAIL_POSITION));
    }

    #[test]
    fn a_single_tail_resume_is_accepted() {
        let checked = check(
            "module m
             fn g() uses { clock } { clock.now() }
             fn f() { handle g() { clock.now() -> resume(1) } }",
        );
        assert!(
            !checked
                .diagnostics
                .iter()
                .any(|d| d.code == codes::CONTINUATION_NOT_AFFINE
                    || d.code == codes::RESUME_NOT_IN_TAIL_POSITION),
            "a well-formed handler must be accepted: {:#?}",
            checked.diagnostics
        );
    }

    #[test]
    fn reaching_past_a_grant_is_rejected_with_a_repair() {
        // The flagship's first beat: authority beyond what the code holds, refused at
        // compile time, with a machine-applicable fix.
        let checked = check(
            "module m
             capability Net { fn get(self, url: Url) -> R uses { io.net } }
             fn reach(url: Url) -> R uses { io.net } { raw(url) }
             fn raw(url: Url) -> R uses { io.net } = ???",
        );
        let diag = checked
            .diagnostics
            .iter()
            .find(|d| d.code == codes::CAPABILITY_EXCEEDS_GRANT)
            .expect("a W2107");
        let repair = diag.repair.as_ref().expect("repair law");
        assert!(
            repair.replacement.contains("Net"),
            "the repair names the capability that would authorize it: {repair:?}"
        );
    }

    #[test]
    fn holding_the_capability_is_accepted() {
        let checked = check(
            "module m
             capability Net { fn get(self, url: Url) -> R uses { io.net } }
             fn fetch(api: Net, url: Url) -> R uses { io.net } { api.get(url) }",
        );
        assert!(
            !checked
                .diagnostics
                .iter()
                .any(|d| d.code == codes::CAPABILITY_EXCEEDS_GRANT),
            "holding the authority must be accepted: {:#?}",
            checked.diagnostics
        );
    }

    #[test]
    fn a_reference_to_a_capability_still_counts_as_holding_it() {
        let checked = check(
            "module m
             capability Net { fn get(self, url: Url) -> R uses { io.net } }
             fn fetch(api: &Net, url: Url) -> R uses { io.net } { api.get(url) }",
        );
        assert!(!checked
            .diagnostics
            .iter()
            .any(|d| d.code == codes::CAPABILITY_EXCEEDS_GRANT));
    }

    #[test]
    fn mutual_recursion_converges() {
        // Neither annotated; the fixpoint must terminate and infer empty rows.
        let checked = check(
            "module m\n\
             fn ping() { pong() }\n\
             fn pong() { ping() }",
        );
        assert!(checked.effects_of("ping").unwrap().is_empty());
        assert!(checked.effects_of("pong").unwrap().is_empty());
    }

    // --- Effects performed directly, and through function values ----------------

    fn row(checked: &Checked, name: &str) -> Vec<String> {
        checked.effects_of(name).expect("function exists").to_vec()
    }

    fn widen_repairs(checked: &Checked) -> Vec<String> {
        checked
            .diagnostics
            .iter()
            .filter(|d| d.code == codes::EFFECT_NOT_IN_ROW)
            .map(|d| d.repair.as_ref().expect("repair law").replacement.clone())
            .collect()
    }

    #[test]
    fn an_ambient_operation_is_charged_to_the_body_that_performs_it() {
        let checked = check(
            "module m\n\
             fn shout() { io.print(\"hi\") }\n\
             fn roll() { random.next_int(6) + clock.now() }",
        );
        assert_eq!(row(&checked, "shout"), ["io.print"]);
        assert_eq!(row(&checked, "roll"), ["clock", "random"]);
    }

    #[test]
    fn a_pure_annotation_cannot_hide_a_direct_performance() {
        let checked = check("module m\nfn main() uses {} { io.print(\"x\") }");
        assert_eq!(widen_repairs(&checked), ["uses { io.print }"]);
    }

    #[test]
    fn an_inferred_row_flows_into_an_annotated_caller() {
        let checked = check(
            "module m\n\
             fn helper() { io.print(\"x\") }\n\
             fn main() uses {} { helper() }",
        );
        assert_eq!(widen_repairs(&checked), ["uses { io.print }"]);
    }

    #[test]
    fn a_function_passed_as_a_value_is_charged_where_it_is_named() {
        // `map` calls `shout`, but no call to `shout` is written: the reference is what
        // makes the value, so the reference is what gets charged.
        let checked = check(
            "module m\n\
             fn shout(x: Int) -> Int { io.print(\"x\") x }\n\
             fn each(xs: List) -> List uses {} { xs.map(shout) }",
        );
        assert_eq!(widen_repairs(&checked), ["uses { io.print }"]);
    }

    #[test]
    fn a_function_stored_in_a_local_is_charged_where_it_is_named() {
        let checked = check(
            "module m\n\
             fn roll() -> Int { random.next_int(6) }\n\
             fn main() uses {} { let f = roll\n f() }",
        );
        assert_eq!(widen_repairs(&checked), ["uses { random }"]);
    }

    #[test]
    fn a_local_that_shadows_a_function_or_an_effect_is_the_local() {
        let checked = check(
            "module m\n\
             fn roll() -> Int { random.next_int(6) }\n\
             fn f(roll: Int) -> Int { roll + 1 }\n\
             fn g(random: Map) { random.get(\"next_int\") }",
        );
        assert!(
            row(&checked, "f").is_empty(),
            "the parameter shadows `roll`"
        );
        assert!(
            row(&checked, "g").is_empty(),
            "the parameter shadows `random`"
        );
    }

    #[test]
    fn a_capability_operation_is_charged_with_the_effects_it_declares() {
        let src = "module m\n\
                   capability Net { fn get(self, url: Str) -> Str uses { io.net } }\n\
                   struct Ctx { net: Net }\n\
                   fn param(api: Net) { api.get(\"u\") }\n\
                   fn by_ref(api: &Net) { api.get(\"u\") }\n\
                   fn narrowed(api: Net) { let a = api.narrow(hosts: [\"h\"])\n a.get(\"u\") }\n\
                   fn field(ctx: Ctx) { ctx.net.get(\"u\") }\n\
                   fn list(xs: List) { xs.get(0) }";
        let checked = check(src);
        for name in ["param", "by_ref", "narrowed", "field"] {
            assert_eq!(row(&checked, name), ["io.net"], "`{name}`");
        }
        assert!(
            row(&checked, "list").is_empty(),
            "a list's `get` is not `Net.get`"
        );
    }

    #[test]
    fn an_operation_only_a_capability_has_is_charged_whatever_the_receiver() {
        // `fetch` is no built-in method's name, so whatever `x` is, only a capability
        // can answer it. `get` is a built-in's name too, and an unknown receiver's
        // `get` stays uncharged: the one blind spot, enforced by the broker instead.
        let checked = check(
            "module m\n\
             capability Web { fn fetch(self, url: Str) -> Str uses { io.net } }\n\
             fn a(x) { x.fetch(\"u\") }\n\
             fn b(x) { x.get(\"u\") }",
        );
        assert_eq!(row(&checked, "a"), ["io.net"]);
        assert!(row(&checked, "b").is_empty());
    }

    #[test]
    fn a_handler_clause_names_an_operation_without_performing_it() {
        let checked = check(
            "module m\n\
             fn roll() -> Int uses { random } { random.next_int(6) }\n\
             fn fixed() -> Int { handle roll() { random.next_int(n) -> resume(4) } }",
        );
        // `fixed` still carries `random` through the call: a `handle` does not yet
        // subtract what it discharges. What it must not do is add anything for the
        // clause `random.next_int(n)` itself.
        assert_eq!(row(&checked, "fixed"), ["random"]);
        let only_clause =
            check("module m\nfn f(g: Fn) { handle g() { clock.now() -> resume(0) } }");
        assert!(row(&only_clause, "f").is_empty());
    }
    #[test]
    fn a_function_literals_effects_are_charged_where_it_is_made() {
        let checked = check(
            "module m
             fn each(xs: List) -> List uses {} { xs.map(fn(x) { io.print(\"x\")
 x }) }",
        );
        assert_eq!(widen_repairs(&checked), ["uses { io.print }"]);
    }

    #[test]
    fn resume_inside_a_function_literal_is_not_a_tail_resume() {
        // A literal could be called after the arm is over, or more than once; resuming
        // from inside one would break the one-shot discipline (§9.3).
        let checked = check(
            "module m
             fn now() uses { clock } { clock.now() }
             fn f() { handle now() { clock.now() -> [1].map(fn(x) { resume(1) }) } }",
        );
        assert!(
            checked
                .diagnostics
                .iter()
                .any(|d| d.code == codes::RESUME_NOT_IN_TAIL_POSITION),
            "{:#?}",
            checked.diagnostics
        );
    }

    // --- The prelude's capabilities ------------------------------------------------

    fn exceeds_grant(checked: &Checked) -> Vec<(String, String)> {
        checked
            .diagnostics
            .iter()
            .filter(|d| d.code == codes::CAPABILITY_EXCEEDS_GRANT)
            .map(|d| {
                let repair = d.repair.as_ref().expect("repair law");
                (d.message.clone(), repair.replacement.clone())
            })
            .collect()
    }

    #[test]
    fn the_preludes_capabilities_govern_every_module() {
        // `io.net` is authority-governed whether or not the module declares anything:
        // there is no ambient network, so a function that claims the effect has to
        // hold the capability that performs it.
        let checked = check("module m\nfn f() uses { io.net } { g() }\nfn g() = ???");
        let found = exceeds_grant(&checked);
        assert_eq!(found.len(), 1, "{found:#?}");
        assert!(found[0].0.contains("`f` performs io.net"), "{found:#?}");
        assert_eq!(found[0].1, "net: Net");
    }

    #[test]
    fn prelude_capability_operations_are_charged_with_their_effects() {
        let checked = check(
            "module m\n\
             fn load(fs: Fs) { fs.read(\"a\") }\n\
             fn save(fs: Fs) { fs.write(\"a\", \"b\") }\n\
             fn look(fs: Fs) { [fs.exists(\"a\"), fs.list(\".\")] }\n\
             fn fetch(net: Net) { net.get(\"https://a.example\") }\n\
             fn send(net: &Net) { net.post(\"https://a.example\", \"body\") }\n\
             fn replace(net: Net) { net.put(\"https://a.example\", Map.new()) }\n\
             fn amend(net: Net) { net.patch(\"https://a.example\", [1]) }\n\
             fn remove(net: Net) { net.delete(\"https://a.example\") }\n\
             fn home() { env.get(\"HOME\") }",
        );
        assert_eq!(row(&checked, "load"), ["io.fs.read"]);
        assert_eq!(row(&checked, "save"), ["io.fs.write"]);
        assert_eq!(row(&checked, "look"), ["io.fs.read"]);
        assert_eq!(row(&checked, "fetch"), ["io.net"]);
        assert_eq!(row(&checked, "send"), ["io.net"]);
        for name in ["replace", "amend", "remove"] {
            assert_eq!(row(&checked, name), ["io.net"], "`{name}`");
        }
        assert_eq!(row(&checked, "home"), ["env"]);
        assert!(!checked.has_errors(), "{:#?}", checked.diagnostics);
    }

    #[test]
    fn a_row_shows_which_functions_call_a_model() {
        // `io.model` is charged where the call is made and carried to every caller, so
        // an auditor reading rows sees which code can ask a model anything.
        let checked = check(
            "module m\n\
             fn triage(model: Model, text: Str) { model.complete(text) }\n\
             fn fields(model: &Model, text: Str) { model.extract(text, Map.from([[\"title\", \"Str\"]])) }\n\
             fn budgeted(model: Model) { model.metered(tokens: 500).narrow(models: [\"anthropic/claude-haiku-5-5\"]) }\n\
             fn pipeline(root: RootCaps, text: Str) { triage(root.model, text) }\n\
             fn tidy(text: Str) { text.trim() }",
        );
        assert_eq!(row(&checked, "triage"), ["io.model"]);
        assert_eq!(row(&checked, "fields"), ["io.model"]);
        // Deriving a weaker capability asks no model anything.
        assert!(row(&checked, "budgeted").is_empty());
        assert_eq!(row(&checked, "pipeline"), ["io.model"]);
        assert!(row(&checked, "tidy").is_empty());
        assert!(!checked.has_errors(), "{:#?}", checked.diagnostics);

        // A row that leaves the effect out is wrong, and the repair widens it.
        let src = "module m\nfn triage(model: Model, text: Str) uses { io.print } { model.complete(text) }";
        let checked = check(src);
        let diag = checked
            .diagnostics
            .iter()
            .find(|d| d.code == codes::EFFECT_NOT_IN_ROW)
            .expect("W0201");
        assert!(diag.message.contains("io.model"), "{}", diag.message);
        let repair = diag.repair.as_ref().expect("repair law");
        assert_eq!(repair.replacement, "uses { io.model, io.print }");

        // And there is no ambient model: the effect needs the capability.
        let checked = check("module m\nfn triage(text: Str) uses { io.model } = ???");
        let found = exceeds_grant(&checked);
        assert_eq!(found.len(), 1, "{found:#?}");
        assert!(
            found[0].0.contains("`triage` performs io.model"),
            "{found:#?}"
        );
        assert_eq!(found[0].1, ", model: Model");
    }

    #[test]
    fn reading_and_writing_are_different_authority() {
        // A function holding `Fs` may read and write; one holding nothing may do
        // neither, and the repair names the capability, not the effect.
        let checked = check("module m\nfn save(path: Str) uses { io.fs.write } = ???");
        let found = exceeds_grant(&checked);
        assert!(found[0].0.contains("io.fs.write"), "{found:#?}");
        assert_eq!(found[0].1, ", fs: Fs");
    }

    #[test]
    fn an_untyped_parameter_used_as_a_capability_is_typed_by_the_repair() {
        // `api.post(…)` can only be a `Net`: no built-in has a `post`. The parameter is
        // already there and already passed by every caller; only its type is missing.
        let src = "module m\nfn send(api, body: Str) { api.post(\"https://a.example\", body) }";
        let checked = check(src);
        let diag = checked
            .diagnostics
            .iter()
            .find(|d| d.code == codes::CAPABILITY_EXCEEDS_GRANT)
            .expect("W2107");
        let repair = diag.repair.as_ref().expect("repair law");
        let (start, end) = (repair.span.start as usize, repair.span.end as usize);
        let fixed = format!("{}{}{}", &src[..start], repair.replacement, &src[end..]);
        assert!(fixed.contains("fn send(api: Net, body: Str)"), "{fixed}");
        assert!(!check(&fixed).has_errors(), "the repair converges");
    }

    #[test]
    fn a_record_holding_a_capability_holds_its_authority() {
        let checked = check(
            "module m\n\
             struct Ctx { net: Net, name: Str }\n\
             fn fetch(ctx: Ctx) { ctx.net.get(\"https://a.example\") }\n\
             fn main(root: RootCaps) { root.net.narrow(hosts: [\"a.example\"]).get(\"u\") }",
        );
        assert_eq!(row(&checked, "fetch"), ["io.net"]);
        assert_eq!(row(&checked, "main"), ["io.net"]);
        assert!(!checked.has_errors(), "{:#?}", checked.diagnostics);
    }

    #[test]
    fn a_modules_own_declaration_is_what_the_name_means_there() {
        // This module's `Net` has a `fetch` and no `get`, so `get` on it is not the
        // prelude's network operation and charges nothing.
        let checked = check(
            "module m\n\
             capability Net { fn fetch(self, url: Str) -> Str uses { clock } }\n\
             fn a(n: Net) { n.fetch(\"u\") }\n\
             fn b(n: Net) { n.get(\"u\") }",
        );
        assert_eq!(row(&checked, "a"), ["clock"]);
        assert!(row(&checked, "b").is_empty());
    }
}

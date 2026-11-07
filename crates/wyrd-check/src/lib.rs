//! The checker: minimal name resolution and effect inference (§9.3).
//!
//! Effects lead the trust model (§2.4): a function's type says *what it may attempt*.
//! This crate infers that row from a function's body and checks it against any
//! declared `uses` annotation. Per §9.3 effects are **inferred everywhere** and
//! annotations are authoritative only where written (public boundaries, holes).
//!
//! ## What M3 does, and its honest boundaries
//!
//! - **Name resolution** is *top-level only*: a symbol table over the module's own
//!   definitions, enough to resolve intra-module calls and to flag a duplicate
//!   definition. Locals, imports, and cross-module resolution come later.
//! - **Effect inference** propagates rows through **first-order intra-module calls**.
//!   An annotated function's declared row is authoritative for its callers; an
//!   unannotated function's row is the union of the rows of the module functions it
//!   calls, computed to a least fixpoint (so mutual recursion converges).
//! - **External / unresolved calls contribute no effects.** Without stdlib effect
//!   signatures or name resolution for imports, the row of `api.get(…)` is unknown;
//!   M3 treats it as empty. This is an **under-approximation**, stated plainly:
//!   sound effect *checking* of code that calls the outside world needs those
//!   signatures, which arrive with the standard library. What M3 checks soundly is
//!   the intra-module effect flow — including the flagship's "body exceeds its
//!   declared row" rejection, which is driven by a call to an annotated function.
//! - **Higher-order effect polymorphism** (a row variable for a function-typed
//!   parameter, §9.3) is not yet modelled — it needs types to identify which
//!   parameters are functions. Deferred.
//! - **Type inference/checking** proper is deferred for the same reason: it needs the
//!   type environment a standard library provides. M3 delivers the *effect* half of
//!   "types & effects", which is the mechanism that leads (§2.4).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::Serialize;
use wyrd_syntax::ast::{Block, Expr, FnBody, FnSig, HandlerArm, Item, Module, Path, Stmt, Type};
use wyrd_syntax::diagnostic::{codes, Diagnostic};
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
    Declared,
    Inferred,
}

/// A function's name and its effect row.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FnEffects {
    pub name: String,
    pub row: EffectRow,
    pub source: EffectSource,
}

/// The result of checking a module: each function's effect row, in source order,
/// plus every diagnostic produced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checked {
    pub functions: Vec<FnEffects>,
    pub diagnostics: Vec<Diagnostic>,
}

impl Checked {
    /// Whether any diagnostic was produced.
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

/// A function under analysis: its signature, declared row (if annotated), and the
/// names it calls in its body.
struct FnInfo<'a> {
    name: String,
    sig: &'a FnSig,
    declared: Option<EffectRow>,
    calls: Vec<String>,
}

/// Check a module: resolve top-level names, infer effect rows, and verify each
/// declared row covers its body.
#[must_use]
pub fn check_module(module: &Module) -> Checked {
    let mut diagnostics = Vec::new();
    let (fns, by_name) = build_symbols(module, &mut diagnostics);
    let inferred = infer_fixpoint(&fns, &by_name);
    check_declared_rows(&fns, &by_name, &inferred, &mut diagnostics);
    check_continuation_affinity(module, &mut diagnostics);
    check_capability_grants(module, &fns, &inferred, &mut diagnostics);
    let functions = collect_effects(&fns, &inferred);
    Checked {
        functions,
        diagnostics,
    }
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
    let mut handlers = Vec::new();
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
    for span in offenders {
        // If a tail `resume` also exists, the arm resumes twice; otherwise the work
        // after `resume` is simply unreachable. Both get a specific code.
        let (code, message, fix) = if tail_resume_span(body).is_some() {
            (
                codes::CONTINUATION_NOT_AFFINE,
                "a continuation may be resumed at most once (§9.3)",
                "keep a single `resume` in tail position",
            )
        } else {
            (
                codes::RESUME_NOT_IN_TAIL_POSITION,
                "`resume` must be the last thing a handler arm does",
                "move the `resume` call into tail position",
            )
        };
        diagnostics.push(Diagnostic::error(code, message, span).with_repair(fix, span, "resume"));
    }
}

/// The span of a tail-position `resume(…)` call, if the expression ends in one.
fn tail_resume_span(expr: &Expr) -> Option<wyrd_syntax::Span> {
    match expr {
        Expr::Call { callee, span, .. } => match callee.as_ref() {
            Expr::Name { ident, .. } if ident.text == "resume" => Some(*span),
            _ => None,
        },
        // A block's tail is its value position.
        Expr::Match { arms, .. } => arms.iter().find_map(|a| tail_resume_span(&a.body)),
        Expr::Handle { body, .. } => tail_resume_span(body),
        _ => None,
    }
}

/// Collect the spans of every `resume` call that is *not* in tail position.
fn collect_non_tail_resumes(expr: &Expr, out: &mut Vec<wyrd_syntax::Span>) {
    match expr {
        // In a call, the arguments are non-tail; the callee position is the tail only
        // when it is the `resume` itself (handled by `tail_resume_span`).
        Expr::Call { callee, args, .. } => {
            let is_resume =
                matches!(callee.as_ref(), Expr::Name { ident, .. } if ident.text == "resume");
            if !is_resume {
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
        Expr::Handle { body, arms, .. } => {
            collect_non_tail_resumes(body, out);
            // A nested handler's arms are checked in their own right.
            let _ = arms;
        }
        // Anything else has no tail position of its own: a `resume` inside it is
        // necessarily consumed as a value, which one-shot semantics cannot express.
        other => collect_resumes_anywhere(other, out),
    }
}

/// Collect the spans of every `resume` call anywhere in an expression.
fn collect_resumes_anywhere(expr: &Expr, out: &mut Vec<wyrd_syntax::Span>) {
    match expr {
        Expr::Call { callee, args, span } => {
            if matches!(callee.as_ref(), Expr::Name { ident, .. } if ident.text == "resume") {
                out.push(*span);
            } else {
                collect_resumes_anywhere(callee, out);
            }
            for arg in args {
                collect_resumes_anywhere(&arg.value, out);
            }
        }
        Expr::Field { base, .. } => collect_resumes_anywhere(base, out),
        Expr::Unary { expr, .. } | Expr::Try { expr, .. } => collect_resumes_anywhere(expr, out),
        Expr::Binary { lhs, rhs, .. } => {
            collect_resumes_anywhere(lhs, out);
            collect_resumes_anywhere(rhs, out);
        }
        Expr::List { elems, .. } => {
            for e in elems {
                collect_resumes_anywhere(e, out);
            }
        }
        Expr::Match {
            scrutinee, arms, ..
        } => {
            collect_resumes_anywhere(scrutinee, out);
            for arm in arms {
                collect_resumes_anywhere(&arm.body, out);
            }
        }
        Expr::Handle { body, .. } => collect_resumes_anywhere(body, out),
        Expr::Lit { .. } | Expr::Name { .. } | Expr::Error { .. } => {}
    }
}

/// Gather every handler arm appearing in a block.
fn collect_block_handlers(block: &Block, out: &mut Vec<HandlerArm>) {
    for stmt in &block.stmts {
        match stmt {
            Stmt::Let { value, .. } | Stmt::Expr { expr: value, .. } => {
                collect_handlers(value, out);
            }
        }
    }
    if let Some(tail) = &block.tail {
        collect_handlers(tail, out);
    }
}

/// Gather every handler arm appearing in an expression (including nested handlers).
fn collect_handlers(expr: &Expr, out: &mut Vec<HandlerArm>) {
    match expr {
        Expr::Handle { body, arms, .. } => {
            collect_handlers(body, out);
            for arm in arms {
                out.push(arm.clone());
                collect_handlers(&arm.body, out);
            }
        }
        Expr::Call { callee, args, .. } => {
            collect_handlers(callee, out);
            for arg in args {
                collect_handlers(&arg.value, out);
            }
        }
        Expr::Field { base, .. } => collect_handlers(base, out),
        Expr::Unary { expr, .. } | Expr::Try { expr, .. } => collect_handlers(expr, out),
        Expr::Binary { lhs, rhs, .. } => {
            collect_handlers(lhs, out);
            collect_handlers(rhs, out);
        }
        Expr::List { elems, .. } => {
            for e in elems {
                collect_handlers(e, out);
            }
        }
        Expr::Match {
            scrutinee, arms, ..
        } => {
            collect_handlers(scrutinee, out);
            for arm in arms {
                collect_handlers(&arm.body, out);
            }
        }
        Expr::Lit { .. } | Expr::Name { .. } | Expr::Error { .. } => {}
    }
}

// --- Capabilities: authority as a value (§9.4) ------------------------------------
//
// Effects say what code *may attempt*; capabilities bound what an execution *may
// actually do*. The static half of that interlock is decidable and cheap: a function
// that performs an authority-governed effect must **hold** a capability authorizing
// it, and a capability is held only by being passed in as an argument. There is no
// ambient authority to fall back on, so "reaching past your grant" is visible in the
// signature.
//
// Scope, stated plainly: this checks *possession*, not attenuation. Whether a held
// `Net` is narrow enough for a particular host is a property of the runtime value, and
// is enforced by the broker at the operation (see `wyrd-eval`). Deciding that
// statically would need the capability's narrowing to be tracked in its type, which
// this milestone does not attempt.
//
// Only effects some declared capability governs are checked. With no capability
// declarations in scope, nothing is authority-governed and nothing is flagged — the
// same "no stdlib yet" boundary the effect rows carry.

/// Which effects each declared capability authorizes, from its operations' `uses`.
fn capability_authority(module: &Module) -> BTreeMap<String, BTreeSet<String>> {
    let mut out = BTreeMap::new();
    for item in &module.items {
        if let Item::Capability {
            name, operations, ..
        } = item
        {
            let effects: BTreeSet<String> = operations
                .iter()
                .flat_map(|op| op.uses.iter().map(Path::dotted))
                .collect();
            out.insert(name.text.clone(), effects);
        }
    }
    out
}

/// The capability named by a parameter's type, looking through `&` / `&mut`.
fn capability_of_type(ty: &Type, caps: &BTreeMap<String, BTreeSet<String>>) -> Option<String> {
    match ty {
        Type::Named { path, .. } => {
            let name = path.dotted();
            caps.contains_key(&name).then_some(name)
        }
        Type::Ref { inner, .. } => capability_of_type(inner, caps),
    }
}

/// Reject any function performing an authority-governed effect it holds no capability
/// for — the flagship's first beat (`W2107`), with a repair that adds the parameter.
fn check_capability_grants(
    module: &Module,
    fns: &[FnInfo],
    inferred: &[EffectRow],
    diagnostics: &mut Vec<Diagnostic>,
) {
    let caps = capability_authority(module);
    if caps.is_empty() {
        return; // nothing is authority-governed in this module
    }
    // An effect is governed if some capability in scope authorizes it.
    let governed: BTreeSet<&String> = caps.values().flatten().collect();

    for (i, info) in fns.iter().enumerate() {
        // Capabilities this function holds, and the effects they authorize.
        let mut held_names = Vec::new();
        let mut authorized: BTreeSet<String> = BTreeSet::new();
        for param in &info.sig.params {
            if let Some(cap) = param.ty.as_ref().and_then(|t| capability_of_type(t, &caps)) {
                if let Some(effects) = caps.get(&cap) {
                    authorized.extend(effects.iter().cloned());
                }
                held_names.push(cap);
            }
        }

        let row = row_of(fns, inferred, i);
        let mut missing: Vec<&String> = row
            .to_vec()
            .iter()
            .filter(|e| governed.contains(e) && !authorized.contains(*e))
            .map(|e| governed.get(e).copied().expect("checked above"))
            .collect();
        missing.sort();
        missing.dedup();
        if missing.is_empty() {
            continue;
        }

        // Name a capability that would authorize the first missing effect, so the
        // repair is a concrete edit rather than an instruction to go read the docs.
        let needed = missing[0];
        let Some(cap_name) = caps
            .iter()
            .find(|(_, effects)| effects.contains(needed.as_str()))
            .map(|(name, _)| name.clone())
        else {
            continue;
        };
        let param = format!("{}: {cap_name}", cap_name.to_lowercase());
        let insertion = Span::new(
            info.sig.params_close.start as usize,
            info.sig.params_close.start as usize,
        );
        let replacement = if info.sig.params.is_empty() {
            param.clone()
        } else {
            format!(", {param}")
        };
        let held = if held_names.is_empty() {
            "no capability".to_string()
        } else {
            format!("only {}", held_names.join(", "))
        };
        let missing_list: Vec<&str> = missing.iter().map(|s| s.as_str()).collect();

        diagnostics.push(
            Diagnostic::error(
                codes::CAPABILITY_EXCEEDS_GRANT,
                format!(
                    "`{}` performs {} but holds {} authorizing it",
                    info.name,
                    missing_list.join(", "),
                    held
                ),
                info.sig.span,
            )
            .with_repair(
                format!("grant the authority explicitly: add `{param}` as a parameter"),
                insertion,
                replacement,
            ),
        );
    }
}

/// Build the top-level symbol table, flagging duplicate definitions (first wins).
fn build_symbols<'a>(
    module: &'a Module,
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
            let mut calls = Vec::new();
            if let FnBody::Block { block } = body {
                collect_block_calls(block, &mut calls);
            }
            // Contract clauses are part of the definition and are *evaluated* when
            // checked, so a call in a `requires`/`ensures` performs its effects just as
            // a call in the body does. Walking them keeps the row from under-reporting
            // (§6.4) — an effect that escapes the row is exactly what W0201 exists to
            // catch, and silence here would be a false "declared pure".
            for contract in sig.requires.iter().chain(&sig.ensures) {
                collect_calls(contract, &mut calls);
            }
            by_name.insert(name.to_string(), fns.len());
            fns.push(FnInfo {
                name: name.to_string(),
                sig,
                declared,
                calls,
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

/// The union of the rows of the module functions a body calls.
fn body_effects(
    fns: &[FnInfo],
    by_name: &HashMap<String, usize>,
    inferred: &[EffectRow],
    i: usize,
) -> EffectRow {
    let mut row = EffectRow::new();
    for callee in &fns[i].calls {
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

// --- Call collection ------------------------------------------------------------

fn collect_block_calls(block: &Block, out: &mut Vec<String>) {
    for stmt in &block.stmts {
        match stmt {
            Stmt::Let { value, .. } => collect_calls(value, out),
            Stmt::Expr { expr, .. } => collect_calls(expr, out),
        }
    }
    if let Some(tail) = &block.tail {
        collect_calls(tail, out);
    }
}

/// Collect the names of directly-called functions in an expression. A "direct call"
/// is `name(args)` where the callee is a bare identifier; method calls (`x.get(…)`)
/// have a field callee and are not resolved here.
fn collect_calls(expr: &Expr, out: &mut Vec<String>) {
    match expr {
        Expr::Call { callee, args, .. } => {
            if let Expr::Name { ident, .. } = callee.as_ref() {
                out.push(ident.text.clone());
            }
            collect_calls(callee, out);
            for arg in args {
                collect_calls(&arg.value, out);
            }
        }
        // A `handle` *discharges* the effects its arms answer, but M4 does not yet
        // subtract them from the row: the arms' own bodies can perform effects, and
        // deciding what is discharged needs the effect signatures a stdlib provides.
        // Both sides are walked, which keeps the row an over-approximation here —
        // the safe direction for a check that rejects.
        Expr::Handle { body, arms, .. } => {
            collect_calls(body, out);
            for arm in arms {
                collect_calls(&arm.body, out);
            }
        }
        Expr::Field { base, .. } => collect_calls(base, out),
        Expr::Unary { expr, .. } | Expr::Try { expr, .. } => collect_calls(expr, out),
        Expr::Binary { lhs, rhs, .. } => {
            collect_calls(lhs, out);
            collect_calls(rhs, out);
        }
        Expr::List { elems, .. } => {
            for e in elems {
                collect_calls(e, out);
            }
        }
        Expr::Match {
            scrutinee, arms, ..
        } => {
            collect_calls(scrutinee, out);
            for arm in arms {
                collect_calls(&arm.body, out);
            }
        }
        Expr::Lit { .. } | Expr::Name { .. } | Expr::Error { .. } => {}
    }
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
             fn net_op() uses { io.net } = ???\n\
             fn f() uses { io.net, clock } { net_op() }",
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
    fn without_capability_declarations_nothing_is_authority_governed() {
        // No capabilities in scope means no effect is governed, so the check must stay
        // silent rather than inventing requirements it cannot justify.
        let checked = check(
            "module m
fn f() uses { io.net } { g() }
fn g() = ???",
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
}

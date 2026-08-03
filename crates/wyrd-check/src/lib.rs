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

use std::collections::{BTreeSet, HashMap};

use serde::Serialize;
use wyrd_syntax::ast::{Block, Expr, FnBody, FnSig, Item, Module, Path, Stmt};
use wyrd_syntax::diagnostic::{codes, Diagnostic};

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
    let functions = collect_effects(&fns, &inferred);
    Checked {
        functions,
        diagnostics,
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

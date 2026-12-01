//! **`WyrdBench` v0** — the learnability harness (§7.1, gates G1 and G9).
//!
//! The design makes learnability a *measured, gated* property rather than a hope, and
//! names two numbers. This crate measures what a compiler alone can establish, and is
//! deliberately explicit about which of the two that is.
//!
//! ## What v0 measures
//!
//! - **`repair_coverage` (G9).** The fraction of emitted diagnostics that carry a
//!   machine-applicable repair. This is the repair law (§6.3) turned into a number:
//!   "a diagnostic that reports a violation without a suggested edit is a bug." It is
//!   directly computable and needs nothing but the compiler.
//! - **`repair_convergence`.** The fraction of broken tasks that reach a clean compile
//!   when the compiler's **own** repairs are applied mechanically, one per round. This
//!   is the *precondition* for G1: if applying the compiler's suggested fix does not
//!   converge, no model driven by those diagnostics will either. It measures the
//!   quality of the feedback signal, independent of any model.
//!
//! ## What v0 does **not** measure, stated plainly
//!
//! It does **not** produce a convergence-under-repair number for a model — §7.1's
//! headline metric, gated by G1. That requires a frontier model in the loop, sampling
//! solutions and revising from diagnostics — `bench/learnability.wy` (M13) is that
//! measurement — and it cannot be simulated by applying the compiler's own fixes to
//! itself. Reporting this harness's
//! output as a learnability score for a model would be exactly the blurred claim
//! §11.1 and §15.4 forbid, so the report says so in its own payload.
//!
//! What it *is* good for: these two numbers move first. A repair the compiler cannot
//! suggest is a repair a model cannot be handed, so G9 and convergence bound G1 from
//! below — and they regress loudly, in CI, without an inference budget.

pub mod tasks;

use serde::Serialize;
use wyrd_syntax::diagnostic::Diagnostic;
use wyrd_syntax::parse;

pub use tasks::{Category, Task, TASKS};

/// The published floor for diagnostics-with-repair coverage (§18, G9).
///
/// Set from what the toolchain actually achieves, not from an aspiration; the point of
/// a floor is that it fails the build when coverage regresses. Raise it as gaps close.
pub const REPAIR_COVERAGE_FLOOR: f64 = 0.80;

/// The number of repair rounds a task is allowed before it counts as unconverged.
///
/// Matches the largest of the N reporting points §7.1 publishes against (1, 3, 5).
pub const MAX_ROUNDS: usize = 5;

/// Every diagnostic a source produces — lexical, syntactic, and checker.
///
/// A parse failure that left a gap short-circuits the checker: rows computed over a
/// partial tree are not meaningful, and reporting them would imply a check that did
/// not happen. A habit read as the Wyrd form it means leaves the tree whole, and is
/// checked with it ([`wyrd_syntax::Parsed::is_whole`]).
#[must_use]
pub fn diagnose(source: &str) -> Vec<Diagnostic> {
    let parsed = parse(source);
    if !parsed.is_whole() {
        return parsed.diagnostics;
    }
    let mut found = parsed.diagnostics;
    found.extend(wyrd_check::check_module(&parsed.module).diagnostics);
    found.sort_by_key(|d| (d.span.start, d.span.end));
    found
}

/// What `main` gives back when `source` runs as `wyrd.run` runs it: checked, then run
/// with nothing granted, seed 0, the virtual clock, and a bounded number of steps. The
/// value as text, or the runtime error that stopped it.
///
/// # Errors
///
/// The runtime error that stopped `main`.
pub fn run_main(source: &str) -> Result<String, wyrd_eval::RuntimeError> {
    let parsed = parse(source);
    let checked = wyrd_check::check_module(&parsed.module);
    let config = wyrd_eval::RunConfig {
        step_limit: 1_000_000,
        effect_bound: checked
            .effects_of("main")
            .map(|row| row.to_vec().into_iter().collect()),
        ..wyrd_eval::RunConfig::default()
    };
    wyrd_eval::run_in_world(&parsed.module, "main", config, &mut wyrd_eval::NoWorld)
        .map(|run| run.value.to_string())
}

/// What `source` still gets wrong as `task`: its diagnostics, and — for a task that
/// states what `main` returns — once it checks, the runtime's diagnostic if `main` stops.
#[must_use]
pub fn diagnose_task(task: &Task, source: &str) -> Vec<Diagnostic> {
    let found = diagnose(source);
    if !found.is_empty() || task.expected.is_none() {
        return found;
    }
    match run_main(source) {
        Err(failure) => vec![failure.diagnostic()],
        Ok(_) => Vec::new(),
    }
}

/// Whether `source` is done as `task`: nothing to report, and `main` returns what the
/// task expects, where it states that.
fn done(task: &Task, source: &str, current: &[Diagnostic]) -> bool {
    current.is_empty()
        && task
            .expected
            .is_none_or(|expected| run_main(source).is_ok_and(|value| value == expected))
}

/// Apply a repair to `source`, returning the edited text.
///
/// This is the whole point of "machine-applicable": a repair is a span plus a
/// replacement, so applying one is a splice — no heuristics, no parsing of prose.
#[must_use]
pub fn apply_repair(source: &str, repair: &wyrd_syntax::Repair) -> String {
    let start = repair.span.start as usize;
    let end = repair.span.end as usize;
    if start > end || end > source.len() {
        return source.to_string();
    }
    // Splice on char boundaries only; a bad span must not panic mid-benchmark.
    if !source.is_char_boundary(start) || !source.is_char_boundary(end) {
        return source.to_string();
    }
    let mut out = String::with_capacity(source.len() + repair.replacement.len());
    out.push_str(&source[..start]);
    out.push_str(&repair.replacement);
    out.push_str(&source[end..]);
    out
}

/// How one task fared.
#[derive(Clone, Debug, Serialize)]
pub struct TaskOutcome {
    /// The task's name.
    pub name: &'static str,
    /// What kind of defect it holds.
    pub category: Category,
    /// What a solver has to notice, in one line.
    pub description: &'static str,
    /// Diagnostics before any repair was applied.
    pub initial_diagnostics: usize,
    /// How many of those carried a machine-applicable repair.
    pub initial_with_repair: usize,
    /// Repair rounds actually performed.
    pub rounds: usize,
    /// Whether the task reached zero diagnostics within [`MAX_ROUNDS`].
    pub converged: bool,
    /// Diagnostic codes seen in the first round, in order.
    pub codes: Vec<String>,
}

/// The whole benchmark run.
#[derive(Clone, Debug, Serialize)]
pub struct BenchReport {
    /// The report's schema.
    pub schema: &'static str,
    /// How each task fared, in the task set's order.
    pub tasks: Vec<TaskOutcome>,
    /// Total diagnostics observed across every round of every task.
    pub diagnostics_total: usize,
    /// How many of those carried a repair.
    pub diagnostics_with_repair: usize,
    /// `diagnostics_with_repair / diagnostics_total` (G9).
    pub repair_coverage: f64,
    /// The published floor this run is checked against.
    pub repair_coverage_floor: f64,
    /// Broken tasks that reached a clean compile by applying the compiler's own
    /// repairs, over broken tasks attempted.
    pub repair_convergence: f64,
    /// Tasks that converged, over all tasks (controls included).
    pub converged: usize,
    /// Tasks in the set.
    pub total: usize,
    /// Stated in the artifact itself so a reader cannot mistake it for G1.
    pub measures: &'static str,
    /// What the run does not measure, stated beside what it does.
    pub does_not_measure: &'static str,
}

impl BenchReport {
    /// Whether repair coverage meets the published floor (§18, G9).
    #[must_use]
    pub fn meets_floor(&self) -> bool {
        self.repair_coverage >= self.repair_coverage_floor
    }
}

/// Drive one task: apply the compiler's own repairs, one per round, until the source
/// is clean, no repair is offered, or [`MAX_ROUNDS`] is spent.
///
/// One repair per round is deliberate — applying several at once would invalidate the
/// spans of the rest, and it mirrors the shape of a real agent loop.
///
/// Returns the outcome plus the diagnostics seen and repairs offered across all
/// rounds, which the caller folds into the coverage number.
#[must_use]
pub fn run_task(task: &Task) -> (TaskOutcome, usize, usize) {
    let mut source = task.source.to_string();
    let first = diagnose_task(task, &source);
    let initial_diagnostics = first.len();
    let initial_with_repair = first.iter().filter(|d| d.repair.is_some()).count();
    let codes: Vec<String> = first.iter().map(|d| d.code.to_string()).collect();

    let mut seen_total = initial_diagnostics;
    let mut seen_with_repair = initial_with_repair;
    let mut current = first;
    let mut rounds = 0;

    while !current.is_empty() && rounds < MAX_ROUNDS {
        let Some(repair) = current.iter().find_map(|d| d.repair.as_ref()) else {
            break; // nothing mechanically applicable — the loop cannot proceed
        };
        let next_source = apply_repair(&source, repair);
        if next_source == source {
            break; // a no-op repair would spin forever
        }
        source = next_source;
        rounds += 1;
        current = diagnose_task(task, &source);
        seen_total += current.len();
        seen_with_repair += current.iter().filter(|d| d.repair.is_some()).count();
    }

    let outcome = TaskOutcome {
        name: task.name,
        category: task.category,
        description: task.description,
        initial_diagnostics,
        initial_with_repair,
        rounds,
        converged: done(task, &source, &current),
        codes,
    };
    (outcome, seen_total, seen_with_repair)
}

/// Run the whole task set.
#[must_use]
pub fn run_bench() -> BenchReport {
    let mut tasks = Vec::with_capacity(TASKS.len());
    let mut diagnostics_total = 0;
    let mut diagnostics_with_repair = 0;

    for task in TASKS {
        let (outcome, total, with_repair) = run_task(task);
        diagnostics_total += total;
        diagnostics_with_repair += with_repair;
        tasks.push(outcome);
    }

    // Coverage is over diagnostics actually emitted; a run with none is vacuously
    // covered rather than a division by zero.
    #[allow(clippy::cast_precision_loss)]
    let repair_coverage = if diagnostics_total == 0 {
        1.0
    } else {
        diagnostics_with_repair as f64 / diagnostics_total as f64
    };

    // Convergence is scored over *broken* tasks: a control that starts clean says
    // nothing about whether repairs work.
    let broken: Vec<_> = tasks
        .iter()
        .filter(|t| t.category != Category::Control)
        .collect();
    let broken_converged = broken.iter().filter(|t| t.converged).count();
    #[allow(clippy::cast_precision_loss)]
    let repair_convergence = if broken.is_empty() {
        1.0
    } else {
        broken_converged as f64 / broken.len() as f64
    };

    let converged = tasks.iter().filter(|t| t.converged).count();
    let total = tasks.len();

    BenchReport {
        schema: "wyrd.bench.v0",
        tasks,
        diagnostics_total,
        diagnostics_with_repair,
        repair_coverage,
        repair_coverage_floor: REPAIR_COVERAGE_FLOOR,
        repair_convergence,
        converged,
        total,
        measures: "diagnostics-with-repair coverage (G9), and whether applying the \
                   compiler's own repairs converges - the precondition for G1",
        does_not_measure: "convergence-under-repair for a model (7.1, G1): that needs \
                           a frontier model in the loop - bench/learnability.wy (M13)",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_control_task_is_clean_and_untouched() {
        let control = TASKS
            .iter()
            .find(|t| t.category == Category::Control)
            .expect("a control task");
        let (outcome, _, _) = run_task(control);
        assert_eq!(outcome.initial_diagnostics, 0, "control must start clean");
        assert_eq!(outcome.rounds, 0, "no repair should be applied to it");
        assert!(outcome.converged);
    }

    #[test]
    fn every_broken_task_actually_reports_something() {
        for task in TASKS.iter().filter(|t| t.category != Category::Control) {
            let (outcome, _, _) = run_task(task);
            assert!(
                outcome.initial_diagnostics > 0,
                "`{}` is meant to be broken but reported nothing",
                task.name
            );
        }
    }

    #[test]
    fn applying_a_repair_is_a_pure_splice() {
        let source = "module m\nstruct S { a: T ";
        let diags = diagnose(source);
        let repair = diags
            .iter()
            .find_map(|d| d.repair.as_ref())
            .expect("the missing brace carries a repair");
        let fixed = apply_repair(source, repair);
        assert_ne!(fixed, source);
        assert!(diagnose(&fixed).len() < diags.len(), "it should help");
    }

    #[test]
    fn a_habit_and_a_misnamed_method_are_reported_in_the_same_round() {
        // Cold G1, word-counts, round 1: `let mut` (the parser) and
        // `split_whitespace` (the checker) used to take a round each.
        let found = diagnose(
            "module m\nfn f(text: Str) -> List {\n    let mut words = text.split_whitespace()\n    words\n}",
        );
        let codes: Vec<&str> = found.iter().map(|d| d.code).collect();
        assert_eq!(codes, ["W0104", "W0208"], "{found:#?}");
    }

    #[test]
    fn the_run_is_deterministic() {
        let a = run_bench();
        let b = run_bench();
        assert!((a.repair_coverage - b.repair_coverage).abs() < f64::EPSILON);
        assert_eq!(a.converged, b.converged);
    }
}

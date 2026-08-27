//! The G9 gate, run as an ordinary test so a regression fails the build.
//!
//! §18 makes diagnostics-with-repair coverage a *gated* property with a published
//! floor, not a dashboard number. Wiring it here means a change that drops a repair
//! breaks CI in the same breath as a broken test — which is the only way a floor
//! stays meaningful.

use wyrd_bench::{run_bench, Category, MAX_ROUNDS, REPAIR_COVERAGE_FLOOR};

#[test]
fn repair_coverage_meets_the_published_floor() {
    let report = run_bench();
    assert!(
        report.meets_floor(),
        "repair coverage {:.1}% is below the published floor of {:.0}% \
         ({}/{} diagnostics carry a repair) — per the repair law (§6.3) a diagnostic \
         without a suggested edit is a bug, not a style shortfall",
        report.repair_coverage * 100.0,
        REPAIR_COVERAGE_FLOOR * 100.0,
        report.diagnostics_with_repair,
        report.diagnostics_total,
    );
}

#[test]
fn every_broken_task_converges_from_the_compilers_own_repairs() {
    // The precondition for G1: if mechanically applying the compiler's suggestion does
    // not reach a clean compile, a model driven by the same diagnostics cannot either.
    let report = run_bench();
    let stuck: Vec<_> = report
        .tasks
        .iter()
        .filter(|t| t.category != Category::Control && !t.converged)
        .map(|t| format!("{} (codes {:?}, {} rounds)", t.name, t.codes, t.rounds))
        .collect();
    assert!(
        stuck.is_empty(),
        "these tasks did not converge within {MAX_ROUNDS} repair rounds: {stuck:#?}"
    );
}

#[test]
fn the_report_states_what_it_does_not_measure() {
    // The honesty requirement (§11.1, §15.4) applies to the benchmark artifact too:
    // this harness must never be read as a model learnability number.
    let report = run_bench();
    assert!(
        report.does_not_measure.contains("G1"),
        "the report must disclaim the metric it does not produce"
    );
    assert_eq!(report.schema, "wyrd.bench.v0");
}

#[test]
fn a_control_task_is_present_so_the_harness_can_be_wrong() {
    // Without a program that starts clean, a harness that reported "converged" for
    // everything would look identical to a correct one.
    assert!(
        run_bench()
            .tasks
            .iter()
            .any(|t| t.category == Category::Control),
        "the task set needs at least one already-correct control"
    );
}

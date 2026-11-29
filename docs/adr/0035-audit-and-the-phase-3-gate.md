# 35. `wyrd audit`, and the Phase 3 gate

- **Status:** Accepted
- **Date:** 2026-11-29

## Context

The design asks for one artifact a person reads before code runs (§16.1): the ceiling
of what it can ever be granted, and the obligation report of what its checked surface
is, rendered together by `wyrd audit`. Each part exists on its own. `wyrd effects` gives
a module's rows, `wyrd verify` the obligation report (M25), `wyrd authors` who wrote
each definition an entry point reaches (M10), and a refused run names the grants it
lacks (M8). Policies say what a deployment allows (M29, ADR-0034). Nothing renders them
together for one entry point, and nothing answers "would this run start under these
grants?" without starting it.

The phase's gate (§17) is *structural checks total across stdlib; T0 overhead within
budget*. G3 puts the budget at "low single-digit percent on an I/O-bound agent
workload" (§18).

## Decision

**`wyrd audit <file>` renders, for one entry point, what it can ever do and what it
takes, everything it reaches and who wrote it, what the checker held it to, and, under
the grants and policies given, whether a run of it would start. It runs nothing and
reaches nothing (`wyrd.audit.v0`).**

- **The ceiling.** The entry point's effect row, declared or inferred, is the most a
  run of it can perform: the interpreter stops any effect outside it. Each capability
  it takes is listed with the grant that supplies it and the grants the program's own
  text names, and so is a `Principal` it takes. The capabilities the module declares
  are listed with their operations, and with the arguments the operator can narrow
  them by.
- **What it reaches.** Each definition the entry point reaches, as `wyrd authors` finds
  them, with its kind, hash, and row. With `--store`, each is shown with its author, or
  as not on the record.
- **What the checker held it to.** The obligation report of the definitions it
  reaches, as `wyrd verify` states it: each class at its grade, every site left to run
  time, the contracts and what their property tests found. Nothing is called proved.
- **Under the grants given.** With `--grant`, `--as`, and `--policy`, as a run would
  take them: the capabilities still ungranted, and each policy refusal of the run
  before it starts, with the same repair the run would give. The audit says whether the
  run would start. With no grant given, it says what every run needs: nothing is
  granted by default.
- **The policies.** Each rule of each policy named, and what it does to this entry
  point: a `deny effect` its row holds refuses it outright, or when its `when` holds;
  a `require` is held against the grants; a `deny admit` is for admissions.
- **What is not in the language yet.** The design has `wyrd audit` enumerate every
  `unsafe` block and every foreign declaration an entry point reaches (§9.10, §12.2).
  The language has neither, and the audit says so.
- **Exit codes.** 0 for an audit. 1 when the module does not check, when the entry
  point is not defined, or when, under the grants and policies given, the run would be
  refused before it starts: so an audit can gate a deployment.

**The Phase 3 gate is measured on what the project ships, and held by a test.**

- **Wyrd's standard library is its prelude**, built into the toolchain: the functions,
  methods, ambient operations, and capability operations every program can call. Its
  structural surface is its table of signatures. Every row carries a signature and an
  effect classification, the checker reads programs against that table, and
  `wyrd-eval/tests/signatures.rs` holds every signature to what the interpreter does.
  The gate's test counts the rows and requires every one to have both.
- **The libraries written in Wyrd**, Reeve's tool library and its planner, are held
  total: every structural class with no site left to run time, and every `match`
  decided.
- **Every other Wyrd module the repository ships** is reported, not gated. Its sites
  left to run time are pinned by name, so the published number changes only on
  purpose.
- **T0's overhead** is G3 as M28 measured it on Reeve's workload, reading the real
  GitHub API: the median round 0.020% of its run, the worst 0.079%, and all twenty
  rounds together 0.025%, against a budget of low single-digit percent. The gate's test
  holds the recorded measurement under 1%. The ledger's own benchmark is run again on
  this build, to show it has not moved.

## Alternatives considered

- **Extending `wyrd verify` with the ceiling.** `verify` answers what was checked, for
  every definition of a module. An audit answers what one entry point may do and
  whether it may start. They are read by different people for different decisions, and
  `verify`'s report keeps its shape (`wyrd.verify.v0`).
- **A package manifest first** (§16.1's `[capabilities]` table). There are no packages
  yet. The ceiling an audit renders is the one a manifest would state, read off the
  code, and a manifest can be checked against it when packages come.
- **Gating every module in the repository.** The examples include the design's own
  north-star program, which calls methods its sketch names and no type has (three
  sites, kept on purpose), and the G1 harness, whose one site is the effect row's
  known static blind spot. The harness is frozen with the published measurements. A
  gate that required these to be zero would mean rewriting the design's example and a
  measured artifact to pass a test. Reporting them by name is the honest grade.
- **Measuring T0 again live.** M28's measurement was on this code, two milestones ago;
  the ledger has not changed since. The live measurement spends real GitHub requests
  for a number the benchmark shows to be unchanged.

## Consequences

- One command says, before anything runs, what a program can do, what it needs, what
  was checked, who wrote it, and whether it would start under a deployment's grants and
  policies.
- The Phase 3 gate is met, at the scope above, and a test holds it.
- **What it is not.**
  - Not a package manifest, and nothing is installed.
  - The ceiling is the entry point's row and parameters, not a bound on what a
    capability's narrowing allows; that is what the grants say.
  - Authorship is only for what came through `wyrd admit`.
  - An audit judges the grants and policies given, not every deployment there could be.

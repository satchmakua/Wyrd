# 28. Property tests for contracts

- **Status:** Accepted
- **Date:** 2026-11-24

## Context

§11.1 sorts contract obligations into three classes. The deep class covers functional
correctness and anything nonlinear or floating-point, and it is discharged by "property
tests with shrinking; runtime checks; optional external proof". The flagship report the
design aims at says *"deep: 1 property-tested at 10⁵ cases, 0 failures"*, and never
"proved".

Until now nothing ran a contract. `requires` and `ensures` parsed, the checker resolved
their names and charged their effects, and the obligation report (M25, ADR-0026) listed
each clause with its tier as `stated`. The interpreter never evaluated one, during a run
or anywhere else. A contract was a comment the hash covered.

## Decision

**`wyrd test <file>` runs each function that states a contract on generated inputs its
`requires` admits, and checks its `ensures` on what it gives back. A failure is shrunk to
a smallest input that still fails. `wyrd verify` and `wyrd admit` report what the tests
found. Nothing about a run changes, and no diagnostic changes.**

- **What is run.** Every function with a `requires` or an `ensures`, and a body, whose
  effect row is empty. Such a function is pure: it cannot reach the world, draw
  randomness, or read the time. A function that performs effects, a hole, a parameter
  with no declared type, and a type that cannot be generated (a capability, a principal,
  another module's type) are each reported as not run, with the reason. The case runs
  in the interpreter with nothing granted and an empty effect bound, so anything a
  function performs stops it.
- **Inputs, from the parameters' declared types.** `Int`, `Float`, `Bool`, `Str`,
  `Unit`, `List[T]`, `Map[K, V]` (keys `Int`, `Str`, or `Bool`), `Option[T]`,
  `Result[T, E]`, and the module's own structs and enums, recursive ones included when
  they can end.
  - Sizes grow with the inputs drawn: numbers up to 100 from zero, collections and text
    up to eight elements.
  - One draw in twenty is an edge: 0, ±1, and the largest and smallest `Int`, where
    arithmetic overflows.
  - Text includes an accent, a character with no case, an emoji, a quote, a backslash,
    and whitespace.
  - Past three levels of nesting, each part is the smallest it can be, so a recursive
    type ends.
- **Seeded and portable.** Generation uses the runtime's own `SplitMix64`. Each
  function's seed is the run's seed (`--seed`, default 0) mixed with the FNV-1a hash of
  its name, so the same seed draws the same inputs on every machine. Adding a function
  changes no other function's inputs.
- **A case.**
  - The `requires` clauses are evaluated in order, with the parameters bound. The first
    that gives `false` turns the input away. At most twenty inputs are drawn for each
    case asked for (`--cases`, default 100).
  - Then the call is made.
  - Then each `ensures` is evaluated with `result` bound as well.
  - The contract fails when an `ensures` gives `false`, when the call stops on the input,
    or when a clause stops or gives something other than a `Bool`. A call that stops on
    an admitted input failed to give back, which is what the `ensures` promises. A case
    has a budget of a million steps, so a call that does not finish fails too.
- **Shrinking.** Greedy, up to a thousand runs: each parameter in turn is replaced by a
  simpler value wherever the contract still fails with it.
  - Numbers move toward zero.
  - Text and lists get shorter, then their elements simpler.
  - An option becomes `None`, and an enum an earlier case at its smallest.
  - A record is simplified field by field.

  A sum whose `ensures result >= 0` is wrong shrinks to `xs = [-1]`; a magnitude that
  overflows stays at the smallest `Int`, the one input that breaks it.
- **Faces.**
  - `wyrd test` prints each contract and what it came to: held at N inputs, out of M
    drawn; failed at a counterexample, written as a program writes it, with how it
    failed; or not run, and why. `--json` gives `wyrd.test.v0`. The command exits 1 when
    a contract fails.
  - `wyrd verify` runs the same tests. Its definitions gain `property_test`, and its
    summary ends `property tests: 6 held at 100 cases, 0 failed, 1 not run`. A tier line
    now reads `deep: N stated`, since its "0 property-tested" is said by the tests.
  - `wyrd admit` records each admitted definition's line with what its tests found.
- **A failure is recorded, not refused.** Admission refuses only what the checker
  refuses. A failing property has no machine-applicable repair, and §6.3's law asks one
  of every rejection. Refusing a failing contract at admission is a policy, which is
  M29's.

## Alternatives considered

- **Evaluating contracts when a program runs.** §11.1 lists runtime checks as another
  way to hold the deep class. But they would change what a run does, and what its
  journal holds, for every recorded run. They are left as a later opt-in.
- **Testing functions with effects under scripted handlers.** That is possible: the
  handlers that answer `random` and `clock` exist. But what such a test says depends on
  the script. This milestone tests what is pure, and says so of the rest.
- **Counting property-tested clauses per tier.** A test exercises a function's contract
  as a whole. One broken `ensures` stops the case, and a call that stops breaks every
  `ensures` at once. So the report counts contracts, and the tiers keep classifying
  clauses by what could discharge them.
- **A larger default.** At 10⁵ cases a test is stronger, but `wyrd verify` and `wyrd
  admit` run the tests too, and should stay fast. `wyrd test --cases` takes any number.

## Consequences

- `examples/contracts.wy` states seven contracts. Six hold at 100 inputs, and `roll`,
  which draws randomness, is not run.
- The repository's other contracts are not run: `examples/forecast.wy`'s `fetch_obs`
  performs `io.net`, and `examples/dedupe.wy`'s are on holes.
- **What it is not.**
  - Tested, not proved: a contract that held, held at the inputs it was run on.
  - Generation is naive: uniform in size, with no coverage guidance and no input
    shapes beyond the declared types. Floats are thousandths and a few edges, never NaN
    or infinite.
  - `requires` is assumed by the tests, not checked where a function is called.
  - The design's `old(…)` and `implies` are not in the language.
  - A contract over a function with effects is not run.

# 26. The obligation report

- **Status:** Accepted
- **Date:** 2026-11-22

## Context

Phase 3 opens with the structural class of obligations (§11.1): effect rows, capability
sufficiency, exhaustiveness, and the rest, checked by the compiler with no hints, with
"total" as the goal. The design gives engineering effort to this class first, and
makes "a total structural check across an entire codebase" the claim worth defending.
The checker already ran most of the class on every definition. What it did not do was
state it:

- `wyrd check` reports diagnostics and how many expressions were typed. A program with
  none says only "ok".
- `wyrd admit` recorded a fixed list of what admission checks, the same for every
  change.
- What the checker leaves to the run was written down only as prose: in code comments,
  in ADR-0010, and in the project's own list of gaps. That included the effect row's one
  blind spot, methods it cannot name, and what gradual types do not hold.

The honesty requirement (§11.1) asks for obligation reports that state class and
evidence grade, never "N/N proved". The Phase 3 gate asks for structural checks total
across the standard library, which cannot be measured before it is stated.

## Decision

**`wyrd verify <file>` reports, for each definition, each structural class at the grade
the checker holds it, with every site it leaves to the run, and each contract clause
with the tier that could discharge it. The sites are collected where the checker leaves
them, as data beside the diagnostics. None of them is a diagnostic, so no diagnostic
changes.**

- **Classes, from the checker's own codes:** names (`W0200`, `W0207`–`W0209`); effects
  (`W0201`); capabilities (`W2107`, `W2109`); handlers (`W0202`, `W0203`); bodies
  (`W0204`–`W0206`); stated types (`W0210`–`W0220`); and exhaustiveness, which has no
  check yet. Affinity and resources, shapes, and index bounds are listed as not in the
  language.
- **Grades:**
  - `total`: held on the whole definition.
  - `left to run time`: held but for the sites listed.
  - `gradual`: stated types, held where the checker sees both sides (ADR-0010), with
    the definition's typed coverage.
  - `not checked`: exhaustiveness, wherever a `match` has no catch-all arm. Where no
    `match` lacks one, nothing is at stake, and the class is `total`.

  No grade is "proved", and a test scans every string a report can print for it.
- **The sites**, each with what was left and what holds it when the program runs:
  - **Names:** a method no type in the prelude or the module has, with none near it to
    name. Name resolution has always stayed silent there. The run stops with `W3001`,
    unless the value has the method: one from an imported module may.
  - **Effects:** a call on a receiver of unknown type, by a name a built-in method shares
    with an operation of a capability in scope. The row does not count it, which is the
    blind spot `wyrd-check` names. Effect inference finds the candidates. The type walker
    then removes each whose receiver it knows is not a capability, so a map's `get` is not
    listed. The entry point's row and the broker hold what is left.
  - **Capabilities:** a call of a module function that leaves out a capability nothing in
    scope can supply, and that no other check reports. The run stops with `W3007`.
  - **Stated types:**
    - a prelude method given a count of arguments it does not take (`W3007` at run
      time);
    - a record literal that leaves out a field (`W3000`);
    - a body that can end with no value, against a declared result. Nothing holds that
      one at run time: the body gives back `()`.
  - **Exhaustiveness:** each `match` with no catch-all arm (`W3008` at run time).
- **Contracts.** Each `requires` and `ensures` clause is sorted by syntax:
  - **Arithmetic-shallow:** linear integer arithmetic and comparisons over what the
    clause names, joined by `&&`, `||`, and `!`. A field, or a measure taken with no
    arguments (`batch.len()`), counts as a term.
  - **Deep:** everything else.

  There is no solver and no property test yet, and the interpreter does not evaluate a
  contract. So every clause is `stated`, and the report says so.
- **Faces.** The text lists each function, the holes, and the declarations, then a
  summary by class. `--json` is `wyrd.verify.v0`. Each definition also has its
  obligations in a line, which is what `wyrd admit` records. The command exits 1 only for
  a program the checker rejects, whose diagnostics come first. A report with sites left
  to the run is still a report.
- **`wyrd admit`** records each admitted definition's line in a field added to its
  admission. A `wyrd.store.v0` log without the field still reads. The list of what is
  not checked now names exhaustiveness too. `wyrd authors` shows the line, and
  `wyrd why --json` carries it.

## Alternatives considered

- **Diagnostics for what is detectable.** A missing field, a wrong count of arguments, or
  a `match` with no catch-all could each be a diagnostic. Every diagnostic change stops
  the published G1 journals from replaying, so it waits for a measurement. Exhaustiveness
  comes in M26, with the sixth one. Until then, reporting these sites tells the truth
  without changing what is rejected.
- **A coverage score.** One number, say "structural: 97%", is easy to read and hides
  what is left. Sites with their locations are what a reviewer can act on.
- **Counting the effect blind spot from effect inference alone.** Inference's resolver
  knows less than the type walker. On its own it would list every `m.get(k)` on a map
  bound by `let`, which is most of them. Filtering by what the walker settles leaves the
  calls nobody knows.
- **Grading exhaustiveness `not checked` everywhere.** It is true, but it says nothing
  where no `match` could miss a case. The grade is about what is at stake.
- **Replacing `verification` in the store's record.** That would change the shape every
  reader of the log expects. The new field is additive.

## Consequences

- **Shown:** `crates/wyrd-check/src/obligations.rs` has a test for each kind of site
  (one program, one site, of the right class and grade, at the right span), for a clean
  function, for the tier of a contract, and that a map's `get` is not listed.
  `crates/wyrd-cli/tests/verify.rs` holds every Wyrd program in the repository to the
  report, through the binary. The examples, the flagship's module, Reeve's library and
  planner, and the G1 harness all verify: 92 functions, 4 holes, and 13 declarations.
  - Four sites are left to the run in all. Three are names in `examples/forecast.wy`, a
    method of a value from an imported module each. One is an effect in the G1 harness,
    a `get` on parsed JSON, which the checker cannot tell from `Net.get`.
  - No stated type is left unheld.
  - 3,430 of 3,920 expressions are typed.
  - 28 `match`es have no catch-all.
  - 3 contracts are stated: 2 arithmetic, 1 deep, none discharged.

  The fifth G1 journal still replays, which shows no diagnostic changed.
- **What it is not:**
  - It is not a proof of anything. `total` means the checker held a class on a definition
    with no site left. It does not mean the program is right.
  - The sites are where the checker knows it left a check. A gap the checker does not
    know it has is not listed. Patterns not typed against what they match are one: the
    report says so in prose, not by site.
  - Contracts are not evaluated, discharged, or tested yet.
  - Exhaustiveness is reported, not checked, until M26.

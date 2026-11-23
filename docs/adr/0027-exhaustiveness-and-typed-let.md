# 27. Exhaustiveness, holes in bodies, and a typed `let`

- **Status:** Accepted
- **Date:** 2026-11-23

## Context

Exhaustiveness is in the structural class §11.1 names: "checked by the compiler, always,
no hints, total". Until now it was not checked at all. A `match` that missed a case ran
until a value reached it, and stopped there with `W3008`. The obligation report (M25,
ADR-0026) graded the class `not checked`, with a site at each `match` that had no
catch-all arm: 28 across the repository's programs.

§9.1 lists algebraic data types "with exhaustive `match`" among the language's
foundations. The repair law (§6.3) requires a machine-applicable edit for every
rejection. The edit for a missing case cannot be the case's code, because the compiler
does not know it. It can be an arm whose body is still to be written: a hole (§6.6).
Before this change, a hole could only be a whole function's body (`= ???`).

The fifth G1 run (M18.5) found the other half of this change. In `farthest-point`, the
model's first line was `let mut best: Point = points[0];`. Each habit in it has its own
repair: `let mut` is `var`, `xs[i]` is `xs.get(i).unwrap()`, and a `;` is dropped. But a
`let` could not declare a type, so the line cascaded instead: `W0100` and `W0101`, three
times in that task. Whether `let` takes a declared type was left open then, as a
language decision rather than a repair. This ADR decides it: it does.

## Decision

**A `match` covers every value it can be given, or the checker says which cases it
misses and repairs it with an arm for each, its body a hole. `???` is an expression. A
`let` or `var` may declare its type, which the checker holds as it holds a parameter's.**

- **The cases.** They come from the type of what is matched, where the checker knows
  it: an enum the module declares, `Option`, `Result`, `Bool`, or `()`. Where the type is
  unknown, they come from the arms' own patterns: `Risk.High` says a `Risk` is matched,
  `Some(x)` an `Option`. A number, text, a record, or a list has no cases a pattern can
  name, so only a catch-all covers one. Nested patterns are held case by case
  (`Some(Risk.High)`), with the usual algorithm: the arms are specialised by each case in
  turn, and what no arm covers is listed (Maranget, "Warnings for pattern matching",
  2007).
- **`W0221`, a `match` that misses a case.** The message lists what is missing. The
  repair adds an arm for each missing case after the last arm, indented as the canonical
  form indents arms, with the comma that ends an arm. A canonical `match` stays canonical:
  `Risk.Severe -> ???`. Past twelve missing cases, one catch-all arm `_ -> ???` stands
  for them.
- **`W0222`, a pattern that can never match.** This covers a case the matched type does
  not have, a case of another type (`Color.Red` where a `Risk` is matched), and a case
  given the wrong number of values. Its arm never runs. The repair names the nearest case,
  or gives the case the values it holds. Where no case is near, the repair deletes the
  arm, which changes nothing the program does. A qualified case the enum lacks
  (`Risk.Hgh`) is `W0209`, as in an expression. A `match` reports its first such pattern,
  and no missing cases until that pattern is fixed: the rename may cover them.
- **What the checker cannot list is left to the run.** A `match` whose patterns name a
  case nothing in the module declares (an imported enum's), name an unqualified case
  that more than one enum has, or name cases of more than one type is a site in the
  obligation report. It is graded `left to run time`, held by `W3008`. No diagnostic is
  given for it: an unknown type is never an error (ADR-0010).
- **`???` is an expression** (`Expr::Hole`). It checks against any type, because a run
  that reaches it stops and gives back nothing. The run stops with **`W3011`**. A call to a
  function declared `= ???` now stops with `W3011` too, where it gave `W3000`. `wyrd
  holes` lists each hole in a body (`in_bodies`, added to `wyrd.holes.v0`). Each entry
  gives the function it is in, the case its arm stands for, the type a fill gives back
  where the checker knows it, and the function's effect row, which bounds what a fill may
  do. `wyrd.check` counts holes in bodies among its `holes`, so the G1 harness asks for
  them to be filled. `= ???` is still a function declared a hole, with the same tree and
  hash.
- **A typed `let`.** `let best: Point = …` and `var total: Int = 0` parse, format, and
  hash with their type. A `let` written without a type has the tree and hash it always
  had. The value is held to the type where the checker sees both sides (`W0214`). The
  repair is a conversion where there is one, and otherwise drops the declared type, so the
  name takes its value's type, as a `let` without one does. From then on the name has the
  declared type. A typed `var`'s assignments are held to it, as a typed parameter's are.
  No cast is inserted (ADR-0010). Rust's `let mut x: T` is one `W0104`, repaired to `var
  x: T`.
- **The obligation report.** Exhaustiveness is held with `W0221` and `W0222`. It is
  `total` where every `match` is decided, and `left to run time` at each one that is
  not. `wyrd admit` lists it among what is checked. A literal pattern is still not held to
  the type of what it matches, so `wyrd verify` says so.

## Alternatives considered

- **A catch-all repair, `_ -> ???`, for every missing case.** It is one edit and always
  valid. But it hides which cases are missing, and a later variant would fall into it
  silently. Listing the cases is what the check is for. The catch-all is kept only for
  open types and for more than twelve cases.
- **Making the missing arm's body a value instead of a hole.** A default such as `0` or
  `""` would make the program run on, wrongly. A hole runs only as far as the case
  first reached, and `wyrd holes` lists it.
- **Unreachable arms** (an arm after a catch-all) as a diagnostic. Such an arm is
  harmless to run, and reporting it would reject programs that run correctly today. A
  pattern that can never match is different: it almost always names the case its author
  meant, and leaves that case unhandled, so it is reported.
- **Holding an unknown scrutinee's patterns against each other** (`Some(x)` beside
  `Ok(y)`) as a diagnostic. With no declared type, the checker cannot know which of the
  two arms is wrong, or whether the value is either. It is left to the run.
- **Keeping `let` untyped and repairing the annotation away.** This was the other option
  the fifth run left open. Taking a declared type costs nothing at run time (no cast),
  and it holds where a parameter's type already holds. It also turns the most common
  cascade the G1 runs met into one repair per habit.

## Consequences

- Every Wyrd program in the repository checks unchanged. All 28 `match`es that had no
  catch-all are decided and covered, so exhaustiveness is `total` on every function.
- The fifth G1 journal no longer replays with this toolchain: its harness meets a
  different diagnostic. G1 is measured a sixth time with it, and that journal is the one
  that replays.
- WyrdBench gains five tasks, and the suite has 99: a missing case, a misspelled case, an
  `Option` with no `None` arm, a typed `let mut`, and a typed `let` given text. Each
  converges by the compiler's own repairs to what `main` should return.
- **What it is not.** The cases come from what the module declares. An imported enum's
  `match` is left to the run. A literal pattern of the wrong type is not reported. Arms
  that can never run because an earlier arm covers them are not reported. A hole's type
  is reported only where the checker knows the type of what it stands for. Exhaustiveness
  says each value has an arm, not that the arm is right.

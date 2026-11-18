# 10. Static types, gradually

- **Status:** Accepted
- **Date:** 2026-11-18

## Context

Static type checking was Phase 0's debt (§17). Through M13.5 a type error was a runtime
error: it had a code, a span, and a repair for the classes the first learnability
measurement met (ADR-0009), but a program had to run to find it. A fault on a path the
run never took was not found at all, and a repair task with no `main` to run converged by
checking alone.

Two things shaped how the debt is paid.

**Programs already exist that state little.** A Wyrd signature may leave a parameter
untyped, name `List` without saying what it holds, or give no result type. Every example,
the G1 harness, and every program a model wrote in two measurements ran under those
rules. A checker that demanded more would reject programs that run.

**A wrong rejection costs more than a missed one.** The compiler is the environment a
model works in (§6.3). The second measurement showed what a wrong signal does: five
repairs that checked and were wrong. A type error the checker invents sends a model to
fix code that was right.

## Decision

**The checker types what the program states, and reports only what is certain.** It
gives every expression a type where one follows from a literal, a declared parameter or
result, a prelude signature, or a struct's declaration. It reports an operation only
where those types make it certain to fail when it runs, or where a value contradicts a
type the program declares. The rules:

- **Gradual.** What the program does not state has the unknown type, and an unknown type
  is never an error. The interpreter still checks every operation as it runs, so the
  run-time codes of ADR-0009 remain, as the backstop for what the checker cannot see.
- **Modular.** A function's declared signature is all its callers know of it. A result
  type it does not declare is unknown to them. Types are inferred inside a body, never
  across one.
- **No check is inserted.** Where a value of unknown type meets a declared type, nothing
  is checked there, statically or as the program runs. A declared type is a contract the
  checker holds only where it can see both sides. This is a stated limit and there is no
  soundness claim: a program that checks can still stop with a type error at run time,
  with its code and, for the classes that have one, its repair.
- **A `var` has the type every assignment to it agrees on.** The body is walked until
  that stops changing (eight rounds at most; a `var` still unsettled is unknown). Only
  the kind of a collection a `var` holds is kept: a list written in place may come to
  hold anything.
- **A module that imports nothing has only the prelude's methods.** One that imports may
  get methods the prelude lacks, so there a method the prelude does not know is left to
  the run.
- **Types are erased.** They are a checker over the surface (§8.1): nothing elaborates
  differently for them, the kernel is untouched, and the interpreter never sees one.

**The prelude's types are data.** Each method, function, ambient operation, and
capability operation carries its signature as text — `(Int) -> Option[T]` — beside its
arity and effect (`prelude.rs`). `ty::Signature` reads it: the receiver binds `T`, `K`,
`V`, and `E`; an argument can widen a variable and never narrows one. Two tests hold the
data to the code. In `wyrd-check`, every row's signature parses and agrees with what the
row already said it gives back. In `wyrd-eval`, every method, function, and ambient
operation is called with sample arguments, and the interpreter's answer must be of the
type the signature declares (`tests/signatures.rs`).

**The codes**, each with the repair it carries:

| code | what is certain | repair |
|---|---|---|
| W0208 | a method the receiver's type does not have; an operation a capability does not have | that type's method for it, by another language's name or a close spelling; for `unwrap` on a plain value, dropping the call; for a fold over a list, the `var` and `for` it means |
| W0210 | `x = x.set(…)`: the nothing an in-place method gives back, kept | the call alone |
| W0211 | an `Option` or `Result` turned into text | taking the value out first |
| W0212 | an `Option` or `Result` where the value inside was meant | `?` where the function gives back the same kind, `.unwrap()` otherwise |
| W0213 | an operator on types it does not take | `++` for text; `.to_float()` for an `Int` beside a `Float` |
| W0214 | a value where the program declares another type | the conversion, where there is one |
| W0215 | a condition that is not a `Bool` | the test it stands for: `!= 0`, `.is_some()`, `!xs.is_empty()` |
| W0216 | a `for` over what it cannot walk | `range(n)` for an `Int` |
| W0217 | a call with the wrong number of arguments | dropping the extra; passing a local of the missing parameter's name |
| W0218 | a field its owner does not have | the nearest field it does have |
| W0219 | an in-place method on a value nothing holds | the method that gives back a changed copy |

W0210 and W0211 existed (M13.5) as rules over what a call was known to give back. They
are now cases of the type checker and keep their codes. W0208 existed for names in the
habits table and is broadened to any typed receiver.

**How much was typed is reported, as a count.** `wyrd check` says how many expressions
it typed of how many there are, in all and per function (`types` under `--json`). The
figure is coverage (§11.1). It is not a proof of anything: an expression that is typed
may still hold a value of another type at run time if that value came through an
unknown one.

**Scored by the Checkable Surface Law (§2.2).** Decidable: inference is one pass over a
body, repeated a bounded number of times for `var`s, with no constraints solved across
functions. Learnable: measured — in the third G1 run a model fixed each of the fifteen
type tasks in one round from the diagnostic alone, and where its own program had four
type errors at once they came back together and took one round
(`bench/results/README.md`). Purchasable: every code above has a repair for its common
cases.

## What it does not do

Each of these is left to the run, or not checked at all:

- No soundness, as above. A declared type is not enforced on a value of unknown type.
- No type parameters on a module's own functions, and no syntax for a function's type.
  `List[Int]` and `Map[Str, Int]` can be written; `fn(Int) -> Int` cannot.
- No exhaustiveness check, and patterns are not typed against what they match. A
  `match` on a list by `Nil` and `Cons(x, rest)` checks and stops with W3008, which has
  no repair. The second measurement met exactly that.
- A struct literal that leaves a field out, and a prelude method called with the wrong
  number of arguments, are left to the run. The third measurement met the second:
  `m.get(k, 0)` stops with `W3007` and no repair, where `get_or` was meant.
- A body that ends without a value is not held to the result its function declares.
- An unknown method on a typed receiver is reported (W0208) but has a repair only where
  one can be named. With no near name, the diagnostic stands alone.
- A capability operation on an untyped receiver that shares a built-in's name is still
  the effect row's blind spot. Types do not close it.

## Consequences

- A mistake the run used to find is now found before it, on paths the run would not have
  taken. Seven programs in the first two measurements checked and then stopped when they
  ran; the checker now reports six of them before they run, each with its repair
  (`wyrd-bench/tests/what_g1_found.rs` holds the first run's). The seventh is the `Nil`
  and `Cons` above.
- Nothing that ran is rejected, with one kind of exception that is the point of a
  declaration: a value that contradicts a type the program itself declares is reported
  (`W0214`), though the run, which erases types, would not have stopped. Every example,
  the G1 harness, every authoring reference, and the 220 programs that converged in the
  first two measurements check cleanly under the new checker.
- WyrdBench's run-time tasks moved: the three from M13.5 are caught statically now, so
  they are type tasks, and the run-time category holds faults on values whose type the
  checker cannot see.
- Every diagnostic change is a change to what the G1 harness sends a model. A published
  G1 journal replays only with the toolchain that recorded it, so the second
  measurement's journal stops replaying here, as the first's did at M13.5. Each
  measurement is published with the suite, card, and report it was made from.

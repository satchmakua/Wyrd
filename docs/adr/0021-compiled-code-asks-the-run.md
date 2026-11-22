# 21. Compiled code asks the run: callbacks, and a hand-back answered from the record

- **Status:** Accepted
- **Date:** 2026-11-20

## Context

M20.5 compiled pure functions: values through the interpreter's own operations, and any
failure handed back for the interpreter to report in full. A function that performed an
effect, or held a function literal, stayed interpreted. That left out five of the G1
harness's thirty functions and two of the flagship's three: the ones that do the work a
person runs them for. M20.6 is where a function no longer has to be pure to compile.

Two things constrain how. ADR-0019 ruled out compiled code performing effects through a
runtime of its own: a second broker, a second record of provenance, two implementations of
the guarantee. And hand-back, which made M20.5's failures exact, re-runs a call. That is
sound only while the call performed nothing. Once compiled code can cause an effect, running
its call again would cause it twice.

## Decision

**Compiled code asks the run to evaluate an expression.** What compiled code does not do
itself, it hands the run by where it is in the source. That covers:

- an effect;
- an operation on a parameter declared a capability or a principal, or a method no value
  has;
- a method that takes a function;
- a call of a function value, of a function that did not compile, or with named
  arguments;
- a function literal.

With the expression go the values of every local in scope there, the innermost of each
name, and the compiled functions on the way to it. The functions that ran since compiled
code last asked go too, as do how deep it is and the steps it spent. The interpreter
evaluates the expression exactly as it would have there: with those locals in scope, those
functions on the call chain (§13.4), at that depth, its steps charged to the run. So
arguments by name, the written site of a budget for its repair, narrowing, the broker's
checks, handlers, and the journal's provenance are all the interpreter's, unchanged. The
value comes back as a handle.

**An expression asked for writes no local and does not leave itself.** It holds no
assignment, no mutating method on a name, and no `return`, `?`, `break`, or `continue`,
outside the function literals in it. A function with one that does is not compiled, and
the report says why. So nothing compiled code holds changes behind it.

**Where evaluation goes, the run goes.** A failure inside the expression, or a handler
arm that finishes without resuming, leaves it. Compiled code unwinds to the run's call,
and the run goes on from there, as it would have from the interpreted call
(`NativeOutcome::Left`).

**Hand-back stays, answered from the record.** The run records what each expression it
was asked for came to. A call handed back is run again by the interpreter, which answers
each of those expressions from the record instead of evaluating it again, and runs nothing
as compiled code until the record is spent. So nothing is performed twice, and the failure
is still the interpreter's, reported in full with its repair. The record is a faithful
answer because the work between expressions is deterministic and is the interpreter's own
operations. Functions run again are not said to have run a second time: what they did the
first time is already on the record of what ran.

**Compiled code alone asks nothing.** With no run behind it (`wyrd run --native`), an
entry point that asks, or calls a function that does, is refused with `W4001`. A call that
asks anyway, through a value the checker could not type, is handed back.

## How this bears on §20.2.8

This is the shape effects take on either branch. Compiled code calls out for each effect,
and whatever hosts it performs the effect through the one broker: the interpreter today,
then the Weft kernel, or the host of a WebAssembly component. What this slice shows is
that the interface can be an expression of the module plus the scope it is in, rather than
a value-level ABI for every operation. It also shows that provenance survives it. The G1
harness, every function compiled, makes the same interactions with the same `calls` and
`ran` as when it is interpreted.

## Alternatives considered

- **Compiled code performs effects through a runtime of its own.** ADR-0019's reasons
  stand: one broker, one record of provenance.
- **Call back with values, one entry point per kind of operation.** The interpreter's
  capability operations read their arguments as written: names, and the site a budget was
  set at, which its refusal's repair names. A value path for each would be a second
  implementation, held to the first only by tests.
- **After a call back, report a failure from compiled code itself.** The interpreter's
  repairs read the expression that failed and the value it failed on. Running the call
  again with the record gives them exactly, with no second copy of that logic.
- **Refuse hand-back after a call back.** It would trade exact diagnostics for nothing.

## Consequences

- All 30 of the G1 harness's functions compile, all 3 of the flagship's, and all 5 of
  `examples/tiered.wy`'s. A recorded run of either is the same as an interpreted one,
  provenance included, and the fifth G1 journal replays with the harness compiled.
- `wyrd build` says how many expressions each function asks for (`asks` in
  `wyrd.build.v0`). `wyrd run --compiled` and `wyrd replay --compiled` count calls back
  (`called_back`). Both are additive.
- `Compiled::call` takes the run to ask (`Back`), and `Compiled::asks` names the
  expressions it asks for. `NativeOutcome::Left`, `Site`, `Answer`, and `Alone` are new.
  `NativeStats` gains `called_back`.
- The record of answers lasts as long as a call of compiled code. For an entry point
  compiled whole, that is the whole run.
- A call handed back runs again from its start, interpreted, so a long call handed back
  late repeats its pure work.
- Each call back copies the locals in scope, which are reference-counted values, and
  pushes the call chain. The bookkeeping costs more than the interpreter's own evaluation
  of the expression saves: in one sitting, a loop of 100,000 prints ran in 58 ms
  compiled and 41 ms interpreted, about 170 ns more for each call back
  (`crates/wyrd-native/tests/baseline.rs`, `the_cost_of_asking_the_run`). Code that is
  mostly effects gains nothing from compiling, and a run built for compiled code would
  make effects without this crossing.
- A function with `handle` or `as` stays interpreted, and compiled code calls it through
  the run.

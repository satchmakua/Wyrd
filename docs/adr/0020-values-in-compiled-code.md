# 20. Values beyond numbers in compiled code: handles, the interpreter's operations, and hand-back

- **Status:** Accepted
- **Date:** 2026-11-20

## Context

M19 compiled the integer core, and M20 called it from a real run. But real functions hold
text, lists, maps, records, and enums: the G1 harness, a real program of 30 functions,
compiled none of them, and the flagship's routine only through its arithmetic. M20.5 is
where compiled code holds those values. Its Test asks for more than speed: the same value,
or the same failure — code, message, place, and repair — whichever way a function runs.

A value's operations are most of the language's surface: the prelude's methods and
functions, the operators over every kind, patterns, iteration, and each one's failures
with their diagnostics and repairs. Implementing them again for compiled code would be a
second copy of all of it, held to the first only by tests.

## Decision

**Compiled code holds handles, and does nothing to a value itself.** A function outside
the integer core compiles in a general mode when it performs no effects, has no
contracts, and uses only what that mode lowers. Each value it holds is a handle, an index
into a heap of the interpreter's own `Value`s that the call owns. Each operation is a call
into a runtime (`crates/wyrd-native/src/general.rs`), which does it with the interpreter's
own pure operations, the ones the interpreter evaluates with, exported for this as
`wyrd_eval::pure`. A value comes out of compiled code as it would have come out of the
interpreter, because it is made by the same code. The integer core keeps its machine
words, and a call between the two modes converts at the boundary.

**A failure is handed back.** When an operation fails (a value of the wrong kind, a
method the value lacks, a field a record lacks, no arm that matches), the runtime builds
no diagnostic. It marks the frame, the compiled call unwinds, and the interpreter runs the
call again from its start, meets the same failure, and reports it in full, with its
repair. This is sound because compiled code performs no effects, so running the call
again changes nothing but the time it takes. What the attempt ran is a prefix of what the
second run runs, so `ran` (§13.4) is unchanged. The attempt's steps are charged: a tiered
run already counts steps its own way (ADR-0019).

**Compiled code answers only what the interpreter would answer the same way.** A method
call is answered in compiled code only when the interpreter would reach the same pure
operation with the same arguments: a method of the receiver's kind, at an arity it takes,
mutating exactly when it is written in place, and taking no function. A call on a
capability or a principal is never answered there. Compiled code can hold authority,
since a pure function may pass one along, but each operation on it goes back to the
interpreter, which takes it to the broker or derives the principal (`answers`). That
covers the effect row's one static blind spot too, a capability operation on an untyped
receiver: compiled code hands it back, and the interpreter performs it and holds it to the
entry row.

**Memory is bounded as the interpreter's is.** A function marks the heap as it starts and
gives back only its result. Each turn of a loop truncates what the turn before
allocated. A mutable local owns a slot below the loop's mark, which assignment copies
into. A handle out of range is a hand-back, not a read of memory: the heap is a vector
the call owns.

## How this bears on §20.2.8

Either branch has to give compiled code the language's values. Building the kernel means
a value library native code links against. Riding a WebAssembly runtime means values
crossing a component boundary, or a runtime compiled to the guest. This slice measures the
cheapest honest version, handles to the reference implementation's values, and what it
buys over interpreting (`crates/wyrd-native/tests/baseline.rs`). In one sitting, five
programs over text, a map, a record, a list, and enums ran 2.2 to 5.9 times faster
compiled, where the integer core's programs ran 224 to 297 times faster. That gap is the
price of not having a second implementation of the values, and part of what M21 decides
with.

## Alternatives considered

- **Native representations of values.** Unboxed text and arrays would be faster, and would
  be a second implementation of every operation and every failure message. The parity the
  Test asks for would then rest on tests rather than on shared code, and every repair
  would have to be ported. If a hot path needs one, it should come one kind at a time,
  against the baseline.
- **Build the diagnostic in compiled code.** The interpreter's repairs read the expression
  that failed and the value it failed on. Re-running gets them exactly, for free, while
  compiled code performs nothing. That stops being true the moment compiled code performs
  an effect, which is why calls from compiled code back into the interpreter are a
  separate milestone (M20.6).
- **Raw pointers to values.** A pointer in place of a handle saves an index and costs
  `unsafe` at every operation. With handles, `unsafe` stays in two functions: the call
  into compiled code (M19), and the runtime's read of the frame compiled code passes it,
  which finds the call's heap.
- **A collector, or counts on handles.** A heap per call, with marks per function and per
  loop turn, bounds memory without either.

## Consequences

- 25 of the G1 harness's 30 functions compile. Four perform effects, and one uses
  `.map`, which takes a function. The fifth run's journal replays tiered: 589
  interactions, the recorded output and result, 1,395 calls of compiled code, none handed
  back. The flagship's `assess` compiles, and its run is the same either way: journal
  events, provenance, replay, and `why`.
- `wyrd run --compiled` says how many native calls a run made and how many were handed
  back (`calls` and `handed_back` in `wyrd.run.v0`'s `compiled`; additive), and so does
  `wyrd replay --compiled` (`native` in `wyrd.replay.v0`; additive).
- `wyrd_eval::pure` is new public surface: the interpreter's operations compiled code may
  call. Nothing in it reaches the world, and `wyrd-native`'s sources are scanned as the
  interpreter's are (`docs/authority-safety.md`).
- Left to the interpreter: function values (literals, and functions named as values),
  higher-order methods, `handle`, named arguments, effects, and contracts. Each is a
  function the report names, with the reason.

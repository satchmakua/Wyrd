# 19. Tiered runs: compiled code inside the interpreter's run

- **Status:** Accepted
- **Date:** 2026-11-20

## Context

M19 compiled the integer core and ran it alone: `wyrd run --native` runs an entry point
only when everything it calls is in the core, so no program that touches the world can
use it. M20 is where compiled code meets real programs, and the question is how it
reaches the world.

One way is for compiled code to perform effects itself: call a runtime that holds a
broker, a host, and a journal recorder, and does for compiled code what the interpreter
does for interpreted code. That is a second implementation of everything the trust
story rests on — the broker as the single choke point (§9.4), the provenance each
interaction carries (§13.4), the entry row the runtime holds a run to — and two
implementations of a guarantee are two places for it to be wrong. It also needs
compiled code to call back into Rust through raw pointers, which is more `unsafe`.

## Decision

**The interpreter stays the run, and calls compiled code for the functions in the core.**
A run's configuration can name a compile function (`RunConfig::compile`); the run's own
thread compiles the module before it starts, and from then on, whenever the interpreter
calls a function that compiled — with arguments that are the `Int`s and `Bool`s it
declares — it calls the native code instead of walking the tree. Anything else, every
effect included, runs on the interpreter exactly as before. `wyrd run --compiled` and
`wyrd replay --compiled` turn it on.

**So compiled code never holds authority.** It is handed numbers and gives one back. It
reaches no host, consults no broker, and performs nothing a journal records, and the
authority-safety theorem (`docs/authority-safety.md`) holds for a tiered run as stated:
its interactions are the interpreter's.

**What it costs the run is the run's.** Native code runs at the run's depth, against the
run's depth limit, and spends the run's budget of steps — a compiled step at each call
and each turn of a loop. A failure inside it is the interpreter's diagnostic at the same
place, as M19's differential tests hold.

**And what it ran is on the record.** Each compiled function sets its own bit in a word
the run hands it as it starts, and after a call the interpreter adds the functions whose
bits are set to what the next interaction says ran (§13.4). So a tiered run's journal
holds the same interactions with the same provenance as an interpreted run's, `ran`
included; a recording of either replays the other way; and `wyrd why` names the same
definitions.

**One `unsafe` call, still.** Every compiled function gets a trampoline with one fixed
signature — the frame and a pointer to the arguments — so every call from Rust goes
through the same single function, whose obligations now include the argument count and
the words the bits are set in.

**An argument of another kind is interpreted.** Types are gradual (ADR-0010): an untyped
caller can hand a function declared `n: Int` a piece of text. Compiled code is called only
with what it declares; given anything else, the interpreter runs the function and meets
what it would have met.

## Alternatives considered

- **Compiled code performs effects through a runtime of its own.** A second broker, host
  bridge, and provenance, each a place for the guarantees to part — and more `unsafe`. It
  may still be right for code that is mostly effects, once compiled code holds values
  beyond numbers; if so, it should call the interpreter's own services, not copies.
- **Make tiered runs the default.** It changes how a run's steps are counted, so a run
  that stops for its budget can stop at a different place, and `wyrd.run` — which the G1
  harness calls — would change under a published journal. It stays opt-in until that is
  decided with its own measurement.
- **Record in the journal how a run ran.** Nothing replay compares differs between the
  two, so the header stays as it is, and a recording's bytes are what they were; the one
  exception is a run that stops for its budget of steps, which replays to the same stop
  only the way it ran.

## Consequences

- `RunConfig` gains `compile`; `wyrd run` and `wyrd replay` gain `--compiled`; a compiled
  run's report says how many of its functions compiled. `EvalError::NativeStepLimit`'s
  message names the run's budget, whichever way the run ran.
- What compiles is still M19's core: a function over text, lists, records, or effects is
  interpreted. Growing the core — values beyond numbers, through a runtime the compiled
  code calls — is the next step, and the flagship on compiled code waits for it.

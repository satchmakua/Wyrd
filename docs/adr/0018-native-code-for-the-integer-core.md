# 18. Native code: Cranelift, in-process, for the integer core first

- **Status:** Accepted
- **Date:** 2026-11-20

## Context

Phase 2 opens with native code generation (§17), moved early in the design because
interpretation is for bring-up only and runtime speed is the cautionary note on
content-addressed languages (§16.2). Its gate is "codegen baseline published; durable
resumption across process kill". The MVP is Phases 0–1 plus the Phase 2 codegen slice,
and the north star is the flagship on compiled code.

Three things constrain the first slice. The interpreter is the language's reference
semantics, and every guarantee it gives a run — checked integer arithmetic, a depth
limit, a budget of steps, a diagnostic with a code and a place — has to hold for
compiled code too, or "the same program" stops meaning the same thing. Calling machine
code a JIT produced is `unsafe` in Rust, and the workspace forbids `unsafe`. And the
design's strategic fork (§20.2.8: build the Weft kernel, or compile to WebAssembly
components and ride an existing durable runtime) is due at the start of Phase 2 and must
not be defaulted past, so the first slice should be work both branches need.

## Decision

**A new crate, `wyrd-native`, compiles a module's integer core with Cranelift and runs
it in-process.** The core is the functions whose parameters and result are `Int` or
`Bool`, with no effect row and no contracts, whose bodies are `let`, `var`, assignment,
arithmetic, comparison, `&&`, `||`, `!`, `if`, `while`, `break`, `continue`, `return`,
and calls to other functions in the core. What is in it is decided by a type walk over
the tree, to a fixpoint over calls; everything else is reported with its reason, by
function (`wyrd build`, `wyrd.build.v0`). `wyrd run --native` runs an entry point that
compiled, or refuses with the reason and the interpreter as the repair (`W4001`).

**Compiled code keeps the interpreter's guarantees, held by differential tests.** Every
compiled function takes a pointer to a frame it shares with the run. Integer arithmetic
uses Cranelift's overflow-checking instructions, and division checks for zero and for
the least `Int` divided by −1, so each failure is the interpreter's (`W3006`, with its
message) at the same span. Each call counts depth against the interpreter's limit
before it is made (`W3009`), and the run has its own stack, sized for that depth, as the
interpreter's does. Each call and each turn of a loop spends a step of the run's budget
(`W3009`): a compiled step is coarser than the interpreter's, and its message says so.
A corpus of programs runs both ways and must give the same value or the same failure —
code, message, and span.

**Compiled code performs no effects, so authority is unchanged.** Nothing in the
integer core reaches the host or the broker: there is no capability in it, nothing to
authorize, and nothing to journal. `--native` takes no grants. Effects through the same
`Host` and broker are the next slice.

**`unsafe` lives in one function, in one crate.** `wyrd-native` sets
`unsafe_code = "deny"` rather than inheriting the workspace's `forbid`, and the single
function that turns Cranelift's code address into a callable `extern "C" fn` allows it,
with its obligations written beside it: the address is one this crate defined,
finalized, and still holds; the signature is the one it declared, in the target's
default calling convention; and the code touches only the frame's five fields. This is
the boundary §12 asks for around unsafety: a small, named crate, with the obligations
declared where the unsafety is. No other crate gains `unsafe`.

**Cranelift 0.136, pinned by the toolchain.** The newest release, 0.137, needs Rust
1.97; the workspace is pinned to 1.96 (§16.1), and 0.136 builds on it.

**In-process JIT, not object files, for this slice.** It needs no linker and no runtime
library to link against, and a run is one process, as an interpreted run is. Object
files and an ahead-of-time `wyrd build -o` come when compiled code has a runtime to link.

## How this bears on §20.2.8

Both branches need it. Building the kernel needs native code that keeps the
interpreter's semantics; riding a runtime needs a compiler from Wyrd's tree to a target,
and the integer core is the first piece of that tree any target takes. The decision is
not made here. What this slice adds to it is the baseline (`crates/wyrd-native/tests/
baseline.rs`): what compiling buys over interpreting, which is part of what riding a
WebAssembly runtime would cost or keep.

## Alternatives considered

- **WebAssembly first.** It would lean the slice toward one branch of §20.2.8 before the
  decision, and still needs a runtime (wasmtime) to run, with effects across the
  component boundary. Cranelift is also what wasmtime compiles with, so this work is not
  lost on that branch.
- **LLVM.** The design puts Cranelift before LLVM (§16.2); LLVM's build is heavier and its
  compile times worse for a JIT.
- **Compile everything, or nothing.** A partial slice that says, per function, what it
  did not compile is honest about its reach and useful now; the core grows by adding
  cases to the walk, each with the differential test that holds it.
- **Count steps as the interpreter does.** Matching the interpreter's step for step
  would cost compiled code most of its speed; the same code (`W3009`) with its own
  message is the honest version.

## Consequences

- New: `wyrd build`, `wyrd run --native`, `wyrd.build.v0`, `W4001` (§19.1: a code added,
  none changed). `EvalError::NativeStepLimit` reports a compiled run's spent budget.
- New dependencies, all Cranelift's, pinned to 0.136.
- What compiled code cannot do yet: text, floats, lists, maps, records, enums, matches,
  closures, effects, capabilities, handlers, contracts, and entry points that take
  arguments. Each is a function left to the interpreter, with the reason.

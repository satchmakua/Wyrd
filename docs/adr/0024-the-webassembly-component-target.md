# 24. The WebAssembly component target

- **Status:** Accepted
- **Date:** 2026-11-21

## Context

ADR-0022 made the WebAssembly component target the milestone after durable runs. It is
a deployment shape (§15.3), and the bridge to riding a durable component host later,
with Weft's record still inside. As planned, the pure crates (interpreter, broker,
journal) were to become a component whose imports are the `Host` trait, run under
Wasmtime with WASI 0.3.

The pure crates already do no I/O of their own: every interaction a run has with the
world is a call on `Host`. They compiled for `wasm32-unknown-unknown` unchanged. Four
things stood in the way of running them there:

- **The interpreter runs on a thread of its own**, sized for its depth limit. WebAssembly
  has no threads.
- **The recorder times interactions with `Instant`.** `wasm32-unknown-unknown` has no
  clock.
- **The broker asks whether a path is beneath a granted one with `std::path`.** Built for
  a wasm target, `std::path` knows only `/`. A Windows host's paths (`\\?\C:\…`) would
  each read as a single component, and every file a run was granted would be refused.
- **A run's outcome had never crossed a boundary.** `RuntimeError` and `EvalError` have no
  serde, and the CLI's report reads them directly.

## Decision

**The pure crates are built for `wasm32-unknown-unknown` as a component whose imports
are the world a run reaches, and nothing else. Wasmtime runs it, and the host answers
every import as it would for a run made in this process.**

- **No WASI.** On a WASI target the standard library imports its own system interface:
  standard error, the environment, clocks, and randomness, used by the panic handler
  and the hash maps. On `wasm32-unknown-unknown` it imports nothing. The component's
  imports are then exactly what `crates/weft-component/wit/weft.wit` declares:
  - `weft:run/host`, the eleven calls of the `Host` trait a run makes;
  - `weft:run/journal`, the sink its journal is written to and a clock for the
    recorder.

  A test holds the component to that list, so the list is the component's whole
  authority surface. WASI 0.3 is not needed: the `Host` trait is synchronous, and its
  world is Weft's own. A host that speaks WASI can answer `weft:run/host` with an
  adapter component.
- **One export, `run`.** It takes a JSON request (`weft.run.v0`): the program, what it
  runs under as an operator gives it, and the header to record with, if any. It
  answers with the run's outcome as data and the recorded journal's summary.
- **The guest crate, `weft-component`,** is the same run as a library when built
  natively, which is where the request and the answer are defined. On wasm32 it adds
  the bindings wit-bindgen 0.61.1 generates. The workspace forbids `unsafe`. This crate
  denies it instead, and allows it only in the module holding those bindings.
- **The host crate, `weft-wasmtime`,** uses Wasmtime 49.0.7, the newest that builds on
  the pinned Rust 1.96. It compiles with the Cranelift 0.136 `wyrd-native` already uses.
  - Features: the runtime, Cranelift, the component model, and parallel compilation.
    There is no WASI, async, cache, or profiling.
  - The core module cargo builds is encoded as a component with wit-component 0.258.3,
    the encoding Wasmtime 49 and wit-bindgen 0.61 share.
  - Each import is answered with a `Host`, which in the CLI is the real host. Each
    crossing is counted.
  - The component runs on a thread with a 576 MiB stack, and its code may use
    512 MiB of it.
  - The component is linked with a 64 MiB stack of its own, and the interpreter's guard
    is told that size.
- **What changed in the pure crates:**
  - Built for wasm, the interpreter runs on the thread that calls it.
  - The recorder times its run by a `Stopwatch` it is handed. `Monotonic`, over
    `Instant`, is the default. The component lends its recorder the host's clock.
  - **The confinement check is `broker.rs::beneath`.** Built for Windows, it is
    `std::path`'s own comparison. Built for anything else, a path written the Windows
    way, with a drive or `\\`, is read by Windows rules (`winpath.rs`).
    - `winpath.rs` ports the standard library's Windows parsing: the prefixes, which
      separators each allows, which components it keeps, and how prefixes compare.
    - A differential test on Windows holds the port to `std::path` over 40,000
      generated comparisons.
    - Every path compared is one a host answered, and a host that is not Windows never
      answers one written that way. On Linux, nothing changes.
  - **`Outcome`** (`wyrd-eval`) is a run's outcome as data. The CLI writes its report
    from it for a run made either way, so the two read alike.
  - `Recording`, `RecordSummary`, `Span`, `Repair`, and `NativeStats` gain serde. The
    change is additive.
- **`wyrd run --component <wasm>`.**
  - It runs the same pre-flight as `wyrd run`: rejection, default deny, and a durable
    function, then makes the run inside the component.
  - The report adds `component`, with the component's hash, imports, compile time, and
    crossings.
  - With no component to run in, the run is refused with `W6001`, and the repair is the
    build command.
  - It cannot be combined with `--native`, `--compiled`, `--preview`, `--execute`, or
    `--durable`.

## Alternatives considered

- **`wasm32-wasip2`.** Its linker makes a component directly, but the standard library
  then imports WASI. The host would have to provide it (`wasmtime-wasi`, which brings an
  async runtime), and the import list would no longer be the authority surface.
- **Translating paths at the boundary.** The component would see Unix-like paths and the
  host would translate them back. But the journal recorded inside would then hold the
  translated paths, and lineage and messages would spell them that way. It would not be
  the journal a native run writes.
- **Letting the host check confinement.** The broker would leave the component, and with
  it the guarantee that what a run may do is decided where the run is.
- **Deserializing `RuntimeError` on the host.** That needs serde on every `EvalError`
  variant, and values that hold functions. The report only needs facts, which `Outcome`
  carries.
- **Caching the compiled component.** `Component::deserialize` is `unsafe`, because it
  trusts the bytes. Wasmtime's cache brings more dependencies. Each run compiles the
  component instead (see below).

## Consequences

- **Shown:**
  - The flagship's routine, run inside the component by `wyrd`, gives the same value,
    writes the same file, and records the same journal: its header, six events with
    their provenance, and its end, times aside. `journal verify`, `replay`, and `why`
    read it as they read the native one.
  - The broker inside refuses an ungranted read with the same `W2110`, the same limit
    as data, and the same repair.
  - A recursion of depth 19,000 finishes inside, and one of 30,000 stops with `W3009` at
    the same place as here.
- **The boundary's cost**, measured by `crates/weft-wasmtime/tests/boundary_cost.rs`
  (release build, one sitting; ROADMAP M23 holds the table):
  - Making the component ready takes 160 ms.
  - A run costs 0.45 ms more inside, for its thread and instance.
  - The interpreter runs within about 3% of native.
  - An interaction costs 0.40–0.72 µs more inside, and 1.52 µs more when it is recorded.
- **What it is not:**
  - Inside the component there are no durable runs, previews or executions, sessions,
    or compiled code (WebAssembly has no JIT).
  - Replay runs natively. A journal recorded inside replays natively.
  - Paths cross as UTF-8 text.
  - The prelude's float operations (`abs`, `floor`, `ceil`, `round`, `sqrt`) are exactly
    specified by IEEE 754, so they agree inside and out. A transcendental function, if
    one is added, may differ in the last place between the platform's library and
    Rust's.
  - It has not run under any other component host. The WIT world is the bridge.
  - The component's hash names it, and nothing signs it.
  - Every `wyrd run --component` compiles the component again.

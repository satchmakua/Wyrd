# 2. Rust Cargo workspace, split by compiler stratum

- **Status:** Accepted
- **Date:** 2026-07-24

## Context

Wyrd + Weft is a systems language plus a runtime. The foundational design fixes the
implementation stack explicitly (§16.2): **Rust** for the compiler, runtime, broker,
store, and tooling; an incremental query-database compiler architecture; Cranelift
before LLVM; wasmtime for the WebAssembly component target; PyO3-class bindings for
the Python bridge; TypeScript only at the editor and SDK edge. The system is many
components with hard boundaries between them (the four strata of §8, the four Weft
kernel services of §15.1), which the design treats as *constitutional* constraints
against scope creep.

We need a project layout that (a) matches that mandated stack, (b) lets components
version and be reasoned about independently, and (c) starts small without
pre-building empty scaffolding for phases years away.

## Decision

Use a **Cargo workspace** with one crate per component boundary, added phase by
phase. Shared dependency versions and lints live in `[workspace.*]` tables in the
root `Cargo.toml`; `Cargo.lock` is committed (the design treats reproducible builds
as load-bearing, §16.1); the toolchain is pinned in `rust-toolchain.toml`.

The M0 (walking-skeleton) crates are the front of the compiler pipeline only:

- `crates/wyrd-store` — the content-addressed store primitive (BLAKE3), the root of
  "code as durable artifact" (G3, §6.2).
- `crates/wyrd-syntax` — lexer, tokens, and the structured-diagnostic model that
  embodies the repair law (§6.3).
- `crates/wyrd-cli` — the `wyrd` binary, an *agent-first* CLI where every subcommand
  has a `--json` face (§16.5).

Future crates map to design boundaries as their phases arrive — e.g. `wyrd-types`,
`wyrd-effects`, `wyrd-check` (Phase 0); `weft-journal`, `weft-broker`,
`weft-store`, `libweft` (Phases 1–2). They are **not** created empty now.

## Consequences

- The layout is honest to the design's component boundaries; a new contributor can map
  a crate to a design section.
- Independent crates keep compile times and reasoning local, and let a Stratum-1
  checker be rewritten or dropped without a language break (§8.4).
- `unsafe` is `forbid`-den workspace-wide *in the toolchain's own code*; the language
  runtime will later need `unsafe` for FFI (§12) behind a wrapper crate that lifts
  the lint locally — a deliberate, auditable exception, not the default.
- Committing `Cargo.lock` means dependency updates are explicit diffs, matching the
  design's supply-chain stance (§16.1).
- Risk: a workspace can accrete crates faster than boundaries justify. Mitigation:
  the four-stratum rule (§8.1) and the four-service kernel list (§15.1) gate new
  crates the same way they gate new kernel primitives.

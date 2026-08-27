# ROADMAP — Wyrd + Weft

The milestone checklist — build the next unchecked milestone.

**Rules of the road:**
- Each milestone is an **independently runnable** slice — testable end-to-end via the
  `wyrd` CLI, not an internal-only refactor.
- Every milestone ends with explicit **Test** steps: what to do and what should
  happen. These are the acceptance criteria.
- Build **top-down**: a thin end-to-end slice first, then deepen. Counts and scopes
  are budgets, not promises — split a milestone if it grows too big.
- Check a box **only after its Test passes**, then add a `PROGRESS.md` entry.
- The build order follows the foundational design's phases (§17). The MVP is
  **Phases 0–1 plus the Phase 2 codegen slice** — it runs a version of the flagship
  demonstration (§1.5) that nothing else runs, with a published learnability number.

---

## Phase 0 — Kernel (front-end, checker, interpreter, learnability harness)

Gate to exit (§17): *convergence-under-repair measured and published; diagnostics-
with-repair coverage above floor.*

- [x] **M0 — Skeleton & it runs.** Cargo workspace; `wyrd-store` (content-addressed
  BLAKE3 hashing), `wyrd-syntax` (error-recovering lexer + structured diagnostics with
  repairs), `wyrd-cli` (the `wyrd` binary: `version`, `hash`, `tokens`, each with a
  `--json` face). The canonical example `examples/forecast.wy` lexes cleanly.
  **Test:** `cargo test --all` → green (21 tests); `cargo clippy --all-targets --
  -D warnings` → clean; `cargo run -q --bin wyrd -- tokens examples/forecast.wy` →
  token stream; feeding an unexpected char yields a `W0001` diagnostic carrying a
  repair and exit code 1. _(Verified 2026-07-24 — see PROGRESS.md.)_

- [x] **M1 — Parser → canonical AST.** Recursive-descent items + Pratt expressions
  parse the module subset of `examples/forecast.wy` (module/use/struct/enum/trait/fn
  with `uses`/`requires`/`ensures` clauses, generic types, `&`/`&mut`, method chains,
  named args, list literals, `match`, `?`, holes) into an AST. Error-recovering with
  repair-carrying diagnostics (`W0100`/`W0101`) and a fixed recursion-depth guard
  (`W0102`) so `parse()` terminates on all inputs. Added `wyrd parse <file> [--json]`.
  **Test:** `wyrd parse --json examples/forecast.wy` yields `module forecast.core`
  with the 7 expected items (2 `use`, `Site`, `Risk`, `Assess`, `fetch_obs`, `main`)
  and 0 diagnostics; a truncated file yields `W0100 expected }` with an insert repair.
  _(Verified 2026-07-24: 39 tests, clippy/fmt clean; hardened via adversarial review —
  see PROGRESS.md. Note: local-binding name erasure is deferred to M2.)_

- [x] **M2 — Canonical form & content-addressed definitions.** `wyrd fmt` renders the
  one canonical form (§6.1) — precedence-aware minimal parens, re-escaped strings,
  inline-or-block declarations — and is **identity** on already-canonical code. Each
  definition is hashed by its **locally** name-erased canonical tree (params + `let`/
  `var` → `#N` placeholders; patterns/free refs kept for soundness); an append-only
  content-addressed `Store` dedups by hash (§6.2). Added `wyrd fmt` and
  `wyrd defs <file> [--json]`.
  **Test:** `fmt(fmt(src)) == fmt(src)` on the example (and a 24-construct corpus);
  renaming a local/param leaves a definition's hash unchanged; whitespace-only
  variants share a hash; `wyrd defs` lists a stable hash per definition (uses
  excluded). _(Verified 2026-07-31: 60 tests, clippy/fmt clean; a placeholder-collision
  soundness bug was found and fixed. The automated multi-agent review could not finish
  this session — subagent session limit — so the round-trip lens was run directly as a
  property test; a full review is a documented follow-up. Local-name-erasure only;
  reference/def-name erasure awaits name resolution in M3.)_

- [x] **M3 — Effect inference (minimal).** New `wyrd-check` crate: top-level name
  resolution (duplicate defs → `W0200` + delete repair) and **least-fixpoint effect
  inference** over intra-module calls, including contract (`requires`/`ensures`)
  expressions. An annotated `uses` row is authoritative and checked — a body that
  exceeds it yields `W0201` with a **widen-the-row** repair; unannotated functions
  infer (§9.3). Added `wyrd effects <file> [--json]` (`wyrd.effects.v0`).
  **Test:** `fetch_obs`'s row contains `io.net`; a pure helper infers the empty row;
  a fn whose body exceeds its declared row yields `W0201` + widen repair; mutual
  recursion converges; checker unit tests green.
  _(Verified 2026-08-03: 77 tests, clippy/fmt clean. **Type checking is deferred** —
  see PROGRESS.md: the subset has no stdlib type signatures to check against, so M3
  ships the effect half honestly rather than a type checker that cannot decide
  anything. Effect polymorphism over function-valued params is also deferred.)_

- [x] **M4 — One-shot handlers & interpreter.** New `wyrd-eval` crate: a tree-walking
  interpreter for the pure + effectful subset, with `handle e { op(p) -> body }` syntax
  and **one-shot** algebraic effect handlers (§9.3). Ambient effects (`clock`,
  `random`, `io.print`) are performances answered by installed handlers, with the
  interpreter as Weft's outermost handler (§9.4 — no ambient authority). Affinity is
  enforced *statically* (`W0202` resumed-twice, `W0203` non-tail-resume), which is what
  lets a tail `resume(v)` be implemented without capturing a continuation. Added
  `wyrd run <file> [--entry] [--seed]`, which **checks before running**.
  **Test:** `examples/dice.wy` runs and prints; a handler overrides `random` so the
  program is deterministic; the same seed reproduces the run exactly; resuming twice is
  a compile-time affinity error with a repair.
  _(Verified 2026-08-03: 96 tests, clippy/fmt clean. **Boundaries:** handler arms must
  be tail-resumptive — abortive handlers need unwinding, deferred; no block expressions
  in expression position, so an arm is a single expression; values are scalars/strings/
  lists/fn-refs. Evaluation is bounded by step and depth limits so a non-terminating
  program yields a diagnostic, not a hang.)_

- [x] **M5 — Holes & WyrdBench v0.** `wyrd holes <file> [--json]` enumerates
  declared-but-unimplemented (`= ???`) definitions with their obligations — rendered
  signature, effect row, contract counts (§6.6), the native surface for
  specification-first delegation. New `wyrd-bench` crate stands up **WyrdBench v0**: an
  embedded task set spanning syntax / resolution / effects / affinity plus a control,
  and a harness that applies the compiler's **own** repairs mechanically, one per round.
  `wyrd bench [--json]` publishes the numbers and **fails (exit 1) below the floor**.
  **Test:** `wyrd holes --json examples/dedupe.wy` lists 3 holes with signatures and
  inferred effect obligations; `wyrd bench --json` emits **repair coverage 100%**
  (18/18, floor 80%) and **repair convergence 100%** (11/11 broken tasks), 12/12 tasks
  converged; the G9 gate runs as a `cargo test`.
  _(Verified 2026-08-03: 107 tests, clippy/fmt clean. Measuring coverage **found and
  closed 4 repair gaps** — the metric doing its job. **Honest scope:** v0 does *not*
  produce a convergence-under-repair number for a *model* (§7.1's headline, G1) — that
  needs a frontier model in the loop and belongs to Track A. What it measures is G9 plus
  the precondition for G1, and the report says so in its own payload.)_

---

**Phase 0 is complete.** Its exit gate (§17) is *"convergence-under-repair measured and
published; diagnostics-with-repair coverage above floor."* The second half is met and
gated in CI. The first half is **partially** met: the compiler-side precondition is
measured and published, while the model-in-the-loop number remains Track A work — it
cannot be produced without inference budget, and claiming it from this harness would
violate the honesty requirement (§11.1). That is the one thing to carry into Phase 1.

## Phase 1 — Authority (the wedge ships)

Gate to exit (§17): *flagship beats 1–3 and 5 (reject-by-grant, verified accept,
recorded run, causal answer); authority-safety theorem on paper.*

- [ ] **M6 — Capabilities & the broker.** Capability values (affine); attenuation,
  metering, revocation (§9.4); the capability broker enforcing at every effect
  performance crossing to the world; scoped `grant … in` sugar with hard principal
  boundaries. **Test:** a call needing authority beyond its caller's grant is
  **rejected at compile time** with `W2107`-class diagnostic and a repair (the
  flagship's beat 1); a narrowed capability cannot reach a disallowed host at runtime.

- [ ] **M7 — Principals & authorship provenance.** First-class principal values with
  cryptographically-bound delegation lineage (§9.5); per-definition authorship records
  (which principal, instruction hash, verification status) in the store (§6.5).
  **Test:** an accepted patch records `model:…@…`, instruction hash, and delegating
  principal (flagship beat 2); "every definition authored by model X reachable from
  main" is a store query.

- [ ] **M8 — T0 Ledger journal & `libweft` (direct mode).** The always-on T0 tier
  (causal edges, code/data hashes, grants, costs — §13.2/§13.3); `libweft` embeddable
  in direct mode (§9.6, §15.3); a Python SDK slice at process granularity, honestly
  labeled (§15.4). **Test:** `wyrd run --record` produces a hash-chained journal;
  `wyrd why <output>` answers the causal chain (flagship beats 3 & 5); T0 overhead
  within the low-single-digit-percent budget (G3) on an I/O-bound workload.

## Later phases (see foundational design §17 for the full table)

- **Phase 2 — Execution.** Cranelift native codegen, T1 Steps journal, durable
  functions, actors + supervision, fiber mode, WebAssembly component target, `weftd`.
  _(Also the decision point for §20.2.8 — whether to build the Weft kernel or ride an
  existing durable runtime. Build Phase 1's services behind adapter-satisfiable
  interfaces so this stays open.)_
- **Phase 3 — Assurance.** Structural obligations total; property-test tier; T2 Total
  journal; policy engine; `audit`/`verify`/`why`/`replay` complete.
- **Phase 4 — Flow.** Labels (runtime taint, sink enforcement, advisory static,
  declassification); journal signing, crypto-shredding, keyed payload hashing.
- **Phase 5 — Solver.** SMT discharge for arithmetic-shallow obligations.
- **Phase 6 — Tensors.** Symbolic shapes + linear solver, `dyn` boundaries, CPU
  backend, DLPack, StableHLO/ONNX.
- **Phase 7 — Gradients.** Reification-based autodiff, `custom_grad`, affine tapes.
- **Phase 8 — Scale.** MLIR dialects, GPU via the ecosystem, cluster adapters.
- **Track A** (parallel, from Phase 0): the learnability program — corpus
  (translation bootstrap → expert iteration → self-correction) **and** constrained
  generation (incremental prefix-completability engine).
- **Track B** (parallel, from Phase 1): specification, conformance suite, consortium.

---

**North star:** the flagship demonstration's five beats (§1.5, Appendix A) —
**rejection by grant → repair from diagnostic → recorded run → replay of that run →
total causal answer** — performed end-to-end on compiled code, published alongside
the number of repair rounds it took. No shipping system performs all five.

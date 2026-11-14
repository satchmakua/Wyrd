# ROADMAP — Wyrd + Weft

The milestone plan for Wyrd + Weft, in build order. Each entry states what ships and
the test that proves it; a box is ticked only once that test passes.

**Rules of the road:**
- Each milestone is an **independently runnable** slice — testable end-to-end via the
  `wyrd` CLI, not an internal-only refactor.
- Every milestone ends with explicit **Test** steps: what to do and what should
  happen. These are the acceptance criteria.
- Build **top-down**: a thin end-to-end slice first, then deepen. Counts and scopes
  are budgets, not promises — split a milestone if it grows too big.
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
  repair and exit code 1. _(Verified 2026-07-24.)_

- [x] **M1 — Parser → canonical AST.** Recursive-descent items + Pratt expressions
  parse the module subset of `examples/forecast.wy` (module/use/struct/enum/trait/fn
  with `uses`/`requires`/`ensures` clauses, generic types, `&`/`&mut`, method chains,
  named args, list literals, `match`, `?`, holes) into an AST. Error-recovering with
  repair-carrying diagnostics (`W0100`/`W0101`) and a fixed recursion-depth guard
  (`W0102`) so `parse()` terminates on all inputs. Added `wyrd parse <file> [--json]`.
  **Test:** `wyrd parse --json examples/forecast.wy` yields `module forecast.core`
  with the 7 expected items (2 `use`, `Site`, `Risk`, `Assess`, `fetch_obs`, `main`)
  and 0 diagnostics; a truncated file yields `W0100 expected }` with an insert repair.
  _(Verified 2026-07-24: 39 tests, clippy/fmt clean. An adversarial review found an
  unbounded-recursion crash on deeply nested input and a wrong statement span; both
  fixed, with regression tests.)_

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
  excluded). _(Verified 2026-07-31: 60 tests, clippy/fmt clean. A placeholder-collision
  soundness bug was found and fixed; round-trip fidelity is pinned by a property test.
  The review run during M3 found three more canonical-form defects — see M3. Erasure is
  local-only; erasing references needs full name resolution.)_

- [x] **M3 — Effect inference (minimal).** New `wyrd-check` crate: top-level name
  resolution (duplicate defs → `W0200` + delete repair) and **least-fixpoint effect
  inference** over intra-module calls, including contract (`requires`/`ensures`)
  expressions. An annotated `uses` row is authoritative and checked — a body that
  exceeds it yields `W0201` with a **widen-the-row** repair; unannotated functions
  infer (§9.3). Added `wyrd effects <file> [--json]` (`wyrd.effects.v0`).
  **Test:** `fetch_obs`'s row contains `io.net`; a pure helper infers the empty row;
  a fn whose body exceeds its declared row yields `W0201` + widen repair; mutual
  recursion converges; checker unit tests green.
  _(Verified 2026-08-03: 77 tests, clippy/fmt clean. An adversarial review over M2 and
  M3 found and fixed four defects: `fmt` silently deleting an explicit `uses {}`, `match`
  arm bindings not shadowing during erasure (two different programs shared a hash),
  chained `?` rendering as the `???` hole token, and effects escaping through
  `requires`/`ensures`. **Type checking is deferred**: the subset has no standard-library
  signatures to check against, so M3 ships the effect half rather than a type checker
  that cannot decide anything. Effect polymorphism over function-valued params is also
  deferred.)_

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
  _(Verified 2026-08-03: 96 tests, clippy/fmt clean. **Boundaries:** no block
  expressions, so a handler arm is a single expression; values are scalars/strings/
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

**Ordering within Phase 1.** M7–M9 come before principals. The wedge is only worth
something if real programs run under it: until the language has control flow and data
structures, until capabilities perform real I/O, and until the operator — not the
program — decides what a run may touch, a recorded run has nothing real to record and a
grant protects nothing real. Principals and authorship (M10) matter most once there is
genuine work to attribute.

- [x] **M6 — Capabilities & the broker.** `capability Name { fn op(…) uses { … } }`
  declarations: authority as a value (§9.4). **Static half:** a function performing an
  effect some capability governs, without holding a capability that authorizes it, is
  **rejected at compile time** with `W2107` and a repair that adds the capability
  parameter (the flagship's beat 1). **Dynamic half:** a broker in `wyrd-eval` holds the
  authority — capability values are only handles — and enforces it at every operation:
  **attenuation** (`narrow(hosts: […])`, strictly weakening: re-narrowing intersects),
  **metering** (`metered(requests: n)`, charged along the whole derivation chain so a
  budget cannot be dodged by deriving a child), **revocation** (`revoke()`, which kills
  the whole subtree), and refusal of operations the capability never declared. A handler
  may answer a brokered operation, so authority and meaning stay separate concerns.
  **Test:** `examples/capability.wy` → `W2107` on the two functions reaching for
  `io.net` without a `Net`, and applying the compiler's repairs converges in two rounds;
  `examples/broker.wy` → the narrowed `Net` reaches `api.weather.gov` and is **denied**
  `evil.example` at runtime, and the output printed before the denial is still reported.
  _(Verified 2026-10-27: 125 tests, clippy/fmt clean; WyrdBench gained a capability
  task, 21/21 diagnostics carry repairs. **Boundaries, stated plainly:** the static
  check is *possession*, not attenuation — whether a held capability is narrow enough
  is decided by the broker at runtime; capability values are not yet **affine** (no
  ownership system); operations do no real I/O yet (M8); and the entry point still
  receives **unrestricted** root grants, which M8 replaces with operator-specified,
  default-deny grants. Scoped `grant … in` sugar moves to M10: its defining rule is the
  principal boundary, and principals do not exist yet.)_

- [x] **M7 — A language you can write real programs in.** Control flow: `if`/`else` as
  an expression, `while`, `for x in xs`, `break`/`continue`, `return`; `&&`/`||`;
  assignment (`=`, `+=`, `-=`) to `var` bindings and record fields; block expressions.
  Data: records (`Site { id: "PDX" }`, field access and update), enum values
  (`Risk.Low`, `Shape.Circle(2.0)`) with payload patterns, `Result`/`Option`
  (`Ok`/`Err`/`Some`/`None`) with **real `?` propagation**, maps. A pure standard
  library kept as data tables — string, list, and map methods, `range`, `json.parse` /
  `json.stringify` — with value semantics and copy-on-write sharing. Handlers become
  fully one-shot: an arm either resumes once or **aborts**, making the `handle`
  expression evaluate to the arm's value. Checked integer arithmetic. Deep recursion on
  a dedicated large-stack thread. New checks, each with a repair: assigning to an
  immutable binding (`let`→`var`), `break`/`continue` outside a loop, `return` inside a
  handler arm. Added `wyrd check <file> [--json]`.
  **Test:** `examples/wordfreq.wy` counts words with a loop and a map and prints the top
  entries; a `?` on `Err` returns early from the enclosing function; assigning to a `let`
  binding is rejected at compile time with a repair that converges; an aborting handler
  arm makes `handle` evaluate to its value; every new construct round-trips through
  `wyrd fmt`; a 10,000-deep recursion completes without a stack overflow.
  _(Verified 2026-11-07: 188 tests, clippy/fmt clean; WyrdBench 17/17 tasks converge
  and 25/25 diagnostics carry a repair. The tests are named after these steps in
  `crates/wyrd-eval/tests/language.rs` and `crates/wyrd-cli/tests/cli.rs`.
  **Beyond the plan:** `var` parameters and `for var` loop variables, so the
  immutable-binding repair is one inserted word; two statement-boundary rules — a `(`
  that begins a line begins a statement, and a block-like expression that begins a
  statement ends it unless the next token can only continue an expression — which fixed
  real mis-parses and make every repair safe to splice (DESIGN.md §4); a mutating
  method on an immutable binding (`xs.push(…)` on a `let`) is `W0204` too; `?` inside a
  handler arm is `W0206`, like `return`; the prelude's signatures are data in
  `wyrd-check`, held to the interpreter's implementations by a test; and a native-stack
  guard turns stack exhaustion into a diagnostic rather than a crash. **Boundaries,
  stated plainly:** no static type checker yet, so a type mismatch is a runtime error
  with a location; runtime errors do not carry repairs yet; `wyrd fmt` drops comments;
  list methods like `map` take named functions, since there are no closures; a `handle`
  does not yet subtract the effects it discharges from its function's row, so that row
  over-approximates; and maps are built with `Map.new()` / `Map.from(…)` — there is no
  map literal.)_

- [x] **M7.5 — Honest effect rows, and a compiler that answers other languages'
  habits.** Effect inference charges a body with everything it performs: ambient
  operations (`io.print(…)`), capability operations (`api.get(url)`, with the effects the
  capability declares), the rows of the functions it calls, and the rows of the
  functions it refers to as values (`xs.map(f)`). So the entry point's row bounds a whole
  run, and the interpreter stops a run whose ambient effects go beyond it. Every name a
  body uses must resolve (`W0207`); an unknown member of a namespace or enum is `W0209`;
  a misnamed method is `W0208` when the method meant can be named. Other languages'
  syntax — `let mut`, `=>`, `::`, map literals, `import` — is one diagnostic (`W0104`)
  whose repair rewrites it, and the parser reads it as the Wyrd form, so nothing after
  it cascades. `wyrd run --max-steps` sets the run's step budget.
  **Test:** a function declared `uses {}` that prints — directly, through an
  unannotated helper, through `xs.map(f)`, or through `let g = f` — is rejected with a
  widen-the-row repair; an ambient effect outside the entry point's row stops the run;
  `print`, `null`, `xs.length()`, `len(xs)`, `json.loads`, `let mut`, `=>`,
  `Map::new()`, `{"a": 1}`, and `import json` each yield exactly one diagnostic whose
  repair converges; a 3,000,000-iteration loop completes under a raised `--max-steps`.
  _(Verified 2026-11-11: 219 tests, clippy/fmt clean; WyrdBench 29/29 tasks converge
  and 39/39 diagnostics carry a repair. **Found while evaluating the language:** until
  this milestone, inference charged a body only with the rows of the *annotated*
  functions it called, so a function could print, or call an unannotated helper that
  printed, and still be reported pure; the declared-row check held only for effects that
  arrived through an annotated callee. **Boundaries, stated plainly:** a capability
  operation whose receiver's type the tree does not reveal goes uncharged when a
  built-in method shares its name (`get`), though the broker still enforces its
  authority; an unknown method with no likely meaning is left to the runtime; a function
  that only refers to an effectful function is charged with its effects, an
  over-approximation; and lambdas, `for (i, x) in …`, and string interpolation are not
  yet recognized habits.)_

- [x] **M7.6 — Function literals.** `fn(x) { x * 2 }` — a function with no name,
  written the way its type is (§9.3) — passes to `map` / `filter` / `sorted_by`, binds
  to a name, and returns from a function. It closes over the *values* of the locals it
  mentions, as they are when it is made (§9.2), so it cannot change them: a write to a
  captured binding is `W0204`, repaired by a copy local to the literal. Its effects are
  charged where it is made, so the entry point's row still bounds the run, and
  `break` / `continue` / the handler-arm rules stop at its edge. Other languages'
  literals — `|x| …`, `|| …`, `x => …`, `(a, b) => …`, `lambda x: …` — and a nested
  `fn helper(…) { … }` are one `W0104` each, repaired to the Wyrd form.
  **Test:** a literal passed to `map` closes over a local; a literal sees a local's
  value as of its making, not later writes; a literal is stored, returned, and called
  (`adder(1)(1)`); `return` inside a literal returns from the literal; a literal's
  effect is charged to the function that makes it and is answered by the handler in
  force; each foreign form converges to `fn(x) { … }` in one round; `fmt` keeps a
  one-expression body on its line and is idempotent; renaming a literal's parameter
  keeps the definition's hash.
  _(Verified 2026-11-11: 236 tests, clippy/fmt clean; WyrdBench 34/34 tasks converge
  and 44/44 diagnostics carry a repair. **Boundaries, stated plainly:** a literal cannot
  call itself, since a `let` is not in scope in its own initializer — recursion belongs
  in a named function; and a literal captures every visible local, not only the ones it
  mentions.)_

- [x] **M8 — Authority at the boundary & real I/O.** The operator — not the program —
  decides what a run may touch: `wyrd run job.wy --grant net=api.github.com
  --grant fs=./out`. **Default deny:** an entry point that asks for a capability the
  operator did not grant is refused before it runs, with a repair naming the missing
  flag. A standard prelude declares `Fs` (read, write, list, exists — confined beneath
  the granted roots, with `..` and symlink escapes refused) and `Net` (real HTTP GET and
  POST through the broker). `env` and `clock` stay handler-answered and virtual by
  default; the operator opts into real values with `--env NAME` and `--real-clock`.
  **Test:** a script reads a file under one granted root and writes a report under
  another; reading outside the root — directly, via `..`, and via a symlink — is denied;
  an HTTP GET against a local test server succeeds when its host is granted and is
  denied when it is not; running without the needed `--grant` is refused with a repair.
  _(Verified 2026-11-11: 309 tests, clippy/fmt clean; WyrdBench 37/37 tasks converge
  and 49/49 diagnostics carry a repair. The Test steps are
  `crates/wyrd-cli/tests/authority.rs`, run against the built binary, real files, and
  HTTP servers on loopback ports. **How it is built:** the interpreter performs no I/O;
  every external interaction is a call on a `Host` it is handed, made after the broker
  agrees, and a new crate, `weft-host`, is that host for the real world
  ([ADR-0004](docs/adr/0004-host-boundary-and-http-client.md)). The prelude's
  capabilities are data in `wyrd-check`, so `W2107` now governs `io.fs.read`,
  `io.fs.write`, and `io.net` in every module, and the runtime holds capability
  operations to the entry point's row as it does ambient ones. **Beyond the plan:**
  `fs.read=` / `fs.write=` grants and `net=host:port`; attenuation for files
  (`fs.narrow(dir: …)`, `fs.read_only()`); a denial by the operator's grant names the
  flag that would lift it, and a refusal offers the hosts and paths the program names;
  `--env NAME=VALUE`; and reports list a run's grants and the names — never the values
  — of its environment. **Found in review and fixed before shipping:** resolving a path
  consults the filesystem, which on Windows contacts the server a network-share path
  names, so a path is now checked as written before anything is resolved; and a
  program could set `Host`, reaching another site on the same server than the one
  authorized, so routing and framing headers cannot be set. A redirect is authorized
  hop by hop, credentials do not follow one to another origin, and URLs are parsed
  once, strictly, with the client handed the rebuilt result. **Boundaries, stated
  plainly:** GET and POST of text only; a `net` grant is an exact host, with no
  subdomain wildcard; no proxy support; HTTPS is built in (rustls) but no test
  verifies a real certificate chain, since tests never touch the public internet;
  confinement holds against the program, not against another process racing it inside
  a granted directory; an entry point taking `RootCaps` starts and is refused at first
  use rather than before running; a capability a module declares has no implementation
  but a handler; and the `wyrd.run.v0` report gained a `refused` status and the fields
  `grants`, `env`, `clock`, `refusals`, and `repair`, with nothing removed.)_

- [x] **M9 — The journal: record, replay, verify.** The T0 ledger (§13.2, §13.3):
  `wyrd run --record run.wyj` writes a hash-chained journal — a header (definition
  hashes, grants, seed, configuration) and one event per external interaction
  (operation, arguments, result, capability lineage). `wyrd replay run.wyj` re-executes
  the recorded run **offline**, answering every external interaction from the journal
  and naming the first divergence; `wyrd journal verify` checks the chain;
  `wyrd journal show` renders the run's provenance (flagship beats 3 and 5, at
  run-level granularity — per-value causality needs labels, Phase 4). The journal is a
  `Host` that wraps the real one and records what passes through it, and replay is a
  `Host` that answers from the record (ADR-0004). A value given with `--env` may be a
  secret: the journal records which variables a run was given, and a value only as
  what replay needs to answer with, never in a form `show` prints.
  **Test:** record a run that does real file and HTTP I/O, then replay it with the
  server stopped and the files deleted — identical output; flipping one byte of the
  journal makes `verify` name the broken link; editing the program and replaying
  reports a divergence naming the definition whose hash changed; recording overhead on
  an I/O-bound workload is measured and published (G3).
  _(Verified 2026-11-13: 325 tests, plus one benchmark run on demand; clippy/fmt clean;
  WyrdBench 37/37 tasks converge and 49/49 diagnostics carry a repair. The Test steps
  are `crates/wyrd-cli/tests/journal.rs`, run against the built binary, real files, and
  an HTTP server on a loopback port: a run that reads a file, sends a request carrying
  a token from `--env`, and writes a report is recorded; the server is stopped and the
  files deleted; the replay prints the same output and touches nothing. One flipped
  byte makes `verify` — and `replay`, which refuses a broken journal — name the record
  whose link broke. An edited program replays to a divergence at the first interaction
  that differs, naming `main`, whose hash changed; a refactor that behaves the same
  replays as `matched`. `show` never prints the token, though the journal holds it.
  **How it is built:** a new crate, `weft-journal`. The recorder is a `Host` that wraps
  the real one and writes each interaction before handing back its answer; replay is a
  `Host` that answers from the record and compares each call's operation, arguments,
  and provenance with the recorded one, then the output and the result. The format —
  hash-chained JSON lines, payloads stored once by hash beside the events — is
  [ADR-0005](docs/adr/0005-journal-format.md). The interpreter gained two hooks: it
  tells the host on whose authority each call is made, with the capability's lineage
  from the broker, and asks after each call whether to stop. **G3, measured and
  published** (`crates/weft-journal/tests/overhead.rs`, release build): about 8 µs per
  interaction with no I/O underneath, 16–24 µs alongside real I/O, and 3 ms per
  recorded run — +7.6% on HTTP over loopback (0.3 ms a request) and +23% on reading
  2 KiB local files (0.07 ms each). That misses the low-single-digit target for
  sub-millisecond local I/O; against a model call or a remote API, at a millisecond or
  more, the same cost is a few percent at most — by arithmetic, not measurement, since
  tests never touch the public internet. The journal keeps every payload, which a
  hash-only T0 ledger would not, so these figures bound T0 from above. **Found while
  measuring:** a first reading of +414 µs per request was the machine, not the journal
  — the same plain run varied several-fold between sittings — so the benchmark now
  interleaves its arms in a rotating order and takes the median of each round's own
  difference, and reads the per-interaction cost off a host that answers from memory.
  And each record was flushed separately, so a payload and its event cost two system
  calls; now one per interaction, with the guarantee unchanged — an interaction is in
  the file before the program sees its answer. **Boundaries, stated plainly:**
  tamper-evident, not signed; the journal holds the secrets replay needs, so `*.wyj`
  is ignored by git, and a secret a program puts in a URL, a body, or its output is
  recorded as ordinary text; a journal replays on the operating system that recorded
  it; a divergence or a broken link is reported with no repair, as runtime errors are;
  provenance is per interaction, not per value — that needs labels (Phase 4); and
  there is no hash-only mode yet.)_

- [x] **M10 — Principals & authorship provenance.** First-class principal values with
  cryptographically-bound delegation lineage (§9.5); per-definition authorship records
  (which principal, instruction hash, verification status) in the store (§6.5); scoped
  `grant … in` sugar, forbidden across principal boundaries.
  **Test:** an accepted patch records `model:…@…`, instruction hash, and delegating
  principal (flagship beat 2); "every definition authored by model X reachable from
  main" is a store query; a grant context does not cross into code running as another
  principal.
  _(Verified 2026-11-13: 358 tests, plus one benchmark run on demand; clippy/fmt clean;
  WyrdBench 38/38 tasks converge and 50/50 diagnostics carry a repair. The Test steps
  are `crates/wyrd-cli/tests/provenance.rs`, against the built binary: an agent's patch
  that reaches for a filesystem it was never handed is rejected with repairs and changes
  nothing; the corrected patch is accepted, and the store records it as written by
  `model:claude-x@2026-05` for `agent:patchbot` for `human:satchel`, with the
  instruction's hash, the hash it replaced, and what was and was not checked;
  `wyrd authors --by model:claude-x` returns the one definition of the model's that
  `main` reaches, and not the helper it also wrote; and a call inside an `as` block
  that leans on a grant from outside is `W2109`, whose repair writes the argument out,
  after which the run's journal shows the agent's reads as the agent's. **How it is
  built:** principals live in `wyrd-store` beside content hashes: `human:`, `service:`,
  `agent:`, or `model:name@version`, chained root first, each id a BLAKE3 hash over the
  parent's id and the link, so the lineage is bound into the identity. A program gets
  its principal as an entry-point parameter — the runtime mints it from `--as`, as it
  mints capabilities from `--grant` — and has `derive`, `revoke`, and `as p { … }`; the
  interpreter refuses acting as anyone but yourself or a principal derived from you, and
  revoking anyone but a descendant. Every journaled interaction carries the acting
  principal, and replay compares it. `grant … in` is a checker-side elaboration
  (`wyrd elaborate` prints it) into explicit arguments, applied by `run_in_world`; no
  kernel primitive was added. The store is a hash-chained log, `wyrd.store.v0`, of kept
  texts and admissions, written by `wyrd admit` before the module itself, so a change
  never lands unrecorded ([ADR-0006](docs/adr/0006-principals-and-authorship.md)).
  **Beyond the plan:** `--as` on `run`, a new example (`examples/delegate.wy`), a
  WyrdBench task for `W2109`, and admission that splices a patch in by span, so the
  module's comments survive. **Boundaries, stated plainly:** chains are bound by hashes,
  not signed — they show how a principal was derived, not that its root agreed — and an
  author is the operator's word, recorded faithfully and not verified; authorship is on
  the record only for what came in through `wyrd admit`; `authors` follows names, so a
  local that shares a module item's name counts as a use of it; a grant fills only
  trailing parameters typed as capabilities, on direct calls of module functions; a
  handler arm runs as the principal that performed the operation it answers; and, with
  no type checker yet, a call's arity is checked when it runs.)_

- [ ] **M11 — `libweft` & the Python SDK slice.** The broker and journal embeddable in
  direct mode (§9.6, §15.3); a Python SDK slice at process granularity, honestly labeled
  as coarser than the language (§15.4).
  **Test:** a Python program records a journaled, replayable run of its tool calls
  through the SDK; the SDK's trace states its own granularity ceiling.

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

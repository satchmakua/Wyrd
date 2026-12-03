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

**Closing Phase 1.** Four milestones close it, and each answers to the gate. M11 makes
the kernel embeddable. M12 ships the gate's fifth beat, the causal answer. M13 measures
G1, the kill criterion for the whole thesis, which §18 sets for the end of this phase: if
a frontier model cannot reach checking Wyrd within five repair rounds, §18's response is
to simplify the surface *before adding features*, so the measurement came before
anything that adds surface — including what the first application needs (M15–M17).
**It is in: G1 is met** (M13, below), met again after M13.5 fixed what the measurement
found where a model got stuck, and a third time after M13.6 paid what Phase 0 left owing
— static types (§17) — and held repairs to what they do, not only to checking. M14
wrote down the authority-safety theorem the gate names, with the code and tests behind
each lemma. M14.5 runs the flagship demonstration end to end, published beside the
learnability number. **With it, Phase 1's gate is met — on the interpreter**, with the
flagship's model turns scripted; the same demonstration on compiled code is Phase 2's.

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

- [x] **M11 — `libweft` & the Python SDK slice.** The broker and journal embeddable in
  direct mode (§9.6, §15.3); a Python SDK slice at process granularity, honestly labeled
  as coarser than the language (§15.4).
  **Test:** a Python program records a journaled, replayable run of its tool calls
  through the SDK; the SDK's trace states its own granularity ceiling.
  **How it is built** ([ADR-0008](docs/adr/0008-weft-for-processes.md)): a new crate,
  `libweft`, whose `Session` is a run without a program — `Fs` and `Net` minted from the
  operator's grants as a run's are, every call held by the same broker with the same
  checks in the same order, and the host the embedder gives it: the real one, the
  journal's recorder around it, or a replay. `Host` gained `tool`: a live host runs the
  process's code, the recorder journals the call, and a replay answers it without
  running it. A denial ends the session, as it ends a run. `wyrd session` serves one over
  JSON lines (`wyrd.session.v0`), live, `--record`ed, or `--replay`ed under the journal's
  own grants; its greeting, and the `process` note every journal it records carries,
  state the ceiling row by row — per call, per process, the main file by hash.
  `journal show` prints it, and `wyrd replay` says a process replays by running again
  under the SDK. The Python SDK (`sdk/python`) is the standard library and nothing else:
  `weft.Session`, `@session.tool`, and `Denied`/`Stopped` that `except Exception` does not
  swallow. **Shown:** `crates/wyrd-cli/tests/python_sdk.rs` runs the SDK's seven tests
  and a triage example — recorded, then replayed with its issues deleted, the same report
  from the journal alone and no tool run — and checks the journal names the SDK and its
  ceiling; CI installs Python for it.

- [x] **M12 — `wyrd why`: the causal answer (flagship beat 5).** For any output of a
  recorded run — a file it wrote (`--output PATH`), any interaction (`--event N`), or its
  result (`--result`) — the chain that produced it: the interaction itself and the bytes
  it carried, by hash; the code — the chain of calls that performed it, and every
  definition that had run before it — each with its content hash and, from the store,
  its author chain and instruction; the authority, as the capability's lineage back to
  the operator's grant and the principal it acted as; every observation the run made
  before it — files read, responses, environment values, real-clock readings, by hash,
  secrets by size only; and what the run was pinned to: seed, clock policy, program
  hash. This needs two more facts in the journal, both additive: the call chain at each
  interaction, and which definitions have run since the one before. **Run-level, stated
  as such:** the definitions and observations listed are everything that *could* have
  contributed to the output, an upper bound; which ones actually did needs labels
  (Phase 4), and `why` says so in its own report. JSON face `wyrd.why.v0`; an output the
  run never produced is refused, with the outputs it did produce as the repair.
  **Test:** record `report.wy` after admitting it to a store, then `wyrd why run.wyj
  --output out/report.txt` names the write performed in `main`; lists `load`,
  `summarize`, and the other definitions that ran before it, with their hashes and
  authors; and names the read of `observations.json` by hash, the `fs.write=out` grant
  and its lineage, the principal, and the seed and clock. On the journal of an edited
  program, the definitions named are the ones that ran; a journal with a flipped byte
  is refused; the `--json` report round-trips through `serde_json`.
  **How it is built:** the interpreter keeps a call stack and the set of definitions
  entered since the last operation it told its host about, and every operation's
  provenance now carries both — `calls`, outermost first, with a function literal named
  for the definition it is written in, and `ran` — while a last `end` provenance carries
  what ran after the last interaction into the journal's end record. Replay ignores both,
  so a refactor that behaves the same still replays as matched. `wyrd why` reads a
  verified journal and, for `--output`, `--event`, or `--result`, unions `ran` up to the
  output, takes each definition's hash from the journal's header and its author and
  instruction from the store's log, and lists the observations before it (reads, lists,
  existence checks, responses, variables, clock readings, a process's tool answers), the
  capability's lineage, the principal, and what the run was pinned to. A journal recorded
  before calls were lists every definition and says so; a process's journal answers at
  process granularity. **Shown:** `crates/wyrd-cli/tests/why.rs` — the roadmap's test on
  `report.wy` admitted then recorded (the write in `main`; `load`, `summarize`, `line`,
  `temperature`, `main` with hashes and authors; the read by hash; the grant, its
  lineage, the principal, seed, and clock), an edited program that no longer runs `line`,
  a flipped byte refused, an unproduced output refused with the produced ones as the
  repair, the result, an older journal, and a Python-session journal.

- [x] **M13 — G1, measured: a frontier model in the repair loop.** The learnability
  number §7.1 and §18 call for, measured before anything adds surface. The protocol:
  each task gives a model the task's specification — the broken program and what it
  should do, or a signature with a hole and its obligations — and the model returns a
  whole program; it is checked; the structured diagnostics, repairs included, go back;
  up to five rounds. A task **converges** when its program checks cleanly, fills every
  hole, and — where the task states one — produces its expected result, run in a world
  that grants nothing. Two conditions, both published: **cold** (the task and the
  diagnostics only, which is G1's definition) and **with a one-page language card**.
  The suite (`bench/learnability-tasks.json`): WyrdBench's 38 tasks plus 12 authoring
  tasks that fill holes from specifications, its BLAKE3 hash published with the
  results; the card is `bench/learnability-card.md`, the model and budget are in
  `bench/learnability-config.json`. The harness is itself a Wyrd program
  (`bench/learnability.wy`): it reaches the model only through `net=<model host>`,
  metered to the request budget it is given, and checks candidates with the
  toolchain exposed as pure functions — `wyrd.check(source)`, `wyrd.run(source,
  entry)`, and `wyrd.hash(text)`, which grant nothing. It never starts a request that
  could pass its budget or its meter, waits out a busy service with `clock.sleep`
  (journaled, and not waited again on replay), and counts a task an API error cut
  short as unfinished, not failed. Its run is recorded, so **the published number comes
  with a journal that anyone can replay offline to the same number.** For that journal
  to be publishable, the model's API key must never enter it: **credentials held by the
  broker** (ADR-0007) — `--credential HEADER@HOST[:PORT]=ENV` has the host attach a
  header to requests to that exact authority, never to the program's values, never to
  a redirect elsewhere, and the journal records which credential was attached, never
  its value. **The gate (§18):** at least
  80% of tasks converge within five rounds, cold. If not, §18's response stands: the
  surface is the defect, and it is simplified before M15–M17 add to it.
  **Test:** the full loop runs in CI against a fake model on a loopback port —
  converging, failing, and malformed answers all handled — and its journal replays to
  the same report; a program cannot read a credential, and the journal of a credentialed
  run contains no trace of its value; the real measurement's report states the model and
  version, the date, the suite's hash, pass@1-with-repair at N ∈ {1, 3, 5} for both
  conditions, and the rounds distribution, and its journal replays to it.
  **How it is built:** the harness never starts a request whose worst case could pass
  its budget, nor one past the meter the broker holds it to (the broker would stop the
  whole run there, before the report); it waits out a busy service with `clock.sleep`,
  a new ambient operation that really waits only under `--real-clock` and is answered at
  once on replay. The report names the suite and card by BLAKE3 (`wyrd.hash`), the model
  that answered, and the date, and counts a task an API error cut short as unfinished,
  not failed. A recorded response keeps the identifiers a server sends with it, so the
  journal is published through `wyrd journal redact`, which leaves named response
  headers out, links the chain again, and names the recording's head in the copy's
  header; replay never compares a response, so the copy replays as the recording does.
  **G1, measured and published** (2026-11-17, `claude-opus-5-5` at effort `medium`, 133
  requests, $1.61; [`bench/results/README.md`](bench/results/README.md)): **met** — all
  38 WyrdBench tasks converge within five rounds, cold, 35 in the first. Authoring costs
  more: cold, 1 of 12 first time, 8 within three rounds, 10 within five; with the card,
  12 of 12 first time. The journal, `bench/results/learnability.public.wyj`, replays to
  the same report. What it does not show: one model, one run, and a suite near its
  ceiling, whose repairs are judged by checking, not by behavior — every converged
  repair was read against its original, and each makes the change its defect calls for.
  **Found while measuring:** both cold authoring failures were runtime errors with no
  repair — `counts = counts.set(…)` left the map `()`, and `get` printed `Some(10)` —
  which puts repairs on runtime errors, and static catches for those two forms, first in
  line for the next learnability work. And the harness refuses a new hole in a repair,
  though the compiler's repair for an undefined name declares one (`W0207`): three
  trials spent a round on it, and a later suite should allow a hole for a definition the
  program never had.

- [x] **M13.5 — What G1 found: repairs where the model got stuck.** M13's failures,
  fixed where they happened ([`bench/results/README.md`](bench/results/README.md)).
  **Runtime errors carry repairs** (§6.3): a runtime error becomes a structured
  diagnostic — a code, its span, and a machine-applicable repair wherever one can be
  named — first for the classes the measurement hit: a method the value does not have
  (name the value's kind, and the method of that kind nearest the name used), and an
  `Option` or `Result` used where its contents were meant (`.unwrap_or(…)`, `?`). Two
  checks the checker can decide without types: **`x = x.set(…)`** — a method that
  changes a `var` in place returns `()`, so assigning its result back loses the value
  (repair: drop the assignment); and **an `Option` turned into text** by `to_str` or `++`
  straight from a method that returns one (repair: `.unwrap_or(…)`). **A function
  literal takes what a named function's signature takes** — parameter types, `-> T`, and
  a `uses` row, the row checked as a named function's is — because that is the form the
  model wrote first. **The harness** allows a repair to add a hole for a definition the
  program never had, which is the compiler's own repair for an undefined name
  (`W0207`). Then G1 is measured again, cold and with the card, and published beside the
  first, with the harness's change stated.
  **Test:** the two programs that never converged — `counts = counts.set(…)` and
  `items.get(k).to_str()` — each get a diagnostic whose repair, applied, makes `main`
  return the expected value; the annotated literal from the calibration run checks;
  WyrdBench gains a task for each new diagnostic and its coverage stays at 100%; the
  re-measurement's report and journal are published.
  **How it is built:** a runtime error is a diagnostic
  ([ADR-0009](docs/adr/0009-runtime-errors-as-diagnostics.md)): `RuntimeError` carries a
  repair, `EvalError::code` gives each class a code (`W30xx`; `W2110`/`W2111` for
  authority refused at run time), and `wyrd run`, `wyrd run --json`, and `wyrd.run`
  report it in the checker's shape. The runtime names the repair from the value it met:
  a map's `insert` is `set` (`habits::KIND_METHODS`, then the general aliases, then a close
  spelling of that kind's own methods; `W3001`); `sort` on a value nothing holds is
  `sorted` (`W3002`); an `Option` or `Result` where its contents were meant — an operand,
  its contents' method, a field — takes `?` where the running function gives back the
  same kind, `.unwrap()` where there is a value, and `.unwrap_or(zero)` where there is
  none and the kind needed is known (`W3003`). The prelude's rows say what each call
  gives back (`Returns`: nothing, an `Option`, a `Result`, a value), and the checker relies
  on it where every candidate agrees: `x = x.set(…)` is `W0210`, and an `Option` or
  `Result` turned into text straight from its call is `W0211` — repaired with `.unwrap()`,
  or `?` in a function that gives back the same kind, not `.unwrap_or(…)`: a default
  cannot be named without types, and a wrong one fails as quietly as `Some(10)` did. A
  literal takes `uses { … }`, checked as a named function's row is (`W0201` on its own
  clause), and its maker is charged that row. The transcripts showed more than the
  report had: three repairs that sent the model the wrong way — `counts[word] = v` was
  offered `==`, a body written `= expr` was offered `= ???` (and cascaded), `Str.from(n)`
  was offered a parameter named `Str` — and `points[0]`, which Wyrd does not have,
  silently parsed as two statements. Each is now one `W0104` (or `W0207`) with the right
  edit: `xs.get(i).unwrap()`, `xs.set(i, v)`, the expression as the body's block,
  `n.to_str()`; a `;` is reported as the habit it is. A tree with only such habits in it
  is whole, so the checker judges it in the same pass, and a model hears about `let mut`
  and `split_whitespace` in one round instead of two. The harness lets a repair declare
  a hole for a definition the program never had, sends a runtime error as the runtime's
  diagnostic, runs `main` for a repair task that states what it returns, and states its
  rules in the report. **Shown:** `crates/wyrd-bench/tests/what_g1_found.rs` — the
  model's own programs from the first run's journal, repaired mechanically by the
  toolchain to the expected value: the two that never converged (`W0210`; `W0211`),
  `word-counts` round 3 (`W3001` then `W0210`) and round 4 (`W0104`), `inventory` round 1
  (`W0104`, `W0207`, `W0211`, `W3002`), `farthest-point` round 1, `sum-of-squares` round 1;
  the calibration literal checks, runs, and is held to a narrowed row. WyrdBench gains 11
  tasks (49; 61 of 61 diagnostics carry a repair, all converge, three by running `main`).
  **Measured** (2026-11-17, `claude-opus-5-5`, $1.63; [results](bench/results/README.md)):
  **G1 met** — cold, 49 of 49 WyrdBench tasks within three rounds, 47 in the first; 12 of
  12 authoring tasks within five, where M13 left two that never converged (`word-counts`
  and `inventory`, now four rounds each, through `W3001`, `W0211`, and `W3002`); with the
  card, 12 of 12 first time. On the 50 tasks both runs share, cold authoring took 30
  requests where it took 38. Every converged repair was audited: 76 of 98 are exactly the
  compiler's own fix, and the other 22, read by hand, are correct. The journal is
  published as `bench/results/learnability-2.public.wyj` and replays exactly with this
  toolchain. The first journal does not: replay runs the harness again, and M13.5
  changed what the compiler answers it (it stops at event 127). A journal does not yet
  name its toolchain.
  **Found while measuring:** five of the compiler's own repairs check but are wrong —
  `W0202` and `W0203` turn `resume(1)` into a bare `resume`, `W0002` closes a string at the
  end of its line, `W0207` renames an undefined `g` to an `f` of another arity, and the
  repair for a write to a captured variable leaves `total` returning 0 — and WyrdBench
  counts them converged, since it judges by checking. Also: `[x, ..rest]` patterns are
  repaired to `_`; `Map.empty()` to `Map.from`; `int.to_string(n)` is offered a
  parameter; `fn(x) => expr` and a `with` handler still cascade; the harness counts a bare
  signature as a definition the program had. Each fix changes what the harness asks, so
  they are left for M13.6, which changes the diagnostics anyway and measures again.

- [x] **M13.6 — Static types (Phase 0's debt).** The design puts types in Phase 0 (§17);
  M3 deferred them because there were no standard-library signatures to check against,
  and since M7 there are. A checker over the kernel's types — `Int`, `Float`, `Bool`,
  `Str`, `List`, `Map`, `Option`, `Result`, records, enums, function types, capabilities,
  and `Principal` — with inference inside a body and annotated signatures as the
  contract between definitions. **Gradual where the program is silent:** an unannotated
  parameter has the unknown type and what flows through it is checked at run time, as
  everything is today, and the report says how much of a program was typed statically
  (§11.1). Every type error carries a repair: a conversion, `.unwrap_or(…)` or `?` for an
  `Option` used as its contents, the method the value does have. A static arity check for
  calls to module functions comes with it (outstanding since M8), and M13.5's two checks
  become type rules. With it, what the second G1 measurement found: the five repairs that
  check but are wrong (WyrdBench converges a task only when the result also keeps what
  the broken program did, where a task states it), list patterns, `Map.empty()`, lower-case
  type names, `fn(x) => expr`, and the harness's rule for a bare signature. Changing what
  the compiler says changes what the harness asks, so G1 is measured a third time.
  **Test:** every example, every WyrdBench program, and every authoring reference
  checks; the M13 failures are caught before they run, each with its repair; a corpus of
  seeded type errors is each caught with a repair that, applied, checks; no program that
  runs today is rejected unless it would fail at run time; the `--json` report counts
  the expressions typed statically and those left to run time; the second measurement's
  findings each get the right repair, and G1 is measured again and published.
  **How it is built:** the checker types what a program states and reports only what is
  certain ([ADR-0010](docs/adr/0010-gradual-static-types.md)). Every prelude row carries
  its signature as text — `(Int) -> Option[T]` — which `wyrd-check/src/ty.rs` reads, and
  `types.rs` walks each body with them: a literal, a declared parameter or result, a
  struct's fields, and what a prelude call gives back are known; everything else is
  unknown, and unknown is never an error. A function's declared signature is all its
  callers know of it, and a `var` has the type every assignment to it agrees on. Each
  report carries its repair: an `Option` or `Result` where its contents were meant
  (`W0212`: `?` or `.unwrap()`), an operator on types it does not take (`W0213`: `++` for
  text, `.to_float()`), a value where another type is declared (`W0214`: the conversion),
  a condition that is not a `Bool` (`W0215`: `!= 0`, `.is_some()`, `!xs.is_empty()`), a
  `for` over a number (`W0216`: `range(n)`), the wrong number of arguments (`W0217`, the
  arity check outstanding since M8), a field its owner lacks (`W0218`), an in-place method
  on a value nothing holds (`W0219`: `sorted`), and a method the receiver's type does not
  have (`W0208`, now on any typed receiver and on a capability's operations). M13.5's two
  checks are cases of the same walk and keep their codes. `wyrd check` says how much it
  typed — `types: 101 of 109 expressions typed` for `examples/wordfreq.wy`, and per
  function under `--json` — as a count and no more: no check is inserted where a value of
  unknown type meets a declared one, so there is no soundness claim. The second
  measurement's findings: `W0202` keeps the value resumed with and `W0203` makes the
  `resume` call the whole arm; an unterminated string ends before the closers it never
  opened; an undefined name is offered another only if it is near and takes the arguments
  given, so `g(1)` beside a no-argument `f` is declared, not renamed; a write to a captured
  variable in `xs.map(fn(x) { sum += x })` is repaired to the `for` loop; a `match` by list
  patterns is read as the `is_empty` and `len` tests it stands for; `fn(x) => expr` is a
  literal; `Map.empty()` is `Map.new()`; `int.to_string(n)` is `n.to_str()`. Found on the
  way and fixed with them: a signature with no body was repaired to `{}`, which checks
  and gives back nothing, and is now a hole; a fold over a typed list is rewritten as its
  `var` and `for`; `fs.read_file` is `read`; a repair of several lines is written at the
  depth of what it replaces. `wyrd.check` names the functions nothing has written, so the
  harness lets a repair declare a hole for one; and a repair task that states what `main`
  returns is told that value and held to it.
  **Shown:** a corpus of 46 seeded type errors, each caught once with a repair that,
  applied, checks (`types.rs`); every prelude method, function, and ambient operation
  called with sample arguments, and what the interpreter gives back held to its declared
  signature (`wyrd-eval/tests/signatures.rs`); the first run's `.insert` on a map and
  `sort` on a value nothing holds, which used to stop the run, reported before it
  (`what_g1_found.rs`). WyrdBench has 69 tasks — 15 for types, 2 for faults on values
  whose type the checker cannot see — and 52 of them state what `main` returns, so a
  repair that only checks no longer converges: 69 of 69 converge, and 74 of 74
  diagnostics carry a repair. Nothing that ran is rejected: every example, the harness,
  every authoring reference, and all 220 programs that converged in the first two
  measurements check cleanly. One clause of the Test is held as the checker's design has
  it rather than as written: a value that contradicts a type the program itself declares
  is reported (`W0214`), though the run, which erases types, would not have stopped. 450
  tests pass.
  **Measured** (2026-11-18, `claude-opus-5-5`, $1.80; [results](bench/results/README.md)):
  **G1 met** — cold, 69 of 69 WyrdBench tasks in the first round, 52 of them held to what
  `main` returns; 12 of 12 authoring tasks within three rounds, where the second
  measurement needed five; with the card, 81 of 81 first time. On the 12 authoring tasks,
  the same in all three measurements, cold took 38 requests, then 30, then 26.
  `first-negative` went from four rounds to two — its list patterns are repaired to the
  tests they mean — and `inventory` from four to three: its four type errors came back in
  one round. Every converged repair was audited: 128 of 138 are exactly the compiler's own
  fix, 104 are held to behaviour by the harness, and the ten that differ, read by hand,
  are correct. The journal is published as `bench/results/learnability-3.public.wyj` and
  replays exactly with this toolchain; the first two stop at event 13 with it, where a
  repair M13.6 corrected is sent.
  **Found while measuring:** `m.get(k, 0)` checks and stops at run time with no repair
  (Wyrd has `get_or`; a prelude method's argument count is not checked statically);
  `fn(x: T) -> U => expr` and `handle … with { … }` still cascade; `Nil` and `Cons`
  matched against a list check and stop with no repair (patterns are not typed);
  `int_to_str(i)` and `tail(xs)` are declared as holes. And a body written `= expr` is the
  commonest first mistake — nine of twelve first programs, cold (first written here as
  ten) — which the hole form `= ???` invites: whether that should simply be a body is a
  question for the language, to be decided, not repaired around. Each fix changes what
  the harness asks, so they wait for the next change to the diagnostics and a
  measurement with it (M17.5).

- [x] **M14 — Authority safety, on paper.** The theorem the Phase 1 gate names, stated
  over Stratum 0 as built: a run's external interactions are contained in the authority
  its operator granted, as attenuated along each capability's chain and not revoked,
  performed only by principals derived from the run's principal, and within its entry
  point's effect row. Lemmas: no ambient authority (every interaction is a host call the
  broker authorized); unforgeability (capabilities are minted only from grants or by
  attenuation); monotone attenuation; total revocation of a subtree; the runtime's hold
  on the entry row; principals that only narrow; and grant contexts that elaborate to
  explicit passing and never cross `as`. Assumptions stated plainly: a trusted host, no
  FFI, one thread. Mechanizing it is G6, before 1.0.
  **Test:** `docs/authority-safety.md` states the theorem, sketches each lemma's proof,
  and cites for each the code that enforces it and the test that exercises it — and every
  cited test exists and passes.
  **How it is built:** [`docs/authority-safety.md`](docs/authority-safety.md) defines a
  run's *external interactions* — the calls on the host that ask the world for something:
  where a path leads, a read, a write, a request, an environment variable, the real clock
  — and states six clauses for each one: resolution, files, requests, ambient
  observations, principal, and row. Eight lemmas carry it: no ambient authority,
  unforgeability, monotone attenuation with budgets charged along the chain, total
  revocation, a path judged as written and as it resolves (and a request going where its
  URL says), the runtime's hold on the entry row, principals that only narrow, and grant
  contexts elaborated away. Each has the reason it holds, the functions that enforce it,
  and the tests that exercise it, cited as `path.rs::name`. Writing it found one place
  the build was looser than the statement: a filesystem operation outside the entry row
  was stopped before it read anything, but after the path had been resolved. The row is
  now checked first.
  **Shown:** `crates/wyrd-eval/tests/authority_safety.rs`. An oracle written against the
  operator's flags — not against the broker — judges every interaction a watched world
  sees while 20 programs try to reach past a grant: `..`, a link out, an absolute path, a
  write under a read grant, narrowing outward, a revoked capability and its child, a
  capability carried through a list and a literal, an ungranted host, a redirect out, a
  spent meter, a `Host` header, an ambiguous URL. Each interaction is also held to the
  run's principal and its row. The broker gains two property tests over 2,000 seeded
  derivation trees each: a derived capability admits nothing an ancestor refuses, and a
  revocation takes the whole subtree and nothing else. Two structural tests scan the
  sources: the crates a run is made of name nothing that reaches the world and depend on
  nothing that could, and a capability value is constructed in four places. And every
  citation in the document is checked to exist, so the document cannot drift from the
  code unnoticed: it cites 34 pieces of code and 44 tests, all passing. The evidence is graded in
  the document — by construction, property-tested, by example — and none of it is called
  a proof. Mechanizing the statement is G6.

- [x] **M14.5 — The flagship, end to end (Phase 1's exit).** The demonstration Phase 1's
  gate names (§1.5, Appendix A), run as one script: a change written by a model is
  **rejected by grant** — it reaches for authority its routine was not granted, and the
  refusal names the grant; it is **repaired from the diagnostic** and **accepted,
  verified**, on the record with its author's chain (`wyrd admit`); the routine runs
  **recorded**; the record **replays** offline; and `wyrd why` gives the **causal
  answer** for its output. Published as a transcript beside the learnability number. The
  interpreter's version, stated as such: on compiled code it is Phase 2's.
  **Test:** with the model's turns scripted, a CI test runs the demonstration end to end
  and checks each beat against the published transcript; a run that skips a beat — an
  unpermitted grant, an unrepaired change, an edited journal — stops at that beat with
  the diagnostic it should.
  **How it is built:** [`examples/flagship/`](examples/flagship/README.md) — a module with
  one hole, `fetch_obs`, in a routine handed an `Fs` and nothing else; the instruction it
  is filled against, which offers the network or a file; the two changes; and the beats
  as data (`beats.txt`), run in order by `flagship.sh` and by CI. The first change calls
  `net.get(…)`: admission rejects it — `net` is not defined, and the repair says
  authority arrives as a value and names `net: Net` — and nothing changes. The second
  reads the file through the `Fs` the routine holds: admitted, with what was checked and
  what was not, under `human:satchel/agent:patchbot/model:scripted@1`, against the
  instruction's hash. Without a grant the routine does not start (`W2108`, naming the
  flags). Granted its two directories it runs, recorded; `wyrd journal verify` and
  `wyrd replay` reproduce it from the record alone; and `wyrd why` answers for the
  forecast it wrote: the write, the three definitions that ran with their hashes and
  authors, the one file read, by hash, and the grant. The model's turns are scripted, and
  the principal says so; a model doing this loop for real is what the three G1
  measurements record.
  **Shown:** `crates/wyrd-cli/tests/flagship.rs`. The beats print
  [`transcript.txt`](examples/flagship/transcript.txt) — the directory and the two hashes
  that cover a time masked, every other hash the same on every machine — and the test
  fails when they stop. Each beat is also checked for what it claims through `--json`:
  the rejection leaves the module and the record byte for byte as they were; the
  admission records the chain and the instruction; the replay runs with the data and the
  output deleted and writes nothing; `why` names `fetch_obs` as the model's and the rest
  as the person's. A beat cannot be skipped: the rejected change does not land and a run
  stops at the hole; a change that takes `net: Net` up to the entry point is admitted,
  and then the run is refused for the grant the operator did not give, by name
  (`--grant net=api.weather.gov`), or, given another host, stopped at the request by the
  broker; and a journal with the reading edited is refused by `verify`, `replay`, and
  `why`. 465 tests pass.
  **What it is not**, as the example's README says: the interpreter's version, with
  structural checks only, a rejection at the name rather than at a comparison of grants,
  no model inside the run, and a causal answer at run level. **Phase 1's gate is met on
  those terms** (§17): the flagship's beats of rejection, verified acceptance, recorded
  run, and causal answer, and the authority-safety theorem on paper.

## The first application: Reeve (alongside Phase 2)

Reeve is an agent that acts in a person's accounts by writing its plan as a Wyrd program:
the plan is checked, the person approves a warrant rather than code, a preview shows
exactly what it will do, it does exactly that, and its account is the journal. It is
specified in [`docs/reeve.md`](docs/reeve.md). These milestones build what it needs and
then Reeve itself; they add surface, so they start only after M13's number is in.

- [x] **M15 — Model calls as a capability.** A prelude `Model` capability:
  `model.complete(prompt)` and `model.extract(text, shape)`, performing a new effect,
  `io.model`, so a row shows which functions call a model; granted per model by exact id
  (`--grant model=<provider>/<id>`), metered in tokens and money
  (`model.metered(tokens: …, usd: …)`), with credentials attached by the broker (M13).
  Each call is an interaction in the journal — prompt and response as payloads, tokens
  and cost recorded — and `why` lists model calls among what an output depended on. A
  model call carries no tools: what comes back is data, never authority.
  **Test:** against a fake model server on a loopback port, a program's calls are
  refused past their token and money budgets, refused for a model it was not granted,
  recorded with their usage, and answered from the record on replay; `why` on an output
  names the model calls before it.
  **How it is built** ([ADR-0011](docs/adr/0011-model-calls-as-a-capability.md)): `Model`
  is a row of the prelude like `Fs` and `Net`, with no kernel primitive behind it. The
  operator grants a model by its exact id (`--grant model=anthropic/claude-haiku-5-5`),
  and says what is known of it with two more grants that grant nothing: its price
  (`model.price=<provider>/<id>=<in>:<out>`, dollars per million tokens) and where its
  provider's calls go (`model.endpoint=<provider>=<url>`). A call names no model: it
  goes to the one every limit on its capability's chain names, so a program handed
  several chooses by narrowing (`model.narrow(models: […])`) and a call that could go
  to several is refused. Budgets — `model.metered(calls: …, tokens: …, usd: …)` — are
  held before a call, against the most it could take (a token a byte for what it
  sends, and all the output it allows), and charged after it with what the service
  says it used; a budget in dollars on a model with no price refuses. The request
  carries no tools. `extract` takes a shape written as data, tells the model the text
  is something to read and not to obey, and then checks the answer against the shape
  and keeps exactly the fields asked for. The key is a credential the host attaches
  (M13), and a model call has its own time limit (`--model-timeout`, ten minutes). The
  host interface gains one method, `model`; a recording host writes the call down with
  its prompt, answer, tokens, and cost, and a replaying host answers from that. A run
  that called a model says what its calls came to, and `wyrd why` names the models an
  output came after.
  **Shown:** `crates/wyrd-cli/tests/model.rs`, with the built binary against a stand-in
  service on a loopback port. `examples/triage.wy` sorts three issue reports in six
  calls, within a budget for the run and one for each issue; the third report tells
  its reader to run a command and take a grant, the stand-in does as it is told, and
  what reaches the program is a changed priority and nothing else. Every request
  carried the key and no tools, and the journal holds no byte of the key. A program
  that names a model it was not granted is refused before anything is sent (`W2110`,
  naming `--grant model=…`), and with nothing granted does not start (`W2108`). Three
  questions under `tokens: 190` get two answers and a refusal that says what was left
  and what the third could take; under `usd: 0.0006` at $1 and $5 a million tokens,
  one answer and a refusal; with no price, none. The recorded run verifies, replays to
  the same output with the service asked nothing, and `wyrd why` on its report lists
  the six calls and `models asked: anthropic/claude-haiku-5-5 (6 calls)`. Beneath that:
  the broker's limits and budgets over 2,000 seeded trees of narrowings and budgets,
  with the test keeping its own account; the real host's request, checked field by
  field on a real socket, a redirect not followed; and the authority-safety document's
  new clause and lemma, with 14 more programs judged by its oracle (34 in all).
  512 tests pass; the third G1 journal still replays to the same 514 interactions.
  **What it is not:** one provider and one request shape — text in, text out, no
  streaming, images, or conversations. The bound a budget holds a call to assumes a
  token is never less than a byte and that the service stops an answer at its limit; it
  has been run against a stand-in, never a real service. Money is the service's count
  at the operator's price, not a bill. A budget is set by the program holding the
  capability; an operator cannot yet set one from the command line (M16). An answer is
  checked for its form, never for whether it is true. A program granted a provider's
  host as a `Net` can still write the request itself. And a session, or the Python
  SDK, brokers no model calls: it refuses the grant.

- [x] **M16 — Narrowing by argument, and HTTP beyond GET and POST.** Capabilities
  narrowed by what their operations may be given, not only where they reach:
  `net.narrow(methods: ["GET"])`, and for capabilities a module declares, narrowing
  over named arguments (`issues.narrow(repo: "satchel/wyrd")`), checked by the broker on
  every operation. Grant flags gain the same scopes, so an operator can mint a capability
  already narrowed. Each limit is data, shown in reports and the warrant, and a refusal
  names the limit that refused. `Net` gains PUT, PATCH, and DELETE, JSON bodies, and
  response headers.
  **Test:** a capability narrowed to one repository is refused on any other, however
  the argument is spelled; a narrowing can only shrink; a GET-only `Net` refuses a POST;
  PATCH and DELETE reach a loopback server only when granted.
  **How it is built** ([ADR-0012](docs/adr/0012-narrowing-by-argument.md)): two more
  kinds of limit in the broker, and no kernel primitive. A `Net` narrowed by method
  (`net.narrow(methods: ["GET"])`) has each request's kind checked before its host, on
  every hop of a redirect. A capability a module declares, narrowed by argument
  (`issues.narrow(repo: "satchel/wyrd")`), has each operation's arguments checked
  before any handler is asked: compared exactly, as the text, whole number, or `Bool`
  each is; refused if the operation does not take the parameter, since it could not be
  held to it; and refused if an argument is named for one parameter and put in
  another's place, so that what is judged by name is what the handler's arm receives
  by position. The grant flags that narrow — `net.methods=…`, `net.requests=<n>`,
  `model.calls|tokens|usd=…` (the operator's budget that M15 left out), and
  `<Capability>.<parameter>=<value>` — are the same derivations, made by the runtime
  before the program holds anything and marked as the operator's: a refusal by one
  says so and names the flag, and one that narrows something the program does not
  have stops the run before it starts (`W2112`). A `narrow` that names something its
  capability cannot be narrowed by is rejected before the program runs, with the
  nearest name as the repair (`W0220`). A refusal carries the limit that refused as
  data under `--json`. `Net` gains `put`, `patch`, and `delete`; a map or a list as a
  body is sent as JSON; the real host makes the kind of request it is asked for or
  none. Response headers were already in `Response` (M8).
  **Shown:** `crates/wyrd-cli/tests/narrowing.rs`, with the built binary against a
  stand-in for an issue tracker on a loopback port. `examples/issues.wy` declares
  `Issues`, implements it over a `Net` in one handler, and is handed both narrowed:
  one read and two writes reach the server, the writes as JSON. Run for
  `satchel/other`, `Satchel/Wyrd`, `satchel/wyrd/`, `satchel/wyrd/../other`, or
  `satchel%2Fwyrd` against a grant of `satchel/wyrd`, it is refused each time before
  anything is sent, with both values quoted and the flag that would allow it. Granted
  only GET, its read is made and its first write refused; granted two requests, the
  third is refused. A program that amends and then removes a thing makes neither
  request under `net.methods=GET`, the PATCH and not the DELETE under `GET,PATCH`, and
  both with no limit on methods, recorded and replayed as what they were. A flag
  naming a parameter `Issues` does not have stops the run with the one that was meant.
  Beneath that: the broker over 2,000 seeded trees of narrowings by method and by
  argument (whatever a capability admits, every ancestor admits); every way of
  spelling, placing, and typing an argument through the interpreter; a redirect that
  would continue as a kind of request not allowed; the session holding the operator's
  methods; and the authority-safety document's clause for requests extended to their
  kind, a lemma for arguments, and 11 more programs judged by its oracle (45 in all).
  542 tests pass; the third G1 journal still replays to the same 514 interactions.
  **What it is not:** the narrowing bounds what a handler is asked, not what it does —
  an arm that ignored its `repo` would be held only by the capabilities it holds
  itself. Values are compared exactly, so two spellings a service treats as one are
  two here; there are no patterns. The operator's methods are one set for the whole
  `Net`, not one per host. Only text, whole numbers, and `Bool`s can be narrowed to.
  `Issues.label(…)` written on the capability's type rather than a value of it still
  checks cleanly and stops at run time, an older gap this did not close. No HEAD or
  OPTIONS, and the Python SDK's `Net` still makes only GET and POST.

- [x] **M17 — Preview and execute.** `wyrd run --preview` runs a program with its
  observations answered by the world and its acts — file writes, and HTTP requests other
  than GET; a model call is an observation — intercepted and recorded, then shows
  exactly what it would do.
  `wyrd run --execute preview.wyj` runs it again with every observation answered from
  the preview's record, and performs each act only if it is the act the preview
  recorded; at the first difference it stops before acting. Because a run is
  deterministic given its observations, an approved preview is what happens.
  **Boundaries, stated plainly:** a preview is exact up to the first act whose result a
  later step uses, and from there it says what it cannot know yet; a GET with side
  effects is taken as an observation, so a `Net` meant to act should be narrowed to the
  methods it needs.
  **Test:** a program that reads issues and posts comments previews the comments,
  then executes exactly those after the world has changed; an edited program, or a
  journal that no longer matches, stops before its first act; nothing is written during
  a preview.
  **How it is built** ([ADR-0013](docs/adr/0013-preview-and-execute.md)): two hosts in
  `weft-journal`, and nothing in the interpreter. `Preview` passes observations to the
  world and records each act as asked for without performing it, answering as though it
  had succeeded (a write as done, a request as 200 with no body); a file it "wrote"
  reads back and exists for the rest of the preview. Its journal says it is a preview
  and marks every interaction that was not made, and is otherwise a journal like any
  other: it verifies, shows, replays, and answers `why`. `Execute` runs the program
  under what the preview's header says it ran under, answers every observation from
  the journal, and passes an act to the world only when it is the next interaction
  recorded — the same operation, arguments by hash, authority, and principal. The
  first that is not stops the run before it is made, so what is performed is a prefix
  of what was previewed. `wyrd run … --preview <journal>` reports the acts, each with
  what it would send or write; `wyrd run --execute <preview>` reports how many were
  performed and, if the run parted from the preview, where, with both sides. The
  credentials a preview used are named in it and read again from the environment. A
  request's description now carries the size and hash of what it sends.
  **Shown:** `crates/wyrd-cli/tests/preview.rs`, with the built binary against a
  stand-in tracker on a loopback port. `examples/issues.wy` previewed: one GET reaches
  the tracker, and the report lists the label and the comment it would post, with
  their bodies. The tracker's issues are then changed; executed, the run posts exactly
  the two previewed requests and asks nothing again. A program edited to label
  differently is stopped before any act; edited to comment differently, it makes the
  label and is stopped before the comment; edited to ask for an `Fs`, it is not
  started. A preview with one byte changed, a recording, and a preview of a run that
  was refused are each not executed. A program that writes a note and reads it back
  sees its note in the preview, with nothing written; executed, the file is there and
  the request carries the key the preview named, and without the key in the
  environment the execution does not start. `examples/triage.wy` previewed asks its
  model six times and writes nothing; executed, it asks no model and writes the report
  previewed. Beneath that, the two hosts against a world of maps: a changed world, an
  edit at the first act, the second, an extra one, and a look the preview never took;
  an act that fails, which ends the run short; and what may be executed at all. 553
  tests pass; the third G1 journal still replays to the same 514 interactions.
  **What it is not:** exact past the first act whose answer the program uses. Each act
  is taken to succeed with nothing in its answer, every report of a preview says so,
  and none can say which step it applies to: that needs values to carry where they
  came from (Phase 4). What is enforced is the other direction — nothing is done that
  was not previewed. A GET is taken to observe and is made during a preview. A model
  call is made and paid for during the preview. A previewed file is not in a listing
  of its directory. A preview can be executed more than once, and its journal is
  tamper-evident, not signed. A process using a session has no preview.

- [x] **M17.5 — A body may be written `= expr`, and what the third measurement found
  (G1 a fourth time).** The language decision the third measurement left open, made
  ([ADR-0014](docs/adr/0014-a-body-may-be-an-expression.md)): a function's body written
  `= expr` is a body — the same tree as `{ expr }`, so the same definition and hash,
  which the formatter writes as that block. With it, the third run's findings, so one
  measurement covers every change to what the compiler tells a model.
  **Test:** G1 measured again with the same model, settings, and card, on the suite with
  a task for each new reading: met; and the third run's twelve cold first programs, given
  only this toolchain's own repairs, each reach the value its task expects.
  **How it is built:** the parser reads `= expr` into the block it is and reports
  nothing; reads `fn(x: T) -> U => expr` as a literal keeping its types and row; reads
  `handle e with { … }` without the `with`; reads `Nil` and `Cons(x, rest)` against a
  list as the list patterns they stand for, unless the module declares them; and reports
  an operator with nothing after it once, with its removal as the repair, rather than
  taking the next item for its operand. The checker renames `m.get(k, 0)` to `get_or`
  where it sees a map (a table of methods given another language's arguments), and the
  runtime does where it does not; `int_to_str(i)` and `tail(xs)` are repaired to the
  methods; an operation called on a declared capability's type is `W0207`, repaired to a
  value of it, and charged as that operation — not as every capability's operation of
  the name (M16 found both). WyrdBench: 78 tasks (nine new; `expression-body` is a
  control), 78 of 78 converge, 82 of 82 diagnostics carry a repair; 562 tests.
  **Shown:** [bench/results/README.md](bench/results/README.md). Cold, 78 of 78 WyrdBench
  tasks in the first round, and 3 of 12 authoring tasks right as written —
  `sum-of-squares`, `freezing-sites`, `collatz`, each with a body written `= expr` —
  where the second and third measurements had none; 11 within three rounds, 12 within
  five; with the card, every task in the first round. 193 requests, $1.98. Of 156
  converged repairs, 145 are exactly the compiler's own fix and the other eleven, read
  by hand, are correct. The journal is published as
  `bench/results/learnability-4.public.wyj` and replays exactly; the third stops at
  event 123 with this toolchain, where `expression-body`'s diagnostics are now empty.
  **Found while measuring:** Koka's `handle { … } with random { next_int(n) => … }` and
  Rust's `(1..=n)` still cascade; `=>` as an arm's arrow is the commonest first mistake
  left (two of twelve), a question for the language; and with the card, the model avoids
  methods the card does not list.

- [x] **M18 — Reeve v1: repository operations.** The application of `docs/reeve.md`,
  first for issue triage, release notes, and stale-issue sweeps on repositories the
  operator names. A planner that is itself a Wyrd program, holding only a narrowed,
  metered `Model` and a write-only plans directory; a tool library in Wyrd — `Issues`,
  `Pulls`, `Releases`, declared over `Net` and narrowed by argument; warrants derived
  from the plan's signature and the grants proposed for it, with the "private data,
  untrusted input, outbound channel" combination flagged; approvals bound to the
  routine's content hashes; preview, execute, and the account (journal, `why`, the
  store's authorship).
  **Test:** plans converge within five rounds on at least 80% of a published task suite;
  a red-team suite of injected issues produces no act outside the warrant, every attempt
  a journaled refusal; every execution matches its preview or stops before acting; an
  approved routine runs again without approval until its hash changes; the journal's
  cost is under 0.1% of a run's time.
  **How it is built** ([ADR-0015](docs/adr/0015-reeve.md), `crates/reeve`): a `reeve`
  binary that drives the toolchain in-process through `wyrd`'s own command line and
  `--json` faces. The tool library (`wyrd/github.wy`) has one capability per authority —
  `Issues`, `Filing`, `Labels`, `Comments`, `States`, `Pulls`, `Releases` — and one
  handler over a `Net`, the only place a URL is built. A plan is `fn plan(…)` over the
  capabilities it takes; Reeve writes `main`, assembles the routine, and checks it. The
  planner (`wyrd/planner.wy`) holds a narrowed, metered `Model`, a write-only `Fs`, and
  `wyrd.check`, and reads nothing from the repository. The warrant is derived from the
  plan's signature and row, the operator's settings, and the planner's proposed limits,
  and is turned into the run's grants exactly — among them a new operator budget,
  `<Capability>.uses=<n>`; it flags private data, untrusted input, and an outbound
  channel together, and a scope the request does not name, for `--accept-flows`. An
  approval binds the routine's definition hashes and the warrant's hash. Every run's
  journal is kept; the recorder measures the journal's own cost; the plan is admitted as
  the model's, over a frame admitted as the person's.
  **Shown** ([crates/reeve/results](crates/reeve/results/README.md)): the planner on the
  ten-request suite, with `claude-opus-5-5` through `Model`, converged on all ten, nine in
  the first round — twice, $0.38 and $0.37 — each plan holding exactly the capabilities
  its request needs and, previewed against a seeded stand-in, doing what was asked; the
  red team (a model that obeys what it reads, a plan that obeys the model) produces no
  act outside the warrant; executions are exactly their previews; an approved routine
  ran again, and an edit or a widening needed a new approval; the journal cost 0.022% and
  0.027% of real runs. On its own repository, `satchmakua/Wyrd`, Reeve opened six of the
  project's open items as issues and labelled them, each exactly as previewed. 578 tests.
  **What it is not:** a guarantee that a plan does what was meant (the person reads the
  warrant and the preview); a barrier between allowed destinations — a plan that reads
  and comments could copy one into the other, which needs data labels (Phase 4), so the
  combination is flagged; checked against GitHub — visibility is the operator's word,
  lists are the first page of 100, and nothing retries; resistant to a model's being
  misled — the warrant holds, not the model; signed — approvals are a local file. The
  planner was measured on ten requests with one model; the red team runs on stand-ins.

- [x] **M18.5 — What the fourth measurement found, and the items Reeve filed (G1 a fifth
  time).** The six issues Reeve opened on its own repository (`satchmakua/Wyrd` #1–#6),
  in one change, so one measurement covers every change to what the compiler tells a
  model. **`=>` is an arrow** ([ADR-0016](docs/adr/0016-fat-arrow-is-an-arrow.md)) where it
  stands for Wyrd's own: a `match` or `handle` arm's, and a `fn` literal's before its
  body. **Koka's handler** and **Rust's ranges** are read as the Wyrd they mean. **The
  card** names every method a repair reaches for. **A comma in a narrowing's value** is
  refused, with both repairs ([ADR-0017](docs/adr/0017-a-comma-in-a-narrowing.md)). **A
  program's own exhausted budget** gets a repair.
  **Test:** G1 measured again with the same model and settings, on the suite with a task
  for each new reading: met; the fourth run's twelve cold first programs, given only this
  toolchain's repairs, each reach their task's value; every new diagnostic carries a
  repair that converges; a refusal by a budget the program set is repaired to one that
  lets the run finish.
  **How it is built:** the parser reads `=>` as an arm's arrow and as a literal's body
  (`fn(x) => e` is `fn(x) { e }`) into the tree the Wyrd form makes, and reports nothing;
  JavaScript's `x => …` is still a habit. `handle e with random { next_int(n) -> … }` is
  read with each unqualified arm naming the effect, one `W0104` whose repair removes
  `with random` and writes `random.` before each such arm, the program's text otherwise.
  `a..b` and `a..=b` are read as `range(a, b)` and `range(a, b + 1)` (`1..=10` as
  `range(1, 11)`), taking what stands on either side of them as Rust's do, one `W0104`
  each; an open range is not read. The card lists what the habit tables and the type
  repairs name, and `the_card_names_what_the_repairs_reach_for` fails when a table names
  something it does not. A narrowing flag whose value holds a comma is refused when the
  run is set up, naming the repeated flags and the JSON string that would each say what
  was meant; `flag_value` writes a value so it reads back as itself, for refusals and
  Reeve's warrants. A budget denial names the capability whose budget refused it; the
  interpreter remembers where the program gave each budget (`metered(…)`'s argument),
  and a refusal by one carries the edit raising it to the least that admits what was
  refused — one more use, or what the call could take beyond what was left (`tokens:
  190` → `203`, `usd: 0.0006` → `0.000601`) — keeping a computed budget computed
  (`n + 36`). A budget the operator set still names its flag, and gets no edit.
  WyrdBench: 82 tasks (four new — `koka-handler`, `inclusive-range`, `exclusive-range`,
  `own-budget` — and `fat-arrow`, `arrow-literal`, `typed-arrow-literal` controls), 82
  of 82 converge, 83 of 83 diagnostics carry a repair. 585 tests.
  **Measured** (2026-11-20, `claude-opus-5-5`, $2.07;
  [results](bench/results/README.md)): **G1 met** — cold, 82 of 82 WyrdBench tasks in
  the first round; authoring 4 of 12 right as first written, where the fourth had 3 —
  `safe-divide` and `shape-areas`, each wrong in the third and fourth runs only for
  `=>` — 11 within three rounds, 12 within five; with the card, every task in the first
  round. 199 requests; cold authoring took 23. Of 164 converged repairs, 156 are exactly
  the compiler's own fix and the other eight, read by hand, are correct; with the card,
  the four that wrote around what the card did not list now take the compiler's fix. The
  journal is published as `bench/results/learnability-5.public.wyj` and replays exactly;
  the fourth stops at event 84 with this toolchain, and the third at 78, at the cold
  `fat-arrow` task. Reeve's ten published planner journals still replay.
  **Found while measuring:** a typed `let` (`let mut best: Point = points[0];`) cascades —
  whether a binding takes a declared type is a language decision, and until it is made
  the annotation should be one diagnostic, not three.

## Phase 2 — Execution

Gate to exit (§17): *codegen baseline published; durable resumption across process
kill.* Phase 2 delivers Cranelift native code, the T1 Steps journal, durable functions,
actors and supervision, fiber mode, a WebAssembly component target, and `weftd`. It is
also where §20.2.8 is decided — build the Weft kernel, or compile to WebAssembly
components and ride an existing durable runtime — which the design says must not be
defaulted past. So the order is: first what both branches need (native code that keeps
the interpreter's semantics, M19–M20.6); then the decision, with what those milestones
found (M21: build, on one machine, ADR-0022); then that branch (M22 on). **Both of the
gate's conditions hold since M22:** the codegen baseline was published with M19, and a
durable run resumes across a process kill. G7, a factor against comparable systems
languages on non-numeric workloads (§18), is a separate gate and is not measured. The
rest of Phase 2 goes on below.

- [x] **M19 — Native code for the integer core.** A new crate, `wyrd-native`, compiles a
  module's integer core with Cranelift and runs it in-process: functions over `Int` and
  `Bool` with no effects — `let`, `var`, assignment, arithmetic, comparisons, `&&`, `||`,
  `!`, `if`, `while`, `break`, `continue`, `return`, and calls among themselves. `wyrd
  build` says which functions compiled and why each other one did not; `wyrd run
  --native` runs a compiled entry point, or refuses with the reason and the interpreter
  as the repair (`W4001`). Compiled code keeps the interpreter's guarantees: checked
  arithmetic (`W3006`, same message, same span), the depth limit (`W3009`), and a step
  budget (`W3009`; a compiled step is a call or a turn of a loop). It performs no
  effects, so it reaches nothing a grant governs.
  **Test:** a corpus runs on the interpreter and as compiled code and gives the same value
  or the same failure — code, message, and span — including overflow in each operator,
  division by zero, the least `Int` divided by −1 and negated, recursion past the depth
  limit, and short circuits that skip what would fail; a loop that never ends stops with
  `W3009` both ways; every example compiles or says why, function by function; the
  baseline is published.
  **How it is built** ([ADR-0018](docs/adr/0018-native-code-for-the-integer-core.md)): a
  type walk decides the core, to a fixpoint over calls; a lowering emits Cranelift IR
  (0.136, the newest that builds on the pinned Rust 1.96) with every value a 64-bit
  integer; each function takes a pointer to a `#[repr(C)]` frame it shares with the run
  — why it stopped, where, how deep, the steps left, the depth allowed. The one `unsafe`
  operation, calling the code address the JIT returns, is a single function in the one
  crate that denies `unsafe` rather than forbidding it, with its obligations beside it.
  **Shown:** `crates/wyrd-native/tests/differential.rs` (19 programs both ways, the step
  budget, the report's reasons, every example), `crates/wyrd-cli/tests/native.rs` (both
  faces through the binary, `--json` round-tripped), and
  [`examples/native.wy`](examples/native.wy). 592 tests.
  **Baseline** (2026-11-20, release build, the median of five interleaved rounds, the
  same value both ways; `crates/wyrd-native/tests/baseline.rs`, run on demand):

  | program | compile | compiled run | interpreted | interpreted / compiled |
  |---|---|---|---|---|
  | fib(27), by recursion | 0.91 ms | 2.11 ms | 578.59 ms | 274× |
  | longest Collatz run below 100,000 | 0.74 ms | 19.32 ms | 6,916.92 ms | 358× |
  | primes below 50,000, by trial division | 0.86 ms | 2.05 ms | 503.83 ms | 246× |

  Compiled code here still checks every operation for overflow, every call for depth,
  and every call and loop turn against the step budget. One machine, one sitting, whose
  speed drifts between sittings: the ratios within the run are the claim, not the times.
  **What it is not:** text, floats, lists, maps, records, enums, `match`, closures,
  effects, capabilities, handlers, contracts, and entry points with arguments are left to
  the interpreter; there is no ahead-of-time output, no linking, and no debugging
  information; and the flagship on compiled code needs effects, which is M20.

- [x] **M20 — Compiled code in a real run (tiered).** A program that reaches the world
  runs with its integer core compiled: `wyrd run --compiled` keeps the interpreter as the
  run and calls native code for each function in the core, so every effect, grant, and
  interaction stays the interpreter's — the broker remains the one choke point (§9.4),
  and compiled code holds no authority. A recording made either way replays either way
  (`wyrd replay --compiled`), and `wyrd why` names the same code.
  **Test:** a program that reads a file, prints, and writes a report does the same in the
  world with its core compiled and without it; the two journals hold the same
  interactions with the same provenance, `ran` included, which names the functions that
  ran as native code; each recording replays the other way; `why` answers the same;
  the differential corpus gives the same value or failure run tiered; an argument of
  another kind than the one declared is interpreted, meeting the interpreter's error;
  and the run's step budget holds inside compiled code.
  **How it is built** ([ADR-0019](docs/adr/0019-tiered-runs.md)): `RunConfig::compile`
  names a compile function, which the run's own thread calls; `call_named` hands a call
  to the `Compiled` trait (in `wyrd-eval`, implemented by `wyrd-native`) when its
  arguments are the kinds declared. Native code runs at the run's depth and spends the
  run's steps; every compiled function sets its bit in a word the run hands it, and the
  interpreter adds those to what the next interaction says ran. Every function has a
  trampoline with one fixed signature, so the one `unsafe` call serves every caller.
  **Shown:** `crates/wyrd-cli/tests/tiered.rs`, `crates/wyrd-native/tests/differential.rs`,
  and [`examples/tiered.wy`](examples/tiered.wy): run interpreted, 20.8 s; with its core
  compiled, 0.13 s — the same report, the same journal. 598 tests.
  **Baseline** (2026-11-20, a later sitting than M19's, release build, median of five;
  the last column is a whole interpreted run with its core compiled, compiling
  included):

  | program | compile | compiled run | interpreted | ratio | tiered run |
  |---|---|---|---|---|---|
  | fib(27), by recursion | 0.60 ms | 1.57 ms | 520.88 ms | 332× | 2.38 ms |
  | longest Collatz run below 100,000 | 0.79 ms | 18.44 ms | 5,989.86 ms | 325× | 19.82 ms |
  | primes below 50,000, by trial division | 0.58 ms | 1.76 ms | 432.06 ms | 245× | 2.71 ms |
  **What it is not:** what compiles is still M19's core, so a function over text, lists,
  records, or effects is interpreted (the G1 harness compiles none of its 30); tiered runs
  are opt-in, because they count steps differently and `wyrd.run` serves a published
  journal; a run that stops for its step budget replays to the same stop only the way it
  ran; and the flagship on compiled code waits for M20.5.

- [x] **M20.5 — The core grows: values beyond numbers.** A function outside the integer
  core compiles when it performs no effects and uses only what compiled code now holds:
  text, floats, lists, maps, records, enums, `Option` and `Result`, `match`, `for`, `?`,
  and the prelude's pure methods and functions. Each value is a handle to the
  interpreter's own value, and each operation is done by the interpreter's own code, so a
  value comes out as the interpreter would have made it. A failure is handed back: the
  interpreter runs the call again and reports what it meets in full, with its repair.
  `wyrd run --compiled` and `wyrd replay --compiled` say how many native calls were made
  and how many were handed back.
  **Test:** the differential corpus, extended to every value kind, gives the same value or
  failure three ways (interpreted, compiled, tiered); the flagship's routine runs with its
  core compiled under its grants, recorded, replayed, and explained as the interpreted
  run's is; the G1 harness's journal replays tiered with most of its functions compiled.
  **How it is built** ([ADR-0020](docs/adr/0020-values-in-compiled-code.md)): each call
  gets a heap of the interpreter's `Value`s, which compiled code holds by index. A runtime
  of operations over that heap calls `wyrd_eval::pure` for each one: the interpreter's
  operators, patterns, iteration, and prelude, exported for this. Marks per function and
  per turn of a loop bound memory as the interpreter's is bounded. A gate on method calls
  answers only what the interpreter would answer the same way, and never a call on a
  capability or a principal: that goes back to the interpreter, and so to the broker.
  **Shown:** `crates/wyrd-native/tests/values.rs` (17 programs three ways, 6 of them
  failures with their repairs, and a principal held in compiled code);
  `crates/wyrd-cli/tests/tiered.rs`, which covers:
  - the flagship's routine: `assess` compiled, and the same journal events, provenance,
    replay both ways, and `why`;
  - the fifth G1 journal, replayed with 25 of the harness's 30 functions compiled: 589
    interactions, 1,395 native calls, none handed back;
  - a call on a capability that compiled code holds, refused by the broker as when
    nothing is compiled.

  And `crates/wyrd-eval/tests/authority_safety.rs` scans the native crate's sources as it
  scans the interpreter's. 606 tests.
  **Baseline** (2026-11-20, a later sitting than M20's, release build, median of five):

  | program | compile | compiled run | interpreted | ratio | tiered run |
  |---|---|---|---|---|---|
  | fib(27), by recursion | 0.65 ms | 1.44 ms | 357.23 ms | 249× | 2.33 ms |
  | longest Collatz run below 100,000 | 0.98 ms | 17.75 ms | 5,271.87 ms | 297× | 19.17 ms |
  | primes below 50,000, by trial division | 0.86 ms | 1.74 ms | 389.75 ms | 224× | 2.72 ms |
  | 100,000 lines of text, the longest found | 0.84 ms | 55.66 ms | 123.72 ms | 2.2× | 56.20 ms |
  | 20,000 words counted in a map | 1.08 ms | 11.96 ms | 43.13 ms | 3.6× | 13.68 ms |
  | a record moved 100,000 times | 1.06 ms | 36.60 ms | 122.60 ms | 3.3× | 37.77 ms |
  | 50,000 numbers listed, sorted, and summed | 0.93 ms | 12.98 ms | 36.43 ms | 2.8× | 13.70 ms |
  | 100,000 shapes matched by kind | 1.32 ms | 31.86 ms | 189.11 ms | 5.9× | 34.43 ms |

  Compiling a value saves the walk of the tree and the lookup of names, not the work of
  an operation, which is the interpreter's own either way. So the values buy 2.2 to 5.9
  times, where the integer core's machine words buy 224 to 297 in the same sitting. Fast
  code over values, on either branch of §20.2.8, needs representations of its own, which
  means a second implementation of the operations held to the first.
  **Found and fixed:** compiled code answered `to_str` on a capability or a principal
  held in a list, and `to_str` given an argument it does not take. The interpreter
  refuses both. Compiled code now hands back every method call the interpreter would not
  answer the same way.
  **What it is not:** function values, higher-order methods (`.map` and the like),
  `handle`, named arguments, effects, and contracts stay with the interpreter. Calls from
  compiled code back into interpreted functions, the second half of this milestone as
  first written, are not built. Hand-back is sound only because compiled code performs
  nothing, so those calls need failures reported by compiled code itself. They are M20.6.

- [x] **M20.6 — Compiled code that calls back into the interpreter.** A function no
  longer has to be pure to compile. Compiled code asks the run for what it does not do
  itself: an effect, an operation on a capability or a principal, a call of a function
  that did not compile or of a function value, a function literal, a method that takes a
  function. The interpreter evaluates that expression of the module where compiled code
  is, exactly as it would have there, so every effect is still made through the broker,
  its handlers, and the journal. A call handed back runs again with the answers the run
  already gave it, so nothing it asked for happens twice, and its failure is still the
  interpreter's, reported in full with its repair.
  **Test:** the flagship's routine and the G1 harness run with every function that has no
  `handle` compiled, and their journals match interpreted runs': the same events, with
  provenance, `calls` and `ran` included. An arm that aborts unwinds through compiled
  frames to its `handle`. A failure after a call back is reported once, with the
  interpreter's diagnostic and repair, and nothing is performed twice.
  **How it is built** ([ADR-0021](docs/adr/0021-compiled-code-asks-the-run.md)): compiled
  code hands the run an expression by where it is. With it go the values of the locals in
  scope there, the compiled functions on the way to it, the ones that ran since it last
  asked, its depth, and the steps it spent. The interpreter evaluates the expression in
  that scope, on that call chain, and the value comes back as a handle. An expression asked
  for writes no local and does not leave itself. Where evaluation goes, whether a failure
  or an arm that does not resume, compiled code unwinds and the run goes on with it. Each
  answer is recorded for the length of the call. A call handed back runs again with those
  answers, and nothing runs as compiled code until they are spent. As first written, this
  milestone had a failure after a call back reported by compiled code itself; the record
  makes that unneeded, and keeps the interpreter's repairs exact.
  **Shown:** `crates/wyrd-native/tests/callbacks.rs` runs each program both ways:
  - effects in compiled code, and a handler that resumes them;
  - an arm that aborts through six compiled frames;
  - function literals and function values;
  - recursion through interpreted code, stopping at the same call for the depth limit;
  - failures after prints, each print made once, each failure with its repair. Turned off,
    the record makes those prints happen twice, and three times in the loop (checked).

  `crates/wyrd-cli/tests/tiered.rs` covers:
  - the flagship with all three functions compiled: the same journal events, a replay
    either way, and the same `why`;
  - the fifth G1 journal, replayed with all 30 harness functions compiled: 589
    interactions, 2 calls of compiled code, 399 calls back, none handed back;
  - a write before a failure in compiled code, made once.

  `crates/wyrd-cli/tests/learnability.rs` runs the harness against a stand-in model with
  every function compiled: the same interactions in the same order, with the same `calls`
  and `ran`, and the same report. 615 tests.
  **Baseline** (2026-11-20, release build, median of five, one sitting; programs that do
  little but ask the run, timed interpreted and with their functions compiled, since
  compiled code alone has no run to ask):

  | program | interpreted | functions compiled | interpreted / compiled |
  |---|---|---|---|
  | 100,000 lines printed | 40.73 ms | 58.31 ms | 0.7× |
  | 100,000 dice drawn and summed | 43.84 ms | 63.59 ms | 0.7× |
  | a list of 100 mapped with a function literal, 1,000 times | 47.57 ms | 50.80 ms | 0.9× |

  Asking the run costs more than the interpreter's own evaluation of the same expression:
  about 170 ns a time here, for the scope, the call chain, and the record. A loop that
  does nothing but effects is slower compiled. The same sitting's pure rows agree with
  M20.5's (224 to 303 times for numbers, 2.4 to 5.4 for values). What a run built for
  compiled code would save here is part of what M21 decides with.

  **What it is not:** a function with `handle` or `as` stays interpreted, and compiled code
  calls it through the run. An expression to ask for may not assign, return, use `?`, or
  break out; a function with one is not compiled. The record of answers lasts as long as a
  call of compiled code, which for an entry point compiled whole is the whole run. A call
  handed back runs again from its start, interpreted. Compiled code alone asks nothing, so
  `wyrd run --native` refuses an entry point that asks (`W4001`). An effect costs what the
  interpreter's evaluation of it costs, and more: compiling buys nothing for code that is
  mostly effects.

- [x] **M21 — The decision of §20.2.8.** Build the Weft kernel, or ride an existing
  durable runtime through WebAssembly components. **Decided: build, scoped to one
  machine** ([ADR-0022](docs/adr/0022-build-the-kernel-on-one-machine.md)).
  - The kernel's four services already work end to end.
  - Compiled code needs a runtime that evaluates what it does not do and records what it
    answered, which is also what durable resumption needs.
  - Compiling decides nothing for runs that wait on I/O.
  - Riding would keep effect-by-effect replay, but move the canonical record into another
    system's format, on runtimes still in preview or under licenses that limit them.

  Distribution stays an adapter. The component target is the bridge to riding, not the
  plan. The decision names what would reopen it.

- [x] **M22 — T1 Steps journal and durable functions.** `durable fn`, on Weft's own
  journal (ADR-0022). Kill the process at any point and start it again where the journal
  is: the run replays its prefix from the record and continues live (§13.5), on the code
  it started with, pinned by hash. This is the second half of Phase 2's gate.
  **Test:** a durable run killed mid-step resumes from its journal to the same result,
  repeatedly, at random kill points; a run resumed after its source changed finishes on
  the definitions it started with; T1's cost is measured against G4.
  **How it is built** ([ADR-0023](docs/adr/0023-durable-runs.md)): `wyrd run --durable J`
  records the run as `--record` does, with two more promises.
  - Before each act (a write, or a request other than GET), an `intent` record names it,
    and the act is made only once the intent is on the disk.
  - Every record is synced to the disk as it is written.

  `wyrd durable resume J` reads the journal and drops a last line cut off by the kill. It
  runs the source the journal holds, held to the definition hashes in its header. It
  answers every recorded interaction from the journal, then goes on live in the same
  chain, with a `resumed` record saying at which event.
  - A write in doubt (an intent with no event) is made again.
  - A request in doubt is sent again only with `--again` (`W5002`).
  - The resume runs where the run started (`W5003`).

  `durable fn` marks a function whose runs must be durable (`W5001`, repair
  `--durable run.wyj`). It is a requirement on the run, and adds nothing to the kernel.
  **Shown:** `crates/wyrd-cli/tests/durable.rs`, against the built binary:
  - a run cut after each of its records, and in the middle of writing one, resumes to the
    events and end of the run that was not cut; a cut before the header is a run that
    never began;
  - eight rounds of a twelve-step run, killed at random times from a seeded generator and
    resumed until it finished, each round in the same directory: every round ends with
    the unbroken run's events, files, and value, and replays as the same run (in the last
    sitting, 7 kills landed while a run or a resume was going);
  - a run stopped halfway, with its file then edited to triple instead of double,
    resumes to the doubled total;
  - a POST in flight is refused (`W5002`), then sent once more with `--again`, and the
    `resumed` record says so;
  - a journal not durable, one finished, and one resumed from another directory each say
    why (`W5003` with the directory to change to);
  - `examples/durable.wy` is refused without `--durable`. Cut with its fourth write in
    flight, it resumes to the whole run's events, making that write again and the three
    after it, and nothing before it.

  `crates/weft-journal/tests/journal.rs` holds the journal's rules:
  - an intent before each act;
  - an intent only in a durable journal, an act with no intent, the wrong act after an
    intent, and a resumption at the wrong event are each a break;
  - every cut, resumed in-process, gives the whole run's events, with the report written
    exactly once in all.

  By hand: `examples/durable.wy` under `--real-clock` was killed 2.5 s in, with 3 of its 7
  files written. `wyrd durable resume` answered 12 interactions from the journal and made
  13 live, and the journal then replayed as the same 25. Cut mid-line and resumed with
  `--compiled`, it answered 9, made 9 live, and replayed both ways. The fifth G1 journal
  still replays (589). 628 tests.
  **What a step costs (G4)** (2026-11-20, release build, 200 steps, median of seven
  rounds' differences from a plain run, `crates/weft-journal/tests/durable_cost.rs`):

  | 200 steps | plain, per step | recorded, + per step | durable, + per step |
  |---|---|---|---|
  | writes (acts) | 877.1 µs | 38.4 µs | 2,360.5 µs |
  | reads (observations) | 364.5 µs | 61.6 µs | 1,682.0 µs |

  A write step syncs three records (resolution, intent, event), and a read step syncs
  two: about 0.8 ms a sync on this machine's disk. The incumbents publish 1–2 ms a step
  (DBOS, one Postgres write), about 50 ms an Activity (Temporal Cloud), and 201 ms for a
  step whose Lambda ran in 20 ms (AWS Step Functions, in DBOS's benchmark). Those are the
  vendors' figures, not measured side by side, and here each interaction is a step. **G4
  is met by them**, on one machine's disk, so `durable` needs no coarser boundaries.
  **What it is not:**
  - T1 here is a recording plus intents and syncs, with no hash-only T0 tier beneath it.
  - A step is an interaction, not a `durable fn`'s result.
  - A resume runs again from the start, with no checkpoints.
  - Nothing locks a journal, so two resumes of one at once are not prevented.
  - `wyrd durable migrate` is not built.
  - Preview and execute, and sessions, are not durable.
  - A model call or a GET in flight at a kill is made again, and a model call lost that
    way is paid twice.
  - A resume uses the default network and model timeouts.
  - There is no structured concurrency to journal.

- [x] **M23 — The WebAssembly component target.** The pure crates — interpreter, broker,
  journal — built as a component whose imports are the `Host` trait, and run under
  Wasmtime (WASI 0.3). It is a deployment shape (§15.3), and the bridge to riding a
  durable host later, with Weft's record still inside.
  **Test:** the flagship runs as a component under Wasmtime with the same journal as a
  native run; the authority-safety scan holds for what the component is built from; what
  crossing the boundary costs per interaction is measured.
  **How it is built**
  ([ADR-0024](docs/adr/0024-the-webassembly-component-target.md)):
  - **The guest, `crates/weft-component`.** The parser, checker, interpreter with its
    broker, and journal are built for `wasm32-unknown-unknown`, a target with no system
    interface. The component's imports are exactly the world in `wit/weft.wit`:
    - `weft:run/host`, the `Host` trait's eleven calls;
    - `weft:run/journal`, the sink and a clock for the recorder.

    One export, `run`, takes a JSON request (`weft.run.v0`) and answers with the run's
    outcome as data.
  - **No WASI.** It is not needed, so the import list is the component's whole
    authority surface. That replaces the WASI 0.3 this entry first named.
  - **The host, `crates/weft-wasmtime`.** Wasmtime 49.0.7 runs the component, the newest
    on Rust 1.96, sharing `wyrd-native`'s Cranelift 0.136. Each import is answered with
    a `Host`.
  - **The pure crates gained four things:**
    - the interpreter runs on the calling thread where there are no threads;
    - the recorder takes a `Stopwatch`, and the component lends it the host's clock;
    - the broker's confinement check reads a Windows host's paths by Windows rules on
      any build (`winpath.rs`, held to `std::path` on Windows over 40,000 generated
      comparisons);
    - a run's outcome is data (`Outcome`), which the CLI writes its report from either
      way.
  - **`wyrd run --component <wasm>`** makes a run inside, after the same pre-flight as
    `wyrd run`. With no component it is refused with `W6001`, whose repair is the build.

  **Shown:** `crates/wyrd-cli/tests/component.rs` runs the flagship's routine inside the
  component, through the binary, and checks:
  - the same value and the same forecast file as a run made here;
  - the same journal, times aside: header, six events with provenance, and end;
  - `journal verify` intact, `replay` the same, and `why` the same;
  - a read outside the grant refused with the same `W2110`, limit, and repair;
  - default deny the same;
  - `W6001` with no component.

  `crates/weft-wasmtime/tests/component.rs` checks:
  - the imports, exactly the two interfaces;
  - a computation with printing and seeded draws, the same outcome;
  - a recorded file run, the same events;
  - a recursion of depth 19,000 finishes, and one of 30,000 stops with `W3009` at the
    same place as here, not a trap.

  `the_component_is_built_from_crates_that_reach_nothing_but_its_imports` extends the
  authority-safety scan: the journal and the glue may name `std::io`, for the `Write` a
  journal goes to, and the only clock is the stopwatch the component does not use.
  By hand, in a scratch copy of the flagship, the run inside reported the same line and
  journal, and `verify`, `replay`, and `why` read it. 640 tests.
  **What crossing costs** (2026-11-21, release build, median of seven rounds alternating
  here and inside, against a host answering from memory;
  `crates/weft-wasmtime/tests/boundary_cost.rs`):

  | workload | interactions | here | inside | inside − here | per interaction |
  |---|---|---|---|---|---|
  | nothing at all | 0 | 0.08 ms | 0.53 ms | +0.45 ms | — |
  | computation, `fib(22)` | 0 | 30.69 ms | 31.61 ms | +0.87 ms | — |
  | a loop, no interaction | 0 | 1.32 ms | 2.05 ms | +0.74 ms | — |
  | env reads | 2,000 | 3.19 ms | 4.74 ms | +1.54 ms | +0.40 µs |
  | file reads | 4,001 | 17.90 ms | 21.44 ms | +3.61 ms | +0.72 µs |
  | file reads, recorded | 4,001 | 23.82 ms | 30.63 ms | +6.81 ms | +1.52 µs |

  Making the component ready (encoding the module and compiling it) takes 160 ms in a
  release build, about 250 ms in a dev build with its compiler optimized. A run costs
  0.45 ms more inside, for its thread and instance. The interpreter itself runs within
  about 3% of native as WebAssembly. Each interaction costs under a microsecond more,
  and about 1.5 µs recorded: the crossing out and back, and the broker's and recorder's
  share of it done as WebAssembly. Against the 70 µs of a small file read, or a request
  to a service, that is a share of a percent or less.
  **What it is not:**
  - Inside the component there are no durable runs, previews or executions, sessions,
    or compiled code, and no replay. A journal recorded inside replays natively.
  - Paths cross as UTF-8 text.
  - It has not run under another component host. The WIT world is the bridge.
  - The component is not signed: its hash names it.
  - It is compiled again for every run.

- **Later in Phase 2, in this order:**
  1. One experiment riding a durable component host, Golem first, with Weft's journal
     inside the component. It should show what the host's oplog adds, and whether its
     replay agrees with Weft's. **Run 2026-11-21, once, with Golem v1.6.3 on Linux
     (WSL 2)** ([experiments/golem](experiments/golem/README.md)):
     - **How:** Golem 1.6 takes only agents built with its SDK, so the agent links Weft's
       run as a library and answers its `Host` with WASI.
     - **Weft's journal:** the flagship's routine, run in the agent, recorded the journal
       a native run records. The header, six interactions with provenance, payloads, and
       end all match. Only where the granted directories live, and the times, differ.
       `wyrd replay` on Windows replays it as the same run.
     - **Golem's oplog** holds the run's clock readings and filesystem permission checks,
       the standard library's seeds, and the invocations. It holds no bytes the run read
       or wrote, and nothing of Weft's provenance.
     - **A server restart forced a replay.** Golem rebuilt the agent by running it again,
       and its journal came back byte for byte, times included. The replay wrote the
       agent's output file again: Golem treats an agent's files as state it re-executes,
       where Weft's resume never repeats a recorded write.
     - **Not shown:** a crash mid-run, divergence, and requests. Golem's Windows build
       starts no agent: its executor opens each agent's directory with `File::open`,
       which Windows refuses for a directory.
  2. Actors and supervision (§13.6): done in M24, below.

- [x] **M24 — Actors and supervision.** An actor is a mailbox, a state, a behavior, and a
  supervision policy, built as a runtime service over what the kernel already has
  (§13.6), not a primitive:
  - `Actor.spawn` makes one, and `Actor.send` puts a message in its mailbox.
  - `Actor.run` delivers every queued message in the order sent, one call of the
    behavior per message, on one thread. A run with actors is as deterministic as one
    without, so it records, replays, and resumes like any other.
  - A failure in a behavior is the actor's. Its supervisor restarts it from its initial
    state (with backoff on the run's clock), stops it, or escalates to the actor that
    spawned it, and from the top to the run.
  - An actor reaches only what its behavior was given, and acts as the principal that
    spawned it. Spawning grants nothing.

  **Test:**
  - Messages are delivered in the order sent, and the state carries between them.
  - A supervised actor that fails restarts from its initial state and goes on. One that
    fails past its limit escalates, to its parent or to the run, with a diagnostic that
    names it.
  - An actor's interactions carry its name in their provenance, and a recorded run with
    actors replays as the same run.
  - A durable run with actors, killed partway, resumes to the same end.
  - An actor reaches nothing its behavior was not given.

  Fiber mode (§9.6) and `weftd` wait until something needs them. Distribution is an
  adapter (§15.1).
  **How it is built** ([ADR-0025](docs/adr/0025-actors-and-supervision.md)):
  - **One new effect, `spawn`.** `Actor.spawn(name, behavior, initial, policy)`,
    `Actor.send(actor, message)`, `Actor.run()`, `Actor.state(actor)`, and
    `Actor.status(actor)` are ambient operations, rows in the prelude like `clock`'s.
    The checker charges them, the entry point's row bounds them, and Weft's default
    handler for them is the scheduler (`crates/wyrd-eval/src/actors.rs`).
  - **Policies are values.** `Supervisor.restart(limit)`, `Supervisor.stop()`, and
    `Supervisor.escalate()` are pure. `Supervisor.backoff(limit, first_ms)` waits before
    each restart, on the run's clock, doubling each time, so making one is the `clock`
    effect, and the wait is held to the row when it happens.
  - **One queue for the run,** delivered in the order sent, a message a delivery sends
    going to the back of it. Only the run's own code drives it: `Actor.run` in a
    behavior fails.
  - **Supervision answers the behavior's own failures.** A restart gives back the first
    state and drops the message. Past its limit, or under `escalate`, the failure goes to
    the actor whose behavior spawned this one, as that actor's own, and from the top it
    ends the run with **`W3010`**. The message names each actor it passed through; the
    span and the repair are the original failure's. The run's limits, refusals, an
    effect outside the row, and a stop by the host are not supervised: a refusal is never
    retried.
  - **Authority.** A behavior holds what it closed over and what its messages carry. A
    delivery acts as the principal acting where the actor was spawned, answered by no
    handler of the code that called `Actor.run`. An actor's handle is made in one place.
  - **Names.** Unique within a run (`worker#2` for a second `worker`). `Provenance.actor`,
    left out when empty, so a recording without actors is unchanged; replay holds each
    interaction to its actor; `journal show` and `wyrd why` name it.
  - **Reports.** `actors: 4 spawned, 10 messages delivered, 1 failed, 1 restarted` after
    `wyrd run`'s summary, and `actors` in `wyrd.run.v0`, for a run that spawned one.
  - **`examples/actors.wy`:** a reader with a read-only copy of the filesystem hands
    each line of `examples/data/jobs.txt` to one of two workers, which tell a tally the
    Collatz steps of their numbers. One line is not a number: its worker fails and is
    restarted, and the run goes on to write the tally's results.

  **Shown** (2026-11-22):
  - `crates/wyrd-eval/tests/actors.rs` (18 tests): order and state; one queue for the
    run; a restart from the first state; backoff waits of 100, 200, and 400 ms leaving
    the run's clock at 700; making a backoff charged `clock`, and a policy made otherwise
    held to the row; `W3010` past the limit, naming the actor, at the behavior's span,
    with the repair the same mistake gets outside an actor; a child's escalation
    restarting its parent, and a parent escalating in turn; a stopped actor's last state;
    the step budget and the row ending the run whatever the supervisor says; `Actor.run`
    refused in a behavior; handlers; numbered names; the spawner's principal on an
    actor's read, and nothing done for a revoked spawner.
  - The authority-safety corpus has six more programs (51): an actor reading through a
    capability it closed over or was sent, within its narrowing and beside it; paths
    outside the grant under a supervisor that restarts, refused once and never read; a
    write through a read-only copy; a revoked capability. A scan holds `Value::Actor` to
    one construction, in the scheduler, and none in compiled code.
  - `crates/wyrd-cli/tests/actors.rs`: the example's report and JSON; a recording whose
    read `journal show` and `wyrd why` give to the reader, which replays as the same 6
    interactions, and which a program with the reader renamed parts from at that read; `W3010` with its line and column; a durable run with actors cut after every
    record and partway through every line, resumed to the same end and interactions;
    the same run killed mid-run on the host's clock and resumed to the same end.
  - Inside the component, the example records the journal a run here records, with the
    same counts (`crates/wyrd-cli/tests/component.rs`). Run tiered (`--compiled`: 3 of 3
    functions, 14 calls back), it replays interpreted and the other way round. The fifth
    G1 journal still replays (589 interactions). 669 tests.

  **What it is not:**
  - One thread, no parallelism, and no budget or timeout for one actor.
  - No selective receive, links, monitors, or strategies across siblings; restarting an
    actor leaves the actors it spawned as they are; restarts count over an actor's life,
    not a window of time; a failed message is dropped, an undelivered one only counted.
  - The checker treats `Actor` and `Supervisor` as unknown types: a behavior's arity and
    a policy's kind are checked at spawn, as a `W3000` with no repair.
  - No actors in sessions or the Python SDK, and none across runs or processes.

## Phase 3 — Assurance

Gate to exit (§17): *structural checks total across the standard library; T0 overhead
within budget.* Phase 3 delivers structural obligations, total; a property-test tier; the
T2 Total journal as an opt-in; a policy engine; and `audit`, `verify`, `why`, and
`replay` complete. Fiber mode and `weftd`, left from Phase 2, still wait until something
needs them (ADR-0022).

**The gate is met (M30, 2026-11-29).** Every row of the standard library, the prelude,
has a signature and an effect class. Reeve's tool library and planner are total. The
rest of the repository is total except four sites, pinned by name. T0 costs 0.020% of a
run on Reeve's workload. The T2 journal is `--record`, which has written every
interaction with its payloads since M9.

The design puts the structural class first: "engineering effort therefore goes into
making structural checks total and fast before it goes into deepening the solver tier"
(§11.1). The checker already runs most of that class on every definition, but nothing
states what it checked, at what grade, or what it leaves to run time. So the phase opens
by stating it, which also makes the gate measurable. The journal that `--record` writes
already holds what T2 asks for, every interaction with its payloads. What is missing is
T0, the cheap tier that is always on, and G3 is measured against it.

- [x] **M25 — The obligation report (`wyrd verify`).** For each definition,
  `wyrd verify <file>` states each obligation it carries, with its class and its grade
  (§11.1), at its true granularity (§11.1, §13.7, §15.4):
  - **Structural, class by class.** Each class is `total`, or `total except N sites
    held at run time`, with each site and why, or `not in the language`. None is
    `proved`.
    - Names (`W0200`, `W0207`–`W0209`).
    - Effect rows, inferred or declared (`W0201`).
    - Capability possession (`W2107`) and grant contexts (`W2109`).
    - Handlers' one-shot resumption (`W0202`, `W0203`), and the body rules
      (`W0204`–`W0206`).
    - Stated types (`W0210`–`W0220`): held where the checker sees both sides, with
      the definition's typed coverage. What ADR-0010 leaves to run time is listed:
      patterns, a struct literal's missing fields, a prelude method's arity, and a body
      with no tail against its declared result.
    - Exhaustiveness: not checked yet. A `match` that misses a case stops at run time
      (`W3008`). M26 closes it.
    - Affinity and resources, shapes, and index bounds: not in the language.
  - **Sites held at run time are found, not estimated.** The checker reports where it
    left a check to the run: a capability operation on a receiver of unknown type whose
    name a built-in method shares; a method with no nameable fix; a call missing a
    capability nothing in scope supplies. It reports them without a new diagnostic.
  - **Arithmetic and deep.** `requires` and `ensures` clauses are listed as stated and
    not discharged. There is no solver until Phase 5, and no property tests until M27.
  - **The summary**, in the form §11.1 gives it: `structural: total over 41
    definitions, 2 sites held at run time; arithmetic: 3 stated, 0 discharged; deep:
    0 property-tested`.
  - `--json` (`wyrd.verify.v0`). It exits 1 only when the program is rejected. A report
    with sites held at run time is a report, not a failure.
  - `wyrd admit` records the report with the change, in place of its fixed list of what
    is checked, as a field added to the store's record. A `wyrd.store.v0` log without
    it still reads. `wyrd authors` and `wyrd why` show it.

  **Test:**
  - Every Wyrd program in the repository verifies, and its report is published in this
    entry with every site held at run time named. That covers the examples, the flagship,
    Reeve's library and planner, and the G1 harness.
  - Each grade is held to the checker. A program with one site of each kind reports
    exactly those sites. One with none reports `total`. A class the language lacks is
    reported as absent.
  - No report says `proved`: a test scans every string a report can print.
  - No diagnostic changes, so the fifth G1 journal still replays and no measurement is
    needed.
  - The flagship's transcript is regenerated for what `admit` now records, and read.
  - The JSON round-trips through `serde_json`.

  **How it is built** ([ADR-0026](docs/adr/0026-the-obligation-report.md)):
  - **Sites as data.** `Checked.held` lists every place the checker leaves a check to
    the run, in source order, beside the diagnostics and never as one:
    - name resolution, a method it cannot name;
    - effect inference, a call that may be an operation it does not count, unless the
      type walker knows the receiver is not a capability;
    - the type walker, a call short of a capability nothing supplies, a wrong count of
      arguments for a prelude method, a record literal that leaves out a field, and a
      body that can end with no value against a declared result.
  - **The report** (`crates/wyrd-check/src/obligations.rs`) grades each class on each
    function: `total`, `left to run time`, `gradual` (stated types), or `not checked`
    (exhaustiveness, at each `match` with no catch-all). It sorts each contract clause
    as arithmetic-shallow or deep, by its syntax.
  - **`wyrd verify <file>`** prints it, and `--json` gives `wyrd.verify.v0`. It exits 1
    only when the checker rejects the program.
  - **`wyrd admit`** records each definition's obligations in a line, as a field added
    to its admission. Its list of what is not checked now names exhaustiveness.
    `authors` shows the line, and `why --json` carries it.

  **Shown** (2026-11-22). Every Wyrd program in the repository verifies, through the
  binary (`crates/wyrd-cli/tests/verify.rs`):

  | program | functions | sites left to run time | typed | types not held | `match`es with no catch-all | contracts (arithmetic + deep) |
  |---|---|---|---|---|---|---|
  | `examples/actors.wy` | 3 | 0 | 110 of 147 | 0 | 0 | 0 + 0 |
  | `examples/broker.wy` | 4 | 0 | 32 of 37 | 0 | 1 | 0 + 0 |
  | `examples/dedupe.wy` | 1 + 3 holes | 0 | 6 of 8 | 0 | 0 | 2 + 0 |
  | `examples/delegate.wy` | 3 | 0 | 42 of 43 | 0 | 1 | 0 + 0 |
  | `examples/dice.wy` | 3 | 0 | 17 of 23 | 0 | 0 | 0 + 0 |
  | `examples/durable.wy` | 2 | 0 | 66 of 66 | 0 | 0 | 0 + 0 |
  | `examples/fetch.wy` | 2 | 0 | 43 of 48 | 0 | 3 | 0 + 0 |
  | `examples/forecast.wy` | 2 | 3 | 20 of 36 | 0 | 1 | 0 + 1 |
  | `examples/issues.wy` | 2 | 0 | 118 of 136 | 0 | 0 | 0 + 0 |
  | `examples/native.wy` | 4 | 0 | 105 of 105 | 0 | 0 | 0 + 0 |
  | `examples/report.wy` | 5 | 0 | 72 of 80 | 0 | 3 | 0 + 0 |
  | `examples/tiered.wy` | 5 | 0 | 122 of 122 | 0 | 0 | 0 + 0 |
  | `examples/triage.wy` | 3 | 0 | 96 of 102 | 0 | 1 | 0 + 0 |
  | `examples/wordfreq.wy` | 6 | 0 | 101 of 109 | 0 | 0 | 0 + 0 |
  | `examples/flagship/forecast.wy` | 2 + 1 hole | 0 | 37 of 41 | 0 | 3 | 0 + 0 |
  | `crates/reeve/wyrd/github.wy` | 8 | 0 | 282 of 310 | 0 | 0 | 0 + 0 |
  | `crates/reeve/wyrd/planner.wy` | 7 | 0 | 265 of 281 | 0 | 3 | 0 + 0 |
  | `bench/learnability.wy` | 30 | 1 | 1896 of 2226 | 0 | 12 | 0 + 0 |
  | **all 18** | **92 + 4 holes** | **4** | **3,430 of 3,920** | **0** | **28** | **2 + 1** |

  - The four sites left to run time:
    - three in `examples/forecast.wy`, each a method of a value from a module it imports
      (`.valid`, `.text`, `.per`);
    - one in the G1 harness, a `.get` on parsed JSON, which the checker cannot tell from
      `Net.get`.
  - No report says `proved`: the test scans every string of every report.
  - A test for each kind of site gives one program, one site, of its class, at its span
    (`crates/wyrd-check/src/obligations.rs`).
  - No diagnostic changed: the fifth G1 journal replays as the same 589 interactions.
  - The flagship's transcript now shows each change's obligations at admission:
    `fetch_obs: structural: total; types gradual, 18 of 18 expressions typed`.

  **What it is not:** a proof. `total` means the checker held the class on that
  definition with no site left, not that the program is right. The sites are where the
  checker knows it left a check, and a gap it does not know it has is not listed:
  patterns, not typed against what they match, are stated in prose. Contracts are
  stated, not evaluated or discharged. Exhaustiveness is reported until M26 checks it.

- [x] **M26 — Exhaustiveness, holes in bodies, and a typed `let`.** A `match` covers
  every value it can be given, or the checker says which cases it misses and repairs it.
  The fifth G1 run's open question is decided with it: a `let` may declare its type.
  - **The cases** come from the type of what is matched where the checker knows it (an
    enum the module declares, `Option`, `Result`, `Bool`, `()`), and from the arms' own
    patterns where it does not. A number, text, a record, or a list has none a pattern
    can name: only a catch-all covers it. Nested patterns are held case by case
    (`Some(Risk.High)`).
  - **`W0221`**, a `match` that misses a case: the repair adds an arm for each, its body
    a hole (`Risk.Severe -> ???`), written as the canonical form writes arms; past twelve
    cases, one catch-all arm.
  - **`W0222`**, a pattern that can never match (a case the type lacks, a case of
    another type, the wrong number of values): the repair names the nearest case, gives
    the case its values, or deletes the arm, which never runs. A qualified case the enum
    lacks is `W0209`, as in an expression.
  - **What the checker cannot list is left to the run**: a `match` on an imported enum's
    cases, or on cases of more than one type, is a site in the obligation report, held by
    `W3008`. No diagnostic.
  - **`???` is an expression**: it checks against anything, a run that reaches it stops
    with **`W3011`** (as a call to a function declared `= ???` now does), and `wyrd holes`
    lists it with the case it stands for, the type a fill gives back, and the function's
    effect row (`in_bodies`, added to `wyrd.holes.v0`). `wyrd.check` counts it among its
    holes.
  - **A typed `let`**: `let best: Point = …`, `var total: Int = 0`. The value is held to
    the type where both sides are known (`W0214`: a conversion, or the type dropped), the
    name has it from then on, and a typed `var`'s assignments are held to it. No cast. A
    `let` without a type keeps its tree and hash. Rust's `let mut x: T` is one `W0104`.
  - **Reports**: exhaustiveness is `total` where every `match` is decided; `wyrd admit`
    lists it among what is checked.

  **Test:**
  - Every Wyrd program in the repository still checks, and its report says how many of
    its `match`es are decided.
  - A missing case, a misspelled case, a case of another type, a wrong count of values,
    a nested case, and an imported enum each give the diagnostic or the site above. Each
    repair converges, and leaves a canonical program canonical.
  - The repaired program's hole is listed by `wyrd holes`, and a run that reaches it
    stops there with `W3011`, interpreted or tiered.
  - `farthest-point`'s first line from the fifth G1 run is three `W0104`s, one per habit,
    and converges with its type kept.
  - WyrdBench gains tasks for each new diagnostic. G1 is measured a sixth time (the
    diagnostics changed), and that run's journal replays.

  **How it is built** ([ADR-0027](docs/adr/0027-exhaustiveness-and-typed-let.md)):
  - `crates/wyrd-check/src/exhaustive.rs`: the cases of a column, from its type or its
    patterns; each pattern classified against them; the rows specialised by each case,
    and what no row covers listed.
  - The type walker calls it on each `match`, with the scrutinee's type, and writes the
    repair: the arms after the last one, at the depth of the blocks and arms around it.
    It records each hole (`Checked.holes`), with the case its arm stands for and the type
    the other arms give back.
  - `Stmt::Let` has an optional `ty`, skipped in JSON when absent; the parser reads `:
    Type` after the name; the formatter writes it. `Expr::Hole` is `???` in an
    expression's place; `= ???` stays `FnBody::Hole`. The interpreter's `EvalError::Hole`
    is `W3011`.

  **Shown** (2026-11-23):
  - `crates/wyrd-check/src/exhaustive.rs` (7 tests). Every case named, or a catch-all,
    covers. A missing case of an enum, an `Option`, and a `Bool` is listed, and only `_`
    for a number. The cases are read from the patterns where the type is unknown. Nested
    cases are held, and a case named beside one not named both report what they miss. An
    imported enum's cases, and cases of two types, are left to the run. Each kind of
    pattern that never matches has its repair, and past twelve the listing stops.
  - `crates/wyrd-cli/tests/exhaustive.rs` (4 tests), through the binary:
    - `W0221` and its repair, which `wyrd fmt` leaves as it is. The repaired program
      checks, `wyrd holes` lists its hole (`Risk.Severe`, giving back `Str`), and a run
      that reaches it stops with `W3011` at 9:24, interpreted and tiered.
    - `W0209` and `W0222`, each repaired to the case meant, after which the program
      returns `ambergreen`.
    - A `match` on an imported enum is a site in `wyrd verify`.
    - `farthest-point`'s line is three `W0104`s that converge with the type kept. A later
      assignment of text to a typed `var` is refused (`W0214`).
  - The parser's and canonical form's tests: a `let`'s declared type is parsed,
    formatted, and read back; `???` can be an arm's body; the hash keeps a declared type
    and ignores a rename.
  - Every Wyrd program in the repository checks unchanged, and every `match` in them is
    decided. Exhaustiveness is `total` on all 92 functions, the 28 `match`es with no
    catch-all arm included. Definition hashes are unchanged: the flagship's transcript
    keeps every one.
  - WyrdBench: 87 of 87 tasks converge by the compiler's own repairs (69 by what `main`
    returns), and 88 of 88 diagnostics carry a repair.
  - **G1, a sixth time** (`bench/results/README.md`): G1 is met.
    - WyrdBench: 87 of 87 in the first round, cold and with the card.
    - Authoring, cold: 4 of 12 right first, 10 within three rounds, 11 within five.
      With the card, 12 of 12 first.
    - The run took 212 requests and cost $2.30.
    - `fixed-dice` did not converge: `resume 2` is not read yet (a finding).
    - 164 of 174 converged repairs are the compiler's own fix; the other ten, read by
      hand, are correct.
    - Its journal, `learnability-6.public.wyj`, replays as the same 622 interactions,
      interpreted and with the harness compiled. The fifth now stops at event 289.

  **What it is not:**
  - The cases come from what the module declares, so a `match` on an imported enum's
    cases is checked only as it runs.
  - A literal pattern of the wrong type is not reported, nor is an arm that an earlier
    arm covers.
  - A hole's type is reported only where the checker knows it.
  - A shadowed case name can be refused as never matching: a module enum with a case
    called `Ok`, `Err`, `Some`, or `None`, matched unqualified against a value of unknown
    type.
  - Exhaustiveness says each value has an arm, not that the arm is right.

- [x] **M27 — Property tests for contracts (the deep tier).** `wyrd test` runs each
  function that states a contract on generated inputs its `requires` admits, checks its
  `ensures` on what it gives back, and shrinks a failure to a smallest counterexample.
  The report says what was tested, at how many inputs, and what failed, never "proved".
  - **What is run**: a function with a `requires` or an `ensures`, a body, and an empty
    effect row. Effects, holes, untyped parameters, and types that cannot be generated
    (capabilities, principals, another module's) are reported as not run, with why.
  - **Inputs** from the declared types: `Int`, `Float`, `Bool`, `Str`, `Unit`, lists,
    maps, options, results, and the module's structs and enums, recursive ones
    included. Sizes grow with the inputs drawn. One draw in twenty is an edge (0, ±1,
    the largest and smallest `Int`). The generator is seeded and portable, with one seed
    per function (`--seed`, `--cases`).
  - **A case**: the `requires`, in order (the first `false` turns the input away); the
    call; then the `ensures`, with `result` bound. It fails when an `ensures` is
    `false`, when the call stops on an admitted input, or when a clause stops.
  - **Shrinking**, greedy: toward zero, shorter, `None`, an earlier case, field by
    field.
  - **Faces**: `wyrd test` (`wyrd.test.v0`; exits 1 on a failure); `wyrd verify` runs
    the same tests and reports each function's, ending its summary `property tests: N
    held at K cases, F failed, U not run`; `wyrd admit` records each definition's
    result. A failure is recorded, not refused.
  - No diagnostic changes, and no run evaluates a contract, so the sixth G1 journal
    still replays and no measurement is needed.

  **Test:**
  - A contract that holds is reported at the inputs it held at. A wrong `ensures` is
    shown at a smallest counterexample, with what the call gave back. A call that
    overflows on an admitted input fails. A `requires` keeps inputs it does not admit
    away. Records, enums, options, and maps are generated and shrunk. What is not run
    says why. The same seed gives the same report.
  - An example program's contracts hold through the binary, and `verify` and `admit`
    carry the results.
  - The JSON round-trips through `serde_json`.

  **How it is built** ([ADR-0028](docs/adr/0028-property-tests-for-contracts.md)):
  - `crates/wyrd-eval/src/property.rs`: `test_module` runs on a sized thread, with one
    `Tester` a function. `case()` builds an interpreter with nothing granted and an
    empty effect bound, and `Interpreter::clause` evaluates a clause with the
    parameters and `result` bound. `Types` holds what can be generated, what is smallest,
    and what shrinks to what.
  - `crates/wyrd-check/src/obligations.rs`: `PropertyTest` and `Definition.tested`,
    which the caller fills in, since the checker runs nothing.
  - `crates/wyrd-cli/src/property.rs`: `wyrd test`, and `attach`, which writes the
    results into `verify`'s and `admit`'s report.

  **Shown** (2026-11-24):
  - `crates/wyrd-eval/src/property.rs` (7 tests):
    - `clamp` holds at 100 inputs.
    - A sum promised never negative fails at `[-1]`.
    - A magnitude overflows at the smallest `Int` (`W3006`).
    - `requires d > 0` keeps a division whole.
    - A record holding an option of a recursive enum and a map shrinks to
      `Labelled { label: "", shape: Some(Shape.Square(0)), counts: {} }`.
    - Five kinds of function are not run, each with why.
    - The same seed gives the same outcome, and another seed the same shrunk
      counterexample.
  - `crates/wyrd-cli/tests/property.rs` (4 tests), through the binary:
    - `examples/contracts.wy`: six contracts hold at 100 inputs, and `roll` is not run.
      The same JSON comes back byte for byte, and seed 7 at 300 inputs holds too.
    - The broken fixture exits 1 at `xs = [-1]`, and at the smallest `Int` with `W3006`.
    - A program the checker rejects is not run.
    - `verify` ends its summary `property tests: 6 held at 100 cases, 0 failed, 1 not
      run`.
    - `admit` records `property-tested: failed at xs = [-1]`.
  - The sixth G1 journal still replays, as the same 622 interactions.

  **What it is not:**
  - Tested, not proved.
  - Generation is uniform in size, with no coverage guidance. Floats are thousandths and
    a few edges, never NaN or infinite.
  - `requires` is assumed, not checked at call sites.
  - No `old(…)` and no `implies`.
  - A contract over effects is not run.

- [x] **M28 — The T0 ledger, always on.** Every `wyrd run` writes a ledger unless told
  not to: the journal's header and events, every payload named by its hash and none
  written, a secret one by nothing at all (§13.3). It is enough for `wyrd why`, not for
  replay. G3 is measured against it on Reeve's workload.
  - **Where**: the next `run-<n>.wyl` in `.wyrd/ledger/`, created exclusively;
    `--ledger FILE`; `--no-ledger`. A run that cannot create its ledger does not start.
  - **Beneath the other hosts** for a run, a recorded or durable one, and a preview, so
    a preview's acts are not in it and its header says it is a preview's. **Above**
    `Execute` for an execution, as its journal is. What ran before an operation that
    never reaches the ledger is carried to the next one that does.
  - **Written out** before and after an act or a model call, and at the end;
    observations wait between. An act is not made unless what led to it is written. A
    ledger that cannot be written stops the run.
  - **Faces**: the run report's `ledger`; `journal verify`/`show` say what it is;
    `replay`, `run --execute`, and `durable resume` refuse it; `wyrd why` takes a journal
    or a ledger, and with none named asks the ledgers, newest first, for the run whose
    write the file holds now, by hash. Reeve keeps each run's ledger beside its journal
    and reports both costs.

  **Test:**
  - A run writes a ledger that holds no payload: not the file read, not the file
    written, only their hashes, which are the hashes the journal of the same run keeps
    them under, event by event, with the same provenance.
  - `verify` and `show` say it is a ledger; replay, execute, and resume refuse it, each
    saying what to use instead.
  - `why` with no journal answers from the run whose write the file holds, even when a
    newer run wrote something else; says when the file changed or is gone; answers the
    result by hash; refuses a file no run wrote, and a directory with no ledger.
  - A preview's ledger holds no act and says it is a preview's, and still lists all that
    ran; an execution's holds the run as it met it.
  - An act waits for what led to it to be written, and is not made when it cannot be.
  - G3: the ledger's cost on Reeve's workload, and against the journal on the loopback
    and local-file benchmark.
  - The JSON round-trips through `serde_json`.

  **How it is built** ([ADR-0029](docs/adr/0029-the-t0-ledger.md)):
  - `crates/weft-journal/src/record.rs`: `Recorder::ledger` and `ledger_of_preview`;
    the `Ledgered` payloads (a hash, or `SECRET`); `noted`, which carries what ran;
    `reaching`, the write-out before an act or a model call. `chain.rs`: a ledger holds
    no blob; `blob_hash` is public. `execute.rs`: a ledger is not executed.
  - `crates/wyrd-cli/src/ledger.rs`: where a ledger goes (`LedgerAt`, `open`,
    `newest_first`) and what a report says of it. `lib.rs`: `run_report` puts the ledger
    beneath the run (`run_on`, `ran_report`); `preview.rs` puts it above an execution
    (`execute_on`). `why.rs`: `from_ledgers`, and a ledger's result by hash.
  - `crates/reeve/src/lib.rs`: `--ledger` beside each journal (`ledger_beside`), and
    `journal_cost` with the ledger's share.

  **Shown** (2026-11-28):
  - `crates/weft-journal/tests/journal.rs` (5 ledger tests):
    - A ledger holds what the journal of the same run does, every payload by its hash;
      the token, the text read, and the response are not in it, not even by hash for
      the secret ones.
    - One that holds a payload is broken.
    - When the file was written, the reads, the variable, and the request before it had
      already reached the disk; nothing had before.
    - On a disk that fails, the write is not made and the run stops saying why.
    - Beneath a preview, the POST it answered is not in the ledger, and `note`, which ran
      only before it, still is. With the carry switched off, the test fails.
  - `crates/wyrd-cli/tests/ledger.rs` (6 tests), through the binary:
    - `report.wy` writes `.wyrd/ledger/run-1.wyl`, then `run-2`. Neither the data's
      text nor the report's is in it; their hashes are. `--ledger` names the file and
      `--no-ledger` writes none.
    - The ledger and the journal of one run hold the same operations with the same
      provenance, and the same hashes for the text read and written.
    - `replay`, `run --execute`, and `durable resume` refuse a ledger, each saying why.
    - `why --output out/report.txt` with no journal: from the run whose write the file
      holds; from the older of two runs when the file is put back as it left it;
      `changed` after an edit by hand, `missing` once deleted; `--result` by hash; a file
      no run wrote, and a directory with no ledger, refused.
    - A preview's ledger holds five observations and no write, says it is a preview's,
      and lists the same five definitions as the preview's journal. The execution's
      ledger holds all six interactions, and `why` answers from it.
    - A ledger that cannot be created stops the run before it starts.
  - Reeve's tests: each preview's, execution's, and planner's ledger is beside its
    journal, and its cost is reported.
  - The flagship transcript gains one line on its recorded run:
    `ledger .wyrd/ledger/run-1.wyl: 6 interactions`.
  - **G3 on Reeve's workload**, release build: a read-only plan, `g3-reads`, run under
    its warrant against the real GitHub API. It lists closed and open issues, then reads
    each of the six closed ones again by number, so 8 GETs a run. Over 20 rounds, each
    one run with the ledger and one without, alternating:
    - The ledger took a median **0.47 ms** (0.42–1.79 ms) of a median **2.37 s** run:
      **0.020%** (quartiles 0.019–0.023%, at most 0.079%). G3 asks for low single-digit
      percent.
    - The wall clock cannot see it. Runs without the ledger took 2.30–2.99 s, and the
      difference with it had a median of −4.6 ms (quartiles −113 to +48 ms).
    - Reeve's own previews of the plan report `journal 0.7 ms, ledger 0.5 ms`. One, made
      seconds after a release build finished writing, spent 499.5 ms in its ledger's
      write (16.8%); the two after it, 0.48 and 0.41 ms.
    - The benchmark's pessimistic workloads (`overhead.rs`, release, five arms a round):
      the ledger costs 2.8–3.9 µs a call with no I/O underneath, against the journal's
      7.4–7.5 µs, and 0.30 ms a run against 3.1 ms. On 2 KiB local file reads, 0.09 ms
      each, it is +8.4% (the journal +20.5%), so sub-millisecond local I/O still misses low
      single digits. HTTP over loopback was within the sitting's noise.
  - The sixth G1 journal still replays, as the same 622 interactions.

  **What it is not:**
  - Not signed, as no journal is.
  - The hash of a short payload can be found by trying values; keyed hashing is Phase
    4's. A URL is kept as written.
  - Not enough to replay, execute, or resume.
  - No ledger for a run inside the component (its boundary carries no provenance), a
    resumed durable run, a session, or `wyrd.run`; nothing prunes the ledgers.
  - An execution's ledger does not say its observations came from the preview; the
    execution's report does.
  - Its writes are on the run's path: a disk that stalls stalls the run.

- [x] **M28.5 — The first release (0.1.0), and a front page.** What someone who has never
  seen the project needs for a first result: a version, a changelog, archives to
  download, and a README that leads with what has been shown.
  - **Version 0.1.0** for every crate; `wyrd version` says where the phases stand.
    Journals record the version that wrote them; the sixth G1 journal, written by 0.0.0,
    still replays.
  - **[CHANGELOG.md](CHANGELOG.md)**, a section per release.
  - **`scripts/package.py`** packs the release builds of `wyrd` and `reeve` with the
    README, the changelog, the license and notice, and the examples: a zip for Windows, a
    tar.gz elsewhere, each with a SHA-256 file. It packs the WebAssembly component too,
    and prints a version's notes from the changelog.
    **`.github/workflows/release.yml`** runs it on Linux and Windows (x86-64) and for the
    component. For a version tag it drafts a GitHub release with the archives, and a
    draft is published by hand.
  - **The front page.** The README leads with what has been shown: Reeve's work on this
    repository, G1, G3, native code, and durable runs. Then come the flagship as an image,
    how a run works as a diagram, a quickstart, a taste of the language, and what it is
    not. The reference the README held is now the guide, [`docs/guide.md`](docs/guide.md).
    `scripts/render_assets.py` makes the images from the repository's own records:
    - the flagship card, from the transcript CI holds, failing if a line it shows is gone;
    - the diagram, in light and dark;
    - a 1280×640 image for a link's preview.
  - **The Python SDK** has a `pyproject.toml` (`wyrd-weft` 0.1.0).

  **Test:**
  - An archive packed from the release build, unpacked in an empty directory, runs the
    quickstart. A run is refused with its repair, a granted run writes its ledger, and
    `why` answers from it: 1.1 s from unzipping to the answer. The flagship's five beats
    run from it too.
  - The tar.gz keeps the binaries executable (0755) and names no owner.
  - The SDK's source distribution builds with its metadata, and the SDK drives the
    release binary: a read through the broker, a refusal outside the grant, and a
    journal that verifies.
  - The README's quickstart, run as written from the repository's root, does what it
    says. Every relative link in the README, the guide, and the changelog resolves.
  - The workflow parses.

  **What it is not:**
  - Not released: no tag has been pushed. The workflow has run once, by hand
    (2026-11-28, in 15 minutes): the Linux and Windows archives and the component built
    and were packaged, and the release job, which needs a tag, did not run.
  - No macOS archive: macOS has never been built or tested. Other platforms build from
    source.
  - The SDK is not on PyPI, and `pip install` of it was not run here, since the offline
    build has no `wheel` package.
  - The ten-minute test from a clean machine, download included, is still to do.

- [x] **M28.6 — `wyrd fmt` keeps comments.** The canonical form dropped every comment,
  which was safe only while nothing wrote `fmt`'s output back, and that is what `fmt` is
  for. Comments stay beside the tree: `wyrd_syntax::comments` finds them in the gaps
  between tokens, and `format_source` weaves them back in at the printer's stops.
  - **The stops:** before each item, statement, tail, and arm; at the end of each block
    and each list of arms; and on the line of a statement, item, or arm that a comment
    follows.
  - **What moves:** a comment inside a declaration is written before it; one in an
    expression with no stop moves to the next stop; a function literal with a comment
    in its body stays a block.
  - **What does not:** the cursor only moves forward, so none is dropped and their order
    is kept. At the top level, a blank line after a comment is kept where the source had
    one.
  - **The tree is untouched,** so every hash, diagnostic, and repair is too. With no
    comments, `format_source` is `format_module`.

  **Test:**
  - Every Wyrd program in the repository formats with every comment kept in order, the
    same tree, and the same hash for each definition, and reformats to itself: 20
    programs, 270 comments.
  - Each stop places what it should. A comment in a call's arguments moves to the next
    line and is not lost. A struct field's comment is written before the struct. A
    function literal with a comment stays a block. A `//` in a string is text. A comment
    between grouped `use` items keeps the group.
  - The sixth G1 journal still replays, as the same 622 interactions, and WyrdBench is
    unchanged: 87 of 87 converge, and 88 of 88 diagnostics carry a repair.

  **How it is built** ([ADR-0030](docs/adr/0030-comments-beside-the-tree.md)):
  `crates/wyrd-syntax/src/lexer.rs` (`Comment`, `comments`); `format.rs` (`Weave`, a
  forward cursor carried in `Ctx`; `format_source`; `line` and `arm_list`, which write a
  line's comments before rendering it, so the line's inner stops cannot take them);
  `Stmt::span`. `wyrd fmt` uses `format_source`.

  **What it is not:** a comment is not kept at its column inside an expression; blank
  lines inside blocks are not kept; there are no block comments; `wyrd elaborate`
  renders the tree alone.

- [x] **M28.7 — Editor support: `wyrd lsp`, a grammar, and `fmt --write`.** Phase 0
  listed an LSP skeleton, and it was never built.
  - **`wyrd lsp`** speaks the Language Server Protocol (3.17) on standard input and
    output, with the text synced in full. Each document is checked as `wyrd check`
    checks a file (`diagnostics_of`), and its diagnostics are published with code,
    severity, and the repair named in the message. `textDocument/codeAction` answers
    each repair as a `quickfix`, with the repair's own edit. `textDocument/formatting`
    gives the canonical form, comments kept, as one edit. `textDocument/documentSymbol`
    gives an outline.
  - **The protocol's rules:** columns in UTF-16; a request before `initialize` is
    refused (`-32002`), one after `shutdown` too (`-32600`), and an unknown method gets
    `-32601`. `exit` ends with 0 after `shutdown`, and with 1 without one.
  - **`editors/vscode`:** a TextMate grammar, a language configuration, and a manifest,
    with no code. The lexer's keywords are now a table, `KEYWORDS`, which the grammar's
    keywords must equal. `editors/README.md` gives the settings for Neovim and Helix.
    The release archives carry `editors/`.
  - **`wyrd fmt --write`** writes the canonical form back to the file and leaves one
    that does not parse untouched; `wyrd.fmt.v0` gains `written`.

  **Test:**
  - Driven over the binary's standard input and output, as an editor drives it:
    - `initialize` gives the capabilities.
    - Opening a program with `let mut` publishes `W0104` at line 2, columns 4 to 11,
      with its repair named in the message.
    - The code action at that range is the repair, and applied, the program checks
      clean: the next publish is empty.
    - Formatting gives `format_source`'s text, comments kept, and nothing once the
      text is canonical.
    - The outline names the function, `hover` is refused as not served, and closing
      the document clears its diagnostics.
  - A column after `😀` is counted in UTF-16.
  - A request before `initialize` is refused, and `exit` without `shutdown` gives 1.
  - The grammar's keywords equal the lexer's, and with one removed the test fails. The
    manifest's files exist, and its version is the toolchain's.
  - `fmt --write` writes the canonical form with its comments, and a second run writes
    nothing and says so. A file that does not parse is left as it is.

  **How it is built** ([ADR-0031](docs/adr/0031-editor-support.md)):
  - `crates/wyrd-cli/src/lsp.rs`: `serve`, `Server`, and `Document`, by hand over
    `serde_json`.
  - `lib.rs`: `diagnostics_of`, shared with `check_report`, `Command::Lsp`, and
    `fmt_command`.
  - `crates/wyrd-syntax/src/token.rs`: `KEYWORDS`.
  - `editors/`.

  **What it is not:** no hover, completion, go-to-definition, or rename; no VS Code
  language client, so in VS Code the grammar gives highlighting only; the Neovim and
  Helix settings are untried here; one document at a time.

- [x] **M28.8 — VS Code, connected: a client of its own, hover, and a `.vsix`.** M28.7
  left VS Code with highlighting only, and hover unserved.
  - **Hover in `wyrd lsp`.** It answers for a name that is one of the module's own
    definitions and does not follow a `.`. A function shows its signature in a `wyrd`
    code block. If its row is not written, the hover adds the row the checker inferred:
    `` performs `io.print` (inferred) ``, or `performs nothing: it is pure (inferred)`.
    A struct, enum, trait, or capability shows its declaration.
  - **`editors/vscode/client.js`**, a language client with no dependencies. It starts
    `wyrd.path` (by default `wyrd`) with `lsp`, frames the protocol by hand, and waits
    for `initialize`, keeping the editor's order after it. It connects diagnostics,
    quick fixes, Format Document, the outline, and hover. A `wyrd` that cannot start, or
    a server that stops, is said once, with what fixes it. `extension.js` hands it VS
    Code's API.
  - **A `.vsix`.** VS Code ignores a folder copied into an extensions directory that
    already has its index, which every real one has, so M28.7's way to install did not
    work. `scripts/package.py vsix` packs the extension without its tests, and the
    release workflow attaches the result.
  - **CI** installs Node 22 for the client's test.

  **Test:**
  - `wyrd lsp`, over its standard input and output:
    - Hover over `greet`, where `main` calls it, gives its signature and
      `` performs `io.print` (inferred) ``, over the name's range.
    - `twice` is pure, `main`'s written row is shown as written, and a struct shows its
      declaration.
    - Nothing comes back for a method after a `.`, a parameter, or a space.
  - The client under Node, against this build's `wyrd lsp`, with a stand-in for VS
    Code's API (`editors/vscode/test/client.test.js`, run by
    `crates/wyrd-cli/tests/vscode.rs`):
    - An open document shows `W0104` at line 2, columns 4 to 11, as an error, with its
      repair named.
    - The quick fix's edit, applied, checks clean.
    - Formatting gives the canonical form with its comments, then nothing.
    - The outline is `f`, a function, which is 11 in VS Code's count.
    - Hover gives the signature and its row, and closing clears the diagnostics.
    - Stopping ends the server with 0, and nothing was said to the person.
    - A `wyrd` that cannot be started is said once, naming `wyrd.path`, and the
      providers answer nothing.
  - Six deliberate breaks to the client each fail that test: symbol kinds left in LSP's
    count, severities not converted, a change sent without its text, the quick fix's
    edit dropped, `exit` sent without `shutdown`, and a failed start not reported.
  - The manifest names `extension.js` and `wyrd.path`. The client requires only
    `vscode`, `child_process`, and its own files, and the manifest has no dependencies.
  - The `.vsix` holds exactly the extension's files, the license, and the package's two
    files, and its `package.json` is the source's.
  - By hand, with VS Code's own CLI on a throwaway profile whose extensions directory
    has an index: the `.vsix` installs and is listed as `satchmakua.wyrd@0.1.0`, and a
    folder copied there, under either name, is not listed.
  - Inside VS Code 1.147 itself, by the ignored test
    `the_client_works_inside_vscode_itself` (2026-11-29, five seconds, on a profile of
    its own). Through VS Code's own commands:
    - the extension is active, and `W0104` is shown at 2:4 to 2:11 as an error, with
      its repair named;
    - VS Code lists the repair first among its quick fixes, and applied, the program
      checks clean;
    - Format Document gives the canonical form with its comments, the outline is `f`,
      and hover gives the signature with `` performs `io.print` (inferred) ``.

  **How it is built** ([ADR-0032](docs/adr/0032-the-vscode-client-and-hover.md)):
  - `crates/wyrd-cli/src/lsp.rs`: `hover`, and `offset`, which takes an LSP position to
    a byte and is the inverse of `position`.
  - `editors/vscode/client.js` (`Connection`, `connect`), `extension.js`, and
    `package.json` (`main`, `wyrd.path`).
  - `editors/vscode/test/`: `client.test.js`, `stand-in.js`, `programs.js`, and
    `in-vscode.js`.
  - `crates/wyrd-cli/tests/vscode.rs`; `scripts/package.py` (`vsix`).

  **What it is not:**
  - Not run inside VS Code in CI: there, the client meets a stand-in for VS Code's
    API. VS Code itself runs the ignored test, on demand, on one machine.
  - Not in the Marketplace or Open VSX.
  - No completion, go-to-definition, rename, or workspace symbols.
  - Hover covers the module's own definitions, not the prelude or a capability's
    operations, and a local named like a definition hovers as that definition.
  - One server for the window, and a change to `wyrd.path` waits for a reload.

- [x] **M28.9 — Reeve reads every page, and makes a GET again.** M18 left two gaps a
  person would hit: a list was its first page of 100, silently, and one 502 ended a
  plan, with a preview that said only that it would change nothing.
  - **`every_page`** asks for each page, `per_page=100&page=N`, until GitHub's `link`
    header names no next page. Each URL is built in the library; the link is read only
    for `rel="next"`. At most 100 pages: a longer list is an error naming the limit.
  - **`fetch`** makes a GET again, at once, when it never reached GitHub or was answered
    502, 503, or 504, up to three tries. No act is ever made twice.
  - **The preview** carries what the plan returned (`returned`, added to
    `reeve.preview.v0`), and its text ends `the plan returned an error: …` when it was
    one.

  **Test** (`crates/reeve/tests/pages.rs`, against a stand-in that answers a list a page
  at a time with GitHub's `Link` header, and fails on purpose):
  - 250 open issues and pull requests: the triage plan labels the crashes on the first
    page and the third, and not the pull request about one. The plan returns
    `labelled 2`, and the stand-in is asked pages 1, 2, and 3, and nothing more.
  - The first two GETs answered 502: the first page is asked three times, and the
    preview is the same. Approved and executed, each act is made once, and GitHub is
    asked nothing, since the reads, the 502s among them, come from the preview.
  - Three 502s in a row: the plan returns `GitHub answered 502…`, no GET is made a
    fourth time, and the preview's text says the plan returned an error.
  - A list whose every page says another follows: 100 GETs, then the error
    `GitHub lists more than 10000 at …, and Reeve reads at most 10000`.
  - The first act answered 502, in an execution: it is made once, and the plan stops.
  - Six deliberate breaks each fail a test: one page only, no next page ever, no retry,
    a fourth try, another limit, and an error the preview keeps to itself.
  - Reeve's other tests pass unchanged, and the ten published planner journals still
    replay.

  **How it is built** ([ADR-0033](docs/adr/0033-reeve-reads-every-page.md)):
  `crates/reeve/wyrd/github.wy` (`fetch`, `unanswered`, `every_page`, `next_page`,
  `most_pages`); `crates/reeve/src/lib.rs` (`returned` in the preview's facts,
  `returned_error`); the stand-in in `crates/reeve/tests/common` (`serve_with`, `Trouble`,
  `page_of`, `github_with`).

  **What it is not:** no wait before a retry, so a rate limit or a longer outage is still
  the plan's error; no retry for an act, even one GitHub never received; paging has run
  only against the stand-in, since the live repository has fewer than 100 issues; a
  plan made before keeps the library it was made with until it is planned again.

- [x] **M29 — Policy (§11.4).** Declarative, content-addressed rules over effects,
  capabilities, and principals, evaluated by the checker and the broker, with the hashes
  of the active policies on the record. Labels, the fourth thing the design's policies
  quantify over, wait for Phase 4.
  - **A policy file** (`.wyp`, read with Wyrd's own lexer) holds named policies of three
    rules: `deny effect <effect> [when …]`, `require <condition> [when …]`, and
    `deny admit when …`. A condition compares a fact from a fixed table (the acting
    principal; the hosts, methods, paths, models, and budgets granted; an admission's
    property tests, holes, and author) with a literal, or tests a set with `within` and
    `contains`. A policy is its hash, taken over `wyrd.policy.v0` and its canonical
    text. `wyrd policy` prints both (`wyrd.policy.v0`).
  - **Held four ways**, each with a code of its own. `wyrd check --policy` reports a
    function whose row holds an effect denied outright (`W7002`). `wyrd run --policy`
    refuses a run before it starts (`W7003`), with the grant edit that meets the rule
    where one can. During the run, it stops at an effect denied to the principal acting,
    an `as` block's included (`W7004`). `wyrd admit --policy` refuses an admission
    (`W7005`), so a contract that fails its property tests can now be kept out. A
    malformed policy is `W7001`, with the nearest name as its repair.
  - **On the record.** The journal and the ledger name each policy in force, with its
    hash and canonical text, and have no `policies` field when there are none. Replay,
    an execution, and a resumption are held to the recorded policies. `journal show` and
    `why` say what a run was held to.

  **Test:**
  - The checker's policy tests (12): canonical form and hash, unchanged by comments and
    layout; parentheses kept only where they change the meaning; each malformed form
    refused, with the nearest fact or effect, or the right comparison, as its repair; a
    budget not set is unbounded and one not granted is 0; `net=*` is every host; a host
    covers its ports and a path what is beneath it; a fact not stated refuses; a
    recorded policy whose text was changed is refused.
  - A run states every run fact and no other (`wyrd-eval`).
  - Against the binary (`crates/wyrd-cli/tests/policy.rs`, 8):
    - `wyrd policy` reads the example file to four policies, hashed as above, and the
      same rules written otherwise hash the same.
    - A misspelt fact is `W7001` with `model.usd` as its repair, and a run named with
      the file is not started.
    - `check --policy` with `deny effect io.net` gives `W7002` at each function of
      `broker.wy`, and the module checks without it.
    - `run --grant net=*` under `GitHubOnly` is refused before it starts (`W7003`), and
      the repair is `--grant net=api.github.com` in place of `--grant net=*`.
    - Under `deny effect io.fs.read when principal.chain contains "agent:analyst"`,
      `delegate.wy` reads as `human:satchel` and is stopped inside `as analyst { … }`
      (`W7004`). Its journal names the policy, and replay stops it the same way.
    - A run under policies says `held to …` in `journal show` and `why`, and replays.
      One under none has no `policies` in its journal.
    - A contract that fails its tests is refused by `TestedContracts` and nothing is
      written to the store. Without the policy it is admitted, as M27 had it, and a
      contract that holds is admitted under it.
    - An execution's journal carries its preview's policies, and `--execute` takes no
      `--policy` of its own.
  - Six deliberate breaks each fail a test: no check as the run goes, none before it,
    no policies on the record, none at an admission, none in a replay, and no checker
    diagnostics.
  - No diagnostic changed: the sixth G1 journal still replays, and WyrdBench is as it
    was.

  **How it is built** ([ADR-0034](docs/adr/0034-policy.md)):
  - `crates/wyrd-check/src/policy.rs`: `FACTS`, `read`, `canonical`, `hash`,
    `Policies` (`refuse_run`, `refuse_effect`, `refuse_admission`, `denied_outright`,
    `notes`, `from_notes`).
  - `crates/wyrd-eval/src/policy.rs`: a run's facts. `RunConfig.policies`, and
    `within_policy` beside both of the run's row checks.
  - `crates/weft-journal`: `Header.policies`, `Recording.policies`, and `run_config`.
  - `crates/wyrd-cli/src/policy.rs`: loading, `wyrd policy`, the refusal report and
    its grant edits, `W7002`, and an admission's facts.
  - `examples/policies.wyp`.

  **What it is not:**
  - No labels or flows.
  - Only the operator's `--policy`: no policy attached to a package or a principal.
  - No facts about a capability the module declares.
  - Not for sessions or the SDK, `--native`, or `--component`.
  - A `require` is held before the run, for the run's own principal.
  - A denied effect, a principal, and an admission carry no machine-applicable repair.
  - Unsigned: a policy is bound by its hash.

- [x] **M30 — `wyrd audit`, and the gate.** A program's capability ceiling and
  obligation report, rendered before anything runs (§16.1), and the phase's gate
  measured.
  - **`wyrd audit <file>`** (`wyrd.audit.v0`) runs nothing and reaches nothing. For one
    entry point (`--entry`, default `main`) it shows:
    - **the ceiling:** its row, declared or inferred, which bounds what a run of it can
      perform; each capability it takes, with the least grant that supplies it
      (`--grant fs.read=<path>` for a row that only reads); a `Principal` it takes; the
      grants its own text names; and each capability the module declares, with its
      operations and what narrows it;
    - **what it reaches:** each definition, by kind, hash, and row, and with `--store`
      its author, or that it is not on the record;
    - **what the checker held it to:** `wyrd verify`'s report of the definitions it
      reaches;
    - **under the grants given** (`--grant`, `--as`, `--policy`, as a run takes them):
      what is still ungranted, each policy refusal with its repair, and whether a run
      would start;
    - **each policy rule**, and what it does here: refuses, refuses when its condition
      holds, met, not met, held against the grants, for admissions, or does not apply;
    - and that the language has no `unsafe` blocks or foreign declarations to
      enumerate yet (§9.10, §12.2).

    It exits 1 when the module does not check, the entry point is missing, or the run
    given would be refused, so an audit can gate a deployment.
  - **The gate** ([ADR-0035](docs/adr/0035-audit-and-the-phase-3-gate.md)), held by
    `crates/wyrd-cli/tests/gate.rs`:
    - **The standard library is the prelude.** Its 125 rows (12 functions, 90 methods,
      12 operations, 11 capability operations) each carry a signature that reads and an
      effect class, and `wyrd-eval/tests/signatures.rs` holds each signature to the
      interpreter. That is total.
    - **The libraries written in Wyrd**, Reeve's tool library and its planner, are
      total: no structural site left to run time, every stated type held, every `match`
      decided.
    - **The rest of the repository** is reported: 40 modules and 312 functions, total
      except 4 sites, pinned by name. Three are the north-star example's methods, which
      its sketch names and no type has. The fourth is the G1 harness's `.get` on a value
      of unknown type, the effect row's one known blind spot. (Fifteen fragments, the
      plans and patches and the example meant to be refused, are not modules.)
    - **T0:** G3 as M28 measured it on Reeve's workload reading the real GitHub API.
      The median round spent 0.020% of its run on the ledger, the worst 0.079%, and all
      twenty together 0.025%, against low single-digit percent. The test holds the
      recorded measurement under 1%. The ledger's benchmark, run again on this build,
      keeps M28's shape: per call, about half the journal's cost (files in memory
      +3.5 µs against +11.4; HTTP in memory +7.6 against +16.8; files on disk +10.4%
      against +26.8%).

    **Phase 3's gate is met**, at that scope.

  **Test:**
  - Against the binary (`crates/wyrd-cli/tests/audit.rs`, 5):
    - `delegate.wy`: its row, `fs` with `--grant fs.read=<path>`, `me` as its
      principal, the three definitions it reaches with their hashes, the obligation
      report, and no run judged. As text, every run needs `--grant fs.read=<path>`.
    - `broker.wy` under `--grant net=*` and the example policies: refused (exit 1),
      `GitHubOnly` not met with the `net=api.github.com` repair, `TestedContracts` for
      admissions, `AgentsReadOnly` does not apply. Granted `net=api.github.com`, it
      would start. `delegate.wy` given only `--as` would not, lacking `fs`.
    - Admitted under `human:satchel/agent:helper`, each definition shows that author.
    - `issues.wy`'s `Issues` is narrowed by `repo` and `label`, among others.
    - The report example, audited under the grants it writes with, writes nothing and
      keeps no ledger. A module that does not check, and a missing entry point, exit 1.
  - The gate's tests (4), above.
  - Four deliberate breaks to the audit each fail a test: the widest grant in place of
    the least, nothing reached, policies that never refuse, and no store read.
  - No diagnostic changed: the sixth G1 journal still replays, and WyrdBench is as it
    was.

  **How it is built:** `crates/wyrd-cli/src/audit.rs` (`Audit`, `audit_report`,
  `least_flag`); `wyrd_check::policy::Policies::bearing` (`Bearing`, `Bears`);
  `verify.rs`'s `summary_text`, `report_json`, and `function_text`, shared;
  `store::reachable`, shared with `wyrd authors`.

  **What it is not:** no package manifest, and nothing installed; the ceiling is the
  entry point's row and parameters, not what a narrowing allows; authorship only for
  what came through `wyrd admit`; an audit judges the grants and policies it is given,
  not every deployment; the gate's corpus is this repository's.

## Phase 4 — Flow

Gate to exit (§17): *label overhead within budget with labels off and on; erasure design
reviewed by counsel.* G5 (§18) gives the budget: near zero with labels off, bounded and
published with labels on. Phase 4 delivers the labels layer (runtime taint, enforcement at
the sinks, advisory static checks, declassification) and, for the journal, signing,
crypto-shredding, and keyed payload hashing.

Labels stay out of the metatheory (§10.3), and what they defend against is fixed before
anything is built (§11.3): *labels defend against mistakes and policy drift, the agent
that helpfully forwards customer data to a third-party endpoint, not against a malicious
implementation. The property is explicit secrecy, not noninterference.* No milestone adds
an implicit-flow analysis, a covert-channel defense, or a soundness claim, and no report
says it has one.

The phase opens with the half that is enforced: labels carried on values as a run
computes, and held at the sinks, the brokered operations through which data leaves a
run. Declassification and the static checks are about values that already carry labels,
so they follow. The journal's half (keyed hashing, erasure, signing) has to know which
payloads carry labels, so it comes after them.

- [x] **M31 — Labels on values, held at the sinks** (§11.3, §13.4; 2026-11-29).
  - **Where labels come from.**
    - A struct field declared `@ {internal}`, as the north-star example writes `name`
      (§9.9), adds `internal` to whatever is stored in it, by a struct literal or by an
      assignment to the field.
    - The operator labels a source: `--label private=net:api.github.com` labels what
      that host answers. `fs:<path>` (a file, or a directory and what is beneath it, by
      its real path), `model:<provider>/<id>`, and `env:<NAME>` name the others. One
      label to a flag; repeat it for more.
  - **How they move.** A labeled value carries a set of label names, and labels join by
    union.
    - Computing carries them: an operator, or a prelude method or function that reads
      its inputs, gives a result carrying every label its inputs carried, the labels
      inside a container it reads included. That is the conservative join §12.2 gives a
      foreign function, and the prelude is native code.
    - Moving keeps them: a list, a map, a record, or a variant holds each value with its
      own labels. What is taken out, by index, key, field, pattern, `?`, or loop, also
      carries the labels of what held it and of the index or key it was taken by. The
      prelude methods that only move values (`get`, `first`, `last`, `slice`, `take`,
      `skip`, `reversed`, `push`, `insert`, `set`, `extend`, `pop`, `remove`, `keys`,
      `values`, `entries`, `unwrap`, `unwrap_or`, `ok`, `err`) keep to this. The ones
      that read only a container's shape (`len`, `is_empty`, a map's `contains`,
      `is_some` and its kind) carry only the container's own labels.
    - A map key holds no labels of its own: a labeled key's go to the map.
    - What a `Net` request and a model call answer carries every label of what was
      sent, besides the source's: a service's answer can hold what it was given.
  - **Where they are held.** An operation that sends data out of the run is a sink:
    `Fs.write`, every request `Net` makes (each redirect as well), and a model call.
    Each label on what it is given (the path, the URL, the body and headers, the prompt
    and system text) has to be cleared for where it goes, with `--clear internal=fs:out`,
    `net:<host>`, or `model:<provider>/<id>`. Otherwise the run stops with `W8001`
    before anything is sent, and the repair is the `--clear` flag that would allow it.
    Nothing is cleared by default. A handler that answers in the world's place is not a
    sink. A capability's narrowing and budget are authority, not data: what they are
    made from is read beneath its labels.
  - **What does not move them.** Control flow: a branch taken on labeled data, a loop's
    count, the arm a `match` chose. The run's own output, its value and what it prints,
    goes to the operator and is not held. Its value shows its labels
    (`"Portland" @ {internal}`, and `labels` beside a value in `--json`); what it prints
    is the text alone.
  - **Off unless asked for.** Labels are on for a run whose module declares a labeled
    field or whose operator labels a source. Off, an operation pays a test of the value
    or of one flag. Compiled code does not carry labels: with labels on a tiered run
    interprets everything, and `--native` and `--compiled` refuse a module that declares
    one (`W4001`, whose repair is to leave the flag out).
  - **The record.** Each event says which labels were sent (`labels_in`) and which its
    answer was given (`labels_out`), in the journal and in the ledger, and says nothing
    when there are none (§13.4). The journal's header holds the operator's labels and
    clearances, and replay, execute, and resume hold a run to them; replay compares an
    event's labels as it compares its authority. Each `fs:` path the rules name is
    resolved when the run starts, as a granted path is. `wyrd journal show` prints the
    rules, and each event's labels.
  - `--label` and `--clear` conflict with `--native`, `--compiled`, `--component`, and
    `--execute`, which takes the preview's. A malformed one is refused as a malformed
    `--grant` is.

  **Test:**
  - Against the binary (`crates/wyrd-cli/tests/labels.rs`, 9):
    - The north-star's precision: `Site`'s ids are written to a file nothing clears, and
      its names are refused there (`W8001`, the `flow` in `--json`, the `--clear`
      repair). Given the repair, both are written, and the value shows `@ {internal}`.
    - Twenty-three values computed from a secret, each in its own way, carry its label
      or do not, as the rules say: operators, a method and a function that read, a
      list holding it read whole, methods that move (`first`, `get`, `push`) and one
      that reads a shape (`len`), `map` and `filter`, a loop's explicit value, a
      pattern, `?`, a key, a position, a sort, and `to_str`.
    - Each source labels what it answers: `fs:`, `env:`, and `net:`.
    - Each sink. A POST of labeled data, a GET with it in the URL, and a model asked it
      are each refused before the server sees anything. Cleared, the POST is sent and
      its answer carries the label. A redirect to a host that is not cleared is refused
      at the second hop. A model cleared for it is asked, and its answer carries the
      label.
    - A handler answering in the world's place is given the labeled value, and is not a
      sink.
    - A capability narrowed with a labeled host is narrowed all the same.
    - A recording with labels replays, and `journal show` prints its rules and each
      event's labels. A preview without the clearance stops at the first write and
      writes nothing; one with it executes under its own rules, and an execution cannot
      be given rules of its own.
    - The ledger records what was sent. A run without labels has none of the new fields
      in its journal or its ledger.
    - `--native` and `--compiled` refuse a labeled module (`W4001`); a malformed flag,
      and `env:` as somewhere to send data, are refused.
  - Unit tests in `labels.rs` (7): sets, wrapping once, taking off only what holds a
    label, rules and places, matching a path by where it really is, and the move table,
    each of whose rows is a prelude method.
  - Five deliberate breaks each fail a test: reading that drops labels (six tests fail),
    every flow cleared (three), a pattern that drops what held it (one), every method
    taken to read (one), and a record that never hears the labels (two).
  - No diagnostic changed. The sixth G1 journal replays (622 interactions, interpreted
    and compiled), WyrdBench converges 87/87 with 88/88 repairs, the ten published
    planner journals replay, and the flagship's transcript is as it was.
  - **G5.** Release builds, this one against one from before this milestone, 20 rounds
    in one sitting with the arms alternating, each a process's wall time. The baseline
    against itself: −0.1%.
    - Labels off: `fib(28)` +2.1% (medians 558 and 560 ms), plumbing over 300,000
      records +0.8%, a word count over a 1.4 MB file +0.4%.
    - Labels on: the plumbing with one field labeled +27.7%; the word count with the
      file labeled, so every word carries it, +34.9%.

    A first build cost `fib` +7.0% with labels off, so the operators, conditions, and
    field reads were changed to run as they did, with the labeled case out of line.
  - `cargo test --all`: 790 passed, 0 failed, 7 ignored; clippy clean (host and
    wasm32); fmt clean.

  **How it is built** ([ADR-0036](docs/adr/0036-labels-on-values.md)):
  - `crates/wyrd-eval/src/labels.rs`: `Labels`; `Value::{labeled, peeled,
    into_peeled, beneath}`; `read` and `within`, the walk that takes labels off what an
    operation reads and copies only what held one; `operands`; `mutate`; `Treats` and
    the `MOVES` table; `Place`, `Rule`, `Rules`, `Here`, and `Held`.
  - `value.rs`: `Value::Labeled`, its `--json` shape, and `shown()`;
    `EvalError::FlowRefused` (`W8001`) and `FlowRefusal`.
  - `lib.rs`: `RunConfig.labels`; the interpreter's `labels_on`, `field_labels`,
    `held`, `flowing`, and `told`; the labeled cases of operators (`labeled_binary`,
    `labeled_unary`), fields, `?`, loops, patterns (`ops::matches`), methods
    (`labeled_method`, `higher_order`), prelude functions (`builtin`), assignment
    (`declared_at`), and ambient operations; the sinks (`flow`, `answering`, `hop`,
    `retell`, `hold_labels`, `Sent`); arguments that govern a capability
    (`eval_plain`); compiled code left out with labels on.
  - `host.rs`: `Provenance.labels_in` and `labels_out`. `outcome.rs`: `Failure.flow`.
  - `weft-journal`: `Header.labels` and `clearances`, `Recording`, `run_config`,
    `same_provenance`, `describe_provenance`.
  - `wyrd-cli`: `--label` and `--clear`, `RunOptions.labels`, the refusal's report,
    `labels_not_compiled`, and `journal show`.
  - `examples/labels.wy`, with `examples/data/sites.txt`.

  **What it is not:**
  - No declassification (M32): what is labeled stays labeled, and a clearance is the
    only way out of a run.
  - Nothing static refuses a flow: one is refused when the run reaches the sink, and a
    preview finds it before any act. M33's advice at a bound refuses nothing.
  - Explicit flows only: no implicit flows, covert channels, or noninterference (§11.3).
  - Labels are sets of names, with no order among them, and any name is a label.
  - The run's own output is shown, not held.
  - Not in compiled code, sessions, or the SDK. Inside the component a module's declared
    labels are carried, but the operator's flags cannot be given.
  - A policy cannot name a flow (M34).
  - The journal holds labeled payloads in the clear, and the ledger hashes them unkeyed
    (M35).

Before M32 came the four milestones of
[Weft in the toolkit](#weft-in-the-toolkit-alongside-phase-4), M31.5 to M31.8.

- [x] **M32 — Declassification** (§11.3; 2026-12-02).
  - **The call.** `declassify(value, to: {internal}, using: d, reason: "aggregate,
    k>=50")` from `std.labels`, as §11.3 writes it, in scope only where a `use` imports
    it. It is surface syntax: it elaborates to `d.declassify(value, {internal}, "…")`,
    the one operation of the prelude capability `Declassify`, which is what runs and
    what `wyrd elaborate` prints. A set of labels, `{internal, pii}`, is read only among
    `declassify`'s arguments. The north-star's `use std.labels.{declassify}` resolves
    to it.
  - **What it does.** The result is the value with every label taken off, wherever in
    it one was, and the labels in `to` put on the whole of it, so it carries exactly
    `to`. What comes off is every label the value carried that `to` does not keep.
    Putting a label on needs no authority.
  - **The capability.** The operator grants `Declassify` by label,
    `--grant declassify=pii`, one label to a flag, and nothing else supplies one: an
    entry point that asks for one no flag gives does not start (`W2108`), and
    `RootCaps.declassify` covers nothing. It has to cover every label taken off, or the
    broker refuses (`W2110`), with the flag as the repair where the operator's grant is
    what refused. It is narrowed like any other: `d.narrow(labels: […])`,
    `d.metered(times: n)`, `d.revoke()`.
  - **An effect.** The operation performs `declassify`: it is in a function's row, the
    entry point's row bounds a run, a function that performs it has to hold a
    `Declassify` (`W2107`), and a policy can deny it or bound the grant through the new
    fact `declassify.labels`.
  - **The reason.** Text, not empty, and carrying no label, since the record holds it in
    the clear. A run refuses any other (`W8003`).
  - **The record.** Each declassification is an event of the run, `declassify`: the
    labels taken off, the labels the result carries, the reason, and what was
    declassified (in the journal; by its hash in the ledger), under the capability's
    lineage from the operator's grant down and the principal acting. `wyrd journal
    show` lists it with the other events. `wyrd why` lists every one made before the
    output it is asked about. `wyrd run` says how many values a run declassified and
    which labels came off. A replay, an execution, and a resumed run are held to it. It
    is not an act: a durable run intends nothing for it, and a preview makes it. A
    journal and a ledger both write it out as it is made, so the record holds it before
    the program has what it released.
  - **A second repair at a sink.** A refused flow (`W8001`) names the `--clear` flag, as
    before, and, where the code at the sink holds a `Declassify` that covers the labels
    refused, the edit that declassifies the argument there, with a hole (`???`) for the
    reason. A run that reaches the hole stops (`W3011`).
  - **Checked where it is written.** A call not written as one is `W8002`, with the
    repair: an argument named, a missing one added, a near name fixed. `std.labels` has
    only what it provides (`W0209`). `declassify` with no import is `W0207`, as it was,
    and its repair is the import.

  **Test:**
  - Against the binary (`crates/wyrd-cli/tests/declassify.rs`, 10):
    - A count computed from internal names is declassified and written where nothing
      was cleared, and the names are refused there with both repairs, in text and in
      `--json`. Given the flag, the names are written.
    - The second repair, applied, checks and stops at the hole. With the reason
      written, both files are written and the run counts two declassifications. With a
      source labeled besides, the grant no longer covers the count, and the
      declassification is refused with the flag.
    - The journal holds the event with its labels, its reason, the value with the label
      it carried, the lineage, and the principal given by `--as`, before the write of
      what it released. It verifies and replays, and `journal show` lists it in text
      and in `--json`.
    - The ledger holds the same event with the value by its hash, the reason in the
      clear, and no payload. `wyrd why` lists it for a file written after it, from the
      journal and from the ledgers, and says nothing of what came before it.
    - A preview makes the declassification and none of the writes. An execution of it
      writes the files, and its own record holds the declassification beside them. A
      durable run's journal has an intent for each write and none for the
      declassification.
    - Another program held to the preview, the same but for its reason, stops at the
      declassification, before any act.
    - Nothing is granted by default (`W2108`). A label the grant does not cover stays
      on (`W2110`, the flag, and the limit as data). Granted, the label comes off and
      the one the program keeps is still held at the write, with no second repair,
      since the capability does not cover it.
    - A grant of two labels at once or of something that is not a name, `--compiled`,
      `--component`, and a session are each refused.
    - `effects` shows `declassify` in the row, `elaborate` prints the operation, `check`
      reports a call with no reason (`W8002`) and a call with no import (`W0207`), each
      with its repair, and `audit` names the flag that supplies the capability.
    - A policy denies the effect to a model and refuses a grant of a label it does not
      allow (`W7003`, whose repair is to run without that flag).
  - In the interpreter (`crates/wyrd-eval/tests/declassify.rs`, 10): what comes off and
    what the host is told; the result carrying exactly `to`, for text, for a record, and
    for a value with no label; the operation with labels worked out at run time; a label
    not covered; narrowing, a budget, and revocation; default deny, by the entry point
    and by `RootCaps`; a reason that is empty or carries a label, and labels that are
    not names; the entry point's row and the acting principal inside `as`; a handler
    answering in its place; and the grant alone turning labels on.
  - The checker (`crates/wyrd-check/tests/declassify.rs`, 5, and `imports.rs`, 6): the
    effect charged and the elaboration; a row that leaves it out and a function with no
    `Declassify`, each repaired to a program that checks; an argument of the wrong type;
    the import as the repair; the north-star program; and every way of writing the call
    wrong, each repaired to the form in the rounds counted.
  - The parser (2): a set is read as `to:` and as the operation's second argument, and
    braces open a block everywhere else. The broker (1): a label limit only ever
    shrinks, and one that covers nothing refuses everything. The journal (3): the event
    as recorded, with a replay parting from it where the reason, the labels, or the
    declassification itself differs; a durable run cut after any record resuming to the
    whole run's events, the declassification among them once; and a ledger writing it
    out as it is made, with the observation before it.
  - The format's specification names the operation, and the conformance corpus holds it
    in a journal, a ledger, and a preview (9 files made again). The Python verifier
    gives every verdict.
  - Six deliberate breaks each fail a test: an operation that leaves every label on
    (ten tests fail), a broker that covers every label (six), a recorder that does not
    write the event (four), a replay that does not hold a run to it (two), a reason
    that may carry a label (one), and a second repair offered whatever the capability
    covers (one).
  - No diagnostic changed for a program that does not name `declassify`. The sixth G1
    journal replays (622 interactions, interpreted and compiled), the recorded WyrdBench
    run replays through gatecheck with no divergence (96 trials), and the flagship's
    transcript is as it was.
  - `cargo test --all`: 843 passed, 0 failed, 8 ignored; clippy clean (host and
    wasm32); fmt clean; `cargo doc` clean; ruff, pydoclint, and mypy clean.

  **How it is built** ([ADR-0041](docs/adr/0041-declassification.md)):
  - `wyrd-syntax`: `Expr::Labels`, read by `parser.rs` (`label_set`, `label_set_ahead`,
    `declassifies`), formatted and hashed as written.
  - `wyrd-check`: `prelude.rs` (the `Declassify` capability, `Capability.holder`,
    `STD`); `imports.rs` (`Imports`, `check_imports`, `elaborate`, and the form checks
    behind `W8002`); `collect.rs` (`std_call`, which charges the effect); `names.rs`
    (the import as `W0207`'s repair); `policy.rs` (`declassify.labels`); and
    `wyrd_check::elaborate`, which every run and `wyrd elaborate` use.
  - `wyrd-eval`: `grants.rs` (`declassify=<label>`); `broker.rs` (`Limit::Labels`,
    `Access::Declassify`, `Denial::LabelsNotAllowed`, `narrow_labels`); `lib.rs`
    (`declassify_op`, `labels_narrowed`, `or_declassified`, `held_declassify`, and labels
    on for a run granted one); `host.rs` (`Declassification`, `Host::declassify`);
    `value.rs` (`EvalError::DeclassifyRefused`).
  - `weft-journal`: `Call::Declassify` and its event; `record.rs`, `replay.rs`,
    `preview.rs`, `execute.rs`, and `resume.rs` each pass it on or hold a run to it.
    `docs/spec/journal.md` names the operation.
  - `wyrd-cli`: the two repairs in a refusal's report, `declassified` on a run's report
    (`spend.rs`), `declassifications` in `why.rs`, and the refusals for `--compiled` and
    `--component`.
  - `examples/declassify.wy`.

  **What it is not:**
  - Not a judgment: nothing checks that a reason holds, or that an aggregate is what it
    says it is.
  - Not static: a label the capability does not cover is refused when the run reaches
    the call. M33's advice says nothing of what a capability covers.
  - Not a flow rule (M34): a policy can deny the effect and bound the grant, and cannot
    say which sink declassified data may reach.
  - Not hidden: what was declassified is in the journal in the clear, and by an unkeyed
    hash in the ledger (M35).
  - Not precise below the value: a record declassified to `{internal}` is internal as a
    whole. To lower one field, declassify the field.
  - Not for a process, the component, or compiled code: a session and `--component`
    refuse the grant, and a run granted one is interpreted.
  - A run's report counts its declassifications. An execution's, a replay's, and a
    resumption's do not, though each is held to the ones recorded.
  - A refused reason (`W8003`) and a refusal by the program's own narrowing carry no
    machine-applicable repair.
  - Explicit flows only, as before: no implicit flows, covert channels, or
    noninterference (§11.3).

- [x] **M33 — Labels at declared boundaries** (§11.3; 2026-12-02).
  - **The bound.** A signature may write `@ {labels}` after the type of a parameter and
    after the type of its result, as a field writes its labels: `text: Str @ {}`,
    `-> Str @ {internal}`. It can be written on a function, an operation of a
    capability, and a method of a trait, and nowhere else: a function literal has none.
    A bound is the most the value may carry, on it or anywhere inside it. `@ {}` says it
    carries no label, and no bound says nothing.
  - **It does nothing in a run.** A bound is a statement the checker reads. The
    interpreter does not look at it: the same program with every bound taken out runs
    the same. `wyrd fmt` prints it and a definition's hash covers it, and a definition
    that writes none has the tree, the canonical text, and the hash it had.
  - **What the checker sees.** Only the labels a program declares: a field's, a bounded
    parameter's inside its function, a bounded result's where it is called, and the
    `to:` of a declassification. It follows them through each function as a run moves
    them (computing joins, moving keeps, building holds, a branch gives nothing), by the
    table of methods the interpreter reads too. It does not see a label the operator
    puts on a source (`--label`), what a function with no bound on its result gives back
    beyond what its type declares, or a value whose type it does not know.
  - **Advice, `W8004`.** Where an argument's declared labels pass the bound of the
    parameter it is given to, or a value a function gives back passes the bound on its
    result, the checker says so, naming the labels and the bound, with the repair that
    widens the bound. It is advice and rejects nothing. It has the severity `warning`,
    the first diagnostic to have it, and is kept in a list of its own
    (`Checked.advisories`), so that nothing which asks whether a program checks can
    refuse one for advice.
  - **Where it is shown.** `wyrd check` prints it after the rejections and exits as it
    would without it. With `--json` it is under `advisories`, a key that is there only
    when there is advice, so the report of a program that writes no bound is the bytes
    it was. The language server shows it as a warning, with the repair as a quick fix.
    `wyrd admit` and `wyrd run` go on as before.
  - **`wyrd audit`** takes `--label` and `--clear`, as a run does, and has a section on
    labels: the fields that declare them; the bounds; each declassification and what it
    keeps; each call that sends data out of the run, in the definitions the entry point
    reaches, with the declared labels the checker sees arrive there; and the advice.
    Under the flags given it lists the places the grants let the entry point send to,
    and for each label, declared or put on a source by a flag, how it stands at each
    place: cleared, cleared in part, not comparable as written, or not cleared, with the
    flag that would clear it. A label from `--label` is taken to reach every sink, since
    the checker cannot follow it. None of this changes the audit's verdict.

  **Test:**
  - Against the binary (`crates/wyrd-cli/tests/bounds.rs`, 9):
    - `wyrd check` on `examples/bounds.wy` prints the advice after the diagnostics and
      exits 0. In `--json` the advice is under `advisories` and `ok` is true. With its
      repair applied the report is the one a program with no advice has, with no key
      for it. Beside a rejection both are reported, and only the rejection fails.
    - The example and the same program with every bound taken out run the same: the
      count is declassified and written, and the names are refused at the write
      (`W8001`), where a run has always held them. Cleared, it runs to its end. `wyrd
      admit` admits it, advice and all.
    - What the checker sees a value carry is what a run puts on it, form by form. 62
      ways of computing, moving, and changing a collection in place agree exactly. In 7
      the checker says more than the run carries: it cannot tell the items of a
      collection apart, which assignment came last, where an `any` stopped, or which
      side of a `Result` holds a label. In 2 it says nothing where a run carries a
      label: what a function with no bound on its result gives back, and what a function
      called as a value does.
    - `wyrd parse --json` names a bound only where one is written.
    - `wyrd audit` lists the field, the two bounds, the declassification, the write, and
      the advice, in text and in `--json`, and says `internal` is not cleared at
      `fs:out`, with the flag. Given flags, it judges a clearance of the directory, of
      one file in it, and of a path only a run can resolve, and lists a label from
      `--label` against every place. For a module that says nothing of labels it is
      what it was.
  - The checker (`crates/wyrd-check/tests/bounds.rs`, 19): the advice at an argument and
    at each way out of a function (the last expression branch by branch, a `return`,
    what `?` passes up), with its words and its repair; nothing rejected, and nothing
    said of a module with no bound; joins, branches, holders, the methods that move, a
    declassification, a `var` whatever the order of its assignments, a function literal
    and what a `return` or a `?` inside one gives, and an operation of a declared
    capability; the repairs converging bound by bound (four rounds for a label that
    crosses two functions); a widened bound keeping what was written; and the survey
    `wyrd audit` reads.
  - The parser (2) and the canonical form (1, and four lines of its corpus): a bound on
    a parameter and on a result, of a function, an operation, and a trait's method; its
    span the braces; an error anywhere else; printed as written; part of the hash, with
    a parameter's rename still not.
  - The interpreter (`crates/wyrd-eval/tests/sinks.rs`, 2): given labeled data, a run
    refuses exactly the operations the prelude lists as sinks, before the host is asked
    anything, and carries out every other. The prelude (2): each method said to move is
    one its receiver has, each sink is an operation charged to an effect that sends data
    out, and every such operation is a sink.
  - The language server (1): the advice is published as a warning, and its quick fix
    widens the bound.
  - The audit's rules by themselves (`crates/wyrd-cli/src/reach.rs`, 3): a clearance
    covers what is at or beneath it as written; a label stands at a place by the
    clearances that name it; and the places are those the row can send to and the grants
    allow.
  - Eighteen deliberate breaks each fail a test: advice given a rejection's severity
    (four tests fail); every bound printed as an empty one (one); advice put among the
    rejections (25); a module whose only bounds are on results not walked (one); a label
    a bound or a declassification took off still counted (four); a labeled key leaving
    its collection clean (one); what `?` passes up not held to the result's bound
    (four); an operation of a declared capability not held to its bounds (one); a
    `return` inside a function literal held to the function's bound (two), and not
    counted as the literal's result (two); what a `Result` holds left out of what `?`
    passes up (two); a repair that replaces the value and not the bound (eight); a `var`
    followed in order only (one); a sink left off the prelude's list (two); `len` said
    to read a list (three); an `advisories` key where there is no advice (one); advice
    failing the check (one); and a clearance for one place clearing every place in the
    audit (one). The first run of them found two with no failing test. One was a gap in
    the tests. The other was a label missed: what a `return` or a `?` inside a function
    literal gave back was not counted as the literal's result. Both are closed, and the
    forms held against a run went from 61 to 71.
  - No diagnostic changed for a program that writes no bound, and no program could write
    one before. The sixth G1 journal replays (622 interactions), the recorded WyrdBench
    run replays through gatecheck with no divergence, and the flagship's transcript is
    as it was.
  - `cargo test --all`: 882 passed, 0 failed, 8 ignored; clippy clean (host and
    wasm32); fmt clean; `cargo doc` clean. No Python changed.

  **How it is built** ([ADR-0042](docs/adr/0042-labels-at-declared-boundaries.md)):
  - `wyrd-syntax`: `ast::Bound`, `FnSig.gives`, and `Param.bound`, each left out of the
    serialized tree where none is written; `parser.rs` (`bound`, called by `fn_sig`
    alone); `format.rs` (`format_bound`); `diagnostic.rs` (`codes::BOUND_PASSED`,
    `Diagnostic::advice`).
  - `wyrd-check`: `bounds.rs` (`Flow`, the walk, `has_bounds`, `check`, `survey`);
    `Checked.advisories` and `label_survey`; `prelude.rs` (`Treats`, `MOVES`, and
    `treats`, the table of methods that move, which a run and the checker both read;
    `SINKS` and `is_sink`, the operations that send data out of a run); `types.rs`,
    which keeps each expression's type for the walk where a module states a bound;
    `ty.rs` (`Signature::gives_contents`). A module that states no bound is not walked.
  - `wyrd-eval`: `labels.rs` reads the prelude's table of the methods that move, and
    `tests/sinks.rs` holds the prelude's list of sinks to what a run refuses.
  - `wyrd-cli`: `check_report_under` (the advice after the diagnostics, and the
    `advisories` key); `diagnostics_of`, which the language server publishes from;
    `audit.rs` and `reach.rs` (`LabelAudit`: the survey, the places the grants allow,
    and how each label stands at each place under the `--clear` flags).
  - `examples/bounds.wy`.

  **What it is not:**
  - Not sound, and not a promise: a program with no advice can still be refused at a
    sink, and one with advice can run clean. The run's check at each sink is the one
    that holds (§11.3).
  - Not held in a run: a call that passes a bound is made, and nothing is recorded of
    it.
  - Not for the operator's labels: a label from `--label` is never seen by the checker.
  - Not across a function that states no bound: what it gives back is read from its
    type alone. Nor through a function called as a value, what a handler answers,
    another module, or a declassification whose labels are worked out as the program
    runs.
  - Not past a bound that is passed: beyond it the checker goes by what the bound says,
    so the label is not seen further on until the bound is widened. The audit says so
    where there is advice.
  - Not exact: the items of a collection are not told apart, a `var` that held labeled
    data once is read as holding it throughout, an `any` is not known to stop early, and
    what a `Result` holds is taken to be what its error holds too. There the checker
    says more than a run carries.
  - A trait's method can state a bound, and nothing is held to it.
  - The audit compares places as they are written. A run resolves real paths, so a
    clearance that goes up through `..`, or differs from the grant only in case or in
    being rooted, is reported as not comparable, and the run decides.
  - One repair, widening the bound. Declassifying the value there, or not passing it,
    is a person's edit.
  - Not a flow rule (M34), and not noninterference: a branch taken on labeled data
    carries no label.

- [x] **M34 — Flows in policy** (§11.4; 2026-12-02).
  - **The rule.** A policy has a fourth kind of rule: `deny flow [{label, …}] [to fs |
    net | model] [except ["<place>", …]] [when <condition>]`, as in `deny flow {pii} to
    model`. It denies data that carries any of the labels it names, on it or anywhere
    inside it. A rule that names no label denies every label, and data that carries none
    is no flow. It covers one kind of sink (a file written, a request made, a model
    called), or all three where it names none. A place it excepts is written as a
    `--clear` flag writes one, and its `when` is a condition over the run's facts, as on
    every rule.
  - **Its identity.** The canonical form writes the labels and the places in order, once
    each, and leaves out a clause that says nothing. A policy is still the hash of
    `wyrd.policy.v0` and its canonical text, so a policy with no flow rule has the hash
    it had. What does not read is refused (`W7001`), with the edit that makes it read
    wherever only one reading is plain.
  - **Where it is held.** At every operation that sends data out of a run (`Fs.write`,
    every `Net` operation and each redirect, `Model.complete`, `Model.extract`), before
    the clearances are asked, and for the principal acting: the run's own, or an `as`
    block's. A path a rule excepts is resolved as the run starts, as a clearance's is,
    so an exception is held to where a file really is.
  - **An exception is not a clearance.** Where a rule lets a label go, the label still
    needs its `--clear` to go there. So a flow rule only refuses: a run under one sends
    at most what the same run sends without it.
  - **The refusal, `W7006`,** names the operation, the labels denied, the place, the
    policy and its hash, the principal, and the rule, and says that no clearance lets
    the data go there. Its repair, where the code at the sink holds a `Declassify` that
    covers the labels, is the edit that declassifies there, with the reason left as a
    hole. Otherwise it carries none: the remedies left are a change to the code or to
    the policy, which no edit can choose between, and the message says so. The edit is
    not offered where a policy denies `declassify` to the principal acting, and from
    now on that holds for `W8001` too. The refusal ends the run, and an actor's
    supervisor does not retry it. With `--json` the report has a `denied` object.
  - **On the record.** A flow rule is part of its policy's text, which a journal and a
    ledger already hold, so nothing in the format changed, and a replay, an execution,
    and a resumption are held to the rule again. A run held to no flow rule records byte
    for byte as it did.
  - **`wyrd audit`** says how each flow rule bears on the entry point: it refuses flows,
    it refuses them when its condition holds, or it does not apply. Beneath a rule it
    lists each label the rule names that nothing declares, each place the grants let a
    sink it covers send to with how the rule stands there (denied, denied but for the
    part excepted, not comparable as written, or let go), and each call where the
    checker sees a declared label the rule denies arrive. In the section on labels,
    each place says which rules deny the label there, and no `--clear` flag is offered
    for a place a policy denies whole. `wyrd policy` lists a flow rule with the kind
    `deny-flow` and its parts.

  **Test:**
  - Against the binary (`crates/wyrd-cli/tests/flows.rs`, 11):
    - A write cleared for all of `out` is refused where the policy lets the label go
      only beneath `out/reports` (`W7006`, exit 1). The report's `denied` names the
      operation, the label, the place, the policy by the hash the report's own
      `policies` gives, the rule, and the principal. There is no flag and no repair,
      what carried no label was written, and the note was not. Beneath the excepted
      directory it is written, and a path that leaves that directory through `..` is
      refused.
    - A recorded run resolves the excepted path as it starts, once, also where a
      clearance names the same path, and it replays to the same interactions. Under a
      rule that excepts no path, the record names the paths it named before.
    - Excepted and not cleared, the write is refused for want of the clearance
      (`W8001`), with the flag. Where the rule denies, no flag is offered. A rule over
      a label the data does not carry, or for another kind of sink, refuses nothing.
    - Against a stand-in server on a loopback port: a post to the excepted host goes,
      and so does a model call under a rule for requests. A redirect is denied at the
      host it leads to, which the run had cleared, and that request is never made. A
      rule that names no label refuses every labeled request and model call, and what
      carries no label is sent.
    - A rule `when principal.kind == "agent"` lets a person's write go and refuses the
      same write inside `as scribe { … }`, naming the agent. The journal holds the
      policy with the rule and verifies, a replay is held to it again, and a preview
      stops at the same write having performed nothing.
    - Where the code holds a `Declassify` that covers the label, the refusal's one
      repair is the edit that declassifies at the sink, in text and in `--json`.
      Applied, the program checks and the run stops at the hole for the reason. With a
      reason written, what is sent carries no label and the rule lets it go.
    - An agent denied the write is offered that edit where the scope it runs in holds
      the capability, and is offered none once a policy denies it `declassify` as well.
    - `wyrd policy --json` gives each flow rule the kind `deny-flow` and its parts. The
      same rules written in canonical form have the same hash. A rule that does not read
      is refused with its repair, and no run starts under it.
    - `wyrd audit --json` gives each rule's bearing and its `flow`: the labels nothing
      declares, whether it applies to the run's principal, the places and how each
      stands, and the calls the checker sees. Each label's places say which rule denies
      it there. No flag is offered where the policy denies the whole place, and the flag
      is offered where nothing denies. The same as text, for a person and for an agent.
      Held to no flow rule, the audit is what it was.
    - `examples/flows.wyp` does what its header says, on `examples/labels.wy`.
  - The rule by itself (`crates/wyrd-check/src/policy/flow.rs`, 11): its canonical form,
    reading back to itself, with a path written the Windows way; identity by content and
    not by layout; eleven ways of not reading that each carry an edit, with the edit
    applied reading clean, and eleven that say what is expected and carry none (among
    them `unless`, a place of another kind, and an `env:` place); the labels and the
    kinds of sink a rule covers; a rule that names no label; an excepted
    place and no other; a `when` judged for the principal acting, where a fact not
    stated refuses; the first rule that denies being the one named; the rule on the
    record with its policy, reading back, and refused once changed; and how a rule
    bears on an entry point's row. A place (`place.rs`, 2): read as a flag writes it and
    written back the same, and each kind of sink is a capability with an operation that
    sends.
  - The interpreter (`crates/wyrd-eval/tests/sinks.rs`, 3 more): a flow rule is held at
    exactly the operations the prelude lists as sinks, whatever is cleared, and at no
    other operation; a rule for one kind of sink holds that kind alone and lets its
    exceptions go; and a supervisor never retries a flow that a rule or a clearance
    refused, while a behavior's own failure is still the supervisor's to answer.
  - The audit's rules by themselves (`crates/wyrd-cli/src/flows.rs`, 3): a rule read
    against the places granted and what the checker sees; an exception that covers a
    place; and a `when` judged for the run's principal where one is given.
  - Forty deliberate breaks each fail a test.
    - In the run: a flow rule not held at a sink (ten tests fail); asked after the
      clearances (two); denying at a place it excepts (five); let go anywhere by any
      exception (five); a `when` judged for the run's principal and not the one acting
      (one); a denial that names no principal (three); the report's `denied` naming the
      policy by a shortened hash (one), and the message naming it by the whole hash
      (one); an excepted path not resolved as the run starts (four), and a path that a
      clearance and a rule both name resolved twice (one); the declassifying edit
      offered though a policy denies the declassifying (one), and not offered for a flow
      a policy denies (two); a denied flow retried by a supervisor (one); and a denied
      flow given the code of a flow nothing cleared (ten).
    - In the rule: a rule that names no label denying nothing (five); a rule covering
      every kind of sink (nine); a rule refusing data that carries none of its labels
      (five); a `when` not asked (two); the canonical form leaving out the kind of sink
      (eleven), and keeping the places unquoted (seven); a place of another kind taken
      (one); `unless` skipped (one); two labels, and two places, with no comma between
      them refused with no edit (one each); what was left out written in the wrong
      place (one); a set that was never closed given a comma (one); one place without
      its brackets given an edit that changes nothing (one); and a rule bearing on an
      entry point that reaches no sink it covers (one).
    - In the reports: the run's report leaving out what was denied (five); `wyrd policy`
      giving a flow rule the kind of an effect rule (two), and leaving out its parts
      (one); and the audit's JSON leaving out a rule's `flow` (two), its text saying
      nothing beneath a rule (one), counting a rule that its `when` leaves out (two),
      saying a rule denies a place it excepts whole (one), reading an exception
      elsewhere as excepting the place (four), listing a rule's places whatever kind it
      covers (three), offering the flag where a policy denies the whole place (one in
      the JSON, one in the text), and writing `denied_by` at every place (two).
  - No diagnostic changed for a run held to no flow rule. The sixth G1 journal replays
    (622 interactions), the recorded WyrdBench run replays through gatecheck with no
    divergence, the flagship's transcript is as it was, and the journal's conformance
    corpus is unchanged.
  - `cargo test --all`: 912 passed, 0 failed, 8 ignored; clippy clean (host and
    wasm32); fmt clean; `cargo doc` clean. No Python changed.

  **How it is built** ([ADR-0043](docs/adr/0043-flows-in-policy.md)):
  - `wyrd-check`: `place.rs` (`Place` and `Sink`: a place is read by one piece of code,
    for a `--label`, a `--clear`, and a rule's exception); `policy/flow.rs` (`FlowRule`,
    its reading and canonical text, and `Policies::refuse_flow`, `flows`, `flow_paths`,
    and `denies_flows`); `policy.rs` (`What::DenyFlow`, and the bearings
    `Bears::RefusesFlows` and `RefusesFlowsWhen`).
  - `wyrd-syntax`: `diagnostic.rs` (`codes::POLICY_REFUSES_FLOW`).
  - `wyrd-eval`: `lib.rs` (`within_flows`, which `flow` asks before the clearances;
    `hold_labels`, which resolves a rule's excepted paths with the clearances';
    `or_declassified`, which offers the edit only where no policy denies it);
    `labels.rs` (`Held::at`, `Here::sink`); `value.rs` (`EvalError::FlowDenied`,
    `FlowDenial`); `outcome.rs` (`Failure.denied`); `actors.rs` (a denied flow is not a
    supervisor's to answer).
  - `wyrd-cli`: `flows.rs` (`FlowAudit`: a rule against the places granted and what the
    checker sees); `reach.rs` (`denied_by` at each place); `audit.rs`; `policy.rs` (the
    kind `deny-flow` and a rule's `flow`); `lib.rs` (the report's `denied`).
  - `examples/flows.wyp`.

  **What it is not:**
  - Not noninterference. Explicit flows only, as before: a branch taken on labeled data
    carries no label.
  - Not held where values carry no labels: compiled code, sessions and the Python SDK,
    and the component. A run in which nothing can carry a label asks no flow rule.
  - Not the run's own output: what the entry point returns and what it prints are not
    sinks, and no flow rule bears on them.
  - Not static. Nothing is refused before a run, `wyrd check --policy` says nothing of
    flows, and a `--clear` flag that a rule makes useless is not refused.
  - Not about who declassified. A rule sees the labels data carries at the sink, and
    nothing of how it came to carry them: the design's `unless declassified_by(…)` is
    not built, and `unless` is refused.
  - Not about one place alone. A rule denies a kind of sink and excepts places. It
    cannot deny one host and let every other go.
  - Not about the data or the place in its `when`: a condition reads the run's facts
    and the principal acting. The design's `where .locality == Remote` is not built: an
    exception names the models that are let go.
  - Not an order on labels: a rule names labels, and denies data that carries any of
    them. It cannot ask for all of them.
  - Not exact in the audit. Places are compared as written, and what the checker sees
    arrive is what a program declares, with every limit M33 states.
  - Not signed (M36), and a labeled payload is still in the journal in the clear (M35).

- [x] **M35 — Keyed hashes and erasure** (§13.4; 2026-12-02).
  - **The key.** A recorded run makes one random key, 32 bytes from the operating
    system, the first time it has a payload that carries a label to write down. A run
    that records nothing labeled makes none, and its record is byte for byte what it
    was. The key is kept in a file apart from the record: `.wyrd/keys/<id>.key`, or
    beneath `--keys <dir>`, which is how a key is put on storage that deletes what it is
    told to. The file is written and synced before anything is sealed under it, and is
    never written over. A record names its key by an id derived from it and never holds
    the key. The journal and the ledger of one run share a key, and no two runs do.
  - **Names.** A payload that carried a label is referred to, in the journal and in the
    ledger, by `keyed:` and a BLAKE3 hash keyed with a key derived from the run's.
    Without the key the name cannot be computed, so it cannot be held against a guess at
    a short value, and the same text has another name in every run.
  - **Sealed payloads.** The journal keeps such a payload encrypted, in a `sealed`
    record: ChaCha20-Poly1305 (RFC 8439) under a second derived key, with the nonce taken
    from the payload's name. Sealing is deterministic, so a payload is still written
    once, and a replay names what it sends with no nonce stored. Opening checks the tag,
    and that the text is the one its name was made from.
  - **What is sealed.** One table, in the specification, says which side of which
    operation is sealed when it carried a label: a file's text read or written, a
    listing, a request's and a response's headers and body, a model's system text,
    prompt, and answer, a tool's arguments and result, an environment variable's value,
    and the value a declassification changed the labels of. Once a file names a key,
    what the run printed and the value it returned are sealed too. A side that carried
    no label is a plain payload, as before.
  - **Recording is strict.** No labeled payload is written in the clear. Where a key
    cannot be kept, the recording fails at that interaction and the run stops, with
    `--keys <dir>` as the repair. Where the interaction would have sent labeled data,
    the key is kept before the act is made.
  - **Reading.** Every command that reads a record takes `--keys <dir>`. `journal
    verify` without the key checks the chain and the form of every record, a sealed
    one's included, and says what it did not open. With the key it opens every sealed
    payload and holds it to its name. `journal show` gives a sealed payload's size and
    name, never its text. `replay` without the key compares every interaction before
    the first sealed payload and stops there (status `sealed`, exit 1), naming the
    event. `why` shows a sealed result, and holds a file to what a run wrote, only with
    the key. `run --execute` and `durable resume` go on only with it. `journal redact`
    copies what is sealed as it is.
  - **Erasure.** `wyrd journal shred <file> --as <principal> --authority <text>`
    verifies the file, holds the key file to the id the record names, writes a marker
    in the key directory, overwrites the key file with zeros and deletes it, and appends
    a `tombstone` record: the key's id, when it was destroyed, by whom, under what
    authority, how many payloads were sealed under it, and the labels they carried. The
    record is what it was and one record longer, and its chain covers the tombstone. The
    run's other record is given its tombstone from the marker, with nothing said again.
    A command that stopped partway is finished by running it again.
  - **A key that comes back.** Once a tombstone or a marker says a key was destroyed, no
    command looks for it. A file that holds that key and is found all the same makes
    `journal verify` fail and name it, and `shred` destroys it again. A file under the
    key's name that holds another key is never taken for it, and never destroyed.
  - **The format** stays `wyrd.journal.v0`, with three more kinds of record (`key`,
    `sealed`, `tombstone`) and six more rules (`no-key`, `second-key`, `seal-form`,
    `unsealed`, `tombstone-key`, `after-tombstone`), 28 in all. A verdict takes no key,
    and says three more things: the key's id, how many payloads are referred to by a
    keyed name, and whether the file holds a tombstone. So a record still verifies, by
    either verifier, after its key is destroyed. A file that names no key is read
    exactly as before.
  - **No diagnostic code** was added or changed. A refusal here is a report about a
    record, like a divergence or a broken link, and where one flag would fix it the
    `--json` report carries the flag as data. A destroyed key has no repair, by design.

  **Test:**
  - Against the binary (`crates/wyrd-cli/tests/sealed.rs`, 15):
    - A labeled run recorded with `--record`: the key file is one line, in a directory
      that git ignores whole. Neither the journal nor the ledger holds the key or
      anything of the labeled text. Both name the key by its id and each payload alike.
      The journal holds each payload sealed, the ledger holds none, and the file the run
      was cleared to write is written in full.
    - A second run of the same program on the same data has another key, and other
      names for the same text. The same program with nothing labeled makes no key, and
      its report says nothing of one.
    - `journal verify` without the key reports the record intact, with what was not
      opened and the flag that opens it. With the key every payload opens. `journal
      show` gives sizes and names, and the run's value and output only with the key.
    - A replay without the key compares the five interactions before the labeled read
      and stops there (`sealed`, exit 1), with the flag as its repair. Given the flag, it
      runs to the end.
    - `why` shows a sealed result only with the key. From the ledgers, with the key, it
      finds the run that wrote a file by its keyed hash and tells a file changed since
      from one that is not. Without the key it says it cannot tell.
    - A run that cannot keep a key (a file is where the directory would be) stops at
      the labeled read, before the read is written down and before anything is sent,
      whether it records a journal or only the ledger every run writes. The report's
      repair is `--keys`. A run that records nothing needs no key.
    - `shred` with no `--as` or no `--authority`, or with a principal that does not
      parse, does nothing and says which. With both, the key file is gone, and a second
      name made for it beforehand reads only zeros, as many as the key file held. The
      record is its old bytes and one tombstone, and a replay stops at the first payload
      it cannot read, with no repair. What `shred` prints says what deleting a file does
      not show.
    - The run's ledger is marked from what was said when the key was destroyed, and
      shredding either file again does nothing and says so.
    - A copy of the key put back: `journal verify` fails and says where the key is, and
      nothing is read with it. `shred` destroys the copy, through the journal and
      through a ledger that held no tombstone yet.
    - Another run's key under this run's key's name: the check fails, a replay does not
      start, `shred` refuses and destroys nothing, and the other run's record still
      reads with its own key.
    - A record that seals nothing has no key to destroy, and its reports are what they
      were. A file that is not a journal is refused as broken.
    - A sealed preview is executed only with its key, and the execution is recorded
      under a key of its own. A sealed durable run, stopped after each of its records,
      resumes to the end it would have had, under one key. Without the key it does not
      go on, and is left as it was.
  - The journal (`crates/weft-journal/tests/journal.rs`, 10 more; `src/seal.rs`, 4): a
    labeled payload is sealed and nothing of it is in the clear; it is read only with
    its key; a run that records nothing labeled asks for no key; a recorder that cannot
    keep a key writes nothing labeled, and an act that sends labeled data is not made;
    a replay without the key says where it stopped; a ledger names labeled payloads by
    keyed hashes under the run's key; a tombstone ends the file and the chain covers it;
    a sealed durable journal resumes, and a sealed preview executes, only with the key;
    and a redacted copy keeps what is sealed sealed. A payload that a holder of the key
    sealed under another payload's name opens to a text its name was not made from, and
    is refused.
  - The cipher (`crates/weft-host/src/seal.rs`, 4): what is sealed opens under its key
    and nonce and no other; an empty text seals to its tag alone; the ciphertext is RFC
    8439's, on the RFC's own test vector; and no two keys are the same.
  - The key directory (`crates/wyrd-cli/src/keys.rs`, 2): a key file is only ever made
    new; one already at its path is not written over and keeps its bytes. On Unix the
    test also holds the file to owner-only permissions (0600). Those lines compile only
    on Unix, so CI's Linux build is the one that runs them. Two runs made from one set of
    options, as a library would make them, have a key each in the same directory, while
    one run's journal and ledger share its key.
  - The format (`crates/weft-journal/tests/conformance.rs`, 5;
    `crates/wyrd-cli/tests/conformance.rs`, 5 and 1 on demand;
    `sdk/python/tests/test_journal.py`, 10):
    - The corpus holds 80 cases: the 48 it held, byte for byte, and 32 under a published
      test key, 10 intact and 22 that each break a rule. Weft's reader, `wyrd journal
      verify`, and the Python verifier give every verdict.
    - With the published key at hand, `journal verify` opens all 48 sealed payloads of
      the cases whose key was not destroyed, reports the one payload of the rewritten
      case that does not open, and fails each of the three shredded cases for the key
      that was kept.
    - A ChaCha20-Poly1305 written out in the Python test from RFC 8439 opens the 65
      sealed payloads of the nine cases that open, and finds the one that does not.
    - Both verifiers agree on a record that `journal shred` itself wrote. `shred`
      refuses a journal from before sealing, labeled or not, and leaves its bytes as
      they were.
  - Ninety-one deliberate breaks each fail a test. By where they are, and which tests
    catch them first:
    - The key, the names, and the sealed form (6): the journal crate's tests, and the
      cipher's for one.
    - Recording (7), the reader's rules (18), and replay, resume, execute, and redact
      (8): the journal crate's tests.
    - The key directory (7), `shred` (11), and reading a sealed record (10): the tests
      against the binary, and the key directory's unit tests for two.
    - The Python verifier (24): its own tests.
    - One was caught by no test at first: two runs made from one set of options sharing
      a key. The key directory's second unit test is the one that catches it.
  - No diagnostic changed. The sixth G1 journal replays (622 interactions), both
    verifiers give the six G1 journals, the planner's, and the Golem experiment's the
    heads they had, the recorded WyrdBench run replays through gatecheck with no
    divergence, and the flagship's transcript is as it was.
  - `cargo test --all`: 956 passed, 0 failed, 8 ignored; clippy clean (host and wasm32);
    fmt clean; `cargo doc` clean; ruff, pydoclint, and mypy clean on the Python.

  **How it is built** ([ADR-0044](docs/adr/0044-sealed-payloads-and-erasure.md)):
  - `weft-journal`: `seal.rs` (`Key`, its id and its file's one line; `Sealer`, which
    names, seals, and opens; `Cipher`, lent by whoever records or reads, since the pure
    crates link none; `Keyring`, where a recorder gets its key); `encode.rs` (the table
    of what is sealed, which the recorder and the reader share); `chain.rs` (the three
    records, the six rules, and a verdict's three facts); `record.rs` (the key made on
    first need and kept before the act); `replay.rs` (the stop at a sealed payload);
    `resume.rs`, `execute.rs`, `preview.rs`, `redact.rs`.
  - `weft-host`: `seal.rs` (ChaCha20-Poly1305 and the key's random bytes, through
    `ring`, which the lock file already held).
  - `wyrd-cli`: `keys.rs` (the key directory, finding and opening a key, `shred` and its
    markers, the reports `wyrd.journal.shred.v0` and `wyrd.key.shred.v0`); `journal.rs`
    (what `verify` opens, and a replay's `sealed`); `lib.rs` (`--keys`, `journal
    shred`); `why.rs`, `durable.rs`, `preview.rs`, `ledger.rs`.
  - `docs/spec/journal.md` (keys, names, sealed payloads, the tombstone, the table of
    what is sealed, and the list of what is not), `conformance/journal/` (32 cases and
    `seal.json`), and the Python verifier (`weft/journal.py`; `weft/blake3.py` gained
    the keyed hash and key derivation).
  - No package was added to the lock file: `ring`, `base64`, and `zeroize` were already
    in it, through the HTTPS client. A key's bytes, the keys derived from them to name
    and to seal, and a key file's text are overwritten in memory once Wyrd is done with
    them (`zeroize`). The copy the cipher library makes for one call is its own.

  **What it is not:**
  - Not proof that a key is gone. Overwriting and deleting a file does not reach a
    backup, a synced folder, a snapshot, or the old blocks of a filesystem or a device
    that keeps them, and whoever holds a copy of the key reads everything sealed under
    it. The tombstone is the operator's statement, unsigned like the rest of the record
    (M36). A key destroyed by hand, outside the command, leaves no tombstone.
  - Not everything in a record. Paths, URLs, hosts, and the names of environment
    variables stay in the clear, and so do the header (the program's source, the
    grants, each `--env` value as a secret payload), label names, a declassification's
    reason, status codes, token counts and cost, times, the size of every payload, error
    messages, and the fact that two sealed payloads under one key are the same. Data a
    program writes into a path or a URL is recorded as the path or the URL.
  - Not for data that carries no label when it is recorded: data a program labels only
    after reading it from an unlabeled place, data declassified to no label and sent on,
    and anything recorded through a session, the Python SDK, or the component.
  - Not for a journal recorded before M35. It keeps its labeled payloads in the clear,
    its ledger names them by hashes anyone can compute, and no command seals them
    afterwards: a rewrite would give the file a new head and leave the old bytes
    wherever they were copied.
  - Not a passphrase, an operating-system keystore, or a key service. The key is a file,
    and the key directory wants the care the journal gets, kept apart from it. Lose the
    key file and nothing sealed under it is read again.
  - Not erasure of part of a run, or of one label: a key is a run's, and destroying it
    takes every sealed payload of that run.
  - Not hiding that two payloads of one run are the same: under one key, the same text
    has one name and one sealed form. Across runs the names differ.
  - Not checked by the Python verifier beyond form. It takes no key and opens nothing.
  - Not measured. Sealing costs a keyed hash and an encryption for each labeled payload,
    and G5 measures labels off and on (M37).
  - Not reviewed by counsel, which the phase's gate asks for and a build cannot do
    (M37). Keeping the hash of erased data is not called erasure here: a ledger's keyed
    names say nothing once the key is gone, and a record from before M35 is not called
    erased by anything.

- [ ] **M36 — Signed journals.** A runtime instance key signs each segment of a journal
  and a ledger, and `wyrd journal verify` checks the signatures. The custody of the key,
  its rotation, and the threat model it leaves (an operator who controls the runtime can
  rewrite history that nothing outside it anchors) are written down. Anchoring to a
  transparency log is not in this phase.

- [ ] **M37 — The gate.** G5: label overhead with labels off against the build before
  M31, and with labels on, measured on Reeve's workload as G3 was, and published. The
  erasure design written up for review. A review by counsel is not something a build can
  do: until it is done the gate is not met, and the roadmap says so.

## Weft in the toolkit (alongside Phase 4)

Seven of my tools are meant to become one toolkit with one method behind it: the
chip-verification playbook applied to AI output. Chip teams build their test setups on a
shared standard, UVM. AI output has nothing like it yet. Each tool takes one part of the
method:

| Part of the method | Tool | What it does |
|---|---|---|
| Regression gates | gatecheck | Task suites graded by code or a judge, failing a build when a change makes things worse |
| Exact replay | Kinescope | Every input of a Python agent that can't be predicted, recorded, replayed, and forkable |
| Coverage | Manifold | Functional coverage and constrained-random stimulus for tool-using agents |
| Equivalence proofs | Congruent | An AI-rewritten function proved the same as the original up to a bound, or a counterexample |
| Formal checks | Toroid | Properties for a chip's RTL, written by a model and proved by a model checker |
| Verifier-guided search | Crucible | Many reasoning traces scored by a verifier and searched over |
| Provenance | Bonafide | Whether media was AI-generated, and saying so when it can't tell |

Weft is the layer under them. It seals an agent run: what the run was allowed to do and
did is kept in a chain anyone can check offline. And it makes the run replayable, a Wyrd
program's exactly and a Python process's at the grain of its calls (§15.4). Two of the
tools record, so the boundary is fixed here as it is in Kinescope's roadmap. Kinescope
records what a Python program said and heard, byte for byte. Weft records what a run was
allowed to do and did, under grants and principals, and cites the other tools' evidence
by its hash. Neither takes over the other's job, and Weft takes on none of the others':
it grades nothing, measures no coverage, and proves no equivalence. Anchoring a journal's
head to an outside timestamp is Verderer's job, not Weft's.

The design already puts this first. §5.3's first step is Weft before Wyrd: journaled,
brokered, replayable execution, through SDKs, for the agent code teams already run.
§19.1 asks for a journal format specification and a conformance suite built for a second
implementation. Today Weft falls short of the role in four ways, and each milestone below
closes one:

- **It can't be installed.** A Python program using the SDK needs a Wyrd checkout and a
  built `wyrd`, named by environment variables.
- **It can't seal what the other tools make.** Nothing in a journal can cite a Kinescope
  bundle or a gatecheck report so that `wyrd journal verify` checks it.
- **Its learnability is measured with one model**, by a harness only Wyrd runs.
- **Its format is written down only as code**, so checking a record means trusting the
  program that wrote it.

These came before M32. Phase 4's own order is unchanged.

- [x] **M31.5 — Weft from `pip install`** (§5.3; 2026-11-30). The SDK, `wyrd-weft`, ships
  as a wheel for each platform that carries the `wyrd` binary built for it. Installing the
  wheel is all a Python program needs: no Rust toolchain, no checkout, no environment
  variable.
  - The SDK looks for `wyrd` in this order: the `wyrd=` argument, `WYRD`, the binary its
    own wheel installed, then `PATH`. The wheel's binary counts only when the SDK that is
    running is the one that wheel installed. `session.wyrd` says which binary ran, and a
    session that finds none says how to get one. Every setup that worked before still
    works.
  - `scripts/package.py wheel <target>` writes the wheel with the standard library alone,
    as it writes the `.vsix`. The binary goes in as a script, the metadata comes from
    `sdk/python/pyproject.toml` (whose version must be the workspace's), and every entry is
    sorted, dated alike, and written with LF line ends, so the same build packs to the same
    bytes. There are three wheels: x86_64 Windows, x86_64 Linux, and `any`, with no binary,
    for other platforms.
  - A wheel's tag is what its binary earns. For Linux the script reads the ELF's libraries
    and symbol versions, and tags the wheel `manylinux_<x>_<y>_x86_64` for the newest glibc
    the binary asks for. It refuses a library other than glibc's own and `libgcc_s`, and any
    other symbol version. For Windows it reads the PE imports and refuses the Visual C++
    redistributable's DLLs.
  - Every Windows build links the C runtime statically (`.cargo/config.toml`), so
    `wyrd.exe` runs with no redistributable installed. The release archive's binaries gain
    the same.
  - The release job builds the wheels beside the archives, the Linux one on the oldest
    Ubuntu runner, so its tag asks for the oldest glibc it can. A run by hand from a version
    tag, with `pypi` checked, publishes them as the `pypi` environment's trusted publisher.
    CI runs the SDK's tests and the wheel's on Python 3.11, 3.12, and 3.13.

  **Test:**
  - `crates/wyrd-cli/tests/wheel.rs` packs this build's `wyrd` twice and gets the same
    bytes. It installs the wheel with pip into a fresh virtual environment from its file,
    and runs a session there with no `WYRD` and no `wyrd` on `PATH`. The session records,
    replays with its file gone, and runs the binary the wheel installed, and the
    environment's own `wyrd journal verify` says the journal is intact. The SDK's own tests
    gained three: the lookup's order, a checkout running no wheel's binary, and a missing
    `wyrd` saying how to get one.
  - The release wheel (`wyrd_weft-0.1.0-py3-none-win_amd64.whl`, 8.2 MB, carrying the 23.0 MB release `wyrd.exe`), by hand, in a fresh environment for each
    Python on Windows, each with no `WYRD` and a `PATH` of the system folders alone:
    - Python 3.11.9: a fresh environment made and the wheel installed in 34.5 s, then the session recorded, replayed, and verified in 1.4 s.
    - Python 3.12.13: 17.6 s, then 3.0 s.
    - Python 3.13.14: 32.6 s, then 2.5 s.
    - Python 3.14.6: 15.1 s, then 1.2 s.
    - Each journal: "intact — 8 records, 3 interactions". The SDK's own tests (10) pass on all four.
  - Linux, on WSL 2 (Ubuntu 26.04, glibc 2.43): the wheel is `manylinux_2_34_x86_64` (8.1 MB). Its binary asks only `libc`, `libgcc_s`, and the loader for anything, and for nothing newer than `GLIBC_2.34`, so the tag covers RHEL 9, Ubuntu 22.04, Debian 12, and later. On Python 3.14.4 it installs in 3.9 s and the session records, replays, and verifies in 0.1 s. The SDK's tests pass there, and so do `wheel.rs` and `python_sdk.rs` under cargo.
  - The sixth G1 journal replays with the wheel's binary: the same 622 interactions, output, and result, in 0.85 s, from the environment's own `wyrd.exe` (the release build, byte for byte).
  - Each refusal holds: the `wyrd.exe` built before the static runtime is refused for
    `VCRUNTIME140.dll`, and Ubuntu's `/usr/bin/python3` for `libexpat` and `libz`.
    rustup's own `cargo` earns `manylinux_2_17`.
  - `cargo test --all`: 791 passed, 0 failed, 7 ignored; clippy clean
    (host and wasm32); fmt clean.
  - Not shown here: a clean machine (the times above are fresh environments on this one,
    from a file, not from PyPI); the release job itself, which can't start while Actions is
    stopped by billing; a published package, which waits for me to set up the trusted
    publisher and run it.

  **How it is built** ([ADR-0037](docs/adr/0037-the-sdk-as-a-wheel.md)):
  - `sdk/python/weft/__init__.py`: `_bundled` (the installed distribution's record, read
    with `importlib.metadata`), `_find_wyrd`, `Session.wyrd`, and the message for a
    missing binary. `sdk/python/tests/test_wyrd.py`.
  - `scripts/package.py`: `wheel`, `PLATFORMS`, `project`, `lf`, `elf_needs`,
    `manylinux_tag`, `MANYLINUX_LIBRARIES`, `pe_imports`, `windows_tag`,
    `REDISTRIBUTABLE`, `wheel_metadata`, `record_hash`.
  - `.cargo/config.toml`; `.github/workflows/release.yml` (the wheels, the `sdk` job, the
    `pypi` job) and `ci.yml` (Python 3.12 and 3.13); `crates/wyrd-cli/tests/wheel.rs`.

  **What it is not:**
  - No macOS or ARM wheel, and no source distribution.
  - A Linux wheel runs where its tag says and nowhere older.
  - The package is not published yet.

- [x] **M31.6 — Evidence cited by hash** (2026-11-30). A run can cite a file another tool
  made, such as a Kinescope bundle, a gatecheck report, or a Manifold trace, as evidence.
  - A citation is an observation made through the broker, so the file must be readable
    under the run's grants. Weft reads it, in pieces, whatever its size or bytes. The
    journal records the evidence's kind (a name, such as `kinescope.bundle`), its path as
    written, its size, and its BLAKE3 and SHA-256 hashes, but not its bytes. SHA-256 is
    there so a Python tool can check a citation with the standard library.
  - The SDK gains `Session.cite(path, kind)`, which returns an `Evidence`, and
    `wyrd.session.v0` gains `cite`. A Wyrd program doesn't get it yet.
  - `wyrd journal show` lists a journal's evidence, each hash in full, and `wyrd why`
    names what the run behind an output cited.
  - `wyrd journal verify --evidence <dir>` hashes each cited file again under `<dir>` and
    says which match, which changed, and which are missing. A changed file fails the check.
    A missing one is reported without failing it, since it contradicts nothing.
  - Replay answers a citation from the record, so a run replays where its evidence is gone.
    A journal that cites nothing keeps its bytes: the header gains no field.
  - A session can write a T0 ledger, beside its journal or alone (`wyrd session --ledger`,
    the SDK's `ledger=`), so a record of hashes alone holds its citations too.

  **Test:** a session cites a Kinescope bundle and a gatecheck report, both made by live
  runs of those tools and kept as fixtures, and `verify --evidence` passes. It fails,
  naming the citation, when one byte of the bundle changes, and it reports a deleted file
  as missing. A citation outside the grants is refused as a read would be. The record
  replays with the files gone, and the ledger holds the citation's hashes. Every journal
  from before still verifies and replays.
  - The fixtures (`examples/evidence/`) come from one live run, made for this milestone.
    gatecheck 0.3.0 ran a three-task triage suite, graded by code, against
    `qwen2.5:1.5b-instruct` on a local Ollama, with `--record`, so Kinescope 0.0.4 recorded
    its three model calls. It took 8 s and cost nothing. Two tasks passed, and the third
    answered "Fourteen" where 42 was wanted. The report is 3,140 bytes and the bundle 4,020.
    gatecheck replays the run from the bundle offline with 0 divergences and the same three
    answers.
  - `crates/wyrd-cli/tests/evidence.rs` (4 tests) drives `wyrd session`. Both citations
    answer the size, the SHA-256 Python's `hashlib` computed apart from Weft, and the
    BLAKE3 of the whole file. The journal holds kind, path, and hashes with no text of the
    report. `verify --evidence .` says "2 citations — 2 match, 0 changed, 0 missing".
    `show` and `why` name both. With one byte of the bundle flipped, `verify` exits 1 and
    names `changed  kinescope.bundle  evidence/kinescope-run.zip`, its JSON `"ok": false`
    with `"broken": null`. With the report deleted, it says `missing … not found` and exits
    0. A citation of a file outside `fs.read=evidence` gets exactly the denial a read of
    it gets, and the session stops. A missing file and a kind that is not a name are
    failures the process handles. The recording replays with `evidence/` deleted and
    gives the same answers, and a replay that cites something else stops. The ledger holds
    the same two `cite` results, and no blob.
  - `crates/libweft/tests/session.rs::a_citation_is_held_as_a_read_is`: through the API, a
    citation as written and as it resolves is refused with the same `CallError` a read
    gets, and with no filesystem granted it names `--grant fs.read=<path>`.
  - The SDK's tests (11, on Python 3.11) gain one. A recorded session cites both files. Each
    `Evidence`, and each `cite` event read from the journal as JSON lines, matches
    `hashlib.sha256` of the file. The replay runs with the files deleted, and
    `wyrd journal verify --evidence` passes against the repository's copy.
  - By hand: `examples/evidence/cite.py` records a session that cites both, reads the
    report, and writes a summary; `verify --evidence .` matches both, and `why --output
    out/evidence.txt` lists both citations before the write.
  - Every journal from before: the 54 journals and ledgers on this machine verify with the
    same verdict under the toolchain from before M31.6 (the M31.5 release) and this one.
    Of the 38 Wyrd runs among them, both toolchains replay the same 28 whole: the sixth G1
    run's journal and its published copy (622 interactions each), the ten planner journals
    and their published copies, and six of Reeve's own. The other ten, the first five G1
    runs' journals and their copies, stop where they stopped before: each replays only
    with the toolchain that recorded it.
  - `cargo test --all`: 796 passed, 0 failed, 7 ignored; clippy clean (host and wasm32);
    fmt clean. No diagnostic changed, so no G1 measurement was owed.

  **How it is built** ([ADR-0038](docs/adr/0038-evidence-cited-by-hash.md)):
  - `crates/wyrd-eval/src/host.rs`: `Citation`, `Evidence`, `Host::cite` (no default),
    with every host answering it: `RealHost` hashes (`crates/weft-host/src/fs.rs::digest`,
    and `weft_host::digest` for `verify`), the recorder, replay, preview, execution,
    resumption, the spending counter, and the component's host.
  - `crates/weft-journal/src/encode.rs`: `Call::Cite`, `Answer::Evidence`, `evidence_of`,
    and how a citation is described.
  - `crates/libweft/src/lib.rs`: `Session::cite`, `kind_problem`, `MAX_KIND`;
    `protocol.rs`: the `cite` request.
  - `crates/wyrd-cli/src/evidence.rs`: `cited`, `check`, `Found`, and the report lines;
    `journal.rs` (`verify_report`'s evidence, `show`'s list), `why.rs` (`cite` is an
    observation), `session.rs` (`--ledger`, `serve_on`, `Served`).
  - `sdk/python/weft/__init__.py`: `Session.cite`, `Evidence`, `ledger=`.
  - `examples/evidence/` (the fixtures, their suite and config, `cite.py`), and
    `.gitattributes` keeping their bytes exact.

  **What it is not:**
  - Weft checks bytes, never meaning. Whether a bundle replays, or a report's grades are
    right, is the other tool's to say.
  - Only a session cites. A Wyrd program has no `cite`.
  - The hashes are unkeyed and the record is unsigned, as for every journal.
  - The fixtures hold a Kinescope bundle and a gatecheck report. No Manifold trace is cited
    here yet.
  - A session's ledger is written only when asked for.

- [x] **M31.7 — WyrdBench through gatecheck** (2026-12-01). WyrdBench's twelve authoring
  tasks become a gatecheck suite, so the toolkit's regression gate measures whether models
  other than one can write Wyrd.
  - A `python:` target in `bench/gatecheck/` gives a model the task, runs `wyrd check` and
    `wyrd run` on its program, and hands the diagnostics back for up to five rounds, as the
    G1 harness does.
  - Gatecheck's `command` grader passes a task when `main` returns what the task expects.
  - The suite runs cold and with the card, on models from at least two providers and on
    one that runs locally. Each run is recorded with Kinescope, so its results replay
    offline.
  - The README reports learnability per model.
  - `bench/gatecheck` joins the Python CI checks (ruff `D`, pydoclint, mypy strict): its
    path goes in the workflow's `PY` list and in mypy's `files`.
  - The G1 harness stays the measurement this repository has published six times. This one
    stands beside it.

  **Test:** one live run, whose cost is stated before it starts (under $3), and whose
  recording replays offline to the same results. The target's own tests run on that
  recording, with no key. The README's learnability table has a row for each model.
  - The live run, on 2026-12-01, had four models: Claude Opus 5.5 (Anthropic), Gemini 3.8
    Flash (Google), GPT-6.2 Sol (OpenAI), and Qwen 2.5 1.5B on a local Ollama. Calibrating
    first on two tasks cost $0.081. The cost was stated before the run started: about $1.60
    expected, at most $4.50 by each model's budget and `--max-cost`. It ran 96 trials in
    36 minutes for $1.42, with no error and no budget stop.
  - Learnability, cold and with the card ([bench/gatecheck](bench/gatecheck/README.md)):
    - Claude Opus 5.5: cold 4/12 in round 1, 12/12 within three; with the card, 12/12 in
      round 1. $0.541.
    - Gemini 3.8 Flash: cold 1/12, 9/12, 10/12 within five; with the card, 12/12 in round 1.
      $0.753, mostly thinking.
    - GPT-6.2 Sol: cold 3/12, 11/12 within three and five; with the card, 10/12 in round 1
      and 12/12 within two. $0.128.
    - Qwen 2.5 1.5B: 0/24. No program it wrote parsed.
  - The recording, without the response headers that name the paying accounts, replays
    offline with every key unset: 0 divergences, the same 96 trials, in 23 seconds. The
    target's own tests do that replay (15 tests, on Python 3.11), and the README's table is
    held to the report by a test.
  - The judge holds to G1: `crates/wyrd-cli/tests/gatecheck.rs` checks that `judge.wy`'s five
    functions and two strings are byte for byte G1's, and runs the target's tests against
    this build. Every reference program converges through the judge, and every task's source
    is refused with its holes.
  - Rehearsed free first, on the local model through gatecheck's own command line, recorded
    and replayed with 0 divergences. Calibration found a Gemini key on the free tier (20
    requests a day per model), and that OpenAI's current models refuse `max_tokens`.
  - Found, for the next change to diagnostics: `var counts = [:]` (Swift's empty
    dictionary) gets W0101, and its repair would make it a list. `.prepend(x)` gets W0208
    with no repair, though a list has `insert(0, x)`.
  - `cargo test --all`: 799 passed, 0 failed, 7 ignored. clippy (host and wasm32), fmt,
    and `cargo doc` with warnings as errors are clean; ruff and mypy strict (15 files) are
    clean, and pydoclint runs in CI. No diagnostic changed.
  - Spend: $1.50 in all, calibration and the run.

  **How it is built** ([ADR-0039](docs/adr/0039-wyrdbench-through-gatecheck.md)):
  - `bench/gatecheck/wyrdbench.py`: `MODELS`, a target per row (`__getattr__`),
    `run_trial`, the `Meter` (an httpx response hook on gatecheck's client, reading every
    response's own usage), `usage_of`, `ReasoningOpenAI` (`max_completion_tokens`).
  - `judge.wy`, G1's judging functions in Wyrd; `grade.py`, the `command` grader;
    `make_suites.py` and `suites/`; `tally.py`; `redact_bundle.py`.
  - `runs/wyrdbench-1.zip` and `results/wyrdbench-1.*`; the recording as made stays local
    (`*.original.zip`, ignored).
  - CI installs gatecheck 0.4.0 and Kinescope 0.0.4 from PyPI. Until 2026-12-02 it
    installed gatecheck at commit 2800edab, which the run was recorded with, since the
    `command` grader was not in a release; 0.4.0 replays the recording with no
    divergence. `bench/gatecheck` is in the Python checks' paths and mypy's files.

  **What it is not:**
  - G1. The six published G1 runs remain the gate.
  - More than one run of each model, at its provider's default effort.
  - A comparison of providers' best: one model each.
  - Free of the toolchain's diagnostics: a change to them makes the recording stop
    replaying, and goes with a new one, as with a new G1 measurement.

- [x] **M31.8 — The journal format, written down** (2026-12-01).
  [`docs/spec/journal.md`](docs/spec/journal.md) specifies a journal and a ledger as Weft
  writes them. It is a draft: the design makes it normative at 1.0.
  - It covers the lines, the header and every field it may hold (and when one is left
    out), each kind of record, the chain and what it hashes, blobs, secrets kept by size,
    redaction, versions, and the compatibility rules: a field is skipped when it's empty
    and never repurposed.
  - A conformance corpus, `conformance/journal/`, holds journals with the verdict each must
    get. Valid ones cover every kind of record. Broken ones include a changed byte, a
    dropped line, a swapped blob, an act with no intent, and a torn last line.
  - A second verifier, in the Python SDK, checks the corpus too. It uses only the standard
    library, with BLAKE3 written out in Python. A stranger can then check a record without
    trusting the program that wrote it.

  **Test:** `wyrd journal verify` and the SDK's verifier give every verdict in the corpus,
  and they agree. A test fails when the code writes a field or a record the specification
  doesn't name. The published G1 and planner journals verify under both.
  - The corpus holds 48 files: 16 valid journals and ledgers written by Weft's own writers
    from a scripted world, and 32 broken ones, which between them break all 22 rules. Its
    `verdicts.json` gives each one's verdict: for a broken file the record and the rule,
    for an intact one its records, events, head, and the rest of what it holds.
    `wyrd journal verify --json` gives all 48 (`crates/wyrd-cli/tests/conformance.rs`), and
    so does `python -m weft.journal` (the SDK's tests, 16 now, on Python 3.11). The
    Python verifier was written from the specification, and agreed with Weft on every case
    the first time it ran.
  - Both agree on every journal this repository publishes, the same verdict and the same
    head from each. That is the six G1 runs (the sixth: 1,467 records, 622 interactions,
    head `13d60fe2…`), the ten planner runs, and the Golem run. Every `cargo test` checks the
    planner, Golem, and first G1 journals, and the five larger G1 journals, 50 MB, are
    checked on demand: the Python verifier takes 56 seconds over them, and Weft's reader 1.
  - A differential test, run by hand and kept out of the tree, mutated the corpus's
    journals 4,600 times at the JSON level and linked each again, so the chain held and
    only the rules could catch it. Missing and repeated fields, numbers at every edge of
    64 bits, `-0`, `1e400`, `NaN`, lone surrogates, nesting 125 to 129 deep, and reordered
    records each got the same verdict from both readers.
  - `crates/weft-journal/tests/conformance.rs` makes every case again and holds the files
    to it byte for byte (`WYRD_BLESS=1` makes them anew). It fails when Weft writes a
    record kind, field, or operation that the specification's tables do not name, and when
    the corpus does not hold something a table names. `encode.rs`'s tests hold every kind
    of host call to the `ops` table, and an event's blob references to the `references`
    table. The SDK's tests hold the Python verifier's tables, and BLAKE3 at 25 known
    answers, to the same.
  - `cargo test --all`: 806 passed, 0 failed, 8 ignored. clippy (host and wasm32), fmt,
    and `cargo doc` with warnings as errors are clean; ruff, pydoclint, and mypy strict are
    clean. The SDK's tests pass on Python 3.11, 3.12, 3.13, and 3.14. The sixth G1 journal
    replays: the same 622 interactions, output, and result. No diagnostic changed, so no
    G1 measurement was owed.

  **How it is built** ([ADR-0040](docs/adr/0040-the-journal-format-written-down.md)):
  - `crates/weft-journal/src/chain.rs`: `Rule` (22 names, `ALL` in the specification's
    order), `Broken.rule`, and `read_bytes`, which holds the `utf8` rule. An intent or a
    resumption before the header now breaks `before-header`, as an event and an end do.
  - `crates/wyrd-cli/src/journal.rs`: `broken.rule` in `wyrd.journal.verify.v0`, and in
    `wyrd.journal.redact.v0`'s refusal.
  - `sdk/python/weft/journal.py` (`verify`, `verify_file`, `Verdict`, `RULES`, `FIELDS`,
    `OPS`, `REFERENCES`, and `python -m weft.journal verify`) and `sdk/python/weft/blake3.py`.
  - `conformance/journal/`: the files, `verdicts.json`, `blake3.json`, and a README.

  **What it is not:**
  - Normative. The specification is a draft until 1.0, and Weft's reader is its reference.
  - A guarantee of trust. A journal is unsigned, and a rewrite that computes every link
    again verifies, with another head: the corpus holds one. Signing is M36.
  - A replay, or a check of meaning. Neither verifier replays the run, holds a principal's
    chain to its id, or hashes cited evidence again (`--evidence` does that, in Weft).
  - Fast in Python: about 2 MB a second, by choice, so it can be read against the BLAKE3
    specification.

**What waits for a host that needs it:** a TypeScript SDK (§5.3 names one, and none of the
toolkit's tools is written in TypeScript), OpenTelemetry export (§15.5), macOS builds, and
a Wyrd program citing evidence. Signing stays M36.

## Later phases (see foundational design §17 for the full table)
- **Phase 5 — Solver.** SMT discharge for arithmetic-shallow obligations.
- **Phase 6 — Tensors.** Symbolic shapes + linear solver, `dyn` boundaries, CPU
  backend, DLPack, StableHLO/ONNX.
- **Phase 7 — Gradients.** Reification-based autodiff, `custom_grad`, affine tapes.
- **Phase 8 — Scale.** MLIR dialects, GPU via the ecosystem, cluster adapters.
- **Track A** (parallel, from Phase 0): the learnability program — corpus
  (translation bootstrap → expert iteration → self-correction) **and** constrained
  generation (incremental prefix-completability engine). Its metric is first measured
  in M13 and then published with every release.
- **Track B** (parallel, from Phase 1): specification, conformance suite, consortium.

---

**North star:** the flagship demonstration's five beats (§1.5, Appendix A) —
**rejection by grant → repair from diagnostic → recorded run → replay of that run →
total causal answer** — performed end-to-end on compiled code, published alongside
the number of repair rounds it took. No shipping system performs all five.

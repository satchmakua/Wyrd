# PROGRESS — Wyrd + Weft

A build log of what shipped and the notable decisions behind it. **Keep it honest** —
this is the working memory between build sessions. The forward-looking plan and
acceptance tests live in [ROADMAP.md](ROADMAP.md); this is the backward-looking
"what got done and why" companion.

**Current phase:** **Phase 0 complete (M0–M5); Phase 1 in progress — M6, M7, M7.5,
M7.6, and M8 verified.** Next: **M9 — the journal: record, replay, verify** (a `Host`
that wraps the real one and records; a `Host` that answers from the record).

## State of the tree

| Component | Where | Status |
|---|---|---|
| Content-addressed hashing | `crates/wyrd-store` | ✓ M0 — `ContentHash` (BLAKE3), hex/short/Display |
| Append-only content store | `crates/wyrd-store` (`store.rs`) | ✓ M2 — `Store`, hash-keyed, idempotent `put`, ordered |
| Lexer + tokens | `crates/wyrd-syntax` (`lexer.rs`, `token.rs`) | ✓ M0 — error-recovering, spans, keyword table |
| Structured diagnostics | `crates/wyrd-syntax/diagnostic.rs` | ✓ M0 — codes + spans + repairs (repair law) |
| Parser + AST | `crates/wyrd-syntax` (`parser.rs`, `ast.rs`) | ✓ M1 — recursive-descent + Pratt, recovery, depth guard |
| Canonical form (`fmt`) | `crates/wyrd-syntax/format.rs` | ✓ M2 — deterministic, idempotent, precedence-aware |
| Name-erasure + def hashing | `crates/wyrd-syntax/erase.rs` | ✓ M2 — local erasure, `definition_hash` (arm-shadowing fixed M3) |
| Name resolution + effects | `crates/wyrd-check` | ✓ M3; M7.5 — every performance charged (`collect.rs`), names resolved (`names.rs`, `W0207`–`W0209`), runtime backstop on the entry row |
| Other languages' habits | `wyrd-check/habits.rs` + parser | ✓ M7.5 — alias tables; parser `W0104` for `let mut`, `=>`, `::`, map literal, `import` |
| `wyrd` CLI | `crates/wyrd-cli` | ✓ M3 — +`effects`, `--json` faces |
| Interpreter + handlers | `crates/wyrd-eval` | ✓ M4; M7 rewrite — control flow, records/enums, `?`, aborting arms, checked math, sized thread + stack guard |
| Prelude (stdlib) | `wyrd-check/prelude.rs` (signatures) + `wyrd-eval/stdlib.rs` | ✓ M7 — ~85 methods/functions, JSON via serde_json, drift test |
| Body rules | `crates/wyrd-check/body.rs` | ✓ M7 — `W0204` immutable assign, `W0205` loop control, `W0206` return/`?` in arm |
| `wyrd check` | `crates/wyrd-cli` | ✓ M7 — every diagnostic + repair, `wyrd.check.v0` |
| Broker, grants, `Host` | `crates/wyrd-eval` (`broker.rs`, `grants.rs`, `host.rs`, `url.rs`) | ✓ M6; M8 — host and path limits, operator grants, default deny, strict URLs, per-hop redirects |
| Real host | `crates/weft-host` | ✓ M8 — confined fs (as-written check, then resolved), HTTP via ureq 3.5 + rustls, env, clock |
| `wyrd run` authority | `crates/wyrd-cli` | ✓ M8 — `--grant`, `--env`, `--real-clock`; `refused` status (`W2108`); denials name the grant |
| Type checking | (deferred) | ◻ prelude signatures now exist; types do not — see M3/M7 entries |
| Holes (`wyrd holes`) | `crates/wyrd-cli` | ✓ M5 — signature + obligations per hole |
| WyrdBench v0 | `crates/wyrd-bench` | ✓ M5 — repair coverage + convergence, gated |
| Capabilities & broker | `wyrd-check` (W2107) + `wyrd-eval/broker.rs` | ✓ M6 — possession check, narrow/meter/revoke |
| Operator grants + real I/O | (M8) | ◻ next |

---

## M8 — Authority at the boundary & real I/O  ·  built 2026-11-11  ·  ✓ verified

**What shipped.**
- Prelude capabilities as data (`wyrd-check/prelude.rs`): `Fs` (read/write/list/exists),
  `Net` (get/post), records `Response` and `RootCaps`, ambient `env.get`,
  `GOVERNING_METHODS` (+ `read_only`). The checker treats them as declared in every
  module unless the module defines the name: effect inference, `W2107` (now always on
  for `io.fs.read` / `io.fs.write` / `io.net`), names. A record holding a capability
  holds its authority (`struct Ctx { net: Net }`, `RootCaps`). `W2107`'s repair types an
  untyped parameter the op is already called on (`api` → `api: Net`) instead of adding
  one; undefined `fs`/`net` → typed parameter; `Fs.read(…)` → `fs.read(…)`. Diagnostics
  with an identical repair are reported once.
- `wyrd-eval`: `host.rs` (`Host` trait, `NoWorld`), `grants.rs` (`Grants::parse`,
  `ungranted` pre-flight), `url.rs` (strict parse, `join`, rebuilt `Display`), broker
  rewrite (`Limit::{Hosts, Roots, ReadOnly}`, `Access::{Operation, Host, Written, Path}`,
  `check` vs `authorize`, `reaches`, denials carry `granted` → `grant_flag()`).
  Interpreter: `run_in_world(module, entry, config, host)`; `root_grants` mints from
  `config.grants` (default deny → `EvalError::Ungranted`); `fs_op` / `net_op`; redirects
  followed in the interpreter, one authorized hop each, credentials dropped cross-origin;
  `reach()` holds capability ops to the entry row; `env.get`, real clock.
- `weft-host`: `RealHost` — `fs::locate` (lexical), `fs::resolve` (lstat walk +
  canonicalize + plain new names), fixed-word errors; `http` with ureq (redirects off,
  status not an error, proxy off, 30 s timeout, 64 MiB body cap, UTF-8 only).
- CLI: flags, `RunOptions::new(..).with_flags(..)`, `run_report(.., host, json)`,
  `refusal_report` (W2108, flag + suggestions from literal targets), denial repair line.
- Examples: `report.wy` (+ `examples/data/observations.json`), `fetch.wy`, `broker.wy`
  moved to the prelude `Net` with a handler; `dedupe.wy` threads `fs: Fs`.
- ADR-0004.

**Decisions.**
- A module-declared capability is an interface: minted without a grant, governed by the
  broker, implemented only by a handler (`EvalError::Unimplemented` otherwise). The M6
  placeholder `<Net.get ok>` is gone.
- Denial = the run stops (not an `Err` value). Bad URL / bad header / transport failure
  = `Err` value. HTTP error status = `Ok(Response)`.
- Grants: `fs`, `fs.read`, `fs.write`, `net=host[:port]`, `net=*`. Exact hosts only.
- Hand-rolled confinement over `cap-std`: threat model is the program (see ADR-0004).
- `RootCaps` supported: ungranted fields are capabilities that reach nothing.

**Found in my own review, fixed before calling it done.**
1. `fs_resolve` ran before authorization, and resolving consults the filesystem —
   on Windows a UNC path contacts the named server. Added `Host::fs_locate` + a
   lexical `Access::Written` check first; `narrow(dir:)` does not resolve an
   unreachable directory either.
2. Program-set `Host` header → another vhost on the same server. Transport headers are
   refused, header names/values validated in the interpreter.

**Verification (2026-11-11).** `cargo test --all` → **309 passed**; clippy `-D warnings`
and fmt clean; WyrdBench **37/37, 49/49**. `crates/wyrd-cli/tests/authority.rs` (9
tests) is the roadmap Test against the built binary, real files, loopback servers.
Ran `report.wy` by hand: refused with no grants; ok with them; each narrower grant
denied with the right flag. On this Windows machine the file-symlink test cannot make
a link and skips itself (says so); directory links are junctions and run for real,
including the dangling case. CI is Linux, where both run.

**Not verified.** A real HTTPS request (certificate chain against the bundled roots):
tests never touch the public internet. Only a TLS handshake against a local non-TLS
server (fails cleanly).

**Gotchas.**
- Bash heredocs in this environment mangle backslashes (`\\n` → newline) and can break
  on quotes. Write patch scripts with the Write tool into the scratchpad and run them.
- `cmd /C mklink /J` reads `/` in a path as a switch: build Windows paths a component
  at a time.
- `PathBuf::join` onto a `\\?\` verbatim path normalizes `/`, `.`, `..` component-wise
  (std does this), so canonical cwd + relative path works.
- First build of ureq/rustls/ring: ~66 s.

## M7.6 — Function literals  ·  built 2026-11-11  ·  ✓ verified

**What shipped.** `Expr::Closure { params, ret, body }`; canonical `fn(x) { … }` (an
unnamed function, matching §9.3's `fn(T) -> U` type syntax). Parser reads `|x| …`,
`|| …`, `x => …`, `(a, b) => …`, `() => …`, `lambda x: …`, and a nested
`fn helper(…) { … }` (→ `let helper = fn(…) { … }`) as the Wyrd form with one `W0104`
each (`foreign_closure` builds the node and renders the repair via the formatter).
Formatter keeps a one-expression body inline. Erasure binds closure params in their
own scope (hash-stable under rename). Interpreter: `Value::Closure { def, captured }` —
`def` indexes a per-run table of `(&[Param], &Block)` keyed by span, so `Value` stays
lifetime-free; `captured` is a sorted snapshot of every visible local; calls get a fresh
env `[captured, params]`, the depth check, and the resume barrier. Checker: `collect.rs`
charges a literal's body to the enclosing function (creation-site rule); `names.rs`
binds params; `body.rs` treats a literal as a function boundary (loops/arms reset) and
rejects writes to captured bindings (`W0204`, repair `var x = x` at the top of the
literal's body). WyrdBench +5 tasks (34).

**Decisions.** Capture by value (snapshot), not by reference: value semantics already
rules out shared mutable state, and a literal that could write its captures would only
ever change its own copy, so the write is rejected rather than silently local. One
canonical literal form; every other language's form is a habit with a repair.

**Verification (2026-11-11).** 236 tests; clippy `-D warnings` and fmt clean; WyrdBench
34/34 converge, 44/44 with a repair; probe `n_lambda_rust` → one exact repair,
`n_lambda_fn` (`fn(x) { … }`) now valid.

**Boundaries.** A literal cannot call itself (`let` is not in scope in its own
initializer). A literal captures every visible local, not just the free ones.

## M7.5 — Honest effect rows, and a compiler that answers other languages' habits  ·  built 2026-11-11  ·  ✓ verified

**Why it came before M8.** An evaluation of the language (probing it with the programs a
model trained on Python/Rust/TypeScript would write) found two things the roadmap had
not: the effect rows were not honest, and the compiler's feedback on the most likely
mistakes was generic token surgery. Both undercut the thesis directly — G1 is about
convergence from diagnostics, and §11.1 forbids a static promise the checker does not
keep — so they were fixed before building more on top.

**The effect-row hole, stated plainly.** Since M3, inference charged a body only with
the rows of *annotated* functions it called. A direct `io.print(…)` in a function
declared `uses {}` passed; an unannotated helper that printed inferred `uses {}`; a
function value passed to `map` was invisible. The M3 crate docs had said external calls
contribute nothing, but by M4/M6 the ambient vocabulary and capability declarations
existed, so the gap was no longer forced. Authority was never at risk (the broker
enforces capabilities at every operation), but `wyrd effects` could report "pure" for
code that printed.

**What shipped.**
- `wyrd-check/collect.rs`: a scope-aware collector — direct performances (ambient ops
  via the prelude's `OPERATIONS` table; capability ops via a small receiver-type
  resolver over param/field/record/return types and `narrow`/`metered`), calls, and
  *references* to functions as values. Function values are charged where they are made.
- Runtime backstop: `RunConfig.effect_bound` (the entry row, passed by `wyrd run`); the
  outermost handler refuses an ambient effect outside it (`EvalError::EffectOutsideRow`).
  `RunConfig` lost `Copy` for this.
- The ambient vocabulary moved from `wyrd-eval/effects.rs` into `wyrd-check::prelude`
  (one table for checker and interpreter).
- `wyrd-check/names.rs`: every name resolves (`W0207`), namespace/enum members
  (`W0209`), misnamed methods only with a nameable fix (`W0208`). Fallback repairs:
  unknown call → declare a hole at module end; unknown value → add a parameter;
  `x = 0` with no `x` → insert `var `. Edit distance is OSA, case-insensitive, limit
  len/3.
- `wyrd-check/habits.rs`: data tables — NAMES, FUNCTIONS_AS_METHODS, METHODS, with
  consistency tests.
- Parser `W0104` (FOREIGN_SYNTAX): `let mut`/`var mut`, `=>` in match/handle arms, `::`
  in paths and postfix, `{k: v}` map literal (rewritten via the formatter to
  `Map.from([[k, v]])`), `import x` (deleted) / `import a.b` / `from a import b` (`use`).
- `wyrd run --max-steps`; `EvalError::StepLimit` no longer claims non-termination; the
  CLI adds a hint. `RunOptions` struct for `run_report`.
- WyrdBench: `Category::Habits` + 12 tasks (29 total). Examples: `forecast.wy` gained
  three `use` lines (body verbatim §9.9) and a current header; `dedupe.wy`'s undefined
  `open_store()` became a `store` parameter (hole count stays 3).

**Decisions.**
- Unknown methods are rejected only with a nameable fix: without types, a method of a
  value from outside the module cannot be ruled out (`forecast.wy` calls `valid()`,
  `text()`, `per()`), and the repair law forbids a rejection without a repair.
- One code (`W0104`) for all foreign syntax; the message names the habit.
- Map literals stay out of the language (a `{` opens a block; one canonical form).
- A reference to a capability-using function makes the referrer need the capability
  (W2107 runs on the full row) — simple and sound; refine if real code hits it.

**Verification (2026-11-11).** `cargo test --all` → **219 passed**; clippy `-D warnings`
clean; fmt clean; WyrdBench **29/29 converge, 39/39 diagnostics with a repair**; every
subcommand exits 0 on `forecast.wy`; `wordfreq` output unchanged; the 13 probe programs:
`print`, `null`, `.length()` now one exact repair each, `let mut`/`=>`/map literal/`import`
one W0104 each (verified by parser tests); lambdas, `for (i, x)`, interpolation, and the
`"abc" + 1` type error remain.

**Gotchas.** `cargo test --all` stops at the first failing test binary — use
`--no-fail-fast` to see everything. Clippy's `too_many_lines` (100) bit `run_report`
again; split the runtime-error report out.

## M7 — A language you can write real programs in  ·  built 2026-11-07  ·  ✓ verified

**What shipped:** `if`/`else` (an expression, `else if` chains), `while`, `for`,
`break`/`continue`, `return`, `&&`/`||` (short-circuit), `=`/`+=`/`-=` to `var` bindings
and record fields, block expressions, records checked against their `struct`, enums
with payload patterns (`Shape.Circle(r)`, bare `Rect(w, h)`, qualified `B.X`),
`Result`/`Option` with real `?`, maps, `()`; `var` params and `for var`. Interpreter
rewritten on a `Flow` enum (Fail / Return / Break / Continue / Abort{handler}). Arms
that do not resume abort to their own `handle`. Checked integer arithmetic. Values use
Arc copy-on-write (`value.rs`, manual `Serialize` keeps `wyrd.run.v0` shapes). The
prelude: signatures as data in `wyrd-check/prelude.rs`, implementations in
`wyrd-eval/stdlib.rs`, drift caught by `every_prelude_*_is_implemented`. JSON via
serde_json (already pinned; no new crate). `wyrd check [--json]`. `examples/wordfreq.wy`.

**Key decisions:**

- **`var` params instead of a `var n = n` insertion repair** — the insertion is not
  splice-safe in a newline-insensitive grammar; `var ` before a name is.
- **Two statement-boundary rules** (DESIGN.md §4): a `(` that starts a line starts a
  statement (parser tracks `newline_before` per token); a block-like expression that
  starts a statement ends it unless the next token can *only* continue (`.`, `?`, infix
  except `-`/`&&`). The formatter parenthesizes `(if …) - 1`-shaped statements. Found
  because `for … { }` then `-1` parsed as subtraction.
- **`?` in a handler arm is `W0206`** like `return` (both would unwind through the
  handled computation to the wrong frame). Runtime also refuses as defence in depth.
- **Mutation by method name**: the checker has no types, so `xs.push(…)` on a `let` is
  flagged by the name being a mutating prelude method — excluding names that are
  operations of a declared capability (`db.insert`). A prelude test requires a name to
  be mutating on every receiver or none.
- **Stack**: one Wyrd call costs ~31–41 KiB native stack unoptimized, ~4–7 KiB at
  opt-level 2. `wyrd-eval` is built at opt-level 2 even in dev/test
  (`[profile.dev.package.wyrd-eval]`). Thread stack = depth_limit × 16 KiB, clamped
  64 MiB–2 GiB (reserved, not committed); default depth 20,000. A stack guard in `tick`
  (address of a local vs. the thread base; safe Rust, no deref) returns `StackExhausted`
  with a 4 MiB margin; `RunConfig::stack_bytes` overrides for tests/hosts.
- **Mutating methods write through the place without a live clone**, so copy-on-write
  updates an unshared list in place (200k-push test guards against quadratic copying).

**How it was verified:** `cargo test --all` → **188 passed, 0 failed**; clippy
`-D warnings` clean; fmt clean; WyrdBench 17/17 converge, 25/25 repairs (4 new tasks:
assign-to-let, assign-to-parameter, break-outside-loop, return-in-handler-arm);
`wyrd check` on all six examples (capability.wy keeps its two intended W2107s);
`wyrd run examples/wordfreq.wy` → 33 distinct words, top five `the 9, program 5,
asks 3, for 3, is 3` (hand-checked; `what` is also 3 and sorts after `is`).

**Boundaries / not done:** no static types (type errors are runtime, with a span);
runtime errors carry no repair; `wyrd fmt` **drops comments** (canonical form has no
trivia) — fix before `fmt` may rewrite files; no closures (higher-order methods take
named fns); `handle` does not subtract discharged effects from the row; no map literal.

**Gotchas:**

- The full gate after source edits compiles three profiles (test, clippy, binary):
  ~8–9 minutes here. Run it in the background; don't estimate 3 minutes.
- Git Bash rewrites a leading `//` in command arguments (MSYS path conversion) — match
  on substrings in patch scripts.
- One python-in-heredoc patch turned `
` escapes inside Rust string literals into real
  newlines; use the Edit tool for replacements containing escapes.

## M6 — Capabilities & the broker  ·  built 2026-10-27  ·  ✓ verified

**What shipped:** `capability Name { fn op(…) uses { … } }`; `W2107` when a function
performs a capability-governed effect without holding a capability that authorizes it
(repair adds the parameter); the broker in `wyrd-eval` — capability values are handles,
authority lives in the broker — with `narrow(hosts: […])` (intersection), `metered(…)`
(charged along the derivation chain), `revoke()` (kills the subtree), and refusal of
undeclared operations; a handler may answer a brokered operation.

**Verified:** 125 tests, clippy/fmt clean; `examples/capability.wy` → two W2107s whose
repairs converge in two rounds; `examples/broker.wy` → narrowed `Net` reaches
api.weather.gov, is denied evil.example, and the output before the denial is kept.

**Boundaries:** possession, not attenuation, is checked statically; capability values
are not affine; no real I/O; the entry point gets unrestricted root grants (M8 replaces
with operator grants); `grant … in` moved to M10. Publishing deferred — see ADR 0003.

## M5 — Holes & WyrdBench v0  ·  built 2026-08-03  ·  ✓ verified  ·  **completes Phase 0**

Two deliverables: the specification-first surface, and the first real number the project
can publish about itself.

**What shipped:**

- **`wyrd holes <file> [--json]`** (§6.6) — enumerates `= ???` definitions with the
  obligations a fill must satisfy: rendered signature, effect row (labelled declared or
  inferred), and contract counts. This is the native shape of delegation: a planner
  writes signatures, an implementing agent fills holes, and the compiler bounds the fill
  *before* review. `examples/dedupe.wy` is the standing fixture.
- **`crates/wyrd-bench` — WyrdBench v0** — an embedded task set (12 tasks: syntax,
  resolution, effects, affinity, plus an already-correct **control**) and a harness that
  applies the compiler's **own** repairs mechanically, one per round, up to 5. Tasks are
  embedded rather than read from disk so a run is reproducible by construction (§16.1).
- **`wyrd bench [--json]`** — publishes the numbers and **exits 1 below the floor**, so
  G9 is a gate rather than a dashboard. It also runs as a `cargo test`.

**The numbers (this build):**

| Metric | Value | Gate |
|---|---|---|
| Repair coverage (G9) | **100%** (18/18 diagnostics carry a machine-applicable repair) | floor 80% ✓ |
| Repair convergence | **100%** (11/11 broken tasks reach a clean compile) | — |
| Tasks converged | 12/12 | — |

**The metric immediately did its job.** First run measured 94.4% and named the gap:
`W0101` carried no repair. Four diagnostic sites were repairless; each got a *genuine*
mechanical fix — delete the stray token (item and expression positions), insert a
placeholder name (expected-identifier), substitute the wildcard `_` (expected-pattern).
Coverage went to 100%. `W0102` (nesting too deep) remains the one diagnostic with no
mechanical repair, which is honest: there is no edit that fixes "this is too nested."

**What v0 does not measure, and why that matters.** §7.1's headline metric is
convergence-under-repair *for a frontier model*. This harness cannot produce it — that
needs a model in the loop, and simulating it by applying the compiler's own fixes to
itself would be a different claim wearing the same name. So the report **states its own
scope in its payload** (`measures` / `does_not_measure` fields, asserted by a test), and
what it actually measures is G9 plus the *precondition* for G1: a repair the compiler
cannot suggest is a repair a model cannot be handed. Those numbers bound G1 from below
and regress loudly in CI without any inference budget.

**How it was verified (concrete evidence):**

- `cargo test --all` → **107 passed, 0 failed** (96 at M4; +11). `cargo clippy
  --all-targets -- -D warnings` → clean; `cargo fmt --all --check` → clean.
- `wyrd holes --json examples/dedupe.wy` → 3 holes; `dedupe` reports
  `effects=[io.fs.read] requires=1 ensures=1`, `merge_key` reports an empty inferred row.
- `wyrd bench --json` → `repair_coverage 1.000` (floor 0.8), `repair_convergence 1.000`,
  12/12 converged, exit 0. All ten subcommands exit 0 on their fixtures.

**Phase 0 exit gate, assessed honestly.** §17's gate is *"convergence-under-repair
measured and published; diagnostics-with-repair coverage above floor."* Coverage: **met
and gated**. Convergence: **partially met** — the compiler-side precondition is measured
and published; the model-in-the-loop number is Track A and needs inference budget. That
is the single outstanding Phase-0 item, and it is recorded rather than glossed.

**Gotchas for the next session:**

- The floor is 80% while the tree sits at 100%. **Raise the floor** once a few more
  tasks land, or it stops catching regressions.
- Adding a diagnostic without a repair will *not* fail the gate until coverage drops
  below 80% — the gate is a floor, not a ratchet.
- The harness applies only the **first** repair per round. A diagnostic list whose first
  entry has a useless repair could mask a better one later in the list.

## M4 — One-shot handlers & interpreter  ·  built 2026-08-03  ·  ✓ verified

Wyrd programs now **run**. New `wyrd-eval` crate plus `handle` syntax, behind
`wyrd run <file> [--entry] [--seed]`.

**What shipped:**

- **`handle e { effect.op(p) -> body, … }`** — new AST node, parser support, canonical
  rendering, and erasure (arm params are ordinary local bindings). `resume` was already
  a reserved word; the parser now accepts it as a call target inside an arm.
- **`wyrd-eval`** — a tree-walking interpreter over the subset: scalars, strings, lists,
  and function references (so `under(pick)` works, the shape §9.3's `with_seed` needs).
  A `handle` pushes a handler frame capturing its defining environment; a performance
  searches frames innermost-first with the stack truncated below the matching frame, so
  a handler never answers its own effects.
- **No ambient authority (§9.4).** `clock.now()`, `random.next_int(n)`, `io.print(x)`
  are *performances*, not library calls on globals. Unhandled ones reach the
  interpreter's outermost handler — Weft's role (§9.3). The vocabulary is a **table**
  (`effects::OPERATIONS`), so adding an operation is a data change.
- **Determinism as configuration (§13.2).** The seed is recorded once and draws are
  re-derived; the PRNG (SplitMix64) is written out in-crate rather than pulled from a
  dependency, because a portable, fixed algorithm is what makes seeded replay sound.
  The default `clock` is virtual, so a default run is reproducible (§13.8).
- **`wyrd run` checks before it runs.** Not a convenience: the interpreter's resumption
  is only sound because the checker has already rejected non-affine arms, so running
  unchecked code would be running code whose reasoning no longer applies (§9.7).

**One-shot continuations, and the design decision behind them.** §9.3 fixes one-shot as
permanent. M4 enforces it **statically and syntactically** — decidable, no type
machinery: `resume` must be in **tail position**, and no path may reach it twice.
`W0202` (resumed twice) and `W0203` (non-tail) both carry repairs. That restriction is
what makes the interpreter simple: a tail `resume(v)` *is* "the performance evaluates to
`v`", so no continuation is ever captured. A runtime use-counter backs it up as defence
in depth in case the static check is ever bypassed.

**A bug my own test caught.** `runaway_recursion_is_bounded_not_hung` **crashed the test
runner with a stack overflow** — the same class of defect the M1 review found in the
parser. One Wyrd frame costs several native frames, so a depth limit of 256 overflowed a
2 MiB test-thread stack. Lowered to 64 with the reasoning written next to it; a native
overflow is a fatal, uncatchable abort, strictly worse than a diagnostic.

**How it was verified (concrete evidence):**

- `cargo test --all` → **96 passed, 0 failed** (77 at M3; +19). `cargo clippy
  --all-targets -- -D warnings` → clean; `cargo fmt --all --check` → clean.
- `wyrd run examples/dice.wy --seed 3` prints three lines and returns `5`;
  `roll()` unhandled draws from the seeded RNG, but under `with_seed`'s handler
  deterministically yields 5 (`resume(4)` → `4 + 1`) — the handler interlock working.
- The same seed reproduces byte-identical output; a different seed differs.
- `resume(resume(1))` → `W0202` + repair; `f(resume(1))` → `W0203` + repair; both
  refuse to run (exit 1).

**Gotchas for the next session:**

- **Handler arms are tail-resumptive and must resume.** Abortive handlers (answering by
  discarding the rest of the computation) need unwinding machinery M4 does not build.
- **No block expressions in expression position**, so an arm body is a single
  expression — an arm cannot print *and* resume yet. This is the most likely thing to
  want next; it needs an `Expr::Block` node threaded through format/erase/check/eval.
- `?` is currently the identity: `Result` has no runtime representation yet.
- The `io.print` effect is a **draft addition** to Appendix B's vocabulary — console
  output has to be an effect because there is no ambient stdout.

## M3 — Effect inference (minimal)  ·  built 2026-08-03  ·  ✓ verified

Added the checker: a new `wyrd-check` crate doing top-level name resolution and
least-fixpoint effect inference, behind `wyrd effects <file> [--json]`.

**What shipped:**

- **`wyrd-check`** — `build_symbols` builds the module symbol table (duplicate
  definitions → `W0200` with a delete repair, first definition wins); `infer_fixpoint`
  computes each unannotated function's row as the union of its callees' rows, iterated
  to a least fixpoint (rows only grow over a finite vocabulary, so it converges — and
  mutual recursion is a test); `check_declared_rows` verifies annotated functions
  against their bodies, emitting **`W0201` with a widen-the-`uses`-row repair**.
- **Annotated vs inferred is a real distinction.** `FnSig::uses_span` (added to the
  AST/parser this milestone) records whether a `uses` clause was *written*, so an
  explicit `uses {}` ("declared pure") is authoritative and checked, while an
  unannotated function is inferred. `wyrd effects` labels each row `(declared)` or
  `(inferred)`.
- **`wyrd effects`** — human table + `wyrd.effects.v0` JSON, exit 1 on diagnostics.

**Scope, stated honestly.** The milestone was titled "types & effect inference";
**type checking is deferred and this ships the effect half.** The parser-accepted
subset has no stdlib type signatures to check against (`Url.parse`, `Net.get`, … are
all free names), so a type checker here could not decide anything real — it would be
a claim the compiler cannot back, which §2.2 and the honesty requirement forbid. Also
deferred: effect polymorphism over function-valued parameters (§9.3's row variables),
and effects of *external* calls, which are treated as empty rather than unknown.

**Four defects found by adversarial review and fixed** (the review that could not
finish during M2 ran here, covering M2 *and* M3; 2 lenses confirmed, the M3-effects
verifiers died on the session limit so I verified that one directly):

1. **(high) `wyrd fmt` silently deleted an explicit `uses {}`.** `format_fn` /
   `fn_sig_inline` gated the clause on `!uses.is_empty()` instead of
   `is_effect_annotated()`. Formatting a rejected program *erased the rejection*: the
   row flipped from declared to inferred and the `W0201` vanished. It also collided
   two definitions' hashes (declared-pure vs unannotated). **Fixed** at all three
   sites; `uses {}` now renders and round-trips.
2. **(high) `match` arm bindings did not shadow in erasure.** Arm bodies were erased
   against the *enclosing* scope, so `fn f(x) { match g() { Ok(x) -> x } }` (arm yields
   the payload) and `fn f(p) { match g() { Ok(x) -> p } }` (arm yields the parameter)
   — genuinely different programs — hashed **identically**, and the append-only store
   deduped them into one object. Dually, renaming a parameter that a pattern shadowed
   *changed* the hash, breaking the invariance M2 promises. **Fixed** with
   `mask_pattern`: each arm pushes a scope where every name the pattern mentions maps
   to *itself*, keeping bodies consistent with verbatim patterns.
3. **(medium) Chained `?` formatted to `x???`.** Three `?` juxtaposed hit the lexer's
   maximal munch and became the **hole** token, so `wyrd fmt`'s own output failed to
   re-parse. **Fixed** by parenthesizing a `Try` under a `Try` → `((r?)?)?`.
4. **(medium, verified by me) Effects escaped through contract clauses.**
   `build_symbols` walked only `FnBody::Block`, so a call in `requires`/`ensures` was
   invisible: `fn f() uses {} requires net_op() { 1 }` reported **0 diagnostics**
   despite performing `io.net`. **Fixed** by walking contract expressions too.

**How it was verified (concrete evidence):**

- `cargo test --all` → **77 passed, 0 failed** (60 at M2; +17). `cargo clippy
  --all-targets -- -D warnings` → clean; `cargo fmt --all --check` → clean.
- `wyrd effects examples/forecast.wy` → `fetch_obs uses { io.net } (declared)`,
  `main uses { clock, io.net } (declared)`, 0 diagnostics, exit 0.
- Each fix re-checked against the reviewer's exact reproduction through the real CLI:
  the `uses {}` program still rejects *after* formatting (exit 1 before and after);
  the two match programs now hash `b8022d…` vs `68811c…` (were both `02bc63…`); the
  param-rename pair now both hash `aa9d74…` (were `bafe12…`/`0868dd…`);
  `((r?)?)?` re-formats cleanly (was a `W0101` parse error).

**Gotchas for the next session:**

- **Definition hashes changed again** (arm shadowing + `uses {}`). Still not a
  compatibility surface; don't record them yet.
- External/unknown calls contribute the **empty** row, not an unknown one. That is an
  under-approximation and is the first thing to revisit when a stdlib arrives — it is
  the one place the checker could currently claim more than it knows.
- The `(declared)`/`(inferred)` distinction rests entirely on `uses_span`. Anything
  that rebuilds a `FnSig` must preserve it or it will silently downgrade an
  authoritative row.

---

## M2 — Canonical form & content-addressed definitions  ·  built 2026-07-31  ·  ✓ verified

Delivered the "code as durable artifact" layer (§6.1, §6.2): a canonical formatter and
content-addressed, name-erased per-definition hashing, behind `wyrd fmt` and `wyrd defs`.

**What shipped:**

- **`format.rs`** — the canonical printer (`wyrd fmt`). Deterministic and **idempotent**
  because it round-trips: the output re-parses to the same tree. Expressions use
  **precedence-aware minimal parenthesization** (an output-precedence table mirroring
  the parser's `infix_op` binding powers); strings are **re-escaped** (the lexer decodes
  escapes, so the value must be re-encoded); declarations render inline when they fit a
  100-col budget, else one member per line; `match` arms are comma-joined so a reparse
  can't merge them.
- **`erase.rs`** — `erase_locals` + `definition_hash` = BLAKE3 of the erased canonical
  form. Erases **local value bindings only** (params, `let`/`var`) to De Bruijn-style
  placeholders; keeps the def's own name, field/variant/method names, free references,
  and — deliberately — `match` patterns.
- **`store.rs`** (in `wyrd-store`) — an append-only, hash-keyed `Store` with idempotent
  `put` and deterministic (ordered) iteration. `wyrd defs` ingests each definition and
  reports `store: N objects`, demonstrating content-addressed dedup.

**Two load-bearing soundness decisions (honesty requirement):**

1. **Patterns are not erased.** A bare pattern identifier (`Low`) is a binding *or* a
   nullary variant, undecidable without name resolution (M3). Erasing it could give two
   *distinct* programs the same hash — a collision is far worse than missing an
   alpha-rename — so patterns and their in-arm references are kept verbatim. Result: the
   hash is **sound** (distinct programs never collide) and invariant under local rename,
   which is exactly what M2 claims. Reference/def-name erasure (Unison-style, needs
   resolution) is deferred to M3+.
2. **Placeholders use a `#` prefix, not `_`.** `_0` is a legal source identifier, so
   `_N` placeholders would let a user's free `_0` collide with a generated one — making
   `fn f(a){g(a)}` and `fn f(a){g(_0)}` (two different programs) hash equal. `#` cannot
   begin an identifier, so placeholders can never coincide with source names. Caught by
   my own analysis while scoping the review; fixed with a regression test.

**How it was verified (concrete evidence):**

- `cargo test --all` → **60 passed, 0 failed** (was 39 at M1; +21 for M2: 12 canonical
  incl. a 24-construct round-trip/idempotence corpus, +3 store, +6 cli).
- `cargo clippy --all-targets -- -D warnings` → clean; `cargo fmt --all --check` → clean.
- `wyrd fmt examples/forecast.wy` is idempotent; `wyrd defs` lists 5 stable hashes
  (uses excluded); local/param rename preserves a hash while a changed body/selector
  does not.

**Review status — a follow-up, stated plainly.** Unlike M1, the automated multi-agent
adversarial review did **not** complete for M2: the first run was lost when the process
exited, and the relaunch hit the subagent session limit. I substituted the round-trip
lens with a direct 24-construct property test and reasoned through the erasure-soundness
and store/CLI lenses manually (which is how the placeholder-collision bug was found).
**A full adversarial review of `format.rs`/`erase.rs` remains an open follow-up** for a
session with subagent budget — worth doing before these hashes are treated as stable
package identities.

**Gotchas for the next session:**

- `definition_hash` changed the placeholder scheme (`_N` → `#N`), so any hash recorded
  before this commit is stale. Hashes are not a compatibility surface yet.
- `format_item` on an erased AST is what gets hashed; it is *not* meant to be re-parsed
  (the `#N` placeholders aren't valid identifiers). Human `wyrd fmt` formats the
  original (un-erased) AST.
- M2 keeps the definition's own name in the hash, so `fn a`/`fn b` with identical bodies
  do **not** share a hash yet. That changes when name resolution lands.

---

## M1 — Parser → canonical AST  ·  built 2026-07-24  ·  ✓ verified

Added the second stage of the compiler pipeline (§16.2): tokens → module AST, behind
`wyrd parse <file> [--json]`.

**What shipped:**

- **`ast.rs`** — the AST for the module subset: `Module`/`Item` (use/struct/enum/
  trait/fn), `FnSig` with `uses`/`requires`/`ensures`, `Type` (named + generics +
  `&`/`&mut`), a Pratt `Expr` (literals, names, field/call/try postfix, unary/binary
  ops, lists, `match`), `Pattern`, `Stmt`, `Block`, and an `Expr::Error` recovery
  node. serde **internally tagged** (`"kind"`/`"body"`) for a clean, navigable
  `wyrd.parse.v0` JSON face.
- **`parser.rs`** — recursive descent for items/declarations + a Pratt loop for
  expressions (postfix binds tighter than any infix; precedence table in `infix_op`).
  **Error-recovering** end to end: `expect()` emits repair-carrying `W0100`; unknown
  items/expressions emit `W0101`; the item loop resynchronizes to the next
  item-start keyword; every loop is guaranteed to make progress.
- **`wyrd parse`** — human outline (module + one line per item) and `--json` tree,
  exit-code-on-diagnostics. Added `mut` keyword + `TokenKind::glyph()` (for
  "insert `X`" repairs) to `token.rs`.

**Newline-insensitivity, by design.** The lexer discards newlines, and the grammar
has no statement terminator — this works because Wyrd has no application-by-
juxtaposition, so `expr expr` always ends the first expression. An adversarial
reviewer flagged this as "statements silently merge"; an independent verifier
**refuted** it (it is the intended, correct parse). Recorded here so it isn't
re-litigated.

**Hardened via adversarial review.** Ran a 4-lens multi-agent review (precedence,
termination/recovery, grammar faithfulness, AST/serde), each finding
independently verified by a skeptic. Two lenses were clean. Two real defects found
and **fixed**:

1. **(high) Unbounded recursion → stack overflow.** The recursive-descent + Pratt
   parser had no depth guard; ~1000 nested `(`/`[`/`!`/`&` (or generic-type args)
   would abort the process with a stack overflow — a fatal, uncatchable crash that
   violates the "parser terminates on all inputs" invariant. **Fix:** a `MAX_DEPTH`
   (256) guard on `expr_bp`/`type_`/`pattern`; past it, `trip_depth()` emits one
   `W0102` and fast-forwards to EOF so the parser unwinds quietly. Regression test
   feeds 20,000-deep nesting of each cycle and asserts graceful termination.
2. **(low) Wrong statement span.** A non-tail expression statement's `Stmt::Expr.span`
   used `prev_span()` (last token only) instead of `join(start, prev_span())`.
   **Fix:** capture `stmt_start` before parsing. Regression test asserts the span
   covers the whole statement.

**How it was verified (concrete evidence):**

- `cargo test --all` → **39 passed, 0 failed** (was 21 at M0; +18 for M1: 12 parser
  integration + 2 hardening regression + parser support, +4 cli).
- `cargo clippy --all-targets -- -D warnings` → clean; `cargo fmt --all --check` → clean.
- `wyrd parse --json examples/forecast.wy` → `forecast.core`, 7 items, 0 diagnostics,
  exit 0. Truncated file → `error[W0100]: expected }` + `repair: insert }`, exit 1.

**Gotchas for the next session:**

- **Name erasure is not done yet.** The AST preserves local names; M2 (canonical form
  + content-addressed definitions) is where renaming a local must stop changing a
  definition's hash (§6.2). Don't assume hash-stability across renames until then.
- `TokenKind::label()` and the internal serde tags are a **stable `--json` surface** —
  add, don't rename.
- The depth guard trades completeness past 256 nesting levels for stack safety; if a
  legitimate program ever hits it, raise `MAX_DEPTH` (it's one const) rather than
  removing the guard.

---

## M0 — Skeleton & it runs  ·  built 2026-07-24  ·  ✓ verified

Stood up the project from the foundational design (v0.2). It is a **Rust Cargo
workspace** — the stack the design mandates (§16.2) — split by component boundary
(see [ADR-0002](docs/adr/0002-rust-cargo-workspace.md)). M0 delivers the front of the
compiler pipeline (§16.2) end-to-end behind the agent-first `wyrd` CLI.

**What shipped:**

- **`wyrd-store`** — `ContentHash`, the content-addressed store primitive (BLAKE3 of
  canonical bytes), the root of "code as durable artifact" (§6.2). Full 64-char hex,
  `7f3a91…` short form for human output, ordered/hashable for use as a map key.
- **`wyrd-syntax`** — an **error-recovering** lexer over a real slice of the surface
  syntax (§9.9): keywords, identifiers, int/float/string literals with escapes,
  multi-char operators (`->`, `::`, `++`, `???` holes, `@` labels), `//` comments, and
  byte-offset spans. Diagnostics are **structured values first, prose second** (§6.3)
  with a versioned code registry (`W0001` unexpected char, `W0002` unterminated
  string) and — per the **repair law** — a machine-applicable repair on each.
- **`wyrd-cli`** — the `wyrd` binary: `version`, `hash <file>`, `tokens <file>`, each
  with a schema-tagged `--json` face (`wyrd.<cmd>.v0`), because the toolchain is an API
  for agents first (§16.5). Command logic lives in the library (testable); `main.rs`
  is a thin wrapper that maps error diagnostics to a non-zero exit code so an agent
  loop can branch on it.
- **`examples/forecast.wy`** — the canonical north-star program from §9.9, kept as the
  standing end-to-end fixture. It lexes with zero diagnostics.
- **Hygiene:** Apache-2.0 `LICENSE` + `NOTICE` (design §19.2 mandates Apache-2.0, not
  the template's MIT — the patent grant matters and the substrate must be
  vendor-neutral); `.gitignore`/`.gitattributes` (Cargo.lock committed for
  reproducible builds, §16.1); pinned `rust-toolchain.toml`; GitHub Actions CI
  (fmt + clippy `-D warnings` + test); `.claude/launch.json` for the `/run` skill.

**Key decisions:**

- **Workspace, not a single crate**, so components version and are reasoned about
  independently along the design's strata/service boundaries — but crates are added
  *per phase*, not scaffolded empty ahead of time.
- **`unsafe_code = "forbid"`** workspace-wide; FFI's later need for `unsafe` (§12) will
  go behind a dedicated wrapper crate that lifts the lint locally and carries declared
  obligations — a deliberate, auditable exception.
- **CLI logic in the library** returning strings, so it's unit- and integration-
  testable without spawning a process (the one integration test that *does* spawn the
  binary uses `CARGO_BIN_EXE_wyrd`, needing no extra dependency).
- Adopted the existing `docs/` foundational suite as the source of truth rather than
  duplicating 114 KB into `DESIGN.md`; `DESIGN.md` is a build-facing orientation that
  points into it by section.

**How it was verified (concrete evidence):**

- `cargo build --all` → clean.
- `cargo test --all` → **21 passed, 0 failed** (5 store + 9 lexer + 4 cli-lib +
  3 cli-integration).
- `cargo clippy --all-targets -- -D warnings` → clean (fixed `format_push_string` and
  `items_after_statements` during bring-up).
- `cargo fmt --all --check` → clean.
- Ran the binary: `wyrd version` prints version + phase; `wyrd hash
  examples/forecast.wy` → `d4b1c3…` (1135 bytes); `wyrd tokens examples/forecast.wy`
  → correct token stream with line:col; feeding `` ` `` yields `W0001` with a
  "remove this character" repair and **exit code 1**.

**Gotchas for the next session:**

- Integration tests reference the example via `concat!(env!("CARGO_MANIFEST_DIR"),
  "/../../examples/forecast.wy")` so they're cwd-independent — keep that path if the
  example moves.
- The lexer is intentionally permissive (recovery over rejection). M1's parser inherits
  the same stance: emit diagnostics with repairs and keep going, don't bail.
- `TokenKind::label()` strings are used in `--json` and tests — treat them as a stable
  surface; add new labels, don't rename existing ones.

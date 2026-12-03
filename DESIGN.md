# Wyrd + Weft — Design

> **Wyrd** is the language machines write and humans trust; **Weft** is the loom it
> runs on.

**This file is the build-facing orientation.** The authoritative, exhaustive spec is
the foundational design document:
[`docs/Wyrd_Weft_Foundational_Design_v0_2.md`](docs/Wyrd_Weft_Foundational_Design_v0_2.md)
(currently **v0.2**). When this file and the foundational document disagree, the
**foundational document wins** — fix this file. Section references below (§N) point
into it. `ROADMAP.md` turns this into a build order and records what has shipped.

> **How to use these docs.** Read this file to orient, then read the foundational
> document's §1–§2 (thesis and governing law) and §17 (phases) before building.
> Section 4 below maps each crate to the design boundary it implements.

---

## 1. Vision & outcomes

For seventy years, languages assumed a human writes the code. By 2026 a large and
growing share of production code is drafted by models. The bottleneck is shifting
from *writing* code to *trusting* code — trusting that a machine-written function
does what its spec says, touches only what it was permitted to touch, and can be
audited afterward. Sandboxes contain blast radius but cannot express *"this function
may read these three files, spend five dollars, and its output carries taint from a
private source."* Only language semantics can (§1.1).

**Wyrd's claim:** trust for machine-authored code is a **language and runtime
problem** (§1.2). A Wyrd program is:

- **Legible by construction** — one canonical form per construct; definitions stored
  by content hash; authorship (which model, which instruction) recorded in the
  artifact (§6).
- **Bounded by construction** — what code *can attempt* is in its type (effects);
  what an execution *may do* is limited by explicit, attenuable, metered, revocable
  grants (capabilities); what data *may flow where* is governed by labels and policy
  (§9, §11).
- **Answerable by construction** — every external interaction is journaled; the same
  journal yields audit, replay, and durable resumption (§13).

**What "done and good" looks like** is one end-to-end demonstration nothing does
today (§1.5, Appendix A): an agent submits a patch; the compiler **rejects** it for
exceeding its caller's capability; the agent revises **from the diagnostic alone**;
the accepted patch carries discharged obligations and a full authorship record; it
runs, every interaction journaled; on another machine `wyrd replay` reproduces the
run exactly and `wyrd why` answers the full causal chain for any output. (Since M12,
`why` answers at run level — everything that could have contributed, an upper bound;
which bytes actually flowed into an output needs labels, Phase 4.)

> **The line that defines the discipline (§1.3):** Wyrd guarantees machine-written
> code is **bounded, auditable, and replayable**. It does **not** guarantee it is
> **correct.** Correctness of intent stays a human judgment. Everything Wyrd promises
> is something a compiler or a broker can *decide*.

## 2. Scope & non-goals

**In scope (the language + runtime):** a small proved kernel (values, ownership,
one-shot algebraic effects, capabilities, principals); elaborated static checkers
(contracts, shapes, labels, policy); a runtime (Weft) providing an artifact store,
journal, capability broker, and replay engine; an agent-first toolchain; a measured
learnability program.

**The wedge, in order (§2.4):** **capabilities lead**, effects ship with them,
everything else layers on top. Within trust, capabilities are the sharpest,
most-learnable, most-purchasable mechanism.

**Non-goals (explicitly out — §4):**

1. Not a Python replacement — interoperate, don't demand loyalty.
2. Not a kernel-performance contender at launch — import and orchestrate Mojo/Triton/
   XLA outputs; native tensor codegen arrives late and honestly.
3. Not English-as-programming — NL is an interface and a spec medium; the substrate is
   precise, typed, canonical, testable.
4. Not an agent framework — provide the primitives frameworks are made of.
5. Not a bootable OS (initially); not a blockchain; not a compliance product; not a
   correctness oracle; not baking in today's AI fashions.

**Beside the verification tools.** Weft is the layer that seals agent runs and makes them
replayable for a family of verification tools, each taking one part of the
chip-verification method: gatecheck's regression gates, Kinescope's exact replay,
Manifold's coverage, Congruent's equivalence proofs, and Toroid's formal checks. Kinescope
records too, so the boundary is fixed. Kinescope records what a Python program said and
heard, byte for byte. Weft records what a run was allowed to do and did, in a chain anyone
can check, and cites the other tools' evidence by its hash (M31.6). Neither takes over the
other's job. The milestones are in
[ROADMAP](ROADMAP.md#weft-in-the-toolkit-alongside-phase-4).

## 3. Constraints (the non-negotiables)

Lifted from §2–§4 and §8. These override convenience; a change that touches one must
be **surfaced, not done silently**.

- **The Checkable Surface Law (§2.2).** Every feature is scored *decidable /
  learnable / purchasable* before admission. Low on decidable → runtime enforcement
  or library, never a static promise.
- **The four-stratum rule (§8.1).** Nothing above the kernel may extend the
  metatheory. Every construct above Stratum 0 must **elaborate** into Stratum 0. A new
  kernel primitive requires a metatheory amendment — it is a constitutional change.
- **The repair law (§6.3).** Every rejection carries a machine-applicable repair.
- **The honesty requirement (§11.1, §13.7).** Report obligation *classes* and *grades*
  (`structural: total; arithmetic: 2 solver; deep: 1 property-tested`), never
  "3/3 proved". Guarantees are stated at their true granularity — never blur the
  SDK's process-level guarantees with the language's expression-level ones (§5.2,
  §15.4).
- **No ambient authority (§9.4).** No global filesystem, network, or clock in library
  code. Authority arrives as capability arguments.
- **Neutrality (§19.2).** No model/chip/cloud vendor may own the substrate.

## 4. Architecture & approach

Four strata, one hard rule — *strata above the kernel may not extend the metatheory*
(§8):

```
Stratum 3  Libraries & dialects — autodiff, inference, search, agents, tensors  (§14)
Stratum 2  Weft runtime services — journal, broker, artifact store, replay,      (§13,
           scheduler, durable execution, actors                                   §15)
Stratum 1  Elaborated checkers — contracts, shapes, labels, policy               (§11)
           (surface syntax + checker + elaboration into Stratum 0; no new metatheory)
Stratum 0  THE KERNEL (proved) — values/ADTs, ownership/affine resources,        (§9,
           one-shot algebraic effects + handlers, capabilities, principals        §10)
```

**Effects and capabilities interlock (§9.4):** effects say *this code may attempt
category X* (static, per expression); capabilities say *this execution may actually
do X, this much, to these targets* (dynamic, brokered). Neither alone suffices.

**The compiler pipeline (§16.2):**

```
source (.wy)
  → lex → parse → canonical AST (hashable, name-erased)
  → name resolution against the content-addressed store
  → typed HIR → effect + capability checking (Stratum 0)
              ; contract / shape / label elaboration (Stratum 1)
  → ownership & affinity checking → Wyrd MIR
  → interpret (bring-up) | Cranelift native/JIT | Wasm component
```

**Repository layout — a Cargo workspace split by component boundary** (see
[ADR-0002](docs/adr/0002-rust-cargo-workspace.md)). Crates are added phase by phase,
never created empty ahead of their phase.

```
crates/
  wyrd-store/    content addressing (BLAKE3), principals and their
                 hash-bound lineage, the authorship log                  → §6.2, §6.5, §9.5
  wyrd-syntax/   lexer, parser, AST, canonical form, name erasure,
                 structured diagnostics (repair law)                    → §6, §9.9, §16.2
  wyrd-check/    name resolution, effect inference, capability possession,
                 body rules, grant-context elaboration, the obligation
                 report; the prelude's signatures and other languages'
                 habits as data                                          → §6.3, §9.3, §9.4, §11.1
  wyrd-eval/     tree-walking interpreter: one-shot handlers, the
                 capability broker, grants, the `Host` interface, the
                 prelude's implementations, the toolchain as pure
                 functions (`wyrd.check`, `wyrd.run`, `wyrd.hash`).
                 Performs no I/O itself                                   → §9.3, §9.4, §13, §16.5
  weft-host/     the real world behind a run: confined files, HTTP,
                 model calls, environment, clock and waits, and the
                 credentials the operator holds. The one crate that does
                 I/O for a program                                        → §9.4, §12, §15.1
  weft-journal/  the journal: a recording host, a replaying host, a
                 previewing host and an executing one, a resuming host,
                 the hash chain and its reader                            → §13.2–§13.5
  weft-component/ the pure crates as a WebAssembly component: built for
                 wasm32, it imports the world a run reaches and nothing
                 else (`weft.wit`); natively, the same run as a library    → §15.3
  weft-wasmtime/ runs that component under Wasmtime, answering each
                 import with a `Host`                                     → §15.3
  libweft/       Weft embedded in a process: a session holds a process's
                 calls to its grants and journals them; `wyrd session`
                 serves one over JSON lines (`wyrd.session.v0`)            → §9.6, §15.3, §15.4
  wyrd-bench/    WyrdBench: repair coverage and convergence (G9)         → §7.1, §18
  wyrd-cli/      the `wyrd` binary — agent-first, --json everywhere       → §16.5
  reeve/         Reeve: a planner, a tool library, warrants, approvals,
                 preview and execute, over the `wyrd` toolchain in-process
                 (docs/reeve.md, ADR-0015)
examples/
  forecast.wy    the canonical north-star program (§9.9)
  wordfreq.wy    a complete program: loops, a map, records, sorting
  report.wy      reads under one granted directory, writes under another
  fetch.wy       an HTTP GET of a URL the operator names
  broker.wy      a narrowed capability, refused past its limit
  delegate.wy    a person hands part of a job to an agent; the record shows who
  triage.wy      issue reports sorted by a model, within budgets, its
                 answers held to a shape
  issues.wy      a capability the module declares, implemented over a `Net`
                 and narrowed to one repository
  actors.wy      a supervised pool: a reader, two workers, a tally, and a
                 worker restarted after it fails
  evidence/      a gatecheck report and a Kinescope bundle from one live run,
                 and cite.py, which cites both from a session (ADR-0038)
bench/           G1: learnability.wy measures it, with its suite and card; results/
                 holds the six published runs                             → §7.1, §18
  gatecheck/     WyrdBench's authoring tasks as a gatecheck suite on several
                 models, judged by G1's own code, recorded with Kinescope
                 (ADR-0039)
docs/            the foundational design suite + ADRs
  spec/          journal.md: the journal format, a draft until 1.0 (ADR-0040) → §19.1
conformance/
  journal/       journals and ledgers with the verdict each must get, and BLAKE3
                 known answers, held to what Weft writes                  → §19.1
sdk/python/      the Python SDK (`wyrd-weft`), standard library only; its wheels
                 carry `wyrd` (scripts/package.py wheel, ADR-0037); weft.journal
                 checks a journal from the specification alone (ADR-0040) → §5.3, §15.4
```

**Statement boundaries.** Statements need no terminator, so two rules settle where
one ends, and both exist to stop a line from silently gluing onto the one above:

1. A `(` that begins a line begins a new statement; it never calls the value on the
   previous line.
2. A block-like expression (`if`, `match`, `while`, `for`, `handle`, a block) that
   begins a statement ends it — unless the next token can only continue an
   expression (`.`, `?`, or an infix operator other than `-` and `&&`). So a loop
   followed by a line `-1` is two statements, while `match x { … } + 1` is one.

The canonical printer parenthesizes the one shape these rules would change
(`(if c { 1 } else { 2 }) - 1` as a statement), so `fmt` never alters meaning. These
rules also make every repair safe to splice: inserting or deleting a statement cannot
merge its neighbours.

## 5. Tech stack & key decisions

The stack is fixed by the foundational design (§16.2). Versions are **pinned** in the
root `Cargo.toml`; `Cargo.lock` is committed; the toolchain is pinned in
`rust-toolchain.toml`. Verify current library APIs against docs, not memory.

| Layer | Choice | Why |
|---|---|---|
| Language | **Rust** (edition 2021, pinned 1.96) | Mandated (§16.2): ownership discipline, no-GC embeddable runtime, mature FFI. |
| CLI | **clap 4** (derive) | The toolchain is an API for agents first (§16.5); derive keeps the surface declarative. |
| Hashing | **blake3 1.x** | Content addressing (§6.2); the journal's chain and its payload references (§13.4, [ADR-0005](docs/adr/0005-journal-format.md)). Its keyed mode names a payload that carried a label, and its key derivation makes the keys that name and seal ([ADR-0044](docs/adr/0044-sealed-payloads-and-erasure.md)). |
| Sealing | **ring 0.17** (ChaCha20-Poly1305, random bytes), **base64**, **zeroize** | A labeled payload is encrypted in the journal under a key kept apart from it (§13.4). All three were already in the lock file through the HTTPS client. Only `weft-host` links the cipher: the pure crates are lent it ([ADR-0044](docs/adr/0044-sealed-payloads-and-erasure.md)). |
| Serialization | **serde + serde_json 1.x** | Every subcommand's `--json` face has a versioned schema (§16.5). |
| Errors | **thiserror 2** (libs), **anyhow 1** (CLI) | Structured library errors; ergonomic top-level handling. |
| HTTP | **ureq 3.5** with **rustls** and bundled roots | Blocking, to match direct mode (§9.6); no system OpenSSL, so builds are the same on every platform. Used only by `weft-host`, one request at a time ([ADR-0004](docs/adr/0004-host-boundary-and-http-client.md)). |
| Codegen (later) | **Cranelift** before LLVM (§16.2) | Fast bring-up; native codegen moved *early* (§17) because interpretation is bring-up only. |
| Sandboxing (later) | **wasmtime** components (§15.1, §16.4) | Portable capability-gated plugin target. |
| Python bridge (later) | **PyO3-class** (§16.4) | SDK-first adoption (§5.3). |

Notable decisions recorded as ADRs under [`docs/adr/`](docs/adr/).

## 6. Data & domain model

The load-bearing data structures, all rooted in content addressing:

- **`ContentHash`** (`wyrd-store`) — BLAKE3 of canonical bytes. Identity *is* content
  (§6.2): two definitions are equal iff their hashes are equal. The root of exact
  dependency identity, free incremental caching, in-flight version pinning, and
  per-definition authorship provenance.
- **`Token` / `Span`** (`wyrd-syntax`) — byte-offset spans (diagnostics reference spans
  by hash and offset, §6.3); line/column derived only for rendering.
- **`Diagnostic` / `Repair`** (`wyrd-syntax`) — diagnostics are **structured values
  first, prose second** (§6.3). Stable codes are a compatibility surface, versioned
  like an ABI (§19.1). Every rejection that has a mechanical fix carries a `Repair`. A
  runtime error is one too: a code (`W30xx`, or `W21xx` for authority refused at run
  time), its span, and a repair the runtime names from the value it was handed where
  one can be named — a map's method for `insert`, `sorted` for `sort` on a temporary,
  `.unwrap()`, `.unwrap_or(…)`, or `?` for an `Option` where its contents were meant
  ([ADR-0009](docs/adr/0009-runtime-errors-as-diagnostics.md)). Where no edit is
  certain, none is offered: a wrong repair costs more than none.
- **The AST and canonical form** (`wyrd-syntax`) — one canonical rendering per tree
  (§6.1); a definition's hash is taken over its tree with locals erased to `#N`
  placeholders, so renaming a local never changes it (§6.2).
- **Effect rows** (`wyrd-check`) — sorted sets of effect paths, inferred to a least
  fixpoint and checked against declared `uses` rows (§9.3). A body is charged with
  what it performs itself — ambient operations such as `io.print(…)`, and capability
  operations, whose effects are the ones the capability declares — plus the rows of the
  functions it calls *and of the functions it refers to as values*. Every function
  value starts as a reference to a named function, so charging the reference charges
  the value wherever it is later called; that is what makes the entry point's row an
  upper bound on everything a run does, without row variables. The interpreter holds a
  run to that bound for ambient effects, stopping it rather than letting the row
  understate it. One blind spot remains: a capability operation whose receiver's type
  the tree does not reveal, when a built-in method shares its name (`get`). The broker
  still enforces that operation's authority at runtime (§9.4).
- **Function literals** — `fn(x) { x * 2 }`, written the way a function's type is.
  A literal closes over the *values* of the locals it mentions, taken when it is made
  (value semantics, §9.2), so later writes are not seen by it and it cannot write to
  them; a write to a captured binding is rejected. Where the literal is run for each
  item and its results dropped — `xs.map(fn(x) { sum += x })` as a statement — the
  repair is the `for` loop that was meant; elsewhere it makes the literal's copy
  explicit, and the message says to give the new value back instead. Its effects are
  charged where it is made, the same rule as a
  reference to a named function. `break`, `continue`, and the handler-arm rules stop
  at its edge, since it is a function of its own, and `return` inside it returns from
  it. A literal may declare parameter types, `-> T`, and a `uses` row, each checked as
  a named function's is. At runtime a literal is a value naming its definition plus the
  snapshot.
- **Name resolution** (`wyrd-check`) — every name a body uses resolves to a local, a
  module item, a name a `use` imports, a built-in, or a prelude namespace; otherwise it
  is `W0207`, and an unknown member of a namespace or enum is `W0209`. A name is
  offered as a repair only if it is close to the one written and takes the arguments
  the call gives: a guess that checks and means something else costs more than none.
- **Types, gradually** (`wyrd-check`, [ADR-0010](docs/adr/0010-gradual-static-types.md))
  — the checker types every expression it can from what the program states: a literal,
  a declared parameter or result, a struct's fields, a prelude signature. It reports
  only what those types make certain to fail when it runs, or what contradicts a type
  the program declares, each with the edit that fixes it where one can be named: an
  `Option` or `Result` where its contents were meant (`W0212`), an operator on types
  it does not take (`W0213`), a value where another type is declared (`W0214`), a
  condition that is not a `Bool` (`W0215`), a `for` over what cannot be walked
  (`W0216`), the wrong number of arguments (`W0217`), a field its owner lacks
  (`W0218`), an in-place method on a value nothing holds (`W0219`), and a method the
  receiver's type does not have (`W0208`). What the program does not state has the
  unknown type, which is never an error: the interpreter checks every operation as it
  runs, as it always has. A function's declared signature is all its callers know, a
  `var` has the type every assignment to it agrees on, and no check is inserted where
  an unknown value meets a declared type — so there is no soundness claim, and
  `wyrd check` reports how many expressions it typed as a count, not a proof (§11.1).
  The prelude's types are data: each row carries its signature as text, held to the
  interpreter by a test that calls every method and compares what it gives back.
  Types are erased; nothing elaborates differently for them (§8.1).
- **Other languages' habits** — data, like the prelude: a table of names other
  languages use for Wyrd's (`print` → `io.print`, `null` → `None`, `len(xs)` →
  `xs.len()`, `.length()` → `.len()`, `int_to_str(n)` → `n.to_str()`, `tail(xs)` →
  `xs.skip(1)`) drives the resolver's repairs, and the parser reads `let mut`, `::`,
  map literals, `import`, `;`, `xs[i]` (`xs.get(i).unwrap()`, or `xs.set(i, v)` when
  assigned to), Rust's ranges (`a..b` as `range(a, b)`, `a..=b` as `range(a, b + 1)`),
  `handle e with { … }`, Koka's `handle e with random { next_int(n) -> … }` (each arm
  naming its effect), and a `match` by list patterns (`[]`, `[x, ..rest]`, or `Nil` and
  `Cons(x, rest)` where the module declares neither: the `is_empty` and `len` tests
  they stand for, where the arms cover every length) as the Wyrd form they mean
  (`W0104`), so each habit is one diagnostic with one exact repair rather than a
  cascade. A body written `= expr` is not a habit but a body: the same tree as
  `{ expr }`, which the formatter writes (ADR-0014). Nor is `=>` where it stands for
  Wyrd's own arrow — a `match` or `handle` arm's, and a `fn` literal's before its body
  (`fn(x) => x * 2`): one arrow, which the formatter writes `->` or as the block
  (ADR-0016); JavaScript's `x => …`, which has no `fn`, is still a habit. An operator with nothing
  after it is reported once, with its removal as the repair, rather than taking the
  next item for its operand. A tree with only such habits in it is whole, so it is
  checked in the same pass: a model hears about `let mut` and a misnamed method in one
  round, not two.
  The type checker answers three more from the receiver's type: a capability's
  operation by another name (`fs.read_file` is `read`), a fold over a list, rewritten as
  the `var` and `for` it means, and a method given what another language's takes
  (`m.get(k, 0)` on a map is `get_or`; on a value whose type it cannot see, the
  runtime names the same repair). A repair of several lines is written at the depth of what
  it replaces.
- **Capability values** (`wyrd-eval`) — handles only; the authority itself lives in
  the broker, which enforces attenuation, metering, and revocation (§9.4). Every check
  walks from the capability to its root, and an operation goes ahead only if every
  capability on that chain admits it, so a derived capability can never reach past
  what it was derived from.
- **Grants** — what the operator gives a run: `net=<host>`, `fs=<path>`,
  `fs.read=<path>`, `fs.write=<path>`, `model=<provider>/<id>`; and what narrows it
  before the program holds it: `net.methods=…`, `net.requests=<n>`, budgets on a
  `Model`, and, for a capability the module declares, `<Capability>.<parameter>=<value>`
  and a budget of operations, `<Capability>.uses=<n>`.
  The prelude declares
  three capabilities, `Fs`, `Net`, and `Model`, and the runtime mints one only from a
  grant, as the limit on a root in the
  broker. Nothing is granted by default: an entry point with a parameter of a
  capability no grant supplies is refused before it runs (`W2108`). A capability a
  module declares itself is an interface — the broker governs it, a handler implements
  it — and needs no grant, because it reaches the world only through a handler that
  holds real capabilities of its own.
- **The host** — `wyrd_eval::Host` is the only way a run reaches the world: one method
  per external interaction, called after the broker has authorized it. The interpreter
  owns no file handle, socket, clock, or environment; `weft-host` implements the
  interface for the real world, and a run given no host can reach nothing. It is the
  interface the journal records and replay answers (§13.2;
  [ADR-0004](docs/adr/0004-host-boundary-and-http-client.md)). Before each call the
  interpreter tells the host on whose authority it is made — the capability operation,
  its target, and the capability's lineage back to its grant — and after each call asks
  whether to stop. A credential the operator names with `--credential` is attached by
  the real host beneath the recorder, so neither the program nor its journal ever holds
  it ([ADR-0007](docs/adr/0007-credentials-held-by-the-host.md)).
- **Narrowing by what an operation is given** (`wyrd-eval`;
  [ADR-0012](docs/adr/0012-narrowing-by-argument.md)) — a `Net` is narrowed by method
  (`net.narrow(methods: ["GET"])`), checked before the host on every hop; a capability a
  module declares is narrowed by argument (`issues.narrow(repo: "satchel/wyrd")`),
  checked before any handler is asked. Arguments are compared exactly — text, whole
  numbers, and `Bool`s, each as what it is — an operation that does not take the
  parameter is refused, and on a narrowed capability an argument has to be in its
  parameter's place, so that what the broker judges by name is what a handler's arm
  receives by position. The operator's narrowing flags are the same derivations, made
  by the runtime before the program holds anything and marked as the operator's, so a
  refusal names the flag; one that narrows nothing stops the run before it starts
  (`W2112`). A refusal carries the limit that refused as data.
- **Model calls** (`wyrd-eval`, `weft-host`;
  [ADR-0011](docs/adr/0011-model-calls-as-a-capability.md)) — a `Model` is a capability
  like the other two, and `model.complete` and `model.extract` perform `io.model`, so a
  row shows which functions ask a model anything. A model is granted by its exact id.
  A call names no model: it goes to the one every limit on its capability's chain
  names, so which model is part of the capability's lineage and a program chooses only
  by narrowing. Budgets of calls, tokens, and money are held before a call, against the
  most it could take — a token a byte for what it sends, and all the output it allows —
  and charged after it with what the service says it used; what a model costs is the
  operator's to state, and a budget in dollars on a model with no price refuses. The
  request offers no tools. `extract` reads the answer against a shape the program
  wrote, as data, and keeps exactly the fields it asked for. Each call is one
  interaction: the journal holds the prompt, the answer, the tokens, and the cost, and
  replay answers from it without asking anyone. The key is a credential the host
  attaches, like any other.
- **The journal** (`weft-journal`) — one file per run, one record per line: a BLAKE3
  link over the previous link and the record's bytes as written, then the record as
  JSON. A `run` header (definition hashes, grants, environment names, seed, clock
  policy, working directory); one `event` per external interaction (operation,
  provenance, arguments, result); `blob` records holding each payload once, by hash,
  before anything refers to it; and an `end`. Events reference payloads by hash, which
  is T0's shape (§13.4); the blobs are what let replay run with nothing but the file.
  Secret payloads — `--env` values and the headers a program sends — are marked, and
  nothing that displays a journal prints them or their hashes. Only what cannot be
  re-derived is recorded (§13.2): the seed and virtual clock are in the header, and
  where a path points as written is recomputed
  ([ADR-0005](docs/adr/0005-journal-format.md)). The format is specified in
  [`docs/spec/journal.md`](docs/spec/journal.md), with the 28 rules a reader checks, and a
  second reader in the Python SDK is held to Weft's on a conformance corpus
  ([ADR-0040](docs/adr/0040-the-journal-format-written-down.md)). Each event also names the principal it
  was done as, and replay holds a run to it. It names, too, the calls that led to it and
  the definitions that ran since the event before; replay ignores both, and `wyrd why`
  unions them into the answer for any output — the code that ran before it, each
  definition's author from the store, the observations before it, and the capability's
  lineage (§1.5 beat 5, at run level: an upper bound until labels arrive in Phase 4).
- **The T0 ledger** (`weft-journal`, `wyrd-cli/src/ledger.rs`;
  [ADR-0029](docs/adr/0029-the-t0-ledger.md)) — every `wyrd run` writes one unless told
  not to, to `.wyrd/ledger/run-<n>.wyl`: the journal's header and events with every
  payload named by its hash and none written, and a secret payload by nothing. It is
  §13.3's always-on tier: enough for `wyrd why`, which with no journal named asks the
  ledgers for the run whose write a file holds now, and not enough to replay. It sits
  beneath every other host, so a preview's acts are not in it, except for an execution,
  where it sits above `Execute` as the execution's journal would. What ran before an
  operation that never reaches it is carried to the next that does. It reaches the disk
  before and after an act or a model call, and at the end; an act is not made unless what
  led to it is written.
- **Sealed payloads and erasure** (`weft-journal/src/seal.rs`, `weft-host/src/seal.rs`,
  `wyrd-cli/src/keys.rs`, §13.4;
  [ADR-0044](docs/adr/0044-sealed-payloads-and-erasure.md)) — a recorded run that has a
  payload carrying a label to write down makes one random key, and keeps it in a file
  apart from the record (`.wyrd/keys/<id>.key`, or beneath `--keys <dir>`) before
  anything is sealed under it. The journal holds each such payload encrypted, in a
  `sealed` record (ChaCha20-Poly1305, the nonce taken from the payload's name), and the
  journal and the ledger both refer to it by a BLAKE3 hash keyed with a key derived from
  the run's. One table, in the specification, says which side of which operation is
  sealed, and the recorder and the reader share it. A record names its key by an id in a
  `key` record and never holds it. A verdict takes no key, so the chain and every
  record's form still verify once the key is gone; with the key, `journal verify` opens
  each payload and holds it to its name. `wyrd journal shred` destroys the key file and
  appends a `tombstone`: who destroyed it, when, under what authority, and what was
  sealed. A replay without the key stops at the first sealed payload and says so. A run
  that records nothing labeled makes no key, and its record is byte for byte what it was.
- **Preview and execute** (`weft-journal`;
  [ADR-0013](docs/adr/0013-preview-and-execute.md)) — two more hosts. `Preview` passes a
  run's observations to the world and records its acts — writes, and requests other
  than GET — without performing them, answering each as though it had succeeded; its
  journal says it is a preview and marks what was not made. `Execute` runs the program
  again with every observation answered from that journal, and passes an act on only
  when it is the next interaction recorded: the same operation, arguments by hash, and
  authority. The first that is not stops the run before it is made, so what is
  performed is a prefix of what was previewed. A model call is an observation: made in
  the preview, answered from it in the execution.
- **Durable runs** (`weft-journal`, `wyrd-cli`, §13.5;
  [ADR-0023](docs/adr/0023-durable-runs.md)) — a recording with two more promises.
  Before each act, an intent naming it reaches the disk, and every record is synced as
  it is written. A run killed anywhere leaves a journal that says what it did and which
  act, if any, was in flight. `wyrd durable resume` runs the source the journal holds,
  held to the definition hashes the run started with. A `Resume` host answers every
  recorded interaction from the journal, then goes on live, appending to the same chain.
  A write in doubt is made again. A request in doubt is sent again only on the
  operator's word (`--again`). A `durable fn` runs only this way (`W5001`): it is a
  requirement on how a run is made, and it adds nothing to the kernel. A step is an
  interaction, and a resume runs again from the start, with no checkpoints.
- **The WebAssembly component** (`weft-component`, `weft-wasmtime`, §15.3;
  [ADR-0024](docs/adr/0024-the-webassembly-component-target.md)) — the parser, checker,
  interpreter with its broker, and journal built for `wasm32-unknown-unknown`, a target
  with no system interface. The component's imports are exactly the world a run
  reaches: the `Host` trait's calls (`weft:run/host`) and the journal's sink and clock
  (`weft:run/journal`), which a test holds it to. It has one export, `run`, taking a JSON
  request and answering with the run's outcome as data. Wasmtime 49 runs it, and each
  import is answered by the real host, as it would be for a run made here. So what a run
  may do is still decided by the broker, inside, and its journal is the component's
  record, in the format a native run writes. `wyrd run --component` makes a run that
  way. For a Windows host, the broker reads paths written the Windows way by Windows
  rules (`winpath.rs`, held to the standard library by a differential test).
- **The obligation report** (`wyrd-check`, §11.1;
  [ADR-0026](docs/adr/0026-the-obligation-report.md)) — for each definition, each
  structural class (names, effects, capabilities, handlers, bodies, stated types,
  exhaustiveness) at its grade: `total`, `left to run time`, or `gradual`.
  The sites the checker leaves to the run are collected where it leaves them, as data
  beside the diagnostics (`Checked.held`), each with what holds it at run time. Contract
  clauses are sorted into arithmetic-shallow and deep by their syntax, and reported as
  stated. `wyrd verify` prints the report, and `wyrd admit` records each definition's
  line with the change. Affinity, shapes, and index bounds are listed as not in the
  language, and nothing is reported as proved.
- **Property tests for contracts** (`wyrd-eval`, §11.1's deep tier;
  [ADR-0028](docs/adr/0028-property-tests-for-contracts.md)) — `property.rs` runs each
  function that states a `requires` or an `ensures`, a body, and an empty effect row, on
  inputs generated from its parameters' declared types (seeded `SplitMix64`, one seed a
  function; sizes growing with the inputs drawn; edges one draw in twenty). The
  `requires` turns inputs away; the call is made in an interpreter with nothing granted
  and an empty effect bound; each `ensures` is checked with `result` bound. A broken
  `ensures`, a call that stops on an admitted input, or a clause that stops fails the
  contract, and the input is shrunk greedily to a smallest one that still fails. `wyrd
  test` reports it (`wyrd.test.v0`); `wyrd verify` and `wyrd admit` carry the result
  through `obligations::PropertyTest`, which the checker leaves for its caller to fill,
  since the checker runs nothing. No run evaluates a contract.
- **Exhaustiveness, holes in bodies, and a typed `let`** (`wyrd-check`, §9.1, §6.6;
  [ADR-0027](docs/adr/0027-exhaustiveness-and-typed-let.md)) — a `match` covers every
  value it can be given. The cases come from the type of what is matched where the
  checker knows it (a declared enum, `Option`, `Result`, `Bool`, `()`), and from the
  arms' patterns where it does not; nested patterns are held case by case
  (`exhaustive.rs`). A missing case is `W0221`, repaired with an arm for each, its body a
  hole; a pattern that can never match is `W0222` (a qualified case the enum lacks,
  `W0209`), repaired to the nearest case or by deleting the arm. A `match` whose cases
  the checker cannot list (an imported enum's) is a site left to the run, held by
  `W3008`. `???` is an expression: it checks against anything, a run that reaches it
  stops with `W3011`, and `wyrd holes` lists it with the case it stands for and the type
  a fill gives back. A `let` or `var` may declare its type, held as a parameter's is.
- **Actors and supervision** (`wyrd-eval`, §13.6;
  [ADR-0025](docs/adr/0025-actors-and-supervision.md)) — a service of the run, not a
  primitive. An actor is a name, a behavior (a function value called with its state and
  a message, giving back its next state), a state, and a supervision policy, all values.
  `Actor.spawn`, `.send`, `.run`, `.state`, and `.status` are one effect, `spawn`, whose
  default handler is the scheduler: one queue for the run, delivered one message at a
  time in the order sent, on the run's thread, so a run with actors is as deterministic
  as one without. A behavior's own failure goes to its supervisor, which restarts the
  actor from its first state (`Supervisor.restart`, or `Supervisor.backoff`, which waits
  on the run's clock and so is `clock`), stops it, or passes the failure to the actor
  that spawned it, and from the top to the run (`W3010`, with the failure's own place and
  repair). Refusals and the run's limits are not supervised. An actor holds what its
  behavior closed over and its messages carry, acts as the principal that spawned it,
  and is named in the provenance of everything it does.
- **Principals** (`wyrd-store`, §9.5) — `human:`, `service:`, `agent:`, or
  `model:name@version`, with the principal each was derived from; written root first,
  `human:satchel/agent:patchbot`. A principal's id is a BLAKE3 hash over its parent's
  id and its own link, so it commits to the whole lineage and a recorded chain that was
  edited no longer derives its id. A run's principal comes from `--as` and reaches the
  program as an entry-point parameter, as capabilities do; the program derives others
  and runs code `as` them. Delegation runs one way: code acts only as its own principal
  or a descendant, and only an ancestor revokes, taking the subtree with it.
- **Grant contexts** (`wyrd-check`, §9.4) — `grant { k: v } in { … }` is elaborated, not
  interpreted: each direct call of a module function in the block gets its missing
  trailing capability parameters from the context by name, each value bound once.
  `wyrd elaborate` prints the result, which is what runs. An `as` block suspends the
  context; a call there that would have used it is `W2109`, repaired by writing the
  argument out. No kernel primitive was added (§8.1).
- **Authorship** (`wyrd-store`, §6.5) — an append-only log, `wyrd.store.v0`, chained
  like the journal: `text` entries keep content by hash (a definition's canonical text,
  an instruction), and `admitted` entries record a definition's content hash, name,
  author chain, instruction hash, the verification classes checked and not checked, and
  what it replaced. `wyrd admit` writes it — before the module, so no change lands
  unrecorded — and `wyrd authors` reads it against what an entry point reaches
  ([ADR-0006](docs/adr/0006-principals-and-authorship.md)).
- **Paths and URLs are checked as what they are.** A path is held against the granted
  directories twice: as written, before the filesystem is consulted at all, and then
  as the operating system resolves it, links and `..` followed; the operation is
  performed on the resolved location. Between the two, an operation that will reach
  the world is held to the entry point's row, so one outside it asks the filesystem
  nothing, not even where its path leads. A URL is parsed once, strictly, into scheme,
  host, port, and target; the broker checks the host, and the client is given the URL
  rebuilt from those parts, so nothing reads it a second, different way. A redirect is
  a new request and is authorized as one.
- **Runtime values** (`wyrd-eval`) — value semantics throughout (§9.2): assigning or
  passing a value never lets two names see each other's writes. Strings and
  collections are shared behind reference counts and copied on first write, so passing
  a large list is O(1) and an unshared list grows in place. Maps iterate in key order,
  never hash order, so a run is reproducible (§16.1).
- **The prelude** — every built-in method and function is a row of data in
  `wyrd-check` (receiver, arity, whether it mutates); the interpreter implements
  exactly those rows, and a test fails the build if the two drift apart. The ambient
  effect operations (`io.print`, `random.next_int`, `clock.now`) are rows in the same
  place, each with the effect it performs, so the operations the checker charges and
  the ones the interpreter performs are one table. The two capabilities, `Fs` and
  `Net`, are rows there too — each operation with its arity and the effect it charges —
  as are the records `Response` and `RootCaps`. Nothing else in the prelude performs
  an effect: reaching the world stays the job of effects and capabilities.

**Design principle:** prefer data-driven representations — the effect vocabulary
(Appendix B), the diagnostic-code registry, and later the policy language are *data*,
not hardcoded control flow.

## 7. Open questions / risks

The foundational document keeps an honest risk register (§20) and 15 numbered targets
for adversarial review (§20.3). The ones that bear on early building:

- **Learnability cost (§7.5, §20.2.2).** The corpus program's price for a language
  with a *partial* correctness oracle is the largest unpriced item. Gated by G1,
  measured three times with `claude-opus-5-5`, **met** each time. The first (M13): 38
  of 38 WyrdBench tasks within five rounds, cold; the price showed in writing new code —
  cold, 1 of 12 authoring tasks right first time and 10 of 12 within five, the two
  failures runtime errors that carried no repair then; with a one-page card, 12 of 12
  first time. M13.5 repaired what it found, and the second: 49 of 49 within three
  rounds, cold, and 12 of 12 authoring tasks within five. M13.6 added static types,
  corrected five repairs that checked and were wrong, and made 52 of the suite's 69
  repair tasks converge only on what the program returns; the third: 69 of 69 in the
  first round, cold, and 12 of 12 authoring tasks within three
  ([results](bench/results/README.md)). Cold, no authoring task has yet been right first
  time: a model does not guess Wyrd, it is told. One model, one run each, a suite near
  its ceiling: the number is a floor to build on, not a settled question.
- **Grant-context ergonomics (§9.4, §20.3.1).** Whether scoped grant contexts stay
  convenient without leaking ambient authority is answerable only by writing real
  code. They exist now (M10), in the narrowest form that is still useful — trailing
  capability parameters of direct calls, by name, stopping at every `as` block — so
  the question can be asked of real programs, and the form widened only on evidence.
- **Second-class borrows (§9.2, G8).** May not survive contact with real programs; the
  region-scoped extension is designed but held until evidence demands it.
- **What confinement holds against.** File confinement is built for the program as
  adversary: it has no operation that makes a link or moves a directory, so it cannot
  change where a path leads between the check and the use. Another process racing it
  inside a granted directory is not defended against, and a hard link there is the
  file it links to. HTTPS is built in, but no test verifies a real certificate chain,
  because tests do not touch the public internet.
- **`RootCaps` is granted lazily.** An entry point that takes a capability by type is
  refused before it runs if the grant is missing. One that takes the design's
  `RootCaps` (§9.4) starts, and a capability in it that was not granted is refused at
  its first use: which of its fields a program will reach for is not decided
  statically.
- **What gradual types leave open.** The checker holds a declared type only where it
  can see both sides, and inserts no check where it cannot: a program that checks can
  still stop with a type error, which then carries its run-time code. A case a pattern
  names is held to the type of what is matched (ADR-0027), but a literal pattern is not,
  and a `match` on an imported enum's cases is left to the run; a struct literal missing a
  field, and a prelude method given the wrong number of arguments, are found by the
  run. An unknown method on a typed receiver is reported, with a repair only where one
  can be named. On an untyped receiver it is still the run's to find, and a capability
  operation there that shares a built-in's name remains the effect row's one blind
  spot.
- **What the journal proves, and what it costs.** A hash chain is tamper *evidence*:
  whoever can rewrite the file can rewrite the chain, and nothing signs a journal yet
  (§13.4 wants a runtime key; journal signing is Phase 4). The file holds
  the secrets replay needs, so it is as sensitive as they are; a secret a program puts
  in a URL, a body, or its output is recorded as ordinary text. Only a payload that
  carried a label when it was recorded is sealed
  ([ADR-0044](docs/adr/0044-sealed-payloads-and-erasure.md)): paths, URLs, the header,
  label names, sizes, times, and error messages stay in the clear, and a journal recorded
  before sealing keeps its labeled payloads in the clear. Erasure is the destruction of a
  key file, and nothing shows that no copy of the key is left: the tombstone is the
  operator's statement, unsigned like the rest of the record. A journal replays on
  the operating system that recorded it, and with the toolchain that recorded it: replay
  runs the program again, so a program whose computation a later interpreter answers
  differently — a harness that asks `wyrd.check` for the diagnostics it sends a model —
  asks different questions, and replay stops where it parts. A journal does not yet
  name the toolchain that wrote it. Recording costs about 8 µs per interaction
  with no I/O underneath and 16–24 µs alongside real I/O: +7.6% on HTTP over loopback
  and +23% on small local file reads, which misses G3's low-single-digit target for
  sub-millisecond local I/O. By arithmetic from the cost per interaction, not by
  measurement, it meets the target wherever an interaction takes a millisecond or more,
  as a model call or a remote API does. The T0 ledger every run writes
  ([ADR-0029](docs/adr/0029-the-t0-ledger.md)) is measured on Reeve's workload against the
  real GitHub API: 0.47 ms of a 2.37 s run, 0.020%, which meets G3. On the benchmark it
  costs 2.8–3.9 µs a call with no I/O underneath and +8.4% on 2 KiB local file reads, so
  sub-millisecond local I/O still misses; recording less (§18) is the lever there.
- **What a durable run promises, and what it costs (G4).** A durable step costs
  1.7–2.4 ms on one machine's disk, nearly all of it the sync of each record. The
  vendors' own figures, not measured beside these, are 1–2 ms for DBOS, about 50 ms for
  Temporal Cloud, and about 200 ms for AWS Step Functions, and here each interaction is a
  step. Nothing locks a journal, so two resumes of one at once are not prevented. A resume
  runs again from the start. Preview, execute, and sessions are not durable. A model
  call or a GET in flight at a kill is made again. Moving a run to new code
  (`wyrd durable migrate`, §13.5) is not built.
- **What a principal chain and an authorship record prove.** A chain is bound by
  hashes, not signed: it shows how a principal was derived, not that its root agreed,
  and an author is the operator's word, which the store keeps faithfully and does not
  verify. Signing both waits for the key custody that journal signing needs (Phase 4).
  Authorship exists only for what came in through `wyrd admit`; an edit made around it
  shows as not on the record rather than as anyone's. Reachability in `wyrd authors`
  follows names, so it can only over-count.
- **Comments stay beside the tree** ([ADR-0030](docs/adr/0030-comments-beside-the-tree.md)).
  The lexer reads none; `wyrd fmt` finds them in the gaps between tokens and weaves them
  back in as it prints, at its stops: before an item, a statement, or an arm, at the end
  of a block, and on the line of what a comment follows. The tree never holds one, so no
  hash and no diagnostic can see a comment. One inside an expression or a declaration
  moves to the nearest line the canonical form has, and none is dropped.
- **Editors** ([ADR-0031](docs/adr/0031-editor-support.md)) — `wyrd lsp`
  (`wyrd-cli/src/lsp.rs`) serves the Language Server Protocol by hand over `serde_json`,
  with no protocol library. It shows each document's diagnostics, computed as `wyrd
  check` computes them (`diagnostics_of`), and each repair as a quick fix. It also
  formats with `format_source` and outlines a module's items. Columns are UTF-16 code
  units. Hover shows a definition's signature and, for a function with no written row,
  the row the checker inferred. `editors/vscode` holds a grammar and a client with no
  dependencies ([ADR-0032](docs/adr/0032-the-vscode-client-and-hover.md)). The client
  frames the protocol by hand and is handed VS Code's API, so its test hands it a
  stand-in and plays the editor against the real server. The lexer's keywords are a
  table (`token::KEYWORDS`), which the grammar is held to by a test.
- **Policy is the operator's, beside the grants** ([ADR-0034](docs/adr/0034-policy.md),
  §11.4). A policy file is read with the language's own lexer, but a program holds no
  policy and cannot change one. `wyrd-check/src/policy.rs` holds the rule language and
  its fact table as data, and decides what a policy refuses given facts it is handed. It
  reads nothing itself. The run states its facts (`wyrd-eval/src/policy.rs`) and checks
  every effect that reaches the world against the `deny effect` rules, beside the entry
  row's check (`within_policy`), for the principal acting. A policy can only refuse. Its
  identity is its hash, over its canonical text. The journal's header carries each
  policy's text, so replay holds the run to the same rules, and has no `policies` field
  when there are none, so other journals keep their bytes.
- **Labels ride on values; the broker holds them at the sinks**
  ([ADR-0036](docs/adr/0036-labels-on-values.md), §11.3). A labeled value is wrapped
  once (`Value::Labeled`), and nothing else holds labels, so a run without them carries
  no wrapper anywhere. `wyrd-eval/src/labels.rs` holds the label set, the operator's
  places and rules, and the walk that takes labels off what an operation reads. Which
  prelude methods only move values is a table in the prelude (`prelude::MOVES`), since
  the checker reads it too. The interpreter peels labels off its
  operands and labels its results, and holds each sink (`Fs.write`, a `Net` request, a
  model call) to the clearances (`flow`) after the broker authorizes it and before the
  host is asked. Labels stay out of the metatheory (§10.3): the authority-safety theorem
  does not mention them, and nothing claims noninterference.
- **A label comes off by a capability's operation, and no other way**
  ([ADR-0041](docs/adr/0041-declassification.md), §11.3). `declassify(value, to: {…},
  using: d, reason: "…")` from `std.labels` is surface syntax: `wyrd-check/src/imports.rs`
  knows what the one standard module provides and rewrites the call into `d.declassify(…)`,
  the operation of the prelude capability `Declassify`, before a run and before the type
  walk. So nothing above the kernel gained a primitive (§8.1): the effect row counts it,
  the broker decides it (`Limit::Labels`, from `--grant declassify=<label>`), and the
  interpreter's `declassify_op` takes the labels off and tells the host
  (`Host::declassify`), which a recorder writes as an event and a replay holds a run to.
  The set of labels `{a, b}` is an expression the parser reads only among `declassify`'s
  arguments.
- **A bound is a statement the checker reads, and advice is not a rejection**
  ([ADR-0042](docs/adr/0042-labels-at-declared-boundaries.md), §11.3). A signature's
  `@ {labels}` is in the tree, the canonical text, and the hash, and the interpreter never
  looks at it, so nothing above the kernel gained a primitive (§8.1). Labels score low on
  static decidability (§2.2), so what the checker says of them is advice and the promise
  stays at the sinks. `wyrd-check/src/bounds.rs` walks each function with what the
  program declares (a field's labels, a bound's, a declassification's `to:`), moving
  labels as a run does, and reports a value that passes a bound as `W8004` with the edit
  that widens it. A module that states no bound is not walked. Advice has its own list,
  `Checked.advisories`, beside `diagnostics`: everything that asks whether a program
  checks reads the second, which holds rejections alone. Two tables are prelude data.
  The methods that move a value (`MOVES`) are read by the interpreter and the checker
  both, so the two cannot come to disagree. The operations that send data out of a run
  (`SINKS`) are what the checker's survey lists, and a test holds the list to what a run
  refuses, operation by operation. `wyrd-cli/src/reach.rs` is the
  audit's part: the checker's survey, the places the grants allow, and how each label
  stands at each under the `--clear` flags, compared as written.
- **A flow rule is policy's word on labels, held where the clearances are**
  ([ADR-0043](docs/adr/0043-flows-in-policy.md), §11.4). `deny flow` is a fourth kind of
  rule in the same files: the labels it denies, the kind of sink it covers, and the
  places it excepts. `wyrd-check/src/policy/flow.rs` reads it, writes its canonical form,
  and decides it. Where a sink is (a real path, a host, a model) is the run's to say, so
  deciding takes that as a question it asks (`Policies::refuse_flow`). The interpreter
  asks the flow rules inside `flow`, before the clearances (`within_flows`), for the
  principal acting, so a refusal for want of a clearance never offers a flag that a
  policy would then refuse. An exception is not a clearance, so a flow rule can only
  refuse, as every policy rule can. A place is read by one piece of code
  (`wyrd-check/src/place.rs`) for a `--label`, a `--clear`, and an exception. Nothing new
  is on the record: the rule is in its policy's canonical text, which a journal's header
  already holds. `wyrd-cli/src/flows.rs` is the audit's part: each rule against the
  places the grants allow and the sinks the checker's survey lists.
- **The audit renders what exists; the gate holds what ships**
  ([ADR-0035](docs/adr/0035-audit-and-the-phase-3-gate.md), §16.1, §17). `wyrd audit`
  (`wyrd-cli/src/audit.rs`) puts the checker's row of an entry point, the capabilities
  it takes, `store::reachable`, `verify`'s report, the grant pre-flight, and
  `Policies::bearing` on one page, and runs nothing. The standard library is the
  prelude, so the structural gate is its table of signatures, which every row fills, and
  the Wyrd-written libraries, which are total. `tests/gate.rs` holds both, and pins the
  repository's remaining sites by name.
- **Whether to build the Weft kernel at all (§20.2.8): decided — build, on one machine**
  ([ADR-0022](docs/adr/0022-build-the-kernel-on-one-machine.md)). The kernel's four
  services already work end to end, and they stand behind the `Host` trait, an interface
  an adapter can satisfy. Durability stays Weft's own, and is built (M22,
  [ADR-0023](docs/adr/0023-durable-runs.md)); distribution stays an adapter. The
  WebAssembly component target is built (M23,
  [ADR-0024](docs/adr/0024-the-webassembly-component-target.md)), as the bridge to a
  durable host, if one is ever wanted. So are actors and supervision (M24,
  [ADR-0025](docs/adr/0025-actors-and-supervision.md)), on one thread, with no fiber
  mode.
  What remains open is what the ADR says would reopen it: a need for hosted,
  multi-machine runs, or a component runtime that is permissively licensed and generally
  available.

**Gates and kill criteria (§18).** Ten numbered gates (G1–G10) with falsification
conditions. G1 (learnability ≥ 80% of WyrdBench within 5 repair rounds) and G6
(mechanized authority-safety theorem before 1.0) are the ones that decide whether the
thesis holds. G1 has been measured and met five times. The theorem G6 asks to be
mechanized is stated on paper, over the interpreter as built, in
[`docs/authority-safety.md`](docs/authority-safety.md): what every external interaction
of a run is contained in, twelve lemmas with the code that enforces each and the tests
that exercise it, and the evidence graded — by construction, property-tested, by
example — with none of it called a proof. Its citations are checked by a test.

**Phase 1's gate (§17)** asks for the flagship's beats of rejection by grant, verified
acceptance, a recorded run, and the causal answer, and for that theorem on paper. Both
exist, on the interpreter: [`examples/flagship/`](examples/flagship/README.md) runs the
demonstration as one script, with a transcript CI holds it to and a test for each way of
skipping a beat. Its model turns are scripted, its checks are structural, and its
`why` is run-level; the example says what it is not. On compiled code (M20.6), the
routine runs with every function compiled and records the interpreted run's journal,
event for event. The demonstration script itself runs interpreted.

---

_The milestone breakdown, per-milestone acceptance tests, and what has shipped live in
[ROADMAP.md](ROADMAP.md). The authoritative spec is
[the foundational design](docs/Wyrd_Weft_Foundational_Design_v0_2.md). The first
application to be built on Wyrd is specified in [`docs/reeve.md`](docs/reeve.md)._

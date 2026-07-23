# WYRD + WEFT

## Foundational Design Document

**Wyrd** — a systems programming language designed for machine authorship.
**Weft** — the runtime that executes Wyrd programs as journaled, replayable, capability-brokered computation.

**Status:** Foundational draft, prepared for adversarial review
**Date:** July 2026
**Naming:** "Wyrd" and "Weft" are adopted pending a formal trademark and domain sweep (§17). Fallback candidates are on file.

**One-sentence positioning:** Wyrd is the language machines write and humans trust; Weft is the loom it runs on.

---

# 1. Thesis

## 1.1 The discontinuity

For seventy years, programming languages have been designed around one constant: a human writes the code. Every ergonomic decision — syntax sugar, naming freedom, stylistic latitude, prose error messages — optimizes for a person at a keyboard.

That constant has broken. By 2026, a large and growing fraction of production code is drafted by language models operating as agents: proposing patches, writing services, generating kernels, wiring integrations. The trajectory only steepens. The bottleneck of software is shifting from *writing* code to *trusting* code — trusting that a function written by a model does what its specification says, touches only what it was permitted to touch, and can be audited after the fact.

The industry's current answer to that trust problem lives entirely outside the language: microVM and container sandboxes that contain the blast radius of agent-generated code. These products exist because agent code "cannot be fully reviewed before running." Their security model is quarantine — if something goes wrong, destroy the box. Quarantine is necessary. It is also blind: a virtual machine boundary cannot express *"this function may read these three files, spend five dollars against this budget, and its output carries taint from a private source."* Only language semantics can express that, and no production language does.

## 1.2 The claim

Wyrd's claim is that **trust for machine-authored code is a language and runtime problem**, and that solving it at that level is the defining systems-programming opportunity of the next decade — comparable to what memory safety was for the last one.

Rust demonstrated the pattern: take a property everyone handled with process discipline and tooling (memory safety), move it into the type system, and an entire industry reorganizes around the language that did it. Wyrd applies the same move to a different property: **bounded authority and total answerability for code whose author is a machine.**

Concretely, a Wyrd program is:

- **Legible by construction.** One canonical form per construct; definitions stored by content hash; diffs are semantic; authorship (human or model, and which model, against which instruction) is recorded in the artifact itself (§5).
- **Bounded by construction.** What code *can do* is visible in its type (effects); what an execution *may actually do* is limited by explicit, attenuable, metered grants (capabilities); what data *may flow where* is governed by labels and policy (§6).
- **Answerable by construction.** Every external interaction of every execution is journaled. The same journal yields audit ("what produced this output?"), bit-exact replay ("show me again"), and durable resumption ("continue where the crash happened") (§7).

## 1.3 Why now, and why this is winnable

Three converging facts define the opening:

1. **Machine authorship is mainstream and accelerating.** Agent workloads are running inside a large share of major enterprises; sandbox-execution platforms have grown by orders of magnitude in under two years. The demand curve for "run machine-written code safely" is the steepest in infrastructure.
2. **The performance lane is closed; the trust lane is open.** The "fast portable AI kernels" position is now held by Mojo/MAX under Qualcomm's ownership (announced June 2026) — a chip giant's strategic asset. Competing there is unwinnable and unnecessary. The "pleasant language for AI-assisted authoring" position is being explored by MoonBit. The *trust substrate* position — capability security, information flow, journaled execution, verifiable machine authorship, in one coherent semantics — is held by no one.
3. **The independence advantage.** A trust substrate must be neutral to be trusted. Wyrd is unaffiliated with any model vendor, chip vendor, or cloud. That neutrality is structural, not incidental: the value of a substrate collapses the moment one platform owns it, a paradox now visibly haunting vendor-acquired languages.

## 1.4 The demonstration that defines success

The project's north star is a single end-to-end demonstration, achievable at MVP scale, that no system on earth performs today:

> An agent submits a patch to a Wyrd codebase. The compiler **rejects** it: the patched function attempts network access outside the capability its caller grants. The agent revises. The accepted patch carries **discharged proof obligations** (some checked by solver, some by generated property tests) and a complete **authorship record** — which model, which version, against which instruction hash. The program runs; every external interaction lands in the **journal**. On another machine, `wyrd replay` reproduces the run **bit-for-bit**, and `wyrd why` answers, for any output, the full causal chain that produced it: code hashes, data hashes, model calls, capability grants, seeds, costs.

Every phase of the roadmap (§13) exists to make one more beat of that demonstration real. Appendix A shows the target transcript.

## 1.5 What Wyrd is not leading with

Wyrd does not lead with tensor performance. AI-era compute is served by an excellent and brutally competitive compiler ecosystem — MLIR, StableHLO, XLA, Triton, Mojo/MAX — and Wyrd's strategy is to *stand on it through interoperation* (§9.1, §11.4), not to re-fight it. Tensors, shape types, and autodiff are designed (§9) and phased (§13), but they are the payload, not the wedge. The wedge is trust.

---

# 2. Design Goals

**G1 — Semantic trust for machine-authored code.** The language must make authority, behavior, and data sensitivity *visible in the program* and *enforceable by the runtime*, at a granularity no external sandbox can reach. This is the project's reason to exist; every other goal serves it.

**G2 — Total answerability.** Any execution must be able to answer: what code (by hash), what data (by hash), what author (human or model, against what instruction), what grants, what external interactions, what seeds, what cost — and must be reproducible and resumable from the same record. One mechanism, three products: audit, replay, durability.

**G3 — Code as durable artifact.** Definitions are content-addressed, canonically formatted, contract-carrying values in an append-only store. Names are metadata. Refactoring, deduplication, caching, and provenance of *code itself* fall out of this representation.

**G4 — A small, stable core that survives paradigm churn.** The core language defines values, types, ownership, effects, capabilities, labels, concurrency, contracts, metaprogramming, ABI, and deterministic builds — and nothing fashionable. Transformers, agents, genomes, and whatever replaces them live in libraries, compiler dialects, and runtime services. In fifty years the core should still be recognizable; the ecosystem should be unrecognizable.

**G5 — Interoperation as the adoption strategy.** Weft ships with Python and TypeScript SDKs before Wyrd is usable for applications; Wyrd speaks C ABI, DLPack, WebAssembly components, StableHLO/ONNX, and the agent protocols (MCP, A2A) rather than demanding ecosystem purity. Purity kills adoption; Wyrd rides existing ecosystems the way TypeScript rode JavaScript.

---

# 3. Non-Goals

Stated bluntly, because scope discipline is the difference between this project and a graveyard of ambitious languages:

1. **Not a Python replacement, on day one or any day.** Python remains the interface language of research. Wyrd interoperates with it bidirectionally and wins workloads, not loyalty oaths.
2. **Not a kernel-performance contender at launch.** No claim of beating Mojo, Triton, or XLA-compiled code on kernels. Wyrd imports and orchestrates their outputs; native tensor codegen arrives late and honestly (§9.1, §13).
3. **Not English-as-programming-language.** Natural language is an interface and a specification medium; the durable substrate is precise, typed, canonical, and testable. A model *writes* Wyrd precisely because Wyrd is not prose.
4. **Not an agent framework.** Wyrd provides the primitives frameworks are made of — typed tools, capability grants, durable supervised processes, journaled traces. Opinionated planning loops, prompt orchestration, and cognitive architectures belong in libraries that compete above the substrate.
5. **Not a bootable operating system, initially.** Weft runs on Linux, macOS, Windows, cloud, and browsers via WebAssembly. If the ecosystem ever justifies a dedicated OS personality for AI appliances, the capability-kernel design leaves that door open (§10.6). Building it first would be a trap.
6. **Not a blockchain, and not a compliance product.** The journal is hash-chained for tamper evidence, not consensus; no tokens, no distributed ledger. Policy-as-code serves engineering trust; regulatory alignment (e.g., audit regimes for AI systems) is a welcome consequence, not the design driver.
7. **Not baking in today's AI fashions.** No transformer opcodes, no vendor model APIs, no prompt-format assumptions in the core. The core encodes computation, authority, flow, and record — concepts that survive architecture churn.

---

# 4. The Wedge and the Adoption Strategy

## 4.1 The four-lane map

The competitive landscape sorts into four lanes. Wyrd's position is defined by what it refuses to fight for as much as by what it claims.

**Lane 1 — Kernel performance and hardware portability.** Mojo/MAX (now Qualcomm-owned), Triton, JAX/XLA, MLIR-based vendor stacks. Closed to newcomers by capital and headcount; open to Wyrd as a *dependency* through StableHLO/ONNX import and, later, MLIR lowering.

**Lane 2 — Languages ergonomic for AI-assisted authoring.** MoonBit is the serious occupant: fast compile feedback, flat structure, mandatory top-level signatures, a `declare`-style specification direction. Valuable prior art — but it addresses how pleasantly machines *write* code, not whether machine-written code can be *trusted to run*. No capability model, no information flow, no journaled execution, no ML semantics.

**Lane 3 — Agent infrastructure.** MicroVM/container sandboxes (E2B, Modal, Daytona, and peers), orchestration (LangGraph, Temporal-style durable execution engines), protocols (MCP for tools, A2A for agent-to-agent). All operate *outside* the code: strong at the boundary, blind within it. Weft adapters treat this lane as complementary substrate (§10.2).

**Lane 4 — Research languages carrying the needed ideas.** Unison (content-addressed definitions, abilities), Koka (row-polymorphic algebraic effects and handlers), the E/Capsicum/Fuchsia lineage (object capabilities), JIF and successors (information-flow labels), Erlang/OTP (supervision), Dex (the cautionary tale of shape types), Lean 4 (machine-discharged proof obligations). None combine these; none target machine authorship as the organizing thesis.

The intersection — capability-secure, information-flow-aware, journaled, content-addressed, effect-typed substrate designed for machine authorship — is empty. That intersection is Wyrd.

## 4.2 The Trojan-horse sequence

Languages do not get adopted because they are good; they get adopted because something people already need runs on them. The sequence:

**Step 1 — Weft before Wyrd.** The Weft kernel (artifact store, journal, capability broker, replay engine — §10.1) ships as an embeddable library and local daemon with first-class **Python and TypeScript SDKs**. Teams running agents today get journaled, replayable, capability-brokered execution of their *existing* Python/TS tool code — coarser-grained guarantees than Wyrd will offer (process-level rather than expression-level), but immediately useful and honestly labeled as such (§10.4). This is the beachhead: dependence on the substrate before the language exists in anger.

**Step 2 — Wyrd as the privileged citizen.** Wyrd arrives as the language whose programs get the *fine-grained* version of every Weft guarantee: effects checked at compile time, capabilities enforced at expression granularity, labels tracked through computation, replay at the level of individual effect performances. The pitch writes itself: "you already trust the journal; here is the language that makes the journal complete."

**Step 3 — The flagship demonstration** (§1.4) as the recruiting artifact — conference-demo-shaped, repository-README-shaped, impossible to ignore because nothing else does it.

**Step 4 — Ecosystem gravity.** Tensors, autodiff, and distributed execution arrive on a substrate people already run, interoperating with the Lane 1 stacks rather than replacing them.

## 4.3 Who adopts first

The design optimizes for three concrete early adopters, in order:

1. **Teams operating coding/ops agents in production** who currently stack microVMs, allowlists, and prayer. They adopt Weft SDKs for the journal and the capability broker.
2. **Platform teams building internal agent platforms** who need per-tool authority, budgets, audit, and crash-resumable workflows — today assembled from Temporal + Vault + OTel + custom glue. They adopt Weft as the coherent kernel under that stack.
3. **Researchers and tool-builders in verification-adjacent AI** (agent safety, code generation evaluation, reproducibility) for whom Wyrd-the-language is the first substrate where their subject matter is native.

General application developers come later, when the toolchain earns them.

---

# 5. Designing for Machine Authorship

The premise: the primary *author* of Wyrd code is a model; the primary *reader* is sometimes a model, sometimes a human auditor; the primary *reviewer* is a human aided by machines. Each consequence below is a concrete design commitment.

## 5.1 Canonical form

There is exactly one way to render any Wyrd construct. The formatter (`wyrd fmt`) is not a style tool; it is part of the language definition — the grammar's canonical projection. Whitespace, ordering of declarations within equivalence classes, delimiter placement: all fixed.

Consequences: diffs are semantic, never stylistic; generation targets are deterministic; two definitions are identical iff their hashes are identical; models never burn tokens or attention on style negotiation; codebase-wide statistical properties (useful for anomaly detection on machine-written code) are stable.

Syntax remains deliberately boring — the Rust/TypeScript/Python family surface documented in §8.7 — because models are trained on oceans of mainstream syntax and transfer degrades with exoticism. Wyrd does not contort its grammar to save tokens on 2026 tokenizers; token economics change yearly, canonical predictability compounds forever.

## 5.2 Content-addressed definitions

Following Unison's core insight, a Wyrd definition (function, type, trait, constant) is stored by the hash of its canonical, name-erased syntax tree. Names are metadata bound in a namespace layer; the codebase is an append-only store of immutable definitions plus a mutable mapping of names to hashes.

What this buys, each item load-bearing:

- **Renames and moves are metadata edits.** An agent reorganizing a codebase cannot break callers; there is nothing to break.
- **Dependencies are exact.** A definition depends on *hashes*, not names; "works on my machine" and version-skew classes of failure are structurally excluded.
- **Code provenance is native.** The journal (§7) and authorship records (§5.5) attach to hashes. "Which model wrote the function that produced this output, and has that exact code ever run before?" is a database query.
- **Builds and tests are incremental by identity.** Unchanged hash ⇒ unchanged compilation, unchanged test results (for pure tests), cached forever.
- **Concurrent agent edits merge structurally.** Two agents patching disjoint definitions cannot conflict; conflicts localize to genuine same-definition disagreements.

Cost, stated honestly: content addressing complicates human-facing tooling (browsing by name, "what changed" views need the namespace layer) and makes the definition store a first-class piece of infrastructure. Unison paid this cost and proved it payable; Wyrd inherits both the design and the obligation to make the tooling excellent (§12).

## 5.3 Diagnostics as data

Every compiler and runtime diagnostic is a structured value first and prose second: a stable error code, source spans by hash+offset, the violated rule, the *specific* unsatisfied constraint (the effect not covered, the capability not in scope, the label that may not flow), and machine-applicable suggested edits where they exist. `wyrd build --json` emits the full stream; the prose renderer is one consumer among several.

This is not a convenience feature. In a machine-authorship loop, the compiler is the tightest, cheapest, most reliable feedback signal an agent receives — effectively the environment in a reinforcement loop. Diagnostic quality and stability are therefore governed like ABI: error codes are versioned, their schemas are specified, and removing or repurposing one is a breaking change (§14).

## 5.4 Contracts as the review interface

When machines write the code, humans review *intent*, and machines prove *conformance*. Wyrd builds the ladder into the function form:

```wyrd
fn transfer(from: AccountId, to: AccountId, amount: Money, ledger: &mut Ledger)
    -> Result[Receipt, TransferError]
    uses { clock }
    requires amount > Money.zero
    requires from != to
    ensures  result.is_ok() implies ledger.balance(from) == old(ledger.balance(from)) - amount
{
    ...
}
```

`requires`/`ensures`/`invariant` clauses are part of the definition (and thus its hash). Each obligation is discharged by one of four graded mechanisms, recorded per-obligation in the artifact:

1. **Solver-checked** — discharged statically via SMT (Z3-class) over the decidable fragment (linear arithmetic, algebraic data, arrays with care).
2. **Property-tested** — compiled into generated-input tests with shrinking; statistical evidence, honestly labeled as such.
3. **Runtime-checked** — asserted at boundaries in checked builds; a fallback, not a proof.
4. **Externally proved** — exported as obligations to a proof assistant (Lean 4 bridge, later phase) for the fragment worth full formality.

A patch's obligation report ("3 solver-discharged, 1 property-tested at 10⁵ cases, 0 runtime-only") is the unit of review. The human asks "is this the right spec?"; the machine answers "the code meets it, to this grade." Verification is graded and optional-by-default precisely to avoid the classic failure of verification-first languages: all-or-nothing formality that nobody adopts.

## 5.5 Authorship provenance

Every definition records, in the artifact store: the **principal** that authored it (`human:<identity>` or `model:<name>@<version>` with session reference), the **instruction hash** — the content-addressed prompt/spec/task the code was written against — and the **verification status** at admission time. Every edit appends; history is immutable.

This makes previously unanswerable questions cheap: *Show every definition authored by model X version Y currently reachable from production. Which specs produced code that later failed its contract? Did any accepted patch's instruction hash differ from the ticket it claims to implement?* When a model family is found to have a systematic flaw, the blast radius is a query, not an archaeology project.

## 5.6 Specification-first workflow: signatures and holes

Wyrd admits **declared-but-unimplemented** definitions: a full signature — types, effects, capability parameters, contracts — with a hole body:

```wyrd
fn dedupe_customers(batch: List[Customer], store: &CustomerStore)
    -> Result[MergeReport, MergeError]
    uses { io.fs.read }
    requires batch.len() > 0
    = ???
```

Holes typecheck against everything known; the toolchain enumerates open holes with their full obligations (`wyrd holes --json`). This is the native workflow for spec-first agent delegation: a human (or planning agent) writes signatures; implementing agents fill holes; the compiler guarantees each fill is used only within its declared bounds *before* any review happens. MoonBit's `declare` direction points here; Wyrd integrates it with contracts and capabilities so the hole *is* the task specification.

## 5.7 The human position

None of the above removes humans; it repositions them. Humans own specifications, capability grants, policy, and declassification decisions — the four places where *values* enter the system. Machines own implementation, proof search, and mechanical review. The language's job is to make that boundary crisp enough to hold under volume: a person who grants a capability and approves a spec can be confident nothing outside those decisions is in play.


---

# 6. The Trust Model: Three Mechanisms

## 6.0 Why one mechanism cannot do it

A tempting simplification is to type everything as one kind of "effect": `io`, `random`, `money`, `pii` in a single list. That conflation fails on contact, because the three things being tracked have different lifecycles:

- Whether code *performs network I/O* is a **static fact about code** — knowable at compile time, attached to functions, composed through calls.
- Whether an execution *may spend up to $5* is a **runtime fact about authority** — a grant, held by a particular execution, attenuable, revocable, metered as it is consumed.
- Whether a value *derives from private data* is a **dynamic fact about data** — it travels with values through arbitrary computation and changes only at explicit declassification points.

Force authority into effect rows and every budget change recompiles the world; force data sensitivity into effect rows and one tainted string poisons entire call-graph signatures (the lesson of two decades of information-flow research: labels need lattices and declassification, not effect lists). Wyrd therefore separates the mechanisms and lets a policy layer quantify across all three. The composite — effects × capabilities × labels × policy, in one language — is Wyrd's central technical claim to originality.

## 6.1 Effects: static facts about behavior

Wyrd uses **row-polymorphic algebraic effects with handlers**, in the Koka tradition, tuned hard for low annotation burden.

**The core effect vocabulary is small and mechanical.** Effects describe interaction categories, not policy: `io.fs.read`, `io.fs.write`, `io.net`, `io.proc`, `clock`, `random`, `env`, `spawn`, `ffi`, `unsafe`, `abort`. Anything expressible as a policy judgment (money, sensitivity, "dangerous") is *not* an effect — it belongs to capabilities or labels. Mutation through `&mut` is tracked by the ownership system, not the effect system; effects cover only what types cannot see.

**User-defined effects are declared operations:**

```wyrd
effect Sample {
    fn sample[T](d: Dist[T]) -> T
    fn observe[T](d: Dist[T], value: T)
}
```

**Handlers give effects their meaning** — and unify what would otherwise be four separate language features:

```wyrd
fn with_seed[T](seed: u64, body: fn() -> T uses {random}) -> T {
    var rng = Pcg64.new(seed)
    handle body() {
        random.next_u64() -> resume(rng.next())
    }
}
```

Mocking a network in tests, sandbox interposition, deterministic seeding, probabilistic inference (§9.3), and the journal's record/replay itself (§7) are all *handlers*. Weft is, semantically, the ambient outermost handler for every external effect — which is what makes journaling total rather than best-effort.

**Effect polymorphism and the annotation-burden problem.** Every higher-order function is effect-polymorphic (`map` performs whatever its argument performs). The historical failure mode is checked-exceptions fatigue: signatures that metastasize until users revolt. Wyrd's mitigations are structural, not aspirational:

1. **Inference-first.** Effects are inferred everywhere; annotations are *required* only at module-public boundaries and hole signatures — exactly where machine authorship needs contracts anyway.
2. **Row variables are invisible by default.** `fn map[T,U](xs: List[T], f: fn(T) -> U) -> List[U]` means, implicitly, "`uses` whatever `f` uses"; the elaborated row is displayed by tooling on demand, never hand-written in the common case.
3. **Elaboration is a tool output.** `wyrd effects <def>` prints the fully inferred row for any definition; humans read effects far more often than they write them.
4. **Annotation burden is a tracked KPI.** The standard library is the benchmark: if stdlib code averages more than a small, published number of written effect tokens per definition, the design is failing and gets revised before 1.0 (§15).

**Divergence and panics.** Recoverable failure is `Result`. Unrecoverable failure is `abort` — an effect that terminates the task and surfaces to supervision (§8.6). There is no unwinding across capability boundaries.

## 6.2 Capabilities: runtime authority as values

Wyrd adopts the **object-capability model** (the E / Capsicum / Fuchsia-handle lineage): authority is an unforgeable value; you can do only what you hold.

**No ambient authority.** There is no global filesystem, no global network, no global clock in library code. The program entry point receives the root grants; everything downstream receives authority as arguments:

```wyrd
capability Net {
    fn get(self, url: Url) -> Result[Response, NetError] uses { io.net }
}

fn main(root: RootCaps) uses { io.net, clock } {
    let api = root.net
        .narrow(hosts: ["api.weather.gov"])
        .metered(requests: 50.per(Hour), budget: Money.usd(1.00))
    run_forecast(api, root.clock)
}
```

**The three operations that make capabilities governable:**

- **Attenuation** — derive a strictly weaker capability (`narrow` to hosts, paths, methods, schemas). Attenuation is cheap and encouraged at every delegation point; handing an agent your root `Net` should feel as wrong as `chmod 777`.
- **Metering** — attach budgets (requests, bytes, tokens, money, wall time) consumed at use. *This is where "money" actually belongs*: spend is not an effect but a metered facet of the capability that authorizes the spending action.
- **Revocation** — every derived capability can be killed by its deriver, immediately invalidating the whole subtree. An agent's grants die with the decision to stop trusting it, not with a redeploy.

**Effects and capabilities interlock.** Effects say *this code may attempt category X*; capabilities say *this execution may actually do X, this much, to these targets*. Performing `io.net` requires a `Net`-family capability; the static system guarantees you cannot smuggle an attempt past the row, the dynamic system guarantees the attempt lands inside the grant. Static analysis narrows what to audit; runtime enforcement bounds what can happen. Neither alone suffices — a static effect row without a runtime broker states intentions it cannot enforce.

**Capabilities are linear resources.** Ownership (§8.3) treats capabilities as affine values: not duplicable by accident, droppable, explicitly clonable where the capability's semantics permit. The same linearity machinery later serves autodiff tapes and device buffers — one core mechanism, multiple payoffs.

**Ergonomics, addressed head-on.** Threading capabilities through ten layers is the model's classic tax. Wyrd's answer is **scoped grant contexts**: a lexical construct that makes named grants available to a subtree without global escape —

```wyrd
grant { net: api, fs: sandbox_dir } in {
    pipeline.run(batch)    // resolves `use net`-style requests within this scope
}
```

— desugaring to explicit passing, visible in elaborated form, and *forbidden across principal boundaries*: an agent's code never inherits a grant context implicitly; it receives arguments. Convenience for trusted code, ceremony exactly where trust changes hands. Whether this balance holds is a named open question for adversarial review (§18).

## 6.3 Labels: information flow on data

The third mechanism tracks what code and grants cannot: **where data came from and where it may go.**

**Labels form a lattice** with two orthogonal facets: confidentiality (`public ⊑ internal ⊑ secret`) and provenance tags (`pii`, `licensed`, `synthetic`, user-defined). A value's type may carry labels — `String @ {pii}` — and labels propagate through computation: combining labeled inputs joins their labels; a summary of PII is PII.

**Checking is hybrid, by design.** Fully static information-flow (the JIF tradition) is sound and famously unusable; fully dynamic taint is usable and famously porous. Wyrd's split:

- **Static** at declared boundaries: function signatures may bound the labels they accept and emit; the checker verifies flows across those boundaries at compile time.
- **Dynamic** within: values carry runtime label state; the runtime blocks disallowed flows at *sinks* — the capability layer's operations. A `Net.get` carrying `@ {pii}` data to a non-allowlisted host fails at the broker with a structured diagnostic, whether or not any static annotation anticipated it.

**Declassification is an audited, capability-gated act**, never an ambient cast:

```wyrd
let summary_public =
    declassify(summary, to: {internal}, using: governance, reason: "aggregate, k>=50")
```

`governance` is a `Declassify` capability; the act, its reason, its principal, and the value hashes land in the journal. Declassification points are precisely where human judgment enters the flow system (§5.7), and the journal makes each one findable.

**Honest scope.** Labels defend against *mistakes and policy drift* — the agent that helpfully ships customer emails to a third-party model — not against a malicious implementation covertly channeling bits through timing. Covert channels are out of scope and said so; overclaiming here is how IFC systems lose credibility.

## 6.4 Policy: quantifying across all three

Policies are declarative, versioned, content-addressed rules evaluated by compiler and broker, spanning the mechanisms:

```wyrd
policy NoPrivateDataToRemoteModels {
    deny flow(data @ {pii}, to: cap ModelRef where .locality == Remote)
        unless declassified_by(DataGovernance)
}

policy AgentSpendCeiling {
    require principal.kind == Model implies cap(Money).budget <= Money.usd(25.00)
}
```

Policies attach to packages, principals, and deployments; active policy hashes are part of every journal entry, so "what rules were in force when this ran?" is answerable forever. For model principals, the stance is **deny-by-default**: an agent principal with no grants can compute and nothing else.

## 6.5 Principals

Every execution runs as a **principal**: `human:<id>`, `service:<name>`, or `model:<name>@<version>`. Grants bind to principals; journal entries record them; policies discriminate on them; authorship records (§5.5) cite them. Principals are what let one codebase safely host code of mixed provenance — the human-written kernel and the machine-written leaf — under different rules, mechanically enforced.

## 6.6 Unsafe

`unsafe` blocks exist (FFI, raw memory, device access) and are governed, not merely permitted: each carries declared obligations in machine-checkable form where possible (`no_alias`, `aligned(16)`, `initialized`) and its hash is flagged in the artifact store. `wyrd audit` enumerates every unsafe block reachable from an entry point with its obligations and authorship. Crucially, **unsafe code does not escape the capability broker**: FFI calls still perform effects through granted capabilities at the boundary. Unsafe suspends the type system's guarantees, never the runtime's.


---

# 7. Execution Semantics: The Journal

## 7.1 One mechanism, three products

Wyrd defines a single execution-recording semantics — **the journal** — from which three historically separate systems fall out:

1. **Provenance / audit** ("what produced this output?") — the journal *is* the answer, queryable.
2. **Deterministic replay** ("show me again, exactly") — re-execute with the journal supplying every recorded external interaction.
3. **Durable execution** ("the process died at step 41,203; continue") — resume by replaying the journal prefix, then go live.

Temporal-class workflow engines proved the third product's value by *convention*: code must be hand-partitioned into deterministic workflow and effectful activities, and violations fail at runtime. Wyrd's effect system makes the partition *checked*: the compiler knows exactly which expressions interact with the world, because interaction is an effect. Record/replay stops being a discipline and becomes a property.

## 7.2 What the journal records

Every **effect performance** that crosses to the world — filesystem, network, clock reads, randomness, process spawns, FFI, model calls, capability meter consumption, declassifications — appends an event:

```
{ index, effect, args_hash, result_hash, principal, capability_id,
  labels_in, labels_out, monotonic_time, wall_time, cost }
```

Events are hash-chained (each entry commits to its predecessor) for tamper evidence, content-addressed for deduplication, and reference large payloads by hash into the artifact store rather than inlining them. Pure computation is **not** recorded — it is reproduced by re-execution, which is what keeps the journal proportional to a program's *interaction* rather than its *work*. Long pure stretches may insert explicit checkpoints (`journal.checkpoint(state)`) to bound replay cost; checkpointing is an optimization, never a correctness requirement.

The journal format is a **specified, versioned interchange format** (§14) — treated like a wire protocol, not an implementation detail — because its consumers include auditors, debuggers, other runtimes, and courts of one kind or another.

## 7.3 Determinism modes, honestly

"Deterministic" hides three different promises; Wyrd names them and prices them:

- **`strict`** — bit-exact reproduction. Fixed evaluation orders, fixed floating-point contraction policy (no fastmath), deterministic collection iteration, no wall-clock or address-space leakage into results, deterministic kernels only. Costs real performance, especially on GPUs (deterministic reductions, no atomics-order dependence); the mode exists because audit and science sometimes need bit-exactness and should get it *labeled*, not simulated.
- **`replay`** (default) — nondeterminism is permitted but *captured*: every nondeterministic observation is journaled, so any run is replayable bit-for-bit even though two fresh runs may differ. This is the sweet spot for agents: full answerability at near-zero semantic cost.
- **`free`** — maximum performance; the journal still records external interactions (audit survives), but replay is best-effort where unrecorded nondeterminism (e.g., parallel reduction order in `free` numeric regions) intervenes.

Modes attach to regions, not whole programs; a `strict` audit core can call `free` numeric kernels through a declared boundary that journals the crossing. Floating-point contract policy (`fp.strict` / `fp.contract` / `fp.fast`) is likewise regional and recorded. The GPU realities — nondeterministic library kernels, atomics — are surfaced as diagnostics ("this call excludes `strict`; nearest deterministic alternative: …"), not papered over.

## 7.4 Durable functions

```wyrd
durable fn ingest_catalog(source: Url, net: Net, store: &ArtifactStore)
    -> Result[CatalogReport, IngestError]
    uses { io.net, clock }
{
    let pages = fetch_all(source, net)?          // each fetch: journaled step
    for p in pages {
        store.put(parse(p)?)                     // each put: journaled step
    }
    Ok(report(store))
}
```

A `durable fn` is an ordinary function whose journaled execution is *resumable*: kill the process at any point, restart anywhere the journal is reachable, and execution replays the prefix (effects satisfied from the record, pure code re-run) and continues live. Structured concurrency inside durables journals task topology, so parallel durables resume correctly.

**The versioning problem is answered by content addressing.** The classic durable-execution trap — code changed while executions were in flight — dissolves when a running execution pins the *hashes* of its definitions: in-flight runs complete on the code they started with (still present, immutably, in the store), new runs use new hashes, and explicit migration (`wyrd durable migrate`) is an audited, opt-in act with the old/new hash pair journaled. §5.2 and §7 are one design.

## 7.5 Virtualized environment

Because clock, randomness, environment variables, and identity are effects, they are trivially virtualizable by handler: tests freeze time, replay restores it, simulations accelerate it, sandboxes fake it — all without library cooperation. There is no `getenv` to sneak past; there is only the effect, and the handler that answers it.

## 7.6 Overhead, budgeted

Journaling is not free and is not pretended to be. The engineering budget, tracked as a release gate: `replay`-mode overhead on an I/O-bound agent workload under a published small percentage; pure-compute regions at zero overhead by construction; journal storage bounded by interaction volume with hash-dedup. If the numbers cannot be met, the design — not the benchmark — is declared wrong (§15, §18).

---

# 8. The Language Core

The core is everything in this section and nothing else. It is intended to fit in one senior engineer's head.

## 8.1 Values, types, modules

Algebraic data types (`struct`, `enum`) with exhaustive `match`; traits (interface + generic bounds, coherence-checked); parametric generics `[T]` with associated types; `Result`/`Option` at the center of error handling; modules as namespaces over the content-addressed store (`module weave.ingest` binds names to hashes); explicit visibility (`pub` at module boundaries, where effect/label annotations are also required).

## 8.2 Compile-time evaluation

A restricted, deterministic, effect-free compile-time interpreter (`const fn`, `comptime` blocks) for constants, table generation, and type-level computation (notably shape arithmetic, §9.1). No I/O at compile time, ever — deterministic builds are a core guarantee, and build-time effects are how ecosystems lose them.

## 8.3 Ownership and memory

Rust's core insight, deliberately simplified:

- **Owned values, moves, borrows** (`&T`, `&mut T`) with aliasing XOR mutability.
- **No lifetime annotations in the surface language, initially.** Borrows are second-class (may not be stored in long-lived structures) in early versions — the Hylo/val-style simplification — trading some expressiveness for a dramatically smaller teaching and inference burden. If real programs demand first-class lifetimes, they arrive versioned, later, with evidence.
- **Regions/arenas** for bulk allocation with scope-bounded frees.
- **Affine/linear resources** for capabilities, handles, device buffers, and (later) autodiff tapes — the one mechanism doing triple duty.
- **No mandatory garbage collector** in the core; reference-counted cells (`Rc`, `Arc`-equivalents) in the standard library where sharing wants them.
- **Explicit mutation**: `let` immutable, `var` mutable, `&mut` visible at call sites.

## 8.4 Error handling

Recoverable errors are values (`Result[T, E]`, `?` propagation). Unrecoverable failure is the `abort` effect: it kills the *task*, not the process, and surfaces to supervision (§8.6). No exceptions, no unwinding across capability or FFI boundaries.

## 8.5 Metaprogramming

Declarative derives (`derive(Serialize, Schema)`) and hygienic, deterministic, effect-free procedural macros that operate on and produce canonical syntax — hence macro *outputs* are content-addressed like everything else, and a macro cannot smuggle nondeterminism into a build. Compiler dialects (§11.3) are the sanctioned path for deep extensions; macros are for the shallow ones.

## 8.6 Concurrency

Load-bearing, and specified in the core rather than left to libraries — because an agent substrate lives or dies on how it handles many unreliable communicating processes.

**Structured concurrency in the core.** Tasks are created in lexical scopes that own them:

```wyrd
scope s {
    let a = s.spawn(fetch(one, net))
    let b = s.spawn(fetch(two, net))
    merge(a.await?, b.await?)
}   // scope closes: all tasks joined or cancelled; nothing leaks
```

`spawn` is an effect; task topology is journaled; cancellation is cooperative and flows through scopes.

**Message passing as the default sharing model.** No shared mutable state across tasks except through explicitly synchronized types; the blessed pattern is ownership transfer through channels. The formal memory model is small because the surface area is small: data races are excluded by construction for safe code, and the model needs only define the synchronized types and FFI edges.

**Actors and supervision in the standard library, on core primitives.** Agents are the Erlang problem — many unreliable, communicating, restartable processes — and get the Erlang answer:

```wyrd
let researcher = Actor.spawn(
    behavior = research_loop,
    grants   = { net: api, model: claude },
    supervise = Supervisor.restart(max: 3, backoff: Exponential.default)
        .escalate_to(operator)
)
```

An actor is a mailbox + state + effect-typed behavior + its grants + a supervision policy. Supervisors restart, back off, escalate; a supervision tree over durable actors is the native shape of a resilient agent system — crash-resumable (§7.4), budget-bounded (§6.2), fully traced (§7.2).

**Async is not a color.** Effects already mark interaction; the runtime schedules blocking effect performances without a separate `async fn` universe. (Implementation reality: this rides the handler mechanism; the claim to defend in review is that it avoids the function-color split without hiding costs — §18.)

## 8.7 Surface syntax

Boring on purpose; the novelty budget is spent on semantics. Canonical form (§5.1) governs all rendering; file extension `.wy`; one composite example standing in for a grammar appendix:

```wyrd
module forecast.core

use std.net.{Net, Url}
use std.labels.{declassify}

struct Site { id: SiteId, name: String @ {internal} }

enum Risk { Low, Elevated, Severe }

trait Assess {
    fn assess(self, obs: Observation) -> Risk
}

fn fetch_obs(site: Site, api: &Net) -> Result[Observation, NetError]
    uses { io.net }
    requires site.id.valid()
{
    let resp = api.get(Url.parse("https://api.weather.gov/obs/" ++ site.id.text())?)?
    Observation.parse(resp.body)
}

fn main(root: RootCaps) uses { io.net, clock } {
    let api = root.net.narrow(hosts: ["api.weather.gov"])
                      .metered(requests: 100.per(Hour))
    match fetch_obs(Site.load("PDX")?, &api) {
        Ok(obs)  -> report(obs)
        Err(e)   -> log.warn(e)
    }
}
```


---

# 9. The AI Strata: Designed Now, Phased Deliberately

Everything in this section is *library, dialect, or runtime service* over the §6–§8 core — per the prime directive: anything fashionable belongs in a library; anything fundamental belongs in the language; anything hardware-specific belongs behind an IR boundary; anything dangerous belongs behind an effect and capability boundary; anything worth trusting must be journaled.

## 9.1 Tensors and shapes (deferred phase; design fixed now)

The tensor type carries dtype, shape, device, and layout — with shape checking scoped to what has actually worked, because the maximalist version has a graveyard (Dex; a decade of type-level naturals):

- **Symbolic dimensions with a linear-arithmetic constraint solver.** `Tensor[f32, [b, s, h]]` composes through matmul/concat/split with dimension equations solved at compile time; the solvable fragment covers the overwhelming majority of model code.
- **Explicit dynamic dimensions.** `dyn` dims (ragged batches, tokenizer outputs, data-dependent shapes) are first-class, with **checked coercion at declared boundaries** — the promise is *shape errors are localized at boundaries you can see*, never *no shape errors*.
- **Layout, device, precision as inferred, inspectable metadata**, annotated only where it matters (`@ on Device.gpu(0)`, precision regions tied to the fp policy of §7.3).
- **Interop before codegen.** Zero-copy exchange with the Python world via DLPack from day one of the tensor phase; StableHLO and ONNX import/export for model artifacts; MLIR lowering (`wyrd.tensor` dialect → linalg → backends) arrives *after* the checked-interop story works, because standing on Lane 1 beats re-fighting it (§4.1).

## 9.2 Autodiff (deferred phase; stance fixed now)

Differentiation is a compiler transformation over a **pure region of the mid-level IR**:

- `diff fn` bodies are checked into the differentiable fragment: effect-free (beyond `compute`-class), mutation restricted to accumulation cells with defined adjoint semantics.
- Everything else enters via `custom_grad { primal …; backward … }` — the honest escape hatch, not an afterthought.
- **The tape is a linear resource.** Ownership gives checkpointing and rematerialization a principled home: the tape's lifetime, splitting, and recomputation are typed, not heuristic. To our knowledge no language has both systems in place to claim this; Wyrd should claim it loudly and prove it in the autodiff phase.
- JAX-class composability (`grad`, `jit`, `vmap` as typed, compiler-visible transformations) is the target ergonomics; JAX's purity discipline is adopted as a *checked* boundary rather than a documentation convention.

## 9.3 Probabilistic programming = effect handlers

No `prob fn` keyword. `Sample`/`observe` are effects (§6.1); inference strategies are handlers: forward sampling, importance weighting, MCMC, SMC as library handlers over the same model code; seeded and journaled like every effect, so a posterior is *reproducible* by construction. This is the modern PPL implementation technique stated as a design commitment — it exercises the effect system instead of duplicating it.

## 9.4 Search, populations, evolution = library + runtime

Evolutionary AI is a library, not language syntax — and is stronger for it. The durable primitives are already core: seeded randomness (effects), parallel evaluation at scale (structured concurrency + Weft scheduling), and **lineage** (the journal — an evolved artifact's ancestry is a provenance query, not a bespoke feature). On those primitives, `std.search` provides population abstractions, selection/mutation/crossover combinators, quality-diversity methods, and LLM-in-the-loop variation operators (the AlphaEvolve-shaped workload: models as mutation operators over code, populations evaluated in parallel, lineage tracked totally). Evolutionary AI stops being syntax and becomes the first showcase workload of the runtime — which is where it always belonged.

## 9.5 Models, prompts, tools

- **A model reference is a capability.** `ModelRef` carries locality (`Local`/`Remote`), attenuation (which operations), and meters (tokens, money, calls). Calling a model is an effect performed through that capability — so model usage is bounded, budgeted, journaled, and policy-visible like any other authority (§6.4's remote-model policy needs nothing special).
- **Prompts are content-addressed artifacts**, versioned in the store like code, with authorship records; a production incident traces to a prompt hash exactly as it traces to a code hash.
- **A tool is a typed function plus a capability requirement plus a schema** — `tool` is a derive over ordinary definitions, not a parallel universe. Exported over MCP by the Weft adapter (§10.2), a Wyrd tool presents its schema outward and enforces its grants inward.

## 9.6 Agents

Not a keyword. An **agent is a pattern**: a durable, supervised actor holding grants, running a policy-bounded loop, fully journaled. The standard library offers two structured shapes — explicit state machines for protocol-like flows, and supervised planner loops with step/token/money budgets for open-ended tasks — because a state machine alone is too rigid for planning agents and an unstructured while-loop is too opaque for anything. Both shapes get the same trust envelope for free: budgets from metering, boundedness from grants, resumability from durability, traceability from the journal. Frameworks with stronger opinions build above (§3).

---

# 10. Weft: Kernel and Adapters

## 10.1 The kernel — only what requires language cooperation

Four services. Anything not on this list is an adapter.

1. **Artifact store.** Content-addressed storage for definitions, namespaces, packages, prompts, models, datasets, journal payloads, policies. Local-first (a directory), sync-capable, backend-pluggable (§10.2). The store is *one* mechanism for code and data — the unification §5.2 and §7 both depend on.
2. **Journal service.** Append, hash-chain, query, export; retention and redaction policies (redaction is itself journaled — the record of removal survives the removal).
3. **Capability broker.** Issues, attenuates, meters, revokes; enforces at every effect performance crossing to the world; evaluates policy (§6.4); pluggable isolation backends beneath it — in-process for trusted code, OS-process + seccomp-class confinement, WebAssembly components for portable plugins, microVM adapters for hostile code. The broker is the *semantic* boundary; the isolation backend is the *blast-radius* boundary; defense in depth means both, and the broker is the layer nobody else provides.
4. **Replay engine.** Deterministic re-execution against a journal; durable resumption; divergence detection (replay that stops matching the record is a first-class diagnostic, not silence).

Plus one primitive the kernel keeps deliberately small: a **local scheduler** for structured-concurrency tasks and durable actors on one machine. Cluster scheduling is an adapter problem.

## 10.2 Adapters — riding the incumbents

Kubernetes/Ray/cloud batch for cluster placement; S3/GCS/R2 for artifact-store backends; OpenTelemetry export for traces (the journal maps cleanly onto spans); Vault-class secret managers (secrets enter the program *only* as capabilities — there is no string-typed secret in a well-formed Wyrd program); HuggingFace/MLflow-class registries (artifacts mirror out, hashes stay authoritative); MCP and A2A protocol adapters (Wyrd tools and agents present as standard endpoints; foreign tools present as capabilities with schemas). Weft's bet is that the kernel's four services are the missing coherent center of this stack, not a replacement for its arms.

## 10.3 Deployment shapes

Embedded (`libweft` linked into a process — the MVP shape); local daemon (`weftd`) multiplexing store/journal/broker across processes; cluster mode later, via adapters; browser/edge via the WebAssembly component target.

## 10.4 The SDK gradient, honestly labeled

The Python and TypeScript SDKs (§4.2) wrap *processes and calls*, not expressions: a Python tool run under Weft gets journaled I/O, brokered capabilities at the process boundary, replayable runs at call granularity, budget enforcement — real, immediately useful, and **coarser** than Wyrd's expression-level guarantees. The documentation states the gradient plainly (per-process vs per-expression; taint at boundaries vs through computation), because the credibility of the fine-grained claims depends on never blurring them with the coarse ones.

## 10.5 Observability

The journal is the trace; `wyrd trace` renders timelines, agent steps, capability consumption, model calls with costs; OTel export feeds existing dashboards. There is no separate instrumentation layer to keep honest — the record *is* the execution.

## 10.6 The long OS question

If Wyrd/Weft earns a decade of substrate status, a dedicated OS personality (capability-native init, journal-native storage, model appliances, robotics targets) is a natural continuation — the capability kernel is exactly the shape microkernel research (seL4-class) wants. It is explicitly out of scope until the ecosystem demands it; this section exists so the door is designed, not so anyone walks through it early.


---

# 11. Packages, Artifacts, and the Compiler

## 11.1 Packages

A package is a **curated view over the content-addressed store**: a set of definition hashes, a namespace mapping, plus metadata — capability manifest, obligation report, authorship summary, licenses, safety notes. Semantic versions are human-facing labels *on top of* hashes; the lockfile pins hashes (definitions, compiler, policies, referenced artifacts), which is what makes builds reproducible rather than probably-reproducible.

```toml
[package]
name    = "forecast-router"
version = "0.3.1"
wyrd    = ">=0.8, <1.0"

[capabilities]                # deny-by-default; this manifest is the ceiling
net        = { hosts = ["api.weather.gov"] }
fs         = { root = "./data", mode = "read-only" }
model      = { locality = "local" }
money      = false

[provenance]
authors.model  = ["claude-*"]        # summary; per-definition records in store
obligations    = "solver:41 property:9 runtime:0"
```

Installing a package is therefore also a *security review artifact*: the manifest states the ceiling of what the code can ever be granted; the obligation report states how much of its contract surface is machine-verified; `wyrd audit` renders both before anything runs. Supply-chain measures — signing (sigstore-class), reproducible-build attestation — bind to hashes, where they belong.

## 11.2 Compiler pipeline

```
source (.wy)
  → parse → canonical AST (hashable form)
  → name resolution against store
  → typed HIR
  → effect + capability + label checking; contract elaboration
  → ownership checking
  → Wyrd MIR  (pure/effectful regions explicit; diff region checkable)
  → interpretation (phase 0–2) | Cranelift native/JIT | Wasm component
  → later: wyrd.core / wyrd.tensor MLIR dialects → linalg/LLVM/StableHLO
```

Implementation choices: **Rust** for compiler, runtime, broker, store, tooling (salsa-style incremental database; chumsky/lalrpop-class parsing; miette/ariadne-class rendering over the structured diagnostics of §5.3); **Cranelift before LLVM** (simpler, Rust-native, fast to bring up); **wasmtime** for component execution and one sandbox backend; **PyO3** for the Python bridge; **TypeScript** only at the editor/SDK edge. C++ enters exactly where MLIR demands it, later, behind a wrapper crate.

## 11.3 Dialects

Deep extensions (tensor lowering, future paradigms) arrive as compiler dialects with the same governance as the core: specified, versioned, conformance-tested. The dialect list starts empty at 1.0 except `wyrd.core`; that emptiness is a feature.

## 11.4 Interop details that decide success

- **C ABI** stable early; `extern c` both directions.
- **Python**: bidirectional calls; **DLPack** for zero-copy tensors when the tensor phase lands; free-threaded CPython (3.13+) assumed in the bridge design; **boundary ownership rules specified in phase 1, not discovered in phase 5** — a value crossing the bridge either *moves* (Wyrd relinquishes; Python owns; re-entry is a new value) or is *shared read-only* under an explicit pin with journaled lifetime. No third mode.
- **WebAssembly Component Model** as the plugin ABI and the portable sandbox target.
- **Model formats**: StableHLO/ONNX import-export at the tensor phase; safetensors-class weight artifacts in the store from the Weft MVP (they are just artifacts).
- **Agent protocols**: MCP/A2A at the Weft adapter layer (§10.2).

---

# 12. Toolchain

One binary, cargo-shaped: `wyrd` — subcommands `build`, `run`, `test`, `fmt` (identity on canonical code), `doc`, `pkg`, `holes`, `effects`, `audit`, `verify`, `trace`, `replay`, `why`, `durable`. The daemon is `weftd`. Every subcommand has a `--json` face with a versioned schema (§5.3's contract extended to the whole toolchain): **the entire toolchain is an API for agents first and a CLI for humans second**, and is tested that way — agent-loop integration tests (generate → check → repair against structured diagnostics) sit in CI beside unit tests.

Human-facing non-negotiables: instant formatter, excellent diagnostics rendering, LSP for VS Code/Zed/Neovim/JetBrains, IR and effect-row viewers, trace/provenance browser (`wyrd why` as a UI, not just a printout), package dependency and capability-ceiling graphs. A trust substrate with bad tooling is a paper substrate.

Performance introspection is a first-class diagnostic mode from the tensor phase onward: *why is this slow, where are the copies, why did this run on CPU, why was this kernel not fused, why is this nondeterministic* — each answerable in structured form.

---

# 13. Implementation Phases and the MVP

Vertical slices; each phase ends in something demonstrable. Tensors sit deliberately in the middle of the line, not the front — the trust kernel is the wedge and ships first.

**Phase 0 — Language kernel.** Parser, canonical form, content-addressed store, name resolution, type checker, effect inference, tree-walking interpreter, `fmt`, structured diagnostics, LSP skeleton, `holes`. *Demo: spec-first workflow — declare signatures with holes, fill them, watch the checker localize errors, all diagnostics consumable as JSON.*

**Phase 1 — Trust kernel (the MVP centerpiece).** Capabilities + broker (in-process), minimal labels (dynamic taint at sinks + declassify), the journal, `replay`, durable functions (local), principals, policy-lite, embedded `libweft`. *Demo: the flagship (§1.4, Appendix A), minus solver-grade obligations — property-test grade at this phase.*

**Phase 2 — Weft daemon + SDKs.** `weftd`; Python and TypeScript SDKs with the coarse-grained guarantees of §10.4; OTel export; MCP adapter; process/wasm sandbox backends. *Demo: an existing Python agent stack runs under Weft with journaled, budgeted, replayable tool calls — no Wyrd code required.*

**Phase 3 — Native + portable.** Cranelift AOT/JIT; Wasm component target; C ABI; test/bench runners. *Demo: a Wyrd tool compiled to a Wasm component, running brokered inside a foreign host.*

**Phase 4 — Contracts at solver grade.** SMT discharge over the decidable fragment; obligation reports in packages; `verify` in CI; Lean export experiment. *Demo: the flagship, now with "3/3 obligations solver-discharged."*

**Phase 5 — Tensors.** §9.1 in full: symbolic shapes + solver, `dyn` boundaries, CPU backend, DLPack, StableHLO/ONNX import-export. *Demo: import a model, run it under capability/label policy, journal every inference.*

**Phase 6 — Autodiff.** §9.2: pure-region AD, custom_grad, linear tapes, gradient checker, `jit` via Cranelift. *Demo: train a small model with a bit-exact `strict` replay of the training run.*

**Phase 7 — Lowering and scale.** MLIR dialects, StableHLO lowering, GPU backends via the ecosystem; cluster adapters; distributed durable actors. *Demo: the same program, laptop to cluster, journal intact.*

**The solo-scale MVP ("Wyrd Mini") = Phases 0–1** plus the Python SDK slice of Phase 2. Interpreter-only, single machine, no tensors — and already the only system in existence that runs the flagship demonstration. That is a portfolio-defining artifact and a community-founding one; everything after it compounds on a substrate people can hold.

---

# 14. Stability, Governance, Licensing

**Spec-first culture.** A written language specification, formal grammar, memory model, effect/capability/label semantics, journal format spec, and diagnostic-code registry — begun in 0.x, normative at 1.0 — with a conformance suite designed for the possibility of second implementations. The stability ladder: **1.0** core language + canonical form + diagnostics registry; **2.0-class** commitments for ABI + artifact/package formats; **3.0-class** for the journal wire format and distributed protocols. LTS releases on a published cadence. Diagnostics, JSON schemas, and the journal format are governed as compatibility surfaces equal to syntax — because agents and auditors depend on them the way linkers depend on ABI.

**Licensing.** Apache-2.0 for compiler, runtime, kernel, SDKs (patent grant matters at this layer); the specification under an open documentation license; the trademark held tightly now and destined for a neutral foundation once there is something worth capturing — the Rust playbook, minus its governance stumbles where avoidable.

**Governance.** BDFL-with-RFCs while the design needs taste more than process; a foundation when adoption needs neutrality more than speed. **Vendor independence is a stated permanent commitment**: no model vendor, chip vendor, or cloud may own the substrate, because (§1.3) a trust layer owned by a platform is a contradiction the market now has a $3.9B object lesson in.

---

# 15. Risks, Named and Priced

1. **Effect-system ergonomics collapse** (checked-exceptions fatigue). Mitigations: inference-first, invisible rows, elaboration-as-tooling, small mechanical core set, annotation burden as a tracked release KPI (§6.1). Kill criterion: if stdlib annotation burden cannot be held to the published target by 0.9, the effect surface gets redesigned before 1.0, not after.
2. **Capability-threading fatigue.** Mitigation: scoped grant contexts with hard principal boundaries (§6.2). Open question flagged for adversarial review (§18).
3. **Label unsoundness or label unusability.** Mitigation: hybrid checking with honest scope (mistakes and drift, not covert channels); dynamic-at-sinks first, static boundaries grown from evidence (§6.3).
4. **Journal overhead.** Mitigation: pure-region elision, hash-dedup, checkpoints, published overhead budget as a release gate (§7.6).
5. **Content-addressing tooling debt.** Mitigation: Unison's proof of payability; tooling excellence budgeted as core work, not polish (§5.2, §12).
6. **Verification over-promise.** Mitigation: graded obligations, honest labeling of statistical vs solver vs runtime evidence, optional-by-default (§5.4).
7. **Determinism theater.** Mitigation: three named modes with stated costs; GPU realities surfaced as diagnostics, never hidden (§7.3).
8. **Python-ecosystem gravity.** Mitigation: the Trojan-horse sequence — SDKs first, language as payload (§4.2); DLPack + free-threaded bridge specified early (§11.4).
9. **Scope explosion** — the disease that kills ambitious language projects. Mitigation: the kernel/adapter split (§10), the four-item kernel list as a constitutional constraint, phases that each end in a demo.
10. **Solo-developer reality.** Mitigation: Wyrd Mini as a complete, unprecedented artifact at Phases 0–1; community formation at the MVP, not after the cathedral; agentic implementation leverage (this project's subject is also its workforce — Wyrd is built *with* the machine authorship it is built *for*).
11. **Casual-use friction** ("all this trust machinery for a script?"). Mitigation: profiles — `wyrd run --dev` defaults to permissive grants + `replay` mode with everything still journaled; strictness is graduated, answerability is not.
12. **Naming risk.** Trademark/domain sweep for Wyrd and Weft pending (§17); fallbacks on file.

---

# 16. What Makes Wyrd Distinct

One sentence: **Wyrd is the first systems language designed on the premise that machines write the code — where authority, behavior, data flow, and history are typed, granted, labeled, and journaled, so machine-written software can be trusted, audited, replayed, and resumed by construction.**

The stack of claims, each individually defensible, jointly unoccupied: machine-canonical, content-addressed code with authorship provenance; effects × capabilities × labels under one policy layer; one journal yielding audit, replay, and durability; supervised durable actors as the agent substrate; graded contracts as the review interface; a four-service runtime kernel that rides — rather than replaces — the existing AI and infrastructure ecosystems.

---

# 17. Names and Meaning

**Wyrd** — Old English: *fate*, specifically fate as something *woven* — the thread of how a thing came to be. The journal is a program's wyrd: the woven, inspectable record of everything that made its outputs what they are. Four letters, greppable, ancient, slightly uncanny; the "weird" homophone follows the self-deprecating naming tradition that served Rust and Git well.

**Weft** — the thread carried across the warp to make cloth. The runtime weaves executions into a single coherent record; language and runtime share one textile metaphor — Wyrd spins the thread, Weft weaves it.

House vocabulary stays technical (journal, broker, store, replay) — the mythology is for the README, not the man pages. **Action item before any public artifact:** full trademark and domain sweep for both names across software classes; spot-checks so far show the devtools space clear, with unrelated-sector collisions only (a tabletop-games company for Wyrd). Fallbacks on file, in order: **Loam** (language, warm-neutral register), **Koine + Stoa** (language + runtime, interop-forward register).

---

# 18. Open Questions for Adversarial Review

Numbered so stress-test sessions can target them:

1. **Grant contexts vs ambient-authority creep** (§6.2): does the `grant … in` sugar reintroduce ambient authority through the back door? Attack the desugaring and the principal-boundary rule.
2. **Effect-row invisibility** (§6.1): find the program where invisible polymorphic rows produce action-at-a-distance surprises that visible annotations would have caught.
3. **No-color concurrency** (§8.6): does effect-based scheduling genuinely avoid the async split, or does it hide blocking costs that bite under load? Attack with a mixed CPU/IO workload design.
4. **Second-class borrows** (§8.3): enumerate the real programs (not puzzles) that the restriction makes painful; decide whether the simplification survives contact.
5. **Journal at agent scale** (§7.6): model the event volume of a 10k-actor system against the overhead budget; find the workload that breaks hash-chaining or storage assumptions.
6. **Dynamic labels at sinks** (§6.3): construct the leak that slips a label past sink-checking through interning, caching, or error paths; decide what minimum static surface is actually required.
7. **Durable migration UX** (§7.4): pin-to-hash solves correctness — does it create operational hoarding of in-flight versions? Design the operator story.
8. **SDK gradient credibility** (§10.4): can the coarse/fine distinction be communicated without either overclaiming for Python or underselling Wyrd? Attack the marketing sentence, not just the semantics.
9. **Content-addressed store as attack surface** (§5.2, §11.1): poisoning, hash-collision policy, garbage collection of orphaned definitions, private-code redaction versus append-only history.
10. **The flagship demo's weakest beat** (§1.4): which of the five beats is most likely to be quietly faked by a competitor's marketing, and what makes Wyrd's version legibly real?

---

# Appendix A. The Flagship Demonstration — Target Transcript

```text
$ wyrd holes forecast.core --json | agentctl assign --model claude-x
# agent drafts a body for fetch_retrying against its signature

$ wyrd verify --patch 7f3a91…
✗ REJECTED  [W2107 capability-exceeds-grant]
  fetch_retrying calls std.net.raw_socket
  requires: io.net via cap Net (unrestricted)
  caller grant: Net{hosts: ["api.weather.gov"], 100/h}
  suggested: use api.get within granted hosts
  machine: {"code":"W2107","def":"7f3a91…","need":…,"grant":…}

$ agentctl revise --with-diagnostics
# agent resubmits

$ wyrd verify --patch 9e11c4…
✓ ACCEPTED
  obligations: 3 total — 2 solver-discharged (Z3), 1 property-tested (10^5, 0 fail)
  author: model:claude-x@2026-05  instruction: b2c4f0…  principal: agent:patchbot

$ wyrd run --record forecast.main
run 01JX8…  complete  journal a8ff02…  (1,204 events, 3 model calls, $0.0093)

$ wyrd replay a8ff02… --strict
✓ identical  1,204/1,204 events  outputs bit-equal

$ wyrd why a8ff02… --output forecast.pdf
forecast.pdf ← render(report) ← assess(obs) ← fetch_obs
  code:    9e11c4… (model:claude-x, verified 3/3)
  data:    api.weather.gov/obs/PDX @ 2026-07-20T14:02:11Z (resp 44d1…)
  grants:  Net{api.weather.gov, 100/h, spent 4}  ModelRef{local/qwen3, 2,113 tok}
  policy:  NoPrivateDataToRemoteModels@v3 (active, no declassifications)
  seeds:   pcg64:42 (journaled)
```

Five beats: **rejection by grant → verified acceptance → recorded run → bit-exact replay → total causal answer.** No shipping system performs all five. The MVP performs all five small.

# Appendix B. Core Effect Vocabulary (draft)

`io.fs.read`, `io.fs.write`, `io.net`, `io.proc` — external interaction, capability-gated. `clock`, `random`, `env` — ambient observations, journaled and virtualizable. `spawn` — task creation, topology journaled. `ffi` — foreign calls, broker-bounded. `unsafe` — checked-guarantee suspension, audited. `abort` — task-fatal failure, supervision-visible. User effects via `effect` declarations; everything else is a library.

# Appendix C. Glossary

**Algebraic effects / handlers** — language mechanism where operations (e.g., `random.next`) are declared abstractly and given meaning by enclosing handlers; enables one code body to be run, mocked, seeded, journaled, or replayed by swapping handlers. **Attenuation** — deriving a strictly weaker capability from a stronger one. **Canonical form** — the single permitted rendering of any construct; formatter-defined, hash-relevant. **Capability (object-capability model)** — an unforgeable value that both designates a resource and authorizes its use; no value, no access (lineage: E language, FreeBSD Capsicum, Fuchsia handles). **Content-addressed storage (CAS)** — storing immutable objects under the hash of their contents; identity = content. **Cranelift** — a Rust-native code generator suited to fast JIT/AOT bring-up; simpler than LLVM. **Declassification** — the explicit, audited act of lowering a value's confidentiality label. **DLPack** — the de-facto standard for zero-copy tensor exchange between frameworks (PyTorch, JAX, NumPy). **Durable execution** — running long-lived workflows so that crashes resume from a journaled history rather than restarting (Temporal-class semantics). **Information-flow control (IFC)** — tracking labels on data through computation to constrain where it may flow (research lineage: JIF and successors). **MCP / A2A** — open protocols for exposing tools to models and for agent-to-agent communication. **MLIR** — extensible multi-level compiler infrastructure for heterogeneous hardware; the substrate of modern ML compilers. **Principal** — the identity (human, service, or model+version) an execution runs as. **Row polymorphism (effects)** — typing functions as performing "these effects plus whatever their arguments perform" without naming the remainder. **SMT solver** — automated prover for decidable logic fragments (Z3-class), used to discharge contract obligations. **StableHLO / ONNX** — portable operation sets / interchange formats for ML models across frameworks and compilers. **Structured concurrency** — tasks owned by lexical scopes that join or cancel them; no orphan tasks. **Supervision tree** — Erlang/OTP pattern: processes monitored by supervisors that restart, back off, or escalate on failure. **WebAssembly Component Model** — an ABI for sandboxed, interoperable Wasm modules with typed interfaces.

---

*End of foundational document. Prepared for adversarial review; open questions in §18 are the intended targets.*

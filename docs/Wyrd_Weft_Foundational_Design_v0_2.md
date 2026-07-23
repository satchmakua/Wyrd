# WYRD + WEFT

## Foundational Design Document

**Wyrd** — a systems programming language designed for machine authorship.
**Weft** — the runtime that executes Wyrd programs as journaled, replayable, capability-brokered computation.

**Version:** 0.2
**Status:** Foundational design — prepared for implementation planning and continued adversarial review
**Date:** July 2026
**Naming:** "Wyrd" and "Weft" are adopted pending a trademark and domain sweep plus a buyer-facing name test (§21.2). Fallback candidates are on file.

**One-sentence positioning:** Wyrd is the language machines write and humans trust; Weft is the loom it runs on.

---

# 1. Thesis

## 1.1 The discontinuity

For seventy years, programming languages have been designed around one constant: a human writes the code. Every ergonomic decision — syntax sugar, naming freedom, stylistic latitude, prose error messages — optimizes for a person at a keyboard.

That constant has broken. By 2026, a large and growing fraction of production code is drafted by language models operating as agents: proposing patches, writing services, generating kernels, wiring integrations. The trajectory only steepens. The bottleneck of software is shifting from *writing* code to *trusting* code — trusting that a function written by a model does what its specification says, touches only what it was permitted to touch, and can be audited after the fact.

The industry's current answer to that trust problem lives entirely outside the language: microVM and container sandboxes that contain the blast radius of agent-generated code. These products exist because agent code cannot be fully reviewed before it runs. Their security model is quarantine — if something goes wrong, destroy the box. Quarantine is necessary. It is also blind: a virtual machine boundary cannot express *"this function may read these three files, spend five dollars against this budget, and its output carries taint from a private source."* Only language semantics can express that, and no production language does.

## 1.2 The claim

Wyrd's claim is that **trust for machine-authored code is a language and runtime problem**, and that solving it at that level is the defining systems-programming opportunity of the next decade — comparable to what memory safety was for the last one.

Rust demonstrated the pattern: take a property everyone handled with process discipline and tooling (memory safety), move it into the type system, and an industry reorganizes around the language that did it. Wyrd applies the same move to a different property: **bounded authority and total answerability for code whose author is a machine.**

Concretely, a Wyrd program is:

- **Legible by construction.** One canonical form per construct; definitions stored by content hash; diffs are semantic; authorship — human or model, which model, against which instruction — is recorded in the artifact itself (§6).
- **Bounded by construction.** What code *can attempt* is visible in its type (effects); what an execution *may actually do* is limited by explicit, attenuable, metered, revocable grants (capabilities); what data *may flow where* is governed by labels and policy (§9, §11).
- **Answerable by construction.** Every external interaction of every execution is journaled. The same journal yields audit ("what produced this output?"), replay ("show me that run again"), and durable resumption ("continue from where the crash happened") (§13).

## 1.3 What Wyrd guarantees, and what it does not

Stated at the top, because the difference is the whole discipline of this document:

> Wyrd guarantees that machine-written code is **bounded, auditable, and replayable**. It does not guarantee that machine-written code is **correct**.

Correctness of intent remains a human judgment, exercised through specifications and capability grants (§6.7). Everything Wyrd promises is a property a compiler or a broker can decide. That restriction is not modesty; it is the source of the design's leverage (§2).

## 1.4 Why now, and why this is winnable

Four converging facts define the opening:

1. **Machine authorship is mainstream and accelerating.** Agent workloads run inside a large share of major enterprises; sandbox-execution platforms have grown by orders of magnitude in under two years. The demand curve for "run machine-written code safely" is the steepest in infrastructure.
2. **The performance lane is closed; the trust lane is open.** The "fast portable AI kernels" position is now held by Mojo/MAX under Qualcomm's ownership — a chip giant's strategic asset. Competing there is unwinnable and unnecessary. The "pleasant language for AI-assisted authoring" position is being explored by MoonBit. The *trust substrate* position — capability security, information flow, journaled execution, verifiable machine authorship, in one coherent semantics — is held by no one.
3. **The independence advantage.** A trust substrate must be neutral to be trusted. Wyrd is unaffiliated with any model vendor, chip vendor, or cloud. That neutrality is structural: the value of a substrate collapses the moment one platform owns it, a paradox now visibly attached to vendor-acquired languages. Neutral infrastructure of this kind is funded by consortium — the Linux, LLVM, Kubernetes, and Rust pattern — and §19.3 names the coalition.
4. **Independent convergence on the diagnosis.** The security research community has already arrived at this design from a different direction. Google DeepMind and ETH Zurich's CaMeL — *Defeating Prompt Injections by Design*, 2025 — defends agents by extracting control flow from the trusted request, quarantining untrusted data from tool access, and running the result under a custom interpreter that tracks the provenance of every value and enforces capability policies before each tool call. That is capabilities, labels, policy, and a trust boundary (§9.4, §11.3, §11.4, §12) built as a bolt-on interpreter because no language provides them. The historical rhyme is exact: the industry did not defeat SQL injection with better detection but with prepared statements — an architectural change that made the attack unexpressible. In application security, 99% detection is a failing grade, because the attacker's job is to find the remaining 1%. Wyrd's claim is that the same architectural move belongs in the language, where it can be checked rather than interpreted.

## 1.5 The demonstration that defines success

The project's north star is a single end-to-end demonstration, achievable at MVP scale, that no system performs today:

> An agent submits a patch to a Wyrd codebase. The compiler **rejects** it: the patched function attempts network access outside the capability its caller grants. The agent revises **from the diagnostic alone**. The accepted patch carries **discharged obligations** — structural checks total, arithmetic checks solver-discharged, deeper properties property-tested and labeled as such — and a complete **authorship record**: which model, which version, against which instruction hash. The program runs; every external interaction lands in the **journal**. On another machine, `wyrd replay` reproduces that recorded run exactly, and `wyrd why` answers, for any output, the full causal chain that produced it: code hashes, data hashes, model calls, capability grants, seeds, costs.

Every phase of the roadmap (§17) exists to make one more beat of that demonstration real. Appendix A shows the target transcript.

## 1.6 What Wyrd is not leading with

Wyrd does not lead with tensor performance. AI-era compute is served by an excellent and brutally competitive compiler ecosystem — MLIR, StableHLO, XLA, Triton, Mojo/MAX — and Wyrd's strategy is to *stand on it through interoperation* (§14.1, §16.4), not to re-fight it. Tensors, shape types, and autodiff are designed (§14) and phased (§17), but they are the payload, not the wedge. The wedge is trust, and within trust, the wedge is **capabilities** (§2.4).

---

# 2. The Governing Law

## 2.1 The coupled spine

Three problems that look independent are the same problem:

- **Metatheory.** How many mechanisms can one team specify and prove sound?
- **Learnability.** How does a model write a language that has no pretraining corpus?
- **Fundability.** Who pays for neutral infrastructure for a decade?

All three are downstream of one question: **what, exactly, can the compiler decide?**

A property the compiler can decide is a property a model can be trained against, because the compiler is the reward signal — this is precisely the mechanism that made a sub-gigabyte-corpus formal language like Lean 4 model-writable, through iterative synthetic generation with the checker as verifier. A property the compiler can decide is also a property that yields an audit artifact, which is the thing a regulated buyer funds. A property the compiler *cannot* decide generates annotation burden, false positives, unprovable claims, and marketing that collapses under scrutiny.

> **Checkability, learnability, and fundability are one problem.** The parts of Wyrd a compiler can check are the parts a model can learn to write, and are the parts an institution will pay for a guarantee about. Design the checkable surface well and all three move together; leave it thin and all three stall together.

## 2.2 The Checkable Surface Law

Every proposed feature is scored on three axes before it is admitted anywhere:

| Axis | Question | Failing answer |
|---|---|---|
| **Decidable** | Can the compiler settle this without human hints, in near-linear time, with a low false-positive rate? | "With a few `assert` hints" / "usually" |
| **Learnable** | Can a model converge to correct usage from compiler feedback alone, without pretraining exposure? | "Once there's a corpus" |
| **Purchasable** | Does the resulting artifact answer a question an institution is already paying humans to answer? | "It's more elegant" |

**Placement rule.** High on all three → the kernel. High on decidable and purchasable but needing elaborate machinery → an elaborated checker (§8). Low on decidable → runtime enforcement or library, never a static promise. Low on all three → cut.

This law is the admission criterion for every feature in this document, and §8's architecture is its direct consequence.

## 2.3 Corollary: broad and shallow beats narrow and deep

Given a fixed engineering budget, coverage beats depth:

- **Broad and shallow** — every function's effects, every call's authority, every tensor's shape, every value's resource class. Cheap, decidable, total, learnable, and each produces an audit artifact.
- **Narrow and deep** — full functional correctness of one chosen function. Expensive, undecidable in general, dependent on human-written lemma hints, and it produces one artifact.

Wyrd optimizes for the first. A competitor can claim "proved." Nobody can fake a *total structural check across an entire codebase*, which is the claim Wyrd can actually make and defend (§11.1).

## 2.4 What leads

Applying §2.2 to the three trust mechanisms gives an unambiguous ordering, and it settles what the project leads with:

| Mechanism | Decidable | Learnable | Purchasable | Verdict |
|---|---|---|---|---|
| **Capabilities** | High — holding a value or not is not a research question | High — the *shape* (dependency injection, passing a handle instead of reaching for a global) is ubiquitous in the training distribution; only the *enforcement* is novel, and enforcement is what the compiler teaches | High — over-broad agent authority is the failure institutions are actively paying to prevent | **Leads** |
| **Effects** | High | High | Medium — enables the above | Ships with capabilities |
| **Labels** | Low static / high dynamic | Medium | High | Later, and layered (§11.3) |

**Capabilities lead.** Effects ride with them, because capabilities need effects to be statically checkable. Everything else layers on top.

---

# 3. Design Goals

**G1 — Semantic trust for machine-authored code.** The language must make authority, behavior, and data sensitivity *visible in the program* and *enforceable by the runtime*, at a granularity no external sandbox can reach. This is the project's reason to exist; every other goal serves it.

**G2 — Total answerability.** Any execution must be able to answer: what code (by hash), what data (by hash), what author (human or model, against what instruction), what grants, what external interactions, what seeds, what cost — and must be replayable and resumable from the same record.

**G3 — Code as durable artifact.** Definitions are content-addressed, canonically formatted, contract-carrying values in an append-only store. Names are metadata. Exact dependency identity, free incremental caching, in-flight version pinning, and per-definition authorship provenance fall out of this representation.

**G4 — A kernel small enough to prove.** The kernel (§9) defines values, types, ownership, one-shot effects, capabilities, and principals — and nothing else. It gets a written calculus and a mechanized soundness proof (§10). Everything else is an elaborated checker, a runtime service, or a library. "Small stable core" is a theorem obligation here, not a slogan.

**G5 — Interoperation as the adoption strategy.** Weft ships with Python and TypeScript SDKs before Wyrd is usable for applications; Wyrd speaks C ABI, DLPack, WebAssembly components, StableHLO/ONNX, and the agent protocols rather than demanding ecosystem purity. Purity kills adoption; Wyrd rides existing ecosystems the way TypeScript rode JavaScript.

**G6 — Learnability as a measured property.** The language is only as good as a model's ability to write it from compiler feedback alone. Convergence-under-repair is a benchmarked, gated release metric (§7), not an aspiration.

---

# 4. Non-Goals

Stated bluntly, because scope discipline is the difference between this project and a graveyard of ambitious languages:

1. **Not a Python replacement, on day one or any day.** Python remains the interface language of research. Wyrd interoperates bidirectionally and wins workloads, not loyalty oaths.
2. **Not a kernel-performance contender at launch.** No claim of beating Mojo, Triton, or XLA-compiled code on kernels. Wyrd imports and orchestrates their outputs; native tensor codegen arrives late and honestly (§14.1, §17).
3. **Not English-as-programming-language.** Natural language is an interface and a specification medium; the durable substrate is precise, typed, canonical, and testable. A model *writes* Wyrd precisely because Wyrd is not prose.
4. **Not an agent framework.** Wyrd provides the primitives frameworks are made of — typed tools, capability grants, durable supervised processes, journaled traces. Opinionated planning loops and cognitive architectures belong in libraries that compete above the substrate.
5. **Not a bootable operating system, initially.** Weft runs on Linux, macOS, Windows, cloud, and browsers via WebAssembly. If the ecosystem ever justifies a dedicated OS personality for AI appliances, the capability-kernel design leaves that door open (§15.6). Building it first would be a trap.
6. **Not a blockchain, and not a compliance product.** The journal is hash-chained and signed for tamper evidence, not consensus; no tokens, no distributed ledger. Policy-as-code serves engineering trust. Regulatory alignment is a *funding vector* (§19.4), never a product goal: Wyrd ships no compliance features and maps itself to no framework — the artifacts audit regimes demand simply fall out of the substrate.
7. **Not a correctness oracle.** Per §1.3, Wyrd bounds and records machine-written code; it does not certify that the code does what was meant.
8. **Not baking in today's AI fashions.** No transformer opcodes, no vendor model APIs, no prompt-format assumptions in the kernel. The kernel encodes computation, authority, flow, and record — concepts that survive architecture churn.

---

# 5. Position, Wedge, and Adoption

## 5.1 The four-lane map

The competitive landscape sorts into four lanes. Wyrd's position is defined by what it refuses to fight for as much as by what it claims.

**Lane 1 — Kernel performance and hardware portability.** Mojo/MAX (Qualcomm-owned), Triton, JAX/XLA, MLIR-based vendor stacks. Closed to newcomers by capital and headcount; open to Wyrd as a *dependency* through StableHLO/ONNX import and, later, MLIR lowering.

**Lane 2 — Languages ergonomic for AI-assisted authoring.** MoonBit is the serious occupant: fast compile feedback, flat structure, mandatory top-level signatures, a specification-first direction. Valuable prior art — but it addresses how pleasantly machines *write* code, not whether machine-written code can be *trusted to run*. No capability model, no information flow, no journaled execution.

**Lane 3 — Agent infrastructure.** MicroVM and container sandboxes; durable-workflow orchestrators (Temporal, Restate, DBOS, Inngest), which repositioned around agents through 2025–2026; protocols (MCP for tools, A2A for agent-to-agent); and the identity layer standardizing on OAuth token exchange with delegation chains. Two occupants deserve specific attention because they are nearest:

- **Golem Cloud** is the closest existing analog to the Weft kernel: durable execution on WebAssembly components with an operation log, per-agent sandboxing, tools and network as explicit grants, runtime-enforced quotas, and journaled grants, under the banner of trust by construction. Its guarantees stop at the component boundary — inside a component, code has ordinary ambient authority over whatever the sandbox permits, cannot express a spend budget on a function, cannot track a label through a computation, and cannot reject a patch at compile time for exceeding its caller's grant. Golem is process-granular; Wyrd is expression-granular. That is the guarantee ladder (§5.2) with a named opponent, and §20.2 records the strategic decision it forces.
- **CaMeL** (§1.4) is the closest existing analog to the trust semantics, implemented as an interpreter for a restricted Python-like language rather than a systems language: no compilation, no ownership, no static effects, no journal, no durability, no authorship provenance.

Everything in this lane operates *outside* the code or at a coarse boundary. Weft adapters treat the lane as complementary substrate rather than competition (§15.2) — a Wyrd component running under a durable WebAssembly runtime is a coherent product, not a contradiction.

**Lane 4 — Research languages carrying the needed ideas.** Unison (content-addressed definitions), Koka and OCaml 5 (algebraic effects and handlers), the E/Capsicum/Fuchsia lineage (object capabilities), the Jif lineage (information-flow labels), Erlang/OTP (supervision), Dex (the cautionary tale of shape types), Lean 4 (machine-discharged obligations, and the proof that a low-resource formal language can be made model-writable). None combine these; none target machine authorship as the organizing thesis.

The intersection — capability-secure, information-flow-aware, journaled, content-addressed, effect-typed substrate designed for machine authorship — is empty. That intersection is Wyrd.

## 5.2 The guarantee ladder

The adoption strategy leads with a runtime SDK (§5.3), which raises an obvious hazard: if the SDK is good enough, nobody pays the cost of the language. The answer is a published ladder in which the top rungs are not *worse* in Python — they are *unavailable*.

| Guarantee | Python / TypeScript SDK | Wyrd |
|---|---|---|
| Journaled external interactions | Per call | **Per effect performance** |
| Capability enforcement | Per process | **Per operation, with attenuation and revocation at every delegation** |
| Budgets and metering | Per process | Per capability, per delegation subtree |
| Replay | Per call boundary | **Per effect, exact within a region** |
| Data labels | Boundary in / out | **Per value, through computation** |
| Authorship provenance | Per file | **Per definition, by hash** |
| Code identity | Version string | **Content hash, pinned for in-flight executions** |
| Contracts | None | **Structural obligations, total** |

The bold rows are the argument for the adoption tax, stated as a table rather than assumed.

## 5.3 The adoption sequence

Languages are adopted because something people already need runs on them.

**Step 1 — Weft before Wyrd.** The Weft kernel (artifact store, journal, capability broker, replay engine — §15.1) ships as an embeddable library and local daemon with first-class **Python and TypeScript SDKs**. Teams running agents today get journaled, replayable, capability-brokered execution of their *existing* tool code at process granularity — immediately useful, and honestly labeled as coarser than what the language offers (§15.4).

**Step 2 — Per-module migration, never a rewrite.** Wyrd modules compile to native libraries and WebAssembly components callable from Python and TypeScript. Adoption starts with the module where authority actually matters — the tool-dispatch layer — and spreads from there.

**Step 3 — The SDK reports its own ceiling.** When an SDK-side operation would have been finer-grained under Wyrd, the trace says so. The product tells the truth about its own limits, which is both honest and the most effective funnel available.

**Step 4 — The flagship demonstration** (§1.5) as the recruiting artifact, published alongside the learnability number (§7.1) — the one claim no competitor can imitate with marketing.

## 5.4 Who adopts first

1. **Teams operating coding and ops agents in production** who currently stack microVMs, allowlists, and hope. They adopt the SDKs for the journal and the broker.
2. **Platform teams building internal agent platforms** who need per-tool authority, budgets, audit, and crash-resumable workflows — today assembled from a workflow engine plus a secrets manager plus a tracing stack plus glue. They adopt Weft as the coherent kernel under it.
3. **Researchers and tool-builders in verification-adjacent AI** — agent safety, code-generation evaluation, reproducibility — for whom Wyrd is the first substrate where their subject matter is native.

General application developers come later, when the toolchain earns them.

---

# 6. Designing for Machine Authorship

The premise: the primary *author* of Wyrd code is a model; the primary *reader* is sometimes a model, sometimes a human auditor; the primary *reviewer* is a human aided by machines.

## 6.1 Canonical form

There is exactly one way to render any Wyrd construct. The formatter (`wyrd fmt`) is not a style tool; it is part of the language definition — the grammar's canonical projection. Whitespace, ordering of declarations within equivalence classes, delimiter placement: fixed.

Consequences: diffs are semantic, never stylistic; generation targets are deterministic; two definitions are identical iff their hashes are identical; models never spend attention on style negotiation; codebase-wide statistical properties stay stable enough to make anomaly detection on machine-written code feasible.

Syntax remains deliberately boring — the Rust/TypeScript/Python family surface in §9.9 — because models are trained on oceans of mainstream syntax and transfer degrades with exoticism. Wyrd does not contort its grammar to save tokens on today's tokenizers; token economics change yearly, canonical predictability compounds forever.

## 6.2 Content-addressed definitions

A Wyrd definition (function, type, trait, constant) is stored by the hash of its canonical, name-erased syntax tree. Names are metadata bound in a namespace layer; the codebase is an append-only store of immutable definitions plus a mutable mapping of names to hashes.

The four benefits that justify the cost, and they are the load-bearing ones:

- **Exact dependency identity.** A definition depends on *hashes*, not names; version-skew failures are structurally excluded.
- **Free incremental caching.** Unchanged hash implies unchanged compilation and unchanged pure-test results, cached forever. The same keying makes call-site caching cheap for the re-execution strategies in §14.3.
- **In-flight version pinning.** A running durable execution pins the hashes it started with, which dissolves the classic durable-execution versioning trap (§13.5).
- **Per-definition authorship provenance.** §6.5 attaches to hashes.

Two honest boundaries, stated rather than discovered:

- **Renames are free inside Wyrd only.** C ABI symbols, WebAssembly component exports, published package APIs, and wire protocols are name-based contracts. Refactoring is free within the language and *versioned at every published interface*.
- **The names layer is a product, not a detail.** Browsing, search, review, and diffing must be hash-backed and name-presented. The precedent for content-addressed languages shows the paradigm's foreignness is a tooling problem; the tooling budget reflects that, and native code generation moves early (§17) because that same precedent's cautionary note is runtime performance.

## 6.3 Diagnostics as data, and the repair law

Every compiler and runtime diagnostic is a structured value first and prose second: a stable error code, source spans by hash and offset, the violated rule, the *specific* unsatisfied constraint — the effect not covered, the capability not in scope, the label that may not flow — and a machine-applicable suggested edit.

> **The repair law: every rejection carries a machine-applicable repair.** A diagnostic that reports a violation without a suggested edit is a bug with a ticket, not a stylistic shortfall.

This is not developer-experience polish. In a machine-authorship loop, the compiler is the tightest, cheapest, most reliable feedback signal an agent receives — it is the environment. Diagnostic quality and stability are therefore governed like ABI: error codes are versioned, schemas are specified, removing or repurposing one is a breaking change (§19.1). The fraction of diagnostics carrying applicable fixes is a tracked release gate (§18, G9), because §7's learnability metric depends on it.

## 6.4 Contracts as the review interface

When machines write the code, humans review *intent* and machines prove *conformance*. The function form builds the ladder in:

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

`requires` / `ensures` / `invariant` clauses are part of the definition and thus of its hash. Obligations are graded, classified, and reported honestly — the full taxonomy is §11.1. The unit of review is the obligation report; the human asks "is this the right specification?" and the machine answers "the code meets it, to this grade, in this class."

## 6.5 Authorship provenance

Every definition records, in the artifact store: the **principal** that authored it (`human:<identity>` or `model:<name>@<version>` with session reference), the **instruction hash** — the content-addressed prompt or specification the code was written against — and the **verification status** at admission. Every edit appends; history is immutable.

Previously unanswerable questions become database queries: *show every definition authored by model X version Y currently reachable from production; which specifications produced code that later failed its contract; did any accepted patch's instruction hash differ from the ticket it claims to implement.* When a model family is found to have a systematic flaw, the blast radius is a query rather than an archaeology project.

## 6.6 Specification-first workflow: signatures and holes

Wyrd admits **declared-but-unimplemented** definitions — a full signature with a hole body:

```wyrd
fn dedupe_customers(batch: List[Customer], store: &CustomerStore)
    -> Result[MergeReport, MergeError]
    uses { io.fs.read }
    requires batch.len() > 0
    = ???
```

Holes typecheck against everything known; the toolchain enumerates open holes with their full obligations (`wyrd holes --json`). This is the native workflow for specification-first delegation: a human or planning agent writes signatures; implementing agents fill holes; the compiler guarantees each fill stays inside its declared bounds *before* review happens. The hole *is* the task specification.

## 6.7 The human position

None of this removes humans; it repositions them. Humans own specifications, capability grants, policy, and declassification decisions — the four places where *values* enter the system. Machines own implementation, proof search, and mechanical review. The language's job is to make that boundary crisp enough to hold under volume: a person who grants a capability and approves a specification can be confident nothing outside those decisions is in play.

---

# 7. The Learnability Program

Wyrd is designed for machine authors and is simultaneously the kind of artifact machine authors handle worst: a new language, with no pretraining corpus, carrying semantics that have no direct analog in the training distribution. This is the project's central research bet. It is not unprecedented — the theorem-proving ecosystem made a sub-gigabyte-corpus formal language model-writable using exactly the loop described below — but it is expensive, and it is treated here as a funded program with a falsifiable metric rather than an assumption.

## 7.1 WyrdBench and convergence-under-repair

The metric is **convergence-under-repair**: *given only the specification and the compiler's structured diagnostics — no pretraining exposure, no human hints — does a frontier model reach a compiling, obligation-discharging solution within N repair rounds?*

`WyrdBench` spans the checkable surface: capability threading, effect discipline, hole-filling against signatures, shape-correct numeric code, contract satisfaction, and repair from diagnostics. Results are published per release as pass@1-with-repair at N ∈ {1, 3, 5}. **If the number stalls, the language surface is the defect, not the model** (§18, G1).

## 7.2 Constrained generation: the compiler as sampler, not just as judge

The repair loop (§6.3) treats the compiler as a judge that rejects after the fact. There is a second, stronger use of the same static structure: **constrain the model's decoding so invalid programs cannot be emitted at all.**

The technique is established. Grammar-constrained decoding masks the sampler so only tokens keeping the output syntactically valid may be chosen. The important finding is how little that buys: only a small fraction of both compilation errors and functional errors in machine-written code are syntactic — a few percent. Syntax was never the problem. But extending the constraint to **types** — admitting only tokens that keep the partial program completable to a well-typed one — resolves on the order of half again as many compilation errors as unconstrained decoding, at moderate sampling overhead. Constraining on semantics works; constraining on syntax does not.

**Why this matters disproportionately for Wyrd.** Every mainstream language offers a decoder one useful thing to constrain against: types. Wyrd offers four — types, **effect rows**, **capability requirements**, and shapes — all statically decidable, all present in the partial program, all checkable incrementally. The design's static structure is unusually rich precisely because §2.2 admitted only decidable properties, which means the surface built for provability is *the same surface* that is constrainable. In the limit this makes a strong statement literally true at the sampling layer rather than the review layer:

> A model generating Wyrd under a completion-constrained decoder cannot emit a capability violation, because no token that leads to one is ever sampled.

**What this requires from the compiler, and it is not free.** A conventional compiler answers "is this program valid?" A constrained decoder needs "can this *prefix* still be completed into a valid program?" — an incremental completion engine, not a batch checker. That is a real engineering commitment and it must be designed in from Phase 0 rather than retrofitted: the type checker, effect inference, and capability checker each need an incremental, prefix-answering mode. The incremental query architecture already required for editor tooling (§16.2) is most of what this needs.

**Status.** A named workstream on Track A (§17) alongside the corpus program, with the same justification: both convert the checkable surface into learnability. Constrained decoding lowers the number of repair rounds G1 measures; the corpus program lowers the number the model needs unaided. They attack the same metric from opposite ends, which is why §7.5's split matters — both operate only on the checkable half.

## 7.3 The corpus track

Adapted from the method that is already proven on an analogous low-resource formal language, and run as a parallel track from the first phase:

1. **Translation bootstrap.** Mine permissively-licensed Rust and Python, translate to Wyrd, keep only what compiles and passes tests. The compiler is the filter; bad translations are discarded automatically.
2. **Expert iteration.** Sample solutions, verify with the compiler and test suite, fine-tune on what verified, repeat.
3. **Verifier-guided self-correction.** Train explicitly on diagnostic-to-repair pairs, which is the behavior the product needs at inference time anyway.
4. **Publish everything.** Corpus, benchmark, and a fine-tune under permissive terms, so the ecosystem inherits the work instead of each adopter repeating it. This is also a consortium deliverable (§19.3).

## 7.4 Why the surface is shaped the way it is

The learnability program and the Checkable Surface Law are the same constraint seen twice. **The oracle's coverage is the corpus program's leverage:** every property the compiler decides is a property the training loop can filter on, and every property it cannot decide is a property the model must guess at. That is the operational reason §2.3 prefers broad shallow checks, and the reason capabilities lead (§2.4) — their *shape* is ubiquitous in the training distribution (passing a handle rather than reaching for a global), and only their *enforcement* is novel, which is exactly the part the compiler can teach.

## 7.5 Honest scope and cost

The bet splits cleanly, and only one half is being claimed:

- **The checkable half** — syntax, types, effects, capabilities, shapes, resource discipline — is learnable by a known method at a known kind of cost.
- **The intent half** — does the code do what was meant — is bounded by what the contract system can check, which §2.3 has deliberately kept shallow. This is accepted residual risk (§20.2), not a solved problem.

The cost is real and is the project's largest unpriced item: the analogous effort required multi-million-statement synthetic corpora and sustained team effort, for a domain with a *complete* correctness oracle. Wyrd's oracle is partial. The corpus track is therefore a named line item with headcount in §19.3's funding case, not a footnote.


---

# 8. Architecture: Four Strata

## 8.1 The stratification rule

Ten mechanisms presented at one architectural level cannot be proved sound, cannot be taught to a model, and cannot be shipped incrementally. Wyrd splits them into four strata with one hard rule:

> **Strata above the kernel may not extend the metatheory.** Every construct above Stratum 0 must **elaborate** into Stratum 0 constructs — it is surface syntax plus a checker, never a new semantic primitive. A feature that cannot be elaborated away either belongs in the kernel and pays the proof cost, or it does not ship.

## 8.2 The strata

**Stratum 0 — The Kernel (proved).** Values and algebraic data types; functions; ownership (moves, borrows, second-class references, affine resources); **one-shot** algebraic effects with handlers; capabilities as affine values; principals. This is the entire formal core. It gets a written calculus and a mechanized soundness proof (§10). It is small enough for one team to hold and prove, which is what makes G4 a theorem obligation rather than a slogan.

**Stratum 1 — Elaborated Checkers (no new metatheory).** Contracts, shape types, labels, policy (§11). Each is surface syntax plus a checker plus an elaboration into Stratum 0. Each versions independently; each can be disabled per module at zero cost; **none can make the language unsound, because none adds a semantic primitive.**

**Stratum 2 — Runtime Services (Weft).** Journal tiers, capability broker, artifact store, replay engine, scheduler, durable execution, actors and supervision (§13, §15). Enforcement lives here — which is why Stratum 1's static checks can be advisory without the *system* being advisory: a static check that misses something is still caught dynamically at the sink, because every sink is a brokered capability operation.

**Stratum 3 — Libraries and Dialects.** Automatic differentiation (a compiler pass over reified graphs), probabilistic inference (a library over traced execution), evolutionary search, agent patterns, numeric kernels, frameworks (§14).

## 8.3 Placement table

| Mechanism | Stratum | Decidable | Learnable | Purchasable | Note |
|---|---|---|---|---|---|
| Ownership / affine resources | 0 | High | Medium | Medium | Proof cost accepted; simplified by second-class borrows |
| One-shot effects + handlers | 0 | High | High | Medium | Enables everything above |
| Capabilities | 0 | High | High | **High** | The wedge |
| Principals | 0 | High | High | High | First-class, with delegation lineage (§9.5) |
| Contracts | 1 | Mixed | Medium | High | Graded; shallow-and-broad by default |
| Shape types | 1 | Mixed | High | Medium | Linear fragment static, `dyn` at boundaries |
| Labels | 1 | Low static / high dynamic | Medium | High | Advisory static, enforced at sinks |
| Policy | 1 | High | High | High | Elaborates to broker queries |
| Journal (tiered) | 2 | — | — | High | Three cost regimes (§13) |
| Durable execution, actors | 2 | — | Medium | High | Built on the journal |
| Autodiff, inference | 3 | — | — | Medium | Via reification (§14.2, §14.3) |
| Evolutionary search | 3 | — | — | Low | Showcase workload |

## 8.4 What the stratification buys

- G4 becomes literally true and provable.
- The least-proven mechanism (labels) ships without placing a research bet inside the kernel.
- Any Stratum 1 checker can fail, be rewritten, or be dropped without a language break.
- The learnability program targets a small, stable surface, so the synthetic corpus does not rot every release.

---

# 9. Stratum 0: The Kernel

Everything in this section, and nothing else, is the formal core.

## 9.1 Values, types, modules

Algebraic data types (`struct`, `enum`) with exhaustive `match`; traits (interface plus generic bounds, coherence-checked); parametric generics `[T]` with associated types; `Result` and `Option` at the center of error handling; modules as namespaces over the content-addressed store (`module weave.ingest` binds names to hashes); explicit visibility, with `pub` boundaries the one place annotations are mandatory.

## 9.2 Ownership and memory

Rust's core insight, deliberately simplified:

- **Owned values, moves, borrows** (`&T`, `&mut T`) with aliasing XOR mutability.
- **No lifetime annotations in the surface language, initially.** Borrows are second-class — they may not be stored in long-lived structures — trading expressiveness for a dramatically smaller teaching and inference burden. Whether this survives contact with real programs is an explicit evidence gate (§18, G8); the designed extension is region-scoped first-class references, versioned in later if the evidence demands it.
- **Regions and arenas** for bulk allocation with scope-bounded frees.
- **Affine resources** for capabilities, handles, device buffers, and autodiff tapes — one mechanism doing quadruple duty.
- **No mandatory garbage collector** in the kernel; reference-counted cells live in the standard library.
- **Explicit mutation:** `let` immutable, `var` mutable, `&mut` visible at call sites.

## 9.3 Effects: one-shot, algebraic, with handlers

Wyrd uses **row-polymorphic algebraic effects with one-shot handlers**, tuned hard for low annotation burden.

**One-shot is permanent, and it is a load-bearing decision.** A handler resumes its captured continuation at most once. This is the choice OCaml 5 made deliberately: one-shot continuations avoid stack-frame copying and are far cheaper, and multi-shot resumption breaks standard reasoning and optimizations in the presence of mutable references. Since the kernel is built on mutation, multi-shot would be both unsound-by-default and expensive. Continuations are affinely typed from the outset — the known fix for the effects-plus-mutation interaction, taken early because retrofitting it is far more expensive than adopting it. §14.2 and §14.3 show how automatic differentiation and probabilistic inference are delivered *without* multi-shot resumption.

**The core effect vocabulary is small and mechanical.** Effects describe interaction categories, never policy judgments: `io.fs.read`, `io.fs.write`, `io.net`, `io.proc`, `clock`, `random`, `env`, `spawn`, `ffi`, `unsafe`, `abort`. Anything expressible as a policy judgment — money, sensitivity, danger — is *not* an effect; it belongs to capabilities or labels. Mutation through `&mut` is tracked by ownership, not effects; effects cover only what types cannot see.

**User-defined effects are declared operations:**

```wyrd
effect Sample {
    fn sample[T](d: Dist[T]) -> T
    fn observe[T](d: Dist[T], value: T)
}
```

**Handlers give effects their meaning,** unifying what would otherwise be several separate language features:

```wyrd
fn with_seed[T](seed: u64, body: fn() -> T uses {random}) -> T {
    var rng = Pcg64.new(seed)
    handle body() {
        random.next_u64() -> resume(rng.next())
    }
}
```

Mocking a network in tests, sandbox interposition, deterministic seeding, tracing for differentiation, and the journal's own record and replay are all *handlers*. Weft is, semantically, the ambient outermost handler for every external effect — which is what makes journaling total rather than best-effort.

**Effect polymorphism and annotation burden.** Every higher-order function is effect-polymorphic. The historical failure mode is checked-exceptions fatigue. Mitigations are structural:

1. **Inference-first.** Effects are inferred everywhere; annotations are *required* only at module-public boundaries and hole signatures — exactly where machine authorship wants contracts anyway.
2. **Row variables are invisible by default.** `fn map[T,U](xs: List[T], f: fn(T) -> U) -> List[U]` implicitly means "uses whatever `f` uses."
3. **Elaboration is a tool output.** `wyrd effects <def>` prints the fully inferred row; humans read effects far more often than they write them.
4. **Annotation burden is a gated KPI** (§18, G2). If the standard library cannot stay under the published ceiling, the design is wrong and gets revised before 1.0.

**Divergence and panics.** Recoverable failure is `Result`. Unrecoverable failure is `abort` — an effect that terminates the task and surfaces to supervision (§13.6). There is no unwinding across capability or FFI boundaries.

## 9.4 Capabilities: runtime authority as values

The object-capability model, from the E / Capsicum / Fuchsia-handle lineage: authority is an unforgeable value; you can do only what you hold. **This is the wedge** (§2.4).

**No ambient authority.** There is no global filesystem, no global network, no global clock in library code. The entry point receives root grants; everything downstream receives authority as arguments:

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

**The three operations that make authority governable:**

- **Attenuation** — derive a strictly weaker capability (narrow to hosts, paths, methods, schemas). Cheap and encouraged at every delegation point; handing an agent a root `Net` should feel as wrong as making a file world-writable.
- **Metering** — attach budgets (requests, bytes, tokens, money, wall time) consumed at use. Spend is not an effect; it is a metered facet of the capability that authorizes the spending action.
- **Revocation** — every derived capability can be killed by its deriver, immediately invalidating the whole subtree. An agent's grants die with the decision to stop trusting it, not with a redeploy.

**Effects and capabilities interlock.** Effects say *this code may attempt category X*; capabilities say *this execution may actually do X, this much, to these targets*. The static system prevents smuggling an attempt past the row; the dynamic system bounds what the attempt can reach. Neither alone suffices — a static effect row without a broker states intentions it cannot enforce.

**Capabilities are affine values** (§9.2): not duplicable by accident, droppable, explicitly clonable only where the capability's semantics permit.

**Ergonomics.** Threading capabilities through ten layers is the model's classic tax. The answer is **scoped grant contexts**: a lexical construct making named grants available to a subtree without global escape —

```wyrd
grant { net: api, fs: sandbox_dir } in {
    pipeline.run(batch)
}
```

— desugaring to explicit passing, visible in elaborated form, and **forbidden across principal boundaries**: an agent's code never inherits a grant context implicitly; it receives arguments. Convenience for trusted code, ceremony exactly where trust changes hands. Whether that balance holds is an open question (§20.3) answerable only by writing a great deal of real code, and G1/G2 will surface it before 1.0.

## 9.5 Principals, with delegation lineage

Every execution runs as a **principal**: `human:<id>`, `service:<name>`, or `model:<name>@<version>`. Principals are **first-class values**, not string tags — a decision taken now because retrofitting it is expensive and because it is what §22's expansion requires.

A principal value can be **derived** (agent A creates a sub-principal for agent B), **carries the lineage of its derivation**, can be **revoked** (killing the subtree), and appears as the same object in capability grants, journal entries, policy predicates, and authorship records. Policy can therefore quantify over principal *relationships* — "a model principal may not delegate a capability broader than its own" — which is unstatable when principals are strings.

Principals are what let one codebase safely host code of mixed provenance under different rules, mechanically enforced.

**Interoperation with the identity layer, specified rather than deferred.** The industry is building this model outside the language and converging fast: OAuth 2.0 Token Exchange (RFC 8693) has become the default primitive for agent delegation, issuing short-lived audience-bound tokens that carry an actor claim identifying the acting agent alongside the subject identifying the user, so downstream services can see the whole delegation chain. Adjacent work adds attenuable tokens carrying embedded policy for multi-hop delegation, workload identity for the agent process itself, and an emerging consensus rule that an agent's effective authority is the **intersection** of its own permissions and the requesting user's — never the union. That rule is attenuation (§9.4), rediscovered under different vocabulary.

Wyrd therefore treats a principal as **serializable to and from a delegation chain**. A principal value can be minted from an inbound token chain and exported as one at an outbound boundary, so a Wyrd program sits inside an existing identity architecture rather than beside it. Two design consequences follow, both cheap now and expensive later:

1. **Derivation must be verifiable, not merely recorded.** The known weakness in token-chain delegation is *splicing* — a compromised intermediary combining tokens to forge a chain it was never granted. Wyrd's derivation lineage is therefore cryptographically bound to its parent, so a derived principal cannot be reparented, and the binding is what gets serialized.
2. **Revocation is local and immediate.** Token systems revoke by expiry, which fails at agent execution speeds — a sixty-second token is sixty seconds of unrevoked authority. In-process, revocation of a principal or capability kills the subtree at once (§9.4); across the boundary, Wyrd exports short expiries and treats them as the weaker outer approximation of the stronger inner guarantee.

This is also the shortest bridge to adoption in enterprises that have already made identity decisions: the security architecture stays, and Wyrd makes the layer beneath it checkable.

## 9.6 Concurrency: the color lives in the handler

A function's type says *what it performs*, never *how it waits*. The concurrency strategy is chosen by which handler is installed at the top of the program:

- **Direct mode** — embedded (`libweft` linked into a host process), kernel-adjacent, no runtime: effect performances are direct blocking calls on OS threads. No fibers, no scheduler, no garbage collector. Fully embeddable.
- **Fiber mode** — the agent story, under `weftd`: the Weft scheduler handler parks fibers instead of blocking threads.

**Same source, same types, same definition hashes.** The colorless/embeddable/no-GC trilemma dissolves because Wyrd does not pick one point on it — the *deployment* picks, and the *source* is invariant. The honest cost travels with the claim: **fiber mode requires the runtime** (growable heap stacks, a scheduler); direct mode does not.

**Structured concurrency in the kernel.** Tasks are created in lexical scopes that own them:

```wyrd
scope s {
    let a = s.spawn(fetch(one, net))
    let b = s.spawn(fetch(two, net))
    merge(a.await?, b.await?)
}   // scope closes: all tasks joined or cancelled; nothing leaks
```

`spawn` is an effect; task topology is journaled; cancellation is cooperative and flows through scopes.

**Message passing as the default sharing model.** No shared mutable state across tasks except through explicitly synchronized types; the blessed pattern is ownership transfer through channels. The formal memory model stays small because the surface is small: data races are excluded by construction for safe code, and the model needs only define the synchronized types and the FFI edges.

**FFI reality.** Stack switching across the C boundary is a real cost — the tax that colorless runtimes pay at every foreign crossing. Direct mode does not pay it. Fiber mode pays it at foreign calls, and the compiler emits a diagnostic for foreign calls on hot fiber paths. Numeric work belongs in direct-mode regions or on dedicated threads; this is in the performance guide, not left to be discovered in production.

**WebAssembly, with an external dependency named.** The stack-switching proposal that would let effect handlers compile efficiently to WebAssembly is at proposal phase 3 with runtime prototypes tracked, not shipped. Until it lands: fiber mode on WebAssembly requires an Asyncify-style whole-program transformation whose code-size and speed costs will be published in the compatibility matrix — *or*, the recommended path, the component runs in direct mode with the host providing concurrency at the component boundary. The proposal is tracked as a dependency with a named owner (§20.2, item 5).

## 9.7 Error handling

Recoverable errors are values (`Result[T, E]`, `?` propagation). Unrecoverable failure is the `abort` effect: it kills the *task*, not the process, and surfaces to supervision (§13.6). No exceptions, no unwinding across capability or FFI boundaries.

**Contract violations are treated differently from failures, and the boundary is deliberate.** A failed `Result` is an expected condition; a violated `requires` clause (§11.1) means an assumption the code was built on is false, and continuing means executing code whose reasoning no longer applies. Prior capability-secure language design argues for terminating immediately in that case — the security argument being that a program operating outside its stated assumptions is exactly the state an attacker wants to keep it in. Wyrd takes the narrower version of that position: a contract violation aborts the **task** unconditionally and is never catchable as an error value, and supervision (§13.6) decides whether to restart, escalate, or stop. The task boundary is what makes this survivable in an agent runtime where killing the process would take down every unrelated actor with it. Whether the task boundary is the right unit, or whether some violations warrant taking the process down, is an open question (§20.3, item 13).

## 9.8 Compile-time evaluation and metaprogramming

A restricted, deterministic, effect-free compile-time interpreter (`const fn`, `comptime` blocks) for constants, table generation, and type-level computation — notably shape arithmetic (§11.2). **No I/O at compile time, ever**; build-time effects are how ecosystems lose deterministic builds.

Declarative derives (`derive(Serialize, Schema)`) and hygienic, deterministic, effect-free procedural macros operating on and producing canonical syntax — so macro *outputs* are content-addressed like everything else and cannot smuggle nondeterminism into a build. Compiler dialects (§16.3) are the sanctioned path for deep extensions; macros are for shallow ones.

## 9.9 Surface syntax

Boring on purpose; the novelty budget is spent on semantics. Canonical form (§6.1) governs all rendering; file extension `.wy`:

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

## 9.10 Unsafe

`unsafe` blocks exist (FFI, raw memory, device access) and are governed rather than merely permitted: each carries declared obligations in machine-checkable form where possible (`no_alias`, `aligned(16)`, `initialized`), and its hash is flagged in the artifact store. `wyrd audit` enumerates every unsafe block reachable from an entry point, with obligations and authorship. Unsafe suspends the type system's guarantees; what it does *not* suspend, and what it cannot fully preserve either, is the subject of §12.

---

# 10. The Kernel Metatheory

## 10.1 λ-wyrd

A written core calculus covering Stratum 0 only: an affine lambda calculus with algebraic effects and one-shot handlers, capability values, and second-class references. Nothing above Stratum 0 appears in it, which is what makes the proof scope achievable.

## 10.2 Proof obligations

In dependency order:

1. **Type soundness** — progress and preservation.
2. **Effect safety** — no effect is performed outside the row its context permits. The static half of the trust claim.
3. **Authority safety** — *no execution performs an operation whose authorizing capability is not derivable, by attenuation, from the grants it was given.* This is the theorem the entire product rests on, and the one worth mechanizing first.
4. **Pure-fragment determinism** — expressions in the pure fragment evaluate identically under any handler assignment. This is the precondition that makes reification (§14.2) sound and journal elision (§13.2) safe.

Mechanized in a proof assistant, on paper first, before 1.0 (§18, G6). Affine typing of continuations is adopted from the outset.

## 10.3 Explicitly outside the proof

Labels (advisory by construction), contracts (elaborated), shapes (elaborated), and the journal (an operational property of the runtime — specified and tested, not proved). Saying so is what keeps the obligation list short enough to discharge.


---

# 11. Stratum 1: Elaborated Checkers

Each mechanism here is surface syntax plus a checker plus an elaboration into Stratum 0. None adds a semantic primitive; none can make the language unsound; each versions independently and can be disabled per module.

## 11.1 Contracts: three obligation classes

The graded-verification design, with the promise lowered to what is deliverable. The decidable fragment of automated proof excludes most of what is interesting about numeric and tensor code — nonlinear arithmetic is undecidable in general, floating point is modeled as ideal reals by most tooling, and real programs routinely need hand-written lemma hints that a model in a corpus-poor language cannot reliably supply. So obligations are classified, and the *default* discipline targets the class that is total and free:

| Class | Examples | Discharge | Coverage goal |
|---|---|---|---|
| **Structural** | effect rows, capability sufficiency, shape agreement in the linear fragment, affinity and resource discipline, exhaustiveness, index-in-bounds where linear | Compiler, always, no hints | **Total** — every definition, every build |
| **Arithmetic-shallow** | `amount > 0`, orderings, non-aliasing, simple invariants over algebraic data | SMT solver, no hints | High, opportunistic |
| **Deep** | functional correctness, numerical stability, anything nonlinear or floating-point | Property tests with shrinking; runtime checks; optional external proof via a proof-assistant export | Selective, opt-in |

**The honesty requirement.** Obligation reports state class and evidence grade. The flagship demonstration reports *"structural: total; arithmetic: 2 solver-discharged; deep: 1 property-tested at 10⁵ cases, 0 failures"* — never "3/3 proved." A competitor can fake "proved." Nobody can fake a total structural check across an entire codebase, and per §2.3 that is the claim worth engineering toward.

Engineering effort therefore goes into making structural checks total and fast before it goes into deepening the solver tier.

## 11.2 Shape types

Tensor shapes are checked where checking is decidable and explicitly deferred where it is not:

- **Symbolic dimensions with a linear-arithmetic constraint solver.** `Tensor[f32, [b, s, h]]` composes through matmul, concat, and split with dimension equations solved at compile time. The linear fragment covers the overwhelming majority of model code.
- **Explicit dynamic dimensions.** `dyn` dims — ragged batches, tokenizer outputs, data-dependent shapes, and the nonlinear cases that reshape and broadcast produce — are first-class, with **checked coercion at declared boundaries**.
- **The promise, precisely.** *Shape errors are localized at boundaries you can see.* Never "no shape errors." Reshape and flatten put dimension arithmetic into nonlinear territory, and the honest answer is a declared `dyn` boundary rather than a solver that quietly gives up.
- **Layout, device, and precision** are inferred, inspectable metadata, annotated only where they matter.

## 11.3 Labels: advisory static, enforced dynamic

Information-flow control is the least production-proven of the three trust mechanisms — the sound research lineage carries roughly sixty annotations per thousand lines and false-alarm rates above ninety percent on implicit flows, with essentially no at-scale production success. It is also part of what makes the language rather than the SDK worth adopting (§5.2). The resolution: **labels live in the surface language and stay out of the metatheory.**

**What ships:**

- **Runtime taint on values.** A label field carried on labeled values, joined on combination. Per-value, through Wyrd computation — strictly finer than any process-level SDK can offer.
- **Enforcement at sinks.** Sinks are brokered capability operations. A `Net.get` carrying `{pii}` toward a non-allowlisted host fails at the broker whether or not any static annotation anticipated it. Enforcement is dynamic and total at the boundary that matters.
- **Advisory static checks at declared boundaries.** Public signatures may bound the labels they accept and emit; violations are diagnostics, not soundness claims.
- **Declassification** as a capability-gated, journaled act with a required reason:

```wyrd
let summary_public =
    declassify(summary, to: {internal}, using: governance, reason: "aggregate, k>=50")
```

**What does not ship, in writing:** no noninterference claim, no implicit-flow analysis, no covert-channel defense, no soundness theorem. The published scope sentence:

> Labels defend against mistakes and policy drift — the agent that helpfully forwards customer data to a third-party endpoint — not against a malicious implementation. The property is *explicit secrecy*, not noninterference.

**Cost control.** Labels are opt-in per module; a module compiled without them pays nothing. Hot numeric loops are the wrong place for taint and are not asked to carry it. The target is data-plumbing code, which is where agent leaks actually happen (§18, G5).

## 11.4 Policy

Policies are declarative, versioned, content-addressed rules evaluated by compiler and broker, quantifying across effects, capabilities, labels, and principals:

```wyrd
policy NoPrivateDataToRemoteModels {
    deny flow(data @ {pii}, to: cap ModelRef where .locality == Remote)
        unless declassified_by(DataGovernance)
}

policy AgentSpendCeiling {
    require principal.kind == Model implies cap(Money).budget <= Money.usd(25.00)
}

policy NoUpwardDelegation {
    deny delegate(from: p, to: q, cap: c) where not c.within(p.grants)
}
```

Policies attach to packages, principals, and deployments; active policy hashes are part of every journal entry, so "what rules were in force when this ran?" is answerable forever. For model principals the stance is **deny-by-default**: an agent principal with no grants can compute and nothing else.

---

# 12. The Trust Boundary

The capability guarantee is not uniform across a running process, and the design states exactly where it changes. Once execution enters foreign code — libtorch, cuDNN, a CUDA kernel, a Python C extension — that code holds raw pointers and runs with the full ambient authority of the OS process. The broker can gate the *call*; it cannot constrain what happens inside it, cannot prevent a kernel from touching device memory it was not granted, and cannot track information flow through a foreign matmul.

## 12.1 The map

| Region | Effects | Capabilities | Labels | Containment |
|---|---|---|---|---|
| **Wyrd-compiled code** | Static, per expression | Enforced per operation | Per value, sink-enforced | Language semantics |
| **FFI boundary** | Declared on the `foreign` binding | Brokered per call | Boundary transfer function (conservative join) | Broker |
| **Foreign code** (C/C++/CUDA/Python) | None | None | None | OS process, seccomp-class confinement, or microVM — adapter tier (§15.2) |

## 12.2 What is done at the boundary

1. Every `foreign` declaration states its effect row and required capabilities; these are auditable and enumerable (`wyrd audit`).
2. Every `foreign` declaration carries a **label transfer function**, defaulting conservatively to "outputs take the join of all input labels." Sound enough for the mistakes-and-drift threat model; not claimed beyond it.
3. Buffer ownership across the boundary is one of exactly two declared modes — **moved** (Wyrd relinquishes; re-entry is a new value) or **shared read-only under an explicit pin** with journaled lifetime. There is no third mode.
4. Foreign calls declared sensitive can be **placed** by the broker into a confined process, so blast radius is contained even where semantics are not.

## 12.3 The claim, stated precisely

> Wyrd gives expression-level guarantees for the code it compiles and boundary-level guarantees for the code it calls. The agent-trust failures that actually occur — over-broad authority, prompt-injected tool use, private data reaching third-party endpoints — occur in the code Wyrd compiles.

Nobody's threat model is a covert channel in a matrix multiply. Everybody's threat model is the agent that emailed the customer database. Conceding the first to win the second is the stronger position, and it is the true one.

---

# 13. Stratum 2: The Journal

## 13.1 One record, three products

A single execution-recording semantics yields three historically separate systems: **audit** ("what produced this output?"), **replay** ("show me that run again"), and **durable execution** ("the process died at step 41,203; continue"). Durable-workflow engines proved the third by *convention* — code must be hand-partitioned into deterministic workflow and effectful activity, and violations fail at runtime. Wyrd's effect system makes the partition *checked*, because interaction is an effect. Record and replay stop being a discipline and become a property.

What the three share is a mechanism. What they do not share is a cost, which is why §13.3 tiers them.

## 13.2 The rule

> **Journal only what cannot be re-derived.**

This single principle removes most of the cost that fine-grained recording would otherwise impose:

- **Randomness** is not recorded draw by draw. The **seed and handler configuration** are recorded once and draws are re-derived on replay — O(1) instead of O(draws).
- **Clock** records the virtual-clock policy, not every read.
- **Pure computation** is never recorded; it is re-executed, which is sound by §10.2's fourth obligation.
- **What must be captured** is only genuinely external, non-re-derivable observation: network responses, filesystem reads, model outputs, wall-clock values that escape into results, and capability meter consumption.

## 13.3 Three tiers

| Tier | Name | Captures | Cost target | Default |
|---|---|---|---|---|
| **T0** | Ledger | Causal edges only: code hashes, principals, capability grants and consumption, declassifications, model calls, external I/O as (args-hash, result-hash), cost | Low single-digit percent on I/O-bound agent workloads | Always on |
| **T1** | Steps | T0 plus full step results at declared boundaries, for crash resumption | Comparable to durable-execution incumbents; amortized over steps of seconds | Inside `durable` scopes only |
| **T2** | Total | Every external effect performance, sufficient for exact replay of the recorded run | Explicitly expensive; region-scoped | Opt-in |

T0 is the audit and provenance product — it must stay cheap enough to leave on in production forever, or it will be switched off and the product is forfeit (§18, G3). T1 inherits durable-execution economics honestly: it is for workflow steps of seconds, not for hot-path interactive transactions, and the documentation says so. T2 is for reproduction runs, incident investigation, and scientific replication, and it is priced as the specialist tool it is.

## 13.4 Event structure and format

Every recorded effect performance appends:

```
{ index, effect, args_hash, result_hash, principal, capability_id,
  labels_in, labels_out, monotonic_time, wall_time, cost }
```

Events are hash-chained, content-addressed for deduplication, and reference large payloads by hash into the artifact store rather than inlining them. Storage scales with *external interaction volume*, not with work. The journal format is a **specified, versioned interchange format** (§19.1) — treated like a wire protocol, because its consumers include auditors, debuggers, and other runtimes.

**Signing and custody.** Hash chaining gives tamper *evidence*, not tamper *resistance*, and evidence is worthless without a signer. Journal segments are signed by the runtime instance key; segment heads may be anchored to an external transparency log for third-party verifiability. Key custody, rotation, and the threat model — an operator who controls the runtime can rewrite unanchored history — are specified in the journal format document. No blockchain, no consensus.

**Erasure.** Append-only history and a right to erasure are reconcilable, but only deliberately. Payloads that may carry regulated data are stored **encrypted** and referenced by hash; erasure is **crypto-shredding** — destroy the key, retain the record's shape. A **tombstone** records that a redaction occurred, when, by whom, under what authority, and is itself journaled. Critically: raw content hashes of low-entropy values are reversible by enumeration, so payload references for label-carrying data use **keyed** hashing, and destroying the key destroys the correlation. Retaining "just the hash" of deleted personal data is not erasure and will not be described as such.

## 13.5 Durable functions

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

A `durable fn` runs under T1. Kill the process at any point, restart anywhere the journal is reachable, and execution replays the prefix — effects satisfied from the record, pure code re-run — then continues live. Structured concurrency inside durables journals task topology, so parallel durables resume correctly.

**Versioning is answered by content addressing.** A running execution pins the *hashes* of its definitions: in-flight runs complete on the code they started with (still present, immutably, in the store), new runs use new hashes, and explicit migration (`wyrd durable migrate`) is an audited opt-in act with the hash pair journaled.

**Checkpoints** bound replay cost (`journal.checkpoint(state)`), and the same mechanism serves T2 replay bounding and the particle forking in §14.3 — one implementation, three uses.

## 13.6 Actors and supervision

Agents are the Erlang problem — many unreliable, communicating, restartable processes — and get the Erlang answer, in the standard library over kernel primitives:

```wyrd
let researcher = Actor.spawn(
    behavior = research_loop,
    grants   = { net: api, model: claude },
    supervise = Supervisor.restart(max: 3, backoff: Exponential.default)
        .escalate_to(operator)
)
```

An actor is a mailbox plus state plus effect-typed behavior plus its grants plus a supervision policy. Supervisors restart, back off, and escalate. A supervision tree over durable actors is the native shape of a resilient agent system: crash-resumable (§13.5), budget-bounded (§9.4), fully traced (§13.4).

## 13.7 Determinism modes

"Deterministic" hides three promises, named and priced:

- **`strict`** — exact reproduction of a recorded run: fixed evaluation orders, fixed floating-point contraction policy, deterministic collection iteration, deterministic kernels only. Costs real performance, especially on GPUs.
- **`replay`** (default) — nondeterminism permitted but *captured*, so any run is replayable even though two fresh runs may differ. The sweet spot for agents.
- **`free`** — maximum performance; T0 still records external interactions, so audit survives, but replay is best-effort where unrecorded nondeterminism intervenes.

Modes attach to regions, not whole programs; floating-point contract policy is likewise regional and recorded. GPU realities — nondeterministic library kernels, atomics ordering — surface as diagnostics ("this call excludes `strict`; nearest deterministic alternative: …"), never papered over.

**The claim, stated precisely.** The guarantee is **replay of a recorded run**, not re-derivation from scratch. Replaying recorded model outputs is replay, not reproduction of inference: even greedy, temperature-zero decoding is not bitwise stable across hardware and batch shapes, because floating-point reduction is not associative. What is novel is not the mechanism — deterministic record-and-replay debuggers exist — but that Wyrd gets it *portably, semantically, and for free from the effect system*, at the level of typed effects rather than syscalls, with no ptrace, no hardware counters, and no platform lock-in.

## 13.8 Virtualized environment

Because clock, randomness, environment, and identity are effects, they are trivially virtualizable by handler: tests freeze time, replay restores it, simulations accelerate it, sandboxes fake it — without library cooperation. There is no `getenv` to sneak past; there is only the effect and the handler that answers it.


---

# 14. Stratum 3: The AI Strata

Everything here is library, dialect, or compiler pass over §9–§13 — per the prime directive: anything fashionable belongs in a library; anything fundamental belongs in the kernel; anything hardware-specific belongs behind an IR boundary; anything dangerous belongs behind an effect and capability boundary; anything worth trusting must be journaled.

## 14.1 Tensors (deferred phase; design fixed)

The tensor type carries dtype, shape, device, and layout, with shape checking scoped per §11.2. **Interop precedes codegen:** zero-copy exchange with the Python ecosystem via DLPack from day one of the tensor phase; StableHLO and ONNX import and export for model artifacts; MLIR lowering (`wyrd.tensor` dialect → linalg → backends) only *after* the checked-interop story works. Standing on Lane 1 beats re-fighting it (§5.1).

## 14.2 Automatic differentiation by reification

Reverse-mode differentiation wants to run a computation forward and then traverse it backward — which looks like resuming a continuation twice. The kernel is one-shot (§9.3), so Wyrd does what production systems actually do: **reify, then transform.**

A `diff` region executes under a **tracing handler** that, instead of performing operations, records them into an explicit graph. That handler resumes **once**. Differentiation is then a transformation over the recorded graph, not a re-entry into a live continuation. The pure-fragment determinism obligation (§10.2, item 4) is exactly the precondition that makes tracing sound.

- Bodies are checked into the differentiable fragment: effect-free beyond compute-class, with mutation restricted to accumulation cells with defined adjoint semantics.
- Everything else enters via `custom_grad { primal …; backward … }` — the honest escape hatch, not an afterthought.
- **The tape is an affine resource** (§9.2), so checkpointing and rematerialization have a principled home: the tape's lifetime, splitting, and recomputation are typed rather than heuristic.
- Composable transformations (`grad`, `jit`, `vmap`) are the target ergonomics, with purity enforced as a *checked boundary* rather than a documentation convention.

## 14.3 Probabilistic inference by addressed traces

`sample` and `observe` are effects (§9.3). Inference is a library over **traced execution with structural addressing** — not multi-shot handler resumption.

The established lightweight Metropolis-Hastings technique needs no continuation capture at all: each random choice is stored in a database indexed by a structural address; a proposal modifies one choice and **re-executes the program**, reusing database values wherever the control flow still reaches them. Wyrd already has both required pieces — `sample`/`observe` as effects, and structural addressing from content-addressed definitions plus call-site paths.

Sequential Monte Carlo, which genuinely wants forking at observation points, gets it by **checkpoint-and-re-execute** using the journal's existing checkpoint mechanism (§13.5). Forking a particle is replaying a prefix.

**The honest cost.** Replay-based resumption is O(re-executed prefix), not an O(1) stack copy; the literature is blunt that naive lightweight MH re-executes the whole program per proposal. The mitigation is call-site caching keyed by content hash — cheaper here than elsewhere, because content-addressed definitions supply a precise cache key for free (§6.2) — and hand-written inference kernels where that is still insufficient.

**The claim, corrected.** Not "inference falls out of the handler mechanism." Instead: *effects give a checkable pure region; reification and addressed tracing turn that region into data; differentiation and inference are transformations over data.* Journaling, checkpointing, and replay turn out to serve durability, audit, *and* particle forking — which strengthens the unification thesis by making it true.

## 14.4 Search, populations, evolution

Evolutionary methods are a library, not syntax, and stronger for it. The durable primitives are already core: seeded randomness (effects), parallel evaluation at scale (structured concurrency plus Weft scheduling), and **lineage** — an evolved artifact's ancestry is a provenance query, not a bespoke feature. On those primitives, `std.search` provides population abstractions, selection/mutation/crossover combinators, quality-diversity methods, and model-in-the-loop variation operators. This is the first showcase *workload* of the runtime, which is where it always belonged.

## 14.5 Models, prompts, tools

- **A model reference is a capability.** `ModelRef` carries locality (`Local`/`Remote`), attenuation, and meters (tokens, money, calls). Calling a model is an effect performed through that capability — so model usage is bounded, budgeted, journaled, and policy-visible like any other authority.
- **Prompts are content-addressed artifacts**, versioned in the store like code, with authorship records. An incident traces to a prompt hash exactly as it traces to a code hash.
- **A tool is a typed function plus a capability requirement plus a schema.** `tool` is a derive over ordinary definitions, not a parallel universe. Exported over MCP by a Weft adapter (§15.2), a Wyrd tool presents its schema outward and enforces its grants inward.

## 14.6 Agents

Not a keyword. An **agent is a pattern**: a durable, supervised actor holding grants, running a policy-bounded loop, fully journaled. The standard library offers two structured shapes — explicit state machines for protocol-like flows, and supervised planner loops with step, token, and money budgets for open-ended tasks — because a state machine alone is too rigid for planning agents and an unstructured loop is too opaque for anything. Both inherit the same trust envelope: budgets from metering, boundedness from grants, resumability from durability, traceability from the journal.

---

# 15. Weft: Kernel and Adapters

## 15.1 The kernel — only what requires language cooperation

Four services. Anything not on this list is an adapter.

1. **Artifact store.** Content-addressed storage for definitions, namespaces, packages, prompts, models, datasets, journal payloads, and policies. Local-first, sync-capable, backend-pluggable. One mechanism for code and data.
2. **Journal service.** Append, hash-chain, sign, query, export; retention, redaction, and crypto-shredding (§13.4).
3. **Capability broker.** Issues, attenuates, meters, revokes; enforces at every effect performance crossing to the world; evaluates policy; pluggable isolation backends beneath it — in-process for trusted code, OS process with seccomp-class confinement, WebAssembly components for portable plugins, microVM adapters for hostile code. The broker is the *semantic* boundary; the isolation backend is the *blast-radius* boundary. Defense in depth means both, and the broker is the layer nobody else provides.
4. **Replay engine.** Deterministic re-execution against a journal; durable resumption; divergence detection as a first-class diagnostic rather than silence.

Plus one deliberately small primitive: a **local scheduler** for structured-concurrency tasks and durable actors on one machine. Cluster scheduling is an adapter problem.

## 15.2 Adapters — riding the incumbents

Kubernetes/Ray/cloud batch for cluster placement; object storage for artifact-store backends; OpenTelemetry export for traces (the journal maps cleanly onto spans); secret managers (secrets enter a program *only* as capabilities — there is no string-typed secret in a well-formed Wyrd program); model and experiment registries (artifacts mirror out, hashes stay authoritative); MCP and A2A protocol adapters. Weft's bet is that the four kernel services are the missing coherent center of this stack, not a replacement for its arms.

## 15.3 Deployment shapes

Embedded (`libweft` linked into a process — the MVP shape, direct mode per §9.6); local daemon (`weftd`) multiplexing store, journal, and broker across processes, with fiber mode available; cluster mode later, via adapters; browser and edge via the WebAssembly component target.

## 15.4 The SDK gradient, honestly labeled

The Python and TypeScript SDKs wrap *processes and calls*, not expressions: journaled I/O, brokered capabilities at the process boundary, replayable runs at call granularity, budget enforcement — real, immediately useful, and coarser than Wyrd's expression-level guarantees. §5.2's ladder is published, the documentation states the gradient plainly, and the SDK reports its own ceiling in traces. The credibility of the fine-grained claims depends on never blurring them with the coarse ones.

## 15.5 Observability

The journal is the trace; `wyrd trace` renders timelines, agent steps, capability consumption, and model calls with costs; OpenTelemetry export feeds existing dashboards. There is no separate instrumentation layer to keep honest — the record *is* the execution.

## 15.6 The long OS question

If Wyrd and Weft earn a decade of substrate status, a dedicated OS personality — capability-native init, journal-native storage, model appliances, robotics targets — is a natural continuation, and the capability kernel is the shape microkernel research already wants. Explicitly out of scope until the ecosystem demands it. This section exists so the door is designed, not so anyone walks through it early.

**The hardware is moving the same direction, which lengthens the runway.** CHERI extends a processor's pointers with bounds, permissions, and a validity tag enforced in silicon, trapping on out-of-bounds access or attempted forgery. It has been demonstrated in an Arm research platform, is moving through RISC-V standardization, and has operating-system ports including a verified microkernel. The relevant consequence for Wyrd is not near-term: it is that capability-based security is becoming a *hardware primitive* on roughly the timescale of this project's maturity, which means the model the language enforces at the type level and the broker enforces at the runtime level may eventually be enforceable beneath both. A CHERI-aware broker — where the foreign-code region of §12 gains real hardware confinement rather than only process isolation — is the natural place that lands, and it would close the trust boundary's widest gap.

---

# 16. Artifacts, Packages, Compiler, Toolchain

## 16.1 Packages

A package is a **curated view over the content-addressed store**: a set of definition hashes, a namespace mapping, and metadata — capability manifest, obligation report, authorship summary, licenses, safety notes. Semantic versions are human-facing labels *on top of* hashes; the lockfile pins hashes (definitions, compiler, policies, referenced artifacts), which is what makes builds reproducible rather than probably-reproducible.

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
obligations    = "structural:total arithmetic:41-solver deep:9-property"
```

Installing a package is therefore also a security review artifact: the manifest states the ceiling of what the code can ever be granted; the obligation report states the class and grade of its checked surface; `wyrd audit` renders both before anything runs. Supply-chain measures — signing, reproducible-build attestation — bind to hashes.

## 16.2 Compiler pipeline

```
source (.wy)
  → parse → canonical AST (hashable form)
  → name resolution against store
  → typed HIR
  → effect + capability checking (Stratum 0); contract, shape, label elaboration (Stratum 1)
  → ownership and affinity checking
  → Wyrd MIR  (pure/effectful regions explicit; diff regions reifiable)
  → interpretation (bring-up only) | Cranelift native/JIT | Wasm component
  → later: wyrd.core / wyrd.tensor MLIR dialects → linalg/LLVM/StableHLO
```

Implementation choices: **Rust** for compiler, runtime, broker, store, and tooling (incremental query-database architecture; structured diagnostics per §6.3 with a prose renderer over them); **Cranelift before LLVM**, and native code generation moved **early** (§17) because the cautionary note attached to content-addressed languages is runtime performance and interpretation is for bring-up only; **wasmtime** for component execution and one sandbox backend; **PyO3-class bindings** for the Python bridge; **TypeScript** only at the editor and SDK edge. C++ enters exactly where MLIR demands it, later, behind a wrapper crate.

## 16.3 Dialects

Deep extensions arrive as compiler dialects under the same governance as the kernel: specified, versioned, conformance-tested. The dialect list starts empty at 1.0 except `wyrd.core`; that emptiness is a feature.

## 16.4 Interop details that decide success

- **C ABI** stable early; `extern c` both directions, with §12's boundary rules.
- **Python**: bidirectional calls; **DLPack** for zero-copy tensors at the tensor phase; free-threaded CPython assumed in the bridge design; boundary ownership specified in the first phase, not discovered in the fifth (moved, or shared read-only under explicit pin — §12.2).
- **WebAssembly Component Model** as the plugin ABI and portable sandbox target. The ecosystem's direction toward hash-pinned, capability-gated execution — operators whitelisting specific binary hashes — aligns exactly with content-addressed definitions plus capability grants.
- **Model formats**: StableHLO/ONNX at the tensor phase; weight artifacts in the store from the first Weft release, because they are just artifacts.
- **Agent protocols**: MCP and A2A at the adapter layer.

## 16.5 Toolchain

One binary, cargo-shaped: `wyrd` — `build`, `run`, `test`, `fmt` (identity on canonical code), `doc`, `pkg`, `holes`, `effects`, `audit`, `verify`, `trace`, `replay`, `why`, `durable`. The daemon is `weftd`. Every subcommand has a `--json` face with a versioned schema: **the toolchain is an API for agents first and a CLI for humans second**, and is tested that way — agent-loop integration tests (generate → check → repair against structured diagnostics) sit in CI beside unit tests, and feed WyrdBench (§7.1).

Human-facing non-negotiables: instant formatter, excellent diagnostic rendering, LSP for the major editors, IR and effect-row viewers, a provenance browser (`wyrd why` as a UI, not just a printout), package dependency and capability-ceiling graphs, and the name-presented view over hash-backed storage that §6.2 requires. A trust substrate with bad tooling is a paper substrate.

Performance introspection is a first-class diagnostic mode from the tensor phase: why is this slow, where are the copies, why did this run on CPU, why was this kernel not fused, why is this nondeterministic — each answerable in structured form.


---

# 17. Phases and the MVP

Vertical slices; each phase ends in something demonstrable. The kernel calculus and the learnability harness sit at the front; native code generation is early; tensors sit deliberately in the middle, because the trust kernel is the wedge and ships first.

| Phase | Delivers | Gate to exit |
|---|---|---|
| **0 — Kernel** | λ-wyrd on paper; parser, canonical form, content-addressed store, types, effect inference, one-shot handlers, interpreter, structured diagnostics **with repairs**, holes, LSP skeleton; checkers built in an **incremental, prefix-answering** mode from the start (§7.2); WyrdBench v0 | Convergence-under-repair measured and published; diagnostics-with-repair coverage above floor |
| **1 — Authority** | Capabilities, broker, principals with delegation lineage, **T0 Ledger journal**, authorship provenance, `libweft` embedded (direct mode), Python SDK slice | Flagship beats 1–3 and 5 (reject-by-grant, verified accept, recorded run, causal answer); authority-safety theorem on paper |
| **2 — Execution** | Cranelift native codegen, T1 Steps journal, durable functions, actors and supervision, fiber mode, WebAssembly component target, `weftd` | Codegen baseline published; durable resumption across process kill |
| **3 — Assurance** | Structural obligations total; property-test tier; T2 Total journal opt-in; policy engine; `audit`, `verify`, `why`, `replay` complete | Structural checks total across stdlib; T0 overhead within budget |
| **4 — Flow** | Labels layer (runtime taint, sink enforcement, advisory static, declassification); journal signing, crypto-shredding, keyed payload hashing | Label overhead within budget with labels off *and* on; erasure design reviewed by counsel |
| **5 — Solver** | SMT discharge for the arithmetic-shallow class; obligation reports in packages; proof-assistant export experiment | Obligation reports state classes and grades honestly |
| **6 — Tensors** | Symbolic shapes with linear solver, `dyn` boundaries, CPU backend, DLPack, StableHLO/ONNX | Shape errors localize at declared boundaries |
| **7 — Gradients** | Reification-based AD, `custom_grad`, affine tapes, gradient checker | Training run replays under T2 |
| **8 — Scale** | MLIR dialects, GPU via the ecosystem, cluster adapters, distributed durable actors | Same program, laptop to cluster, journal intact |
| **Track A** (parallel, from Phase 0) | Learnability program: corpus (translation bootstrap, expert iteration, self-correction training, public release) **and constrained generation** (incremental prefix-completability engine for types, then effect rows, then capability requirements) | WyrdBench improving release over release; constrained decoding measurably reducing repair rounds |
| **Track B** (parallel, from Phase 1) | Specification, conformance suite, consortium formation | Specification normative at 1.0 |

**The MVP is Phases 0–1 plus the Phase 2 codegen slice.** No labels, no solver, no tensors — and it still runs a version of the flagship demonstration (§1.5) that nothing else runs, on compiled code, with a published learnability number. That last item is the part no competitor can fake.

---

# 18. Gates and Kill Criteria

Budgets become numbered gates with consequences. Each has a falsification condition — the observation that means the design, not the benchmark, is wrong.

| # | Property | Gate | If it fails |
|---|---|---|---|
| G1 | **Learnability** | Frontier model converges on ≥ 80% of WyrdBench tasks within 5 repair rounds, from specification plus diagnostics only, by end of Phase 1 | The language surface is the defect. Simplify — grant-context sugar, effect inference defaults — before adding features |
| G2 | **Annotation burden** | Standard library averages below a published ceiling of hand-written effect and capability tokens per definition | Redesign inference defaults and grant contexts before 1.0, not after |
| G3 | **T0 journal overhead** | Low single-digit percent on an I/O-bound agent workload | Reduce what T0 captures; the always-on tier must be affordable or it gets switched off, forfeiting the product |
| G4 | **T1 overhead** | Within the envelope of durable-execution incumbents at comparable step granularity | Restrict `durable` to coarser boundaries and say so |
| G5 | **Label overhead** | Near-zero with labels off; bounded and published with labels on | Labels stay opt-in permanently and are never marketed as always-on |
| G6 | **Authority safety** | Theorem stated and mechanized before 1.0 | Do not ship 1.0 claiming capability security |
| G7 | **Codegen** | Native performance within a published factor of comparable systems languages on non-numeric workloads by Phase 2 | Address before ecosystem growth |
| G8 | **Second-class references** | Real programs written in Phases 0–2 do not routinely need first-class lifetimes | Design the region-scoped extension on evidence, versioned in |
| G9 | **Diagnostics-with-repair** | Published floor on the fraction of diagnostics carrying machine-applicable fixes | Treat as a bug backlog; G1 depends on it |
| G10 | **SDK conversion** | Measurable conversion from SDK users to language users once Phase 2 ships | Revisit the guarantee ladder; the top rungs may not be compelling enough |

---

# 19. Stability, Governance, Licensing, Funding

## 19.1 Specification and compatibility surfaces

A written language specification, formal grammar, memory model, effect/capability/label semantics, journal format specification, and diagnostic-code registry — begun early, normative at 1.0 — with a conformance suite designed for the possibility of second implementations.

The stability ladder: **1.0** covers the kernel language, canonical form, and diagnostics registry; **2.0-class** commitments cover ABI and artifact/package formats; **3.0-class** covers the journal wire format and distributed protocols. LTS releases on a published cadence.

Diagnostics, JSON schemas, and the journal format are governed as compatibility surfaces equal to syntax, because agents and auditors depend on them the way linkers depend on ABI.

## 19.2 Licensing and governance

Apache-2.0 for compiler, runtime, kernel, and SDKs (the patent grant matters at this layer); the specification under an open documentation license; the trademark held tightly now and transferred to a neutral foundation at 1.0. Governance is BDFL-with-RFCs while the design needs taste more than process, and foundation-based when adoption needs neutrality more than speed.

**Vendor independence is a permanent written commitment.** No model vendor, chip vendor, or cloud may own the substrate: a trust layer owned by a platform is a contradiction, and the market has a recent multi-billion-dollar object lesson in the resulting nervousness.

## 19.3 The funding coalition

Neutral infrastructure of this kind is funded by consortium — the pattern of Linux, LLVM, Kubernetes, Python, and Rust, the last backed by three hyperscalers precisely because each wanted a language none of them owned. The question is not *whether* neutrality can be funded but whether this value proposition assembles a coalition. The candidate members and what only this substrate gives them:

| Constituency | What they get that they cannot get otherwise |
|---|---|
| Regulated enterprises (finance, healthcare, defense) | Provenance and audit artifacts for machine-written code, from a substrate no vendor controls |
| Cloud and agent-platform vendors | A neutral trust layer adoptable without endorsing a competitor's language |
| Agent-infrastructure companies (sandboxes, orchestration) | A semantic layer beneath their boundary-level products — complementary, not competitive |
| Model vendors | A credible answer to "can your agent be trusted with authority?" that is not self-certified |
| Research and standards bodies | A reference implementation for machine-authorship provenance |

**Two line items distinguish this from a normal language foundation** and belong in the pitch: the corpus and benchmark program (§7.3), which is capital-intensive and benefits every member equally, and the specification and conformance suite, which is what makes neutrality verifiable rather than declared.

## 19.4 Compliance as funding vector, not product goal

Wyrd ships no compliance features and maps itself to no regulatory framework (§4, item 6). But the artifacts audit regimes demand — what code ran, authored by whom, under what authority, over what data, producing what — fall out of the substrate as a byproduct. That is the funding vector: institutions with an existing budget line for questions Wyrd answers for free.

---

# 20. Risks and Residual Unknowns

## 20.1 Managed risks

| Risk | Mitigation | Kill criterion |
|---|---|---|
| Effect-system ergonomics collapse | Inference-first, invisible rows, elaboration as tooling, small mechanical vocabulary | G2 |
| Capability-threading fatigue | Scoped grant contexts with hard principal boundaries (§9.4) | G1, G2 |
| Journal overhead | Re-derivation rule plus three tiers (§13.2, §13.3) | G3, G4 |
| Label unusability or overclaim | Advisory static, enforced dynamic, explicit-secrecy scope, opt-in per module (§11.3) | G5 |
| Verification over-promise | Three obligation classes with honest grading (§11.1) | Obligation reports audited each release |
| Determinism theater | Three named modes, replay-of-recorded-run language, GPU realities as diagnostics (§13.7) | Claims reviewed before every public artifact |
| Content-addressing tooling debt | Names layer as a funded product; codegen early (§6.2, §16.2) | G7 |
| Python-ecosystem gravity | SDK-first sequence, guarantee ladder, per-module migration (§5.2, §5.3) | G10 |
| Scope explosion | The four-stratum rule (§8.1) and the four-service kernel list (§15.1) as constitutional constraints | Any new kernel primitive requires a metatheory amendment |
| Solo-scale reality | Phases 0–1 as a complete, unprecedented artifact; community formation at the MVP | Phase gates |
| Casual-use friction | `wyrd run --dev` defaults to permissive grants and `replay` mode, everything still journaled | — |

## 20.2 Residual unknowns

Stated plainly, because a design document that resolved everything would be lying.

1. **The intent gap.** Wyrd guarantees bounded, auditable, replayable machine-written code, not correct machine-written code, and no shallow contract system closes that (§1.3, §7.5). Accepted; the human keeps the specification and the grant.
2. **Corpus program cost.** The method is proven on an analogous language; the price for a language with a *partial* oracle is genuinely unknown and could be a multiple of the estimate. The project's largest unpriced item.
3. **Grant-context ergonomics.** Whether scoped grant contexts stay convenient without leaking ambient authority is unsettled and answerable only by writing a great deal of real code.
4. **Second-class borrows.** May not survive contact with real programs (G8). The extension is designed; the evidence does not exist yet.
5. **WebAssembly stack switching.** An external dependency on someone else's standardization timeline. Direct mode is the hedge, and the hedge costs the agent story on WebAssembly until the proposal lands.
6. **Consortium assembly.** The funding model is proven; whether *this* proposition assembles *this* coalition is unknown until someone tries. No technical decision can answer it.
7. **T2 at scale.** Total journaling of a large multi-agent system may be economically infeasible at any granularity. If so, T2 remains a debugging and audit-sampling tool and never becomes an always-on production mode — weakening, though not eliminating, the reproducibility story.

8. **Whether to build the Weft kernel at all — an open strategic decision, not a technical one.** The adoption sequence (§5.3) assumes the runtime tier is unoccupied and that shipping the four kernel services first is the beachhead. That assumption is no longer safe: durable agent runtimes with sandboxing, explicit grants, quota enforcement, and journaled execution are shipping now on WebAssembly components (§5.1, Lane 3). The fork:

   - **Build the kernel** (current plan). Maximum control; the journal is complete because the language and runtime are designed together; T0's re-derivation rule (§13.2) and per-effect replay are only possible with language cooperation. Costs a build in a contested market against funded incumbents.
   - **Ride existing runtimes.** Compile Wyrd to WebAssembly components, run them on a durable runtime that already exists, and make §15.1's kernel an adapter layer rather than a build. Cuts enormous scope, sidesteps the contested tier, and concentrates everything behind the semantics nobody can copy. Costs journal completeness — an external oplog records component-boundary events, not effect performances, which forfeits per-effect replay and pushes several guarantee-ladder rows (§5.2) back down to process granularity.

   **This is not decided here, and it must not be defaulted past.** G10 (SDK conversion) and the Phase 2 codegen work generate most of the information needed; the decision point is the start of Phase 2, and the cheap hedge until then is to build Phase 1's kernel so that its four services sit behind interfaces an adapter could satisfy.

## 20.3 Open questions for adversarial review

Numbered so stress-test sessions can target them:

1. Does the `grant … in` sugar reintroduce ambient authority through the back door? Attack the desugaring and the principal-boundary rule.
2. Find the program where invisible polymorphic effect rows produce action-at-a-distance surprises that visible annotations would have caught.
3. Does deployment-selected concurrency (§9.6) genuinely avoid the function-color split, or does direct mode hide blocking costs that bite under load?
4. Enumerate the real programs — not puzzles — that second-class borrows make painful.
5. Model T0 event volume for a 10,000-actor system. Find the workload that breaks hash-chaining or storage assumptions.
6. Construct the leak that slips a label past sink-checking through interning, caching, or error paths. What minimum static surface is actually required?
7. Pin-to-hash solves durable-migration correctness — does it create operational hoarding of in-flight versions?
8. Can the SDK/language gradient be communicated without either overclaiming for Python or underselling Wyrd? Attack the sentence, not just the semantics.
9. Attack the content-addressed store: poisoning, hash-collision policy, garbage collection of orphaned definitions, private-code redaction against append-only history.
10. Which beat of the flagship demonstration is most easily faked by a competitor's marketing, and what makes Wyrd's version legibly real?
11. Attack the re-execution cost model in §14.3: find the inference workload where content-hash call-site caching fails to recover the loss.
12. Does the four-stratum elaboration rule (§8.1) actually hold for labels, or does dynamic taint smuggle a semantic primitive into the kernel?
13. Is the *task* the right blast radius for a contract violation (§9.7)? Construct the violation where killing only the task leaves the system in a state worse than killing the process.
14. Attack constrained generation (§7.2): find the Wyrd construct whose validity cannot be decided incrementally from a prefix, and estimate how much of the language that class covers. If the incremental completion engine is only tractable for types and not for effect rows or capabilities, the strongest claim in that section collapses to what everyone else already has.
15. Attack the delegation-chain binding (§9.5): can a derived principal be spliced, replayed, or reparented across the serialization boundary, and does the local revocation guarantee survive export to a system that only understands expiry?

---

# 21. Distinctness and Names

## 21.1 What makes Wyrd distinct

One sentence: **Wyrd is the first systems language designed on the premise that machines write the code — where authority, behavior, data flow, and history are typed, granted, labeled, and journaled, so machine-written software is bounded, auditable, replayable, and resumable by construction.**

The stack of claims, each individually defensible and jointly unoccupied: machine-canonical, content-addressed code with per-definition authorship provenance; capabilities as the leading trust mechanism, interlocked with static effects and dynamic labels under one policy layer; one journaling rule producing audit, replay, and durability at three honest cost tiers; supervised durable actors as the agent substrate; graded obligations with a *total* structural tier as the review interface; a four-service runtime kernel that rides rather than replaces the existing ecosystems; and a learnability program that treats "can a model write this language from compiler feedback alone" as a measured, gated property rather than a hope — including a checkable surface rich enough to constrain generation itself, so that the strongest version of the claim is enforced at the sampler rather than at review.

## 21.2 The names

**Wyrd** — Old English for *fate*, specifically fate as something *woven*: the thread of how a thing came to be. The journal is a program's wyrd — the woven, inspectable record of everything that made its outputs what they are. Four letters, greppable, ancient, slightly uncanny.

**Weft** — the thread carried across the warp to make cloth. Wyrd spins the thread; Weft weaves it.

House vocabulary stays technical — journal, broker, store, replay — because the mythology belongs in the README, not the manual pages.

**Open naming action.** The homophone with "weird" is a real go-to-market consideration for a substrate selling seriousness, and it is treated as a decision to test rather than a position to defend: complete the trademark and domain sweep across software classes, then test both names with a small number of target buyers. Retain unless the buyer test flags it. Fallback candidates are on file, in order: **Loam** (language, warm-neutral register), **Koine + Stoa** (language and runtime, interop-forward register).

---

# 22. The Expansion: Mixed-Trust Multi-Agent Systems

Principals plus capabilities plus a journal is a more natural substrate for *multi-agent* systems than for the single-agent framing that the machine-authorship thesis defaults to. When many agents of differing trust author and execute code against shared state, the missing substructure is exactly what Wyrd has: who is acting, under whose authority, derived how, revocable by whom, recorded where. Agent frameworks coordinate, protocols transport, sandboxes contain — none can express delegated, attenuated, revocable authority with an audit trail across agent boundaries.

**This does not replace the thesis; it is its second act.** Machine authorship remains the wedge because it is nearer, sharper, and demonstrable at MVP scale. Mixed-trust multi-agent execution is the expansion the architecture must not foreclose — which is why principals are first-class values with delegation lineage from the first phase (§9.5), and why policy can already quantify over principal relationships (§11.4). That decision costs little now and keeps the second act reachable.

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
  repair: replace std.net.raw_socket(url) with api.get(url)
  machine: {"code":"W2107","def":"7f3a91…","need":…,"grant":…,"fix":…}

$ agentctl revise --with-diagnostics
# agent resubmits, from the diagnostic alone

$ wyrd verify --patch 9e11c4…
✓ ACCEPTED
  obligations: structural total (effects, capabilities, shapes, affinity)
               arithmetic 2 solver-discharged
               deep 1 property-tested (10^5 cases, 0 failures)
  author: model:claude-x@2026-05  instruction: b2c4f0…  principal: agent:patchbot
                                  delegated-by: human:lethal (revocable)

$ wyrd run --record forecast.main
run 01JX8…  complete  journal a8ff02…  (T0: 214 events, 3 model calls, $0.0093)

$ wyrd replay a8ff02…
✓ identical  214/214 events  outputs equal to recorded run

$ wyrd why a8ff02… --output forecast.pdf
forecast.pdf ← render(report) ← assess(obs) ← fetch_obs
  code:    9e11c4… (model:claude-x, structural-total, 2 solver, 1 property)
  data:    api.weather.gov/obs/PDX @ 2026-07-20T14:02:11Z (resp 44d1…)
  grants:  Net{api.weather.gov, 100/h, spent 4}  ModelRef{local/qwen3, 2,113 tok}
  policy:  NoPrivateDataToRemoteModels@v3 (active, no declassifications)
  seeds:   pcg64:42 (recorded once; draws re-derived)
```

Five beats: **rejection by grant → repair from diagnostic → recorded run → replay of that run → total causal answer.** No shipping system performs all five. The MVP performs all five small, and publishes the number of repair rounds it took.

# Appendix B. Core Effect Vocabulary (draft)

`io.fs.read`, `io.fs.write`, `io.net`, `io.proc` — external interaction, capability-gated. `clock`, `random`, `env` — ambient observations, journaled by configuration rather than by draw, and virtualizable. `spawn` — task creation, topology journaled. `ffi` — foreign calls, broker-bounded at the boundary (§12). `unsafe` — checked-guarantee suspension, audited. `abort` — task-fatal failure, supervision-visible. User effects via `effect` declarations; everything else is a library.

# Appendix C. Glossary

**Affine type** — a type whose values may be used at most once; the basis for capabilities, handles, tapes, and one-shot continuations. **Algebraic effects / handlers** — operations declared abstractly and given meaning by enclosing handlers, so one code body can be run, mocked, seeded, traced, journaled, or replayed by swapping handlers. **Attenuation** — deriving a strictly weaker capability from a stronger one. **Canonical form** — the single permitted rendering of any construct; formatter-defined, hash-relevant. **Capability (object-capability model)** — an unforgeable value that both designates a resource and authorizes its use; no value, no access (lineage: the E language, FreeBSD Capsicum, Fuchsia handles). **Content-addressed storage** — storing immutable objects under the hash of their contents; identity equals content. **Convergence-under-repair** — the learnability metric: repair rounds required for a model to reach a compiling, obligation-discharging solution from diagnostics alone. **Cranelift** — a Rust-native code generator suited to fast bring-up; simpler than LLVM. **Crypto-shredding** — erasing data by destroying its encryption key while retaining the record's structure. **Declassification** — the explicit, audited act of lowering a value's confidentiality label. **DLPack** — the de-facto standard for zero-copy tensor exchange between frameworks. **Durable execution** — running long-lived workflows so crashes resume from a journaled history rather than restarting. **Explicit secrecy** — the weaker information-flow property obtained when implicit (control-flow) leaks are out of scope. **Information-flow control** — tracking labels on data through computation to constrain where it may flow. **MCP / A2A** — open protocols for exposing tools to models and for agent-to-agent communication. **MLIR** — extensible multi-level compiler infrastructure for heterogeneous hardware. **One-shot continuation** — a captured continuation that may be resumed at most once; cheaper than multi-shot and sound in the presence of mutable state. **Principal** — the identity (human, service, or model) an execution runs as; in Wyrd a first-class value carrying delegation lineage. **Reification** — turning a computation into an explicit data structure (a graph or trace) so it can be transformed — the basis for differentiation and inference here. **Row polymorphism (effects)** — typing a function as performing "these effects plus whatever its arguments perform" without naming the remainder. **SMT solver** — automated prover for decidable logic fragments, used to discharge arithmetic-shallow obligations. **StableHLO / ONNX** — portable operation sets and interchange formats for models across frameworks and compilers. **Structured concurrency** — tasks owned by lexical scopes that join or cancel them; no orphan tasks. **Supervision tree** — the Erlang/OTP pattern of processes monitored by supervisors that restart, back off, or escalate. **WebAssembly Component Model** — an ABI for sandboxed, interoperable modules with typed interfaces.

---

*End of foundational document. §20.3 lists the intended targets for continued adversarial review.*

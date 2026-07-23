# WYRD + WEFT — Resolutions

### Combining both expert perspectives into a concrete engineering answer

**What this document is:** the design response to every issue raised by the adversarial review and the meta-review. It does not re-argue the critiques; it resolves them. Where the two reviews conflict, it adjudicates and says why. Where an issue cannot be fully solved, it says so and states what is being accepted as residual risk.

**How to read it:** §1 is the organizing principle that most of the fixes derive from. §2 settles the four places the reviewers disagreed. §3 is the master architectural move — the single change that resolves the largest cluster of problems. §4 is the per-issue engineering detail. §5–§8 are the consequences: expansion, phasing, falsifiable gates, and the concrete edits to fold into the design document. §9 is what remains genuinely unresolved.

---

# 1. The Organizing Principle

## 1.1 The coupled spine

The meta-review's closing observation is the most useful thing either review produced, and it is promoted here to the project's governing law:

> **Checkability, learnability, and fundability are one problem.**
>
> The parts of Wyrd a compiler can mechanically check are the parts a model can learn to write from feedback, and are the parts an enterprise will pay for a guarantee about. Design the checkable surface well and all three move together; leave it thin and all three stall together.

This is not a slogan; it is a decision procedure, and it explains why the three critiques that looked independent were the same critique. The metatheory problem (too many mechanisms to prove sound), the bootstrapping problem (no corpus for novel semantics), and the funding problem (who pays for neutral infrastructure) are all downstream of one question: **what, exactly, can the compiler decide?**

- A property the compiler can decide is a property the model can be trained against, because the compiler is the reward signal. This is precisely the mechanism that made a sub-gigabyte corpus language like Lean 4 model-writable: iterative synthetic generation with the prover as verifier, expert iteration, and verifier-guided self-correction.
- A property the compiler can decide is a property that produces an audit artifact, which is the thing a regulated buyer funds.
- A property the compiler *cannot* decide is a property that generates annotation burden, false positives, unprovable soundness claims, and marketing that collapses under scrutiny.

## 1.2 The Checkable Surface Law

Every proposed feature is scored on three axes before it is admitted anywhere:

| Axis | Question | Failing answer |
|---|---|---|
| **Decidable** | Can the compiler settle this without human hints, in near-linear time, with a low false-positive rate? | "With a few `assert` hints" / "usually" |
| **Learnable** | Can a model converge to correct usage from compiler feedback alone, without pretraining exposure? | "Once there's a corpus" |
| **Purchasable** | Does the resulting artifact answer a question a buyer is already paying humans to answer? | "It's more elegant" |

**Placement rule.** Score high on all three → language core. High on decidable and purchasable but requiring elaborate machinery → elaborated layer (§3). Low on decidable → runtime enforcement or library, never a static promise. Low on all three → cut.

Applied honestly, this law does most of the work below. It is also the reason the roadmap changes: capabilities score high on all three axes and static information-flow does not, which settles a dispute the two reviews could not settle between them.

## 1.3 Corollary: prefer broad shallow checks to narrow deep ones

A direct consequence, and the answer to the "verification tier is thin" critique. Given a fixed engineering budget, coverage beats depth:

- **Broad and shallow** — every function's effects, every call's authority, every tensor's shape, every value's resource class. Cheap, decidable, total, learnable, and each produces an audit artifact.
- **Narrow and deep** — full functional correctness of a chosen function. Expensive, undecidable in general, requires human lemmas, and produces one artifact.

Wyrd optimizes for the first. This is a *retreat from* the implied promise of machine-proved correctness and an *advance toward* something deliverable: a substrate where the boring properties are checked everywhere, all the time, by construction.

---

# 2. Adjudications

The two reviews disagree in four places. Leaving these open would produce an incoherent design.

## 2.1 Labels: in the core, or demoted?

**Adversarial position:** information-flow control is the least production-proven pillar (Jif-lineage systems need ~60 annotations/KLoC, ~93% false-alarm rates on implicit flows) and should leave the core.

**Meta position:** labels are a large part of what makes the language, rather than the SDK, worth adopting. You cannot demote the differentiator.

**Ruling: both are right about different things, because they are talking about different senses of "in the core."** Labels leave the **metatheory** and stay in the **surface language**. Concretely (detailed in §4.5): labels are not a new type system with a soundness obligation; they are an *elaboration* into two mechanisms the kernel already has — a runtime taint field on values, and capability-gated checks at sinks. The differentiator survives (per-value taint flowing through Wyrd computation is strictly finer than anything a process-level SDK can offer). The research risk leaves the kernel (no noninterference claim, no static IFC, no implicit-flow analysis). The label layer versions independently and can evolve without a language break.

This is the single most important adjudication in the document, and it generalizes into the architecture in §3.

## 2.2 The bootstrapping paradox: fatal, or the central bet?

**Adversarial position:** a zero-corpus language with novel semantics is the worst case for model authorship; the "no silver bullet" literature says the gap does not close cheaply.

**Meta position:** Lean 4 is the working counterexample — a sub-gigabyte, formal, low-resource language made model-writable through synthetic corpora plus compiler-as-verifier loops.

**Ruling: the meta-review is right that it is not fatal and the adversarial review is right that it is expensive.** The paradox splits, and the split is actionable:

- The **checkable half** (syntax, types, effects, capabilities, shapes, resource discipline) is learnable at known cost by a known method. That method is funded as a first-class workstream (§4.8), not assumed.
- The **intent half** ("does this do what was meant") is bounded by what the contract system can check — which §1.3 has just deliberately kept shallow. This is the residual risk, and it is accepted rather than solved: Wyrd guarantees *bounded, auditable, replayable* machine-written code, not *correct* machine-written code. Those are different products and only the first is deliverable.

The adversarial review's specific claim that capability-threading has no analog in the corpus is **rejected**. The *shape* of capability-passing is one of the most common patterns in the training distribution — dependency injection, `context.Context`, the Reader monad, passing a handle instead of reaching for a global. What is novel is the *enforcement*, and enforcement is exactly what the compiler teaches. Capabilities are therefore among the most learnable of the new features, not the least — which is the second reason they lead (§2.4).

## 2.3 Neutrality and funding

**Adversarial position:** vendor-neutral trust infrastructure has no funder; the OpenSSL/log4j pattern awaits.

**Meta position:** Linux, LLVM, Kubernetes, Python, and Rust are all neutral and funded, by consortium.

**Ruling: the meta-review's counterexamples are decisive on the binary, the adversarial review's concern survives in refined form.** Neutrality is fundable through the consortium model; the real question is whether the value proposition can assemble one. §4.10 specifies the coalition, what each member gets, and the two line items that are genuinely new costs (the corpus program and the specification work). The adversarial review's dismissal of compliance is also corrected: compliance is rejected as a *product goal* and adopted as a *funding vector* — Wyrd does not build compliance features, it makes the artifacts compliance regimes demand fall out of the substrate for free.

## 2.4 What leads

Both reviews converge on "something must lead" and name different things. The ruling follows mechanically from §1.2: **capabilities lead.** They are the only mechanism scoring high on all three axes at once — production-proven (Capsicum, Fuchsia handles), decidable (holding a value or not is not a research question), learnable (familiar shape, enforced by the oracle), and purchasable (over-broad agent authority is the failure enterprises are actively paying to prevent). Effects ride with them because capabilities need effects to be checkable statically. Everything else layers on top.

---

# 3. The Architectural Resolution: Four Strata

## 3.1 The move

The largest cluster of problems — no metatheory, core too big, labels unproven, contracts thin, shapes undecidable — all have one root: the design document presented ten mechanisms as if they occupied one architectural level. They do not. Splitting them into four strata, with a hard rule about what may cross between them, resolves the cluster.

**The rule that makes it work:** *strata above the kernel may not extend the metatheory.* Every construct in Stratum 1 must **elaborate** into Stratum 0 constructs — meaning it is syntactic sugar plus a checker, not a new semantic primitive. If a proposed feature cannot be elaborated away, it either belongs in the kernel (and must pay the proof cost) or it does not ship.

## 3.2 The strata

**Stratum 0 — The Kernel (proved).**
Values and algebraic data types; functions; ownership (moves, borrows, second-class references, affine resources); **one-shot** algebraic effects with handlers; capabilities as affine values; principals. This is the entire formal core. It gets a written calculus and a mechanized soundness proof (§4.1). It is small enough for one team to hold and prove — which is what makes the "small stable core" claim true rather than aspirational.

**Stratum 1 — Elaborated Checkers (no new metatheory).**
Contracts, shape types, labels, policy. Each is a surface syntax plus a checker plus an elaboration into Stratum 0. Contracts elaborate to runtime assertions plus optional solver queries. Shapes elaborate to compile-time constraint solving plus `dyn` coercion checks. Labels elaborate to taint fields plus capability-gated sink checks. Policy elaborates to broker queries. Each versions independently; each may be disabled per-module at zero cost; **none can make the language unsound, because none adds a semantic primitive.**

**Stratum 2 — Runtime Services (Weft).**
Journal tiers, capability broker, artifact store, replay engine, scheduler, durable execution, actors and supervision. Enforcement lives here, which is why Stratum 1's checks can be advisory without the *system* being advisory: a static label check that misses something is caught dynamically at the sink, because the sink is a brokered capability operation.

**Stratum 3 — Libraries and Dialects.**
Automatic differentiation (a compiler pass over reified graphs), probabilistic inference (library over traced execution), evolutionary search, agent patterns, tensors' numeric kernels, frameworks.

## 3.3 Placement table

| Mechanism | Stratum | Decidable | Learnable | Purchasable | Note |
|---|---|---|---|---|---|
| Ownership / affine resources | 0 | High | Medium | Medium | Proof cost accepted; simplified by second-class borrows |
| One-shot effects + handlers | 0 | High | High | Medium | Enables everything above |
| Capabilities | 0 | High | High | **High** | The wedge |
| Principals | 0 | High | High | High | First-class, with delegation lineage (§5) |
| Contracts | 1 | Mixed | Medium | High | Graded; shallow-and-broad by default |
| Shape types | 1 | Mixed | High | Medium | Linear fragment static, `dyn` at boundaries |
| Labels | 1 | Low static / High dynamic | Medium | High | Advisory static, enforced at sinks |
| Policy | 1 | High | High | High | Elaborates to broker queries |
| Journal (tiered) | 2 | — | — | High | Three cost regimes (§4.3) |
| Durable execution, actors | 2 | — | Medium | High | Built on journal |
| Autodiff, inference | 3 | — | — | Medium | Via reification (§4.2) |
| Evolutionary search | 3 | — | — | Low | Showcase workload |

## 3.4 What this buys

- The "small stable core an engineer can hold" claim becomes literally true, and provable.
- Labels ship without a research bet in the kernel (§2.1).
- Any Stratum 1 checker can fail, be rewritten, or be dropped without a language break — de-risking exactly the components the adversarial review flagged as least proven.
- The learnability program (§4.8) targets a small, stable surface, so the synthetic corpus does not rot every release.

---

# 4. Resolutions in Detail

## 4.1 Metatheory: the kernel calculus

**Issue:** ten interacting mechanisms asserted to compose, with no formal core, no soundness argument, and a known landmine (one-shot effects plus mutable references is unsound without affine typing of continuations).

**Resolution.** A written core calculus, **λ-wyrd**, covering Stratum 0 only: an affine lambda calculus with algebraic effects and one-shot handlers, capability values, and second-class references. Four proof obligations, in dependency order:

1. **Type soundness** — progress and preservation.
2. **Effect safety** — no effect is performed outside the row its context permits. (The static half of the trust claim.)
3. **Authority safety** — *no execution performs an operation whose authorizing capability is not derivable, by attenuation, from the grants it was given.* This is the theorem the entire product rests on and the one worth mechanizing first.
4. **Pure-fragment determinism** — expressions in the pure fragment evaluate identically under any handler assignment. (The precondition for reification in §4.2 and for journal elision in §4.3.)

Mechanized in Rocq or Lean 4, on paper first, before 1.0. Affinity of continuations is adopted from the outset — this is the known fix for the effects-plus-mutation unsoundness, and taking it early is cheaper than retrofitting.

**Explicitly outside the proof:** labels (advisory by construction), contracts (elaborated), shapes (elaborated), the journal (an operational property of the runtime, specified and tested, not proved). Saying so is what makes the proof scope achievable.

**Residual risk accepted:** second-class references may prove too restrictive for real programs. Mitigation is a designed escape (region-scoped first-class references, versioned in later) and an explicit evidence gate (§7) rather than a promise.

## 4.2 Effects, autodiff, and inference: resumption by replay

**Issue:** reverse-mode autodiff and MCMC/SMC/importance sampling all want to resume a captured continuation many times. One-shot effect systems cannot. Multi-shot plus mutable state is the unsound, expensive case, and the kernel is built on mutation.

**Resolution — three mechanisms, none of which requires multi-shot resumption.**

**(a) Autodiff by reification.** A `diff` region is executed under a *tracing handler* that, instead of performing operations, records them into an explicit graph. That handler resumes once. Differentiation is then a transformation over the recorded graph, not a re-entry into a live continuation. This is what JAX actually does, and it maps cleanly onto Wyrd's existing machinery: the tracing handler is an ordinary one-shot handler, and the pure-fragment determinism theorem (§4.1, obligation 4) is exactly the precondition that makes tracing sound. The tape remains a linear resource, so checkpointing and rematerialization keep their principled home.

**(b) Inference by addressed trace databases.** The established Lightweight Metropolis-Hastings technique needs no continuations at all: each random choice is stored in a database indexed by a structural address, and a proposal re-executes the program, reusing database values where possible. Wyrd already has the two required pieces — `sample`/`observe` as effects, and structural addressing from content-addressed definitions plus call-site paths. Sequential Monte Carlo, which genuinely wants forking at observation points, gets it by **checkpoint-and-re-execute** using the journal's existing checkpoint mechanism (§4.3). Forking a particle is replaying a prefix.

**(c) The honest cost, stated.** Replay-based resumption is O(re-executed prefix), not O(1) stack copy. The PPL literature is blunt that naive lightweight MH re-executes the whole program per proposal and that callsite caching plus CPS transformation recovers 20–100× on common models. Wyrd's answer is the same: callsite caching keyed by content hash — which is *cheaper here than elsewhere*, because content-addressed definitions give a precise, free cache key. Where that is still insufficient, `custom_grad` and hand-written inference kernels are the sanctioned escape.

**The claim that replaces the old one.** Not "AD and PPL fall out of the handler mechanism" (false). Instead: *effects give a checkable pure region; reification turns that region into data; AD and inference are transformations over data.* Three of the runtime's mechanisms — journaling, checkpointing, replay — turn out to serve durability, audit, *and* particle forking, which strengthens the unification thesis rather than weakening it, because now it is true.

**Kernel consequence:** the core is **one-shot only**, permanently, in writing.

## 4.3 The journal: three tiers and one rule

**Issue:** provenance, durable execution, and bit-exact replay were presented as one mechanism at one cost, when they differ by orders of magnitude. Journaling every clock read and RNG draw is finer than durable-execution systems that already strain at ~100 ms per step.

**Resolution — one rule and three tiers.**

**The rule: journal only what cannot be re-derived.**

This single principle removes most of the cost the review objected to. Randomness is not journaled draw-by-draw; the **seed and handler configuration** are journaled once, and draws are re-derived on replay — O(1) instead of O(draws). Virtual clock policy is journaled, not every read. Pure computation is never journaled; it is re-executed. What must be captured is only genuinely external, non-re-derivable observation: network responses, filesystem reads, model outputs, wall-clock reads that escape into results, and capability meter consumption.

**The tiers:**

| Tier | Name | Captures | Cost target | Default |
|---|---|---|---|---|
| **T0** | Ledger | Causal edges only: code hashes, principals, capability grants and consumption, declassifications, model calls, external I/O as (args-hash, result-hash), cost | Low single-digit % on I/O-bound agent workloads | Always on |
| **T1** | Steps | T0 plus full step results at declared boundaries, for crash resumption | Comparable to durable-execution incumbents; amortized over steps of ≥ seconds | Inside `durable` scopes only |
| **T2** | Total | Every external effect performance, sufficient for bit-exact replay of the recorded run | Explicitly expensive; region-scoped | Opt-in |

T0 is the product for audit and provenance — the thing that must be affordable enough to leave on in production forever. T1 is the durable-execution regime and inherits its economics honestly: it is for workflow steps, not for hot-path interactive transactions, and the documentation will say so. T2 is for reproduction runs, incident investigation, and scientific replication, and it is priced as the specialist tool it is.

**Cross-cutting consequences.** Checkpointing serves T1 resumption, T2 replay cost-bounding, and SMC particle forking (§4.2) with one implementation. Journal payloads are referenced by hash into the artifact store, never inlined. Storage scales with *external interaction volume*, not with work.

## 4.4 Concurrency: the color lives in the handler

**Issue:** colorless concurrency, embeddability as a library, and no mandatory garbage collector are a trilemma; you get two. Compounding it, the WebAssembly stack-switching proposal that would make effect handlers compile efficiently is at proposal phase 3 with prototypes tracked for 2026 — not shipped.

**Resolution — deployment-selected concurrency, which is what effects were actually for.**

A function's type says *what it performs*, never *how it waits*. The strategy is chosen by which handler is installed at the top:

- **Direct mode** (embedded, `libweft`-in-a-host-process, kernel-adjacent, no runtime): effect performances are direct blocking calls on OS threads. No fibers, no scheduler, no GC. Fully embeddable.
- **Fiber mode** (the agent story, `weftd`): the Weft scheduler handler parks fibers instead of blocking threads. Same source, same types, same definitions by hash.

The trilemma dissolves because Wyrd does not pick one point on it — the *deployment* picks, and the *source* is invariant. This is a defensible, precise version of "async is not a color," and the honest cost statement travels with it: **fiber mode requires the runtime** (growable heap stacks, a scheduler); direct mode does not. Anyone embedding Wyrd in a host process gets direct mode and knows what they gave up.

**FFI reality.** Stack switching across the C boundary is the cgo tax. Direct mode does not pay it. Fiber mode pays it at foreign calls, and the compiler flags foreign calls in hot fiber paths as a diagnostic. Numeric work belongs in direct-mode regions or on dedicated threads — stated in the performance guide, not discovered in production.

**WASM plan, with a dependency on someone else's timeline.** Until stack switching ships: fiber mode on WASM requires an Asyncify-style whole-program transformation, whose code-size and speed costs are real and will be published in the compatibility matrix, *or* the component runs in direct mode with the host providing concurrency at the component boundary — the recommended path. The stack-switching proposal is tracked as an external dependency with a named owner. Meanwhile the design leans into where that ecosystem is already going: hash-pinned, capability-gated execution is precisely the direction of the WebAssembly Content Security Policy work, and content-addressed definitions plus capability grants line up with it exactly.

## 4.5 Labels: advisory static, enforced dynamic, honest scope

**Issue:** sound information-flow control has ~60 annotations/KLoC costs and ~93% false-alarm rates on implicit flows, and essentially no at-scale production success. It was carrying equal billing with two production-proven mechanisms. But it is also part of what makes the language, not the SDK, worth adopting.

**Resolution — per §2.1: surface language yes, metatheory no.**

**What ships:**
- **Runtime taint on values.** A label field carried on labeled values; joins on combination. Per-value, through Wyrd computation — strictly finer than any process-level SDK can offer, which preserves the differentiator.
- **Enforcement at sinks.** Sinks are brokered capability operations. A `Net.get` carrying `{pii}` to a non-allowlisted host fails at the broker, whether or not any static annotation anticipated it. Enforcement is dynamic and total at the boundary that matters.
- **Advisory static checks at declared boundaries.** Public signatures may bound the labels they accept and emit; violations are diagnostics, not soundness claims.
- **Declassification** as a capability-gated, journaled act with a required reason.

**What does not ship, in writing:** no noninterference claim, no implicit-flow analysis, no covert-channel defense, no soundness theorem. The published scope sentence: *labels defend against mistakes and policy drift — the agent that helpfully forwards customer data to a third-party endpoint — not against a malicious implementation.* The literature's term for the weaker property is "explicit secrecy," and Wyrd will use that term rather than borrow the stronger one.

**Cost control.** Labels are opt-in per module; a module compiled without them pays nothing. Hot numeric loops are the wrong place for taint and are not asked to carry it — the target is data-plumbing code, which is where agent leaks actually happen.

## 4.6 Contracts: coverage over depth

**Issue:** the solver tier discharges only trivial obligations for the target domain — nonlinear arithmetic is undecidable in general, floating point is modeled as reals in most tools, and real programs need hand-written lemma hints, which a model in a zero-corpus language cannot supply. So "machine proves conformance" degrades to "machine runs tests."

**Resolution — reclassify obligations, and lower the promise to what is deliverable.**

Obligations are sorted into three classes, and the *default* discipline targets the first:

| Class | Examples | Discharge | Coverage goal |
|---|---|---|---|
| **Structural** | effect rows, capability sufficiency, shape agreement in the linear fragment, resource/affinity discipline, exhaustiveness, index-in-bounds where linear | Compiler, always, no hints | **Total** — every definition, every build |
| **Arithmetic-shallow** | `amount > 0`, ordering, non-aliasing, simple invariants over ADTs | SMT, no hints | High, opportunistic |
| **Deep** | functional correctness, numerical stability, anything nonlinear or floating-point | Property tests with shrinking; runtime checks; optional external proof (Lean export) | Selective, opt-in |

**The honesty requirement.** Obligation reports state the class and the evidence grade, and the flagship demo's language changes accordingly: not "3/3 proved" but *"structural: total; arithmetic: 2 solver-discharged; deep: 1 property-tested at 10⁵ cases, 0 failures."* A competitor can fake "proved." Nobody can fake a total structural check across an entire codebase, which is the claim Wyrd can actually make and defend.

**Design consequence, following §1.3:** engineering effort goes into making structural checks total and fast before it goes into making the solver tier deeper. Depth is a later, optional, clearly-labeled tier.

## 4.7 The trust boundary map

**Issue:** "unsafe code does not escape the capability broker" is not true where it matters. Once execution enters libtorch, cuDNN, or a CUDA kernel, that code holds raw pointers and runs with full process authority; the broker can gate the call but not what happens inside it. Expression-granular enforcement therefore collapses to boundary-granular exactly where the FLOPs are.

**Resolution — publish the map, and make the concession the pitch.**

A published table, in the README and the specification, not buried:

| Region | Effects | Capabilities | Labels | Containment |
|---|---|---|---|---|
| **Wyrd-compiled code** | Static, per-expression | Enforced per-operation | Per-value taint, sink-enforced | Language semantics |
| **FFI boundary** | Declared on the `foreign` binding | Brokered per-call | Boundary transfer function (conservative join) | Broker |
| **Foreign code** (C/C++/CUDA/Python) | None | None | None | OS process, seccomp-class confinement, or microVM — adapter tier |

**What is actually done at the boundary, beyond honesty:**
1. Every `foreign` declaration must state its effect row and required capabilities; these are auditable and enumerable (`wyrd audit`).
2. Every `foreign` declaration carries a **label transfer function**, defaulting conservatively to "outputs take the join of all input labels." Sound enough for the mistakes-and-drift threat model; not claimed beyond it.
3. Buffer ownership across the boundary is one of two declared modes — moved, or shared read-only under an explicit pin — never a third.
4. Foreign calls flagged as sensitive can be **placed** by the broker into a confined process, so blast radius is contained even though semantics are not.

**The pitch sentence that replaces the overclaim:**

> Wyrd gives expression-level guarantees for the code it compiles and boundary-level guarantees for the code it calls. The agent-trust failures that actually occur — over-broad authority, prompt-injected tool use, private data reaching third-party endpoints — occur in the code Wyrd compiles.

Nobody's threat model is a covert channel in a matmul. Everybody's threat model is the agent that emailed the customer database. Conceding the first to win the second is the stronger position, and it is true.


## 4.8 The learnability program

**Issue:** the language is designed for machine authors and is simultaneously the artifact machine authors are worst at — a new language with no pretraining corpus and novel semantics. Mitigations named in the design document address style and feedback, not the absence of the semantics from the training distribution.

**Resolution — treat learnability as a funded engineering program with a falsifiable metric, using the method that already worked on an analogous language.**

**(a) The metric, which becomes a release gate.** `WyrdBench`: a task suite spanning the checkable surface — capability threading, effect discipline, hole-filling against signatures, shape-correct tensor code, contract satisfaction, and repair from diagnostics. The measured quantity is **convergence-under-repair**: *given only the specification and the compiler's structured diagnostics, does a frontier model reach a compiling, obligation-discharging solution within N repair rounds?* Reported per release as pass@1-with-repair at N ∈ {1, 3, 5}. If it stalls, the *language surface* is the defect, not the model.

**(b) The design law that makes the loop work.** **Every rejection carries a machine-applicable repair.** A diagnostic that reports a violation without a suggested edit is a bug with a ticket, not a stylistic shortfall. This is testable in CI: the fraction of diagnostics carrying applicable fixes is a tracked number with a floor.

**(c) The corpus program, adapted from what is proven.** The theorem-proving ecosystem solved the sub-gigabyte-corpus problem with a specific recipe, and it transfers directly:

1. **Translation bootstrap** — mine permissively-licensed Rust and Python, translate to Wyrd, keep only what compiles and passes tests. The compiler is the filter; incorrect translations are discarded automatically.
2. **Expert iteration** — sample solutions, verify with the compiler and test suite, fine-tune on what verified, repeat. This is the loop that drove theorem-proving gains against a corpus far smaller than any mainstream language's.
3. **Verifier-guided self-correction** — train explicitly on diagnostic→repair pairs, which is the behavior the product needs at inference time anyway.
4. **Publish everything** — corpus, benchmark, and a fine-tune, under permissive terms, so the ecosystem inherits the work rather than each adopter repeating it. This is also a consortium deliverable (§4.10).

**(d) The honest cost, stated in the plan.** Making a low-resource formal language model-writable took the theorem-proving community multi-million-statement synthetic corpora, dedicated RL pipelines, and sustained team effort — for a domain with a *complete* correctness oracle. Wyrd's oracle is partial (§2.2). So the corpus program is a named, funded line item with real headcount, not a footnote, and its size is the reason §4.6 keeps the checkable surface broad and shallow: **the oracle's coverage is the corpus program's leverage.**

**(e) What is not promised.** Wyrd does not claim models will write correct Wyrd. It claims models can converge to *compiling, capability-respecting, obligation-discharging, fully journaled* Wyrd from feedback — and that the residual correctness question is answered by humans reviewing specifications, exactly as §5.7 of the design document already says.

## 4.9 Adoption: the guarantee ladder

**Issue:** if the Python SDK delivers most of the felt value at process granularity, it removes the reason to pay the (unusually high) cost of adopting the language.

**Resolution — publish the ladder, and make the top rung unreachable from below.**

| Guarantee | Python/TS SDK | Wyrd |
|---|---|---|
| Journaled external interactions | Per call | **Per effect performance** |
| Capability enforcement | Per process | **Per operation, with attenuation and revocation at every delegation** |
| Budgets and metering | Per process | Per capability, per subtree |
| Replay | Per call boundary | **Per effect, bit-exact within a region** |
| Data labels | Boundary in/out | **Per value, through computation** |
| Authorship provenance | Per file | **Per definition, by hash** |
| Code identity | Version string | **Content hash, pinned in-flight (§4.11)** |
| Contracts | None | **Structural obligations, total** |

The rows in bold are not approximable at process granularity — not "worse in Python," *unavailable* in Python. That is the argument for the adoption tax, and it is stated as a table rather than assumed.

**The funnel is made real by construction, not by hope:**
- **Per-module adoption.** Wyrd modules compile to native libraries and WASM components callable from Python and TypeScript. Migration is one module at a time, starting with the module where authority actually matters — the tool-dispatch layer — never a rewrite.
- **The SDK reports its own ceiling.** When a Python-side operation would have been finer-grained under Wyrd, the trace says so. The product tells the truth about its own limits, which is both honest and the most effective possible funnel.
- **The gradient is documented, not blurred** (per the design document's existing commitment): per-process versus per-expression, taint at boundaries versus through computation.

The meta-review's read is adopted: this is a funnel, and TypeScript-on-JavaScript is the precedent. The adversarial concern is retained as a *monitored metric* — conversion rate from SDK users to language users, tracked, with the ladder revisited if it stalls.

## 4.10 Funding, governance, and the consortium

**Issue:** a permanently neutral substrate has no obvious decade-long funder; the counter-observation is that Linux, LLVM, Kubernetes, Python, and Rust are all neutral and funded by consortium.

**Resolution — name the coalition, the value exchange, and the new line items.**

**Who, and what they get:**

| Constituency | What they get that they cannot get otherwise |
|---|---|
| Regulated enterprises (finance, healthcare, defense) | Provenance and audit artifacts for machine-written code, from a substrate no vendor controls |
| Cloud and agent-platform vendors | A neutral trust layer they can adopt without endorsing a competitor's language |
| Agent-infrastructure companies (sandboxes, orchestration) | A semantic layer beneath their boundary-level products — complementary, not competitive |
| Model vendors | A credible answer to "can your agent be trusted with authority?" that is not self-certified |
| Research and standards bodies | A reference implementation for machine-authorship provenance |

**Structure and path.** Apache-2.0 (patent grant matters at this layer); specification under an open documentation license; trademark held tightly, then transferred to a foundation at 1.0. Governance: BDFL-with-RFCs while taste matters more than process; foundation when neutrality matters more than speed. Vendor independence is a permanent written commitment — the substrate's value collapses if one platform owns it.

**The two genuinely new cost lines,** which distinguish this from a normal language foundation and must be in the pitch: (1) the corpus and benchmark program (§4.8), which is capital-intensive and directly benefits every member, and (2) the specification and conformance suite, which is what makes neutrality verifiable rather than declared.

**Compliance, correctly positioned.** Not a product goal — Wyrd does not ship compliance features or map itself to regulatory frameworks. But the artifacts audit regimes demand (what code ran, authored by whom, with what authority, over what data, producing what) fall out of the substrate as a byproduct. That is the funding vector: buyers with an existing budget line for questions Wyrd answers for free.

## 4.11 Content addressing at the boundary

**Issue:** the only production precedent reached 1.0 after six years, remains niche, concedes its runtime performance is not competitive, and reports that the "code in a database" model is too foreign for most teams. Meanwhile the benefits stop at the language boundary, where names rule.

**Resolution — hash-native inside, name-native at every edge, and codegen taken seriously early.**

- **Boundary reality, stated.** Renames are free *within* Wyrd. They are not free at C ABI symbols, WASM component exports, published package APIs, or wire protocols. Those are name-based contracts, and the design document's "refactoring is always free" claim is corrected to "free within the language; versioned at every published interface."
- **The names layer is a product, not a detail.** Browsing, search, review, and diffing are hash-backed but name-presented. The lesson from the precedent is that the paradigm's foreignness is a *tooling* problem; the tooling budget reflects that.
- **Performance is a phase-1 concern, not a phase-7 concern.** Native code generation moves earlier in the plan (§6) specifically because the precedent's cautionary note is runtime performance. Interpretation is for bring-up only.
- **The benefits that actually justify the cost** are narrowed to the four that are load-bearing and hard to get otherwise: exact dependency identity, free caching and incremental builds, in-flight version pinning for durable execution, and per-definition authorship provenance. Those are kept; the broader "code in a database" rhetoric is dropped.

## 4.12 Erasure, signatures, and honest replay language

Three cleanups, each with a real technical answer.

**(a) Append-only history versus data-erasure law.** Tamper-evident history and the right to erasure are reconcilable, but not by the design document's current wording.
- Journal payloads that may carry regulated data are stored **encrypted**, referenced by hash. Erasure is **crypto-shredding**: destroy the key, retain the record's shape. The event, its causal position, its principal, and its chain integrity survive; the content does not.
- A **tombstone** records that a redaction occurred, when, by whom, under what authority — itself journaled.
- **Subtlety that must not be missed:** raw content hashes of low-entropy values are reversible by enumeration (a hash of an email address is not anonymous). Payload references for label-carrying data therefore use **keyed** hashing, so that destroying the key destroys the correlation too. Retaining "just the hash" of deleted personal data is not erasure and will not be described as such.

**(b) Who signs the chain.** Hash chaining gives tamper *evidence*, not tamper *resistance*, and evidence is worthless without a signer. Journal segments are signed by the runtime instance key; segment heads may be anchored to an external transparency log (sigstore/Rekor-style) for third-party verifiability. Key custody, rotation, and the threat model (an operator who controls the runtime can rewrite unanchored history) are specified in the journal format document. No blockchain, no consensus.

**(c) Replay language, corrected.** The achievable guarantee is **replay of a recorded run**, not re-derivation from scratch. Two things are said plainly:
- Replaying recorded model outputs is replay, not reproduction of inference. Even greedy, temperature-zero decoding is not bitwise stable across hardware and batch shapes, because floating-point reductions are not associative.
- The novel part is not the mechanism — deterministic record/replay debuggers exist — but that Wyrd gets it *portably, semantically, and for free from the effect system*, at the level of typed effects rather than syscalls, without ptrace, hardware counters, or platform lock-in. That is the honest and still-strong claim.

**(d) The name.** Retained, with a decision rule rather than a defense. The homophone objection is real for a product selling seriousness, and the pairing with the sober runtime name mitigates it in enterprise contexts. Action: complete the trademark and domain sweep across software classes, then test both names with a small number of actual target buyers. Retain unless the buyer test flags it; fallback is on file. This is a reversible decision made cheaply now, not a defended position.


---

# 5. The Expansion: Mixed-Trust Multi-Agent Systems

Both reviews were subtractive. The meta-review named what a subtractive lens structurally cannot see: **the design is under-claiming its market.**

Principals plus capabilities plus a per-effect journal is a more natural substrate for *multi-agent* systems than for the single-agent "language a model writes" framing both documents default to. When many agents of differing trust author and execute code against shared state, the missing substructure is exactly what Wyrd has: who is acting, under whose authority, derived how, revocable by whom, recorded where. No existing system provides it — agent frameworks coordinate, protocols like MCP and A2A transport, sandboxes contain, and none of them can express delegated, attenuated, revocable authority with an audit trail across agent boundaries.

**This does not replace the thesis; it is its second act.** Machine authorship remains the wedge because it is nearer, sharper, and demonstrable at MVP scale. Mixed-trust multi-agent execution is the expansion the architecture must not foreclose.

**One design consequence, adopted now because retrofitting it is expensive:** principals become **first-class values with delegation lineage**, not tags on journal entries. Concretely — a principal is a value that can be derived (agent A creates a sub-principal for agent B), carries the lineage of its derivation, can be revoked (killing the subtree), and appears in capability grants, journal entries, policy predicates, and authorship records as the same object. Policy therefore quantifies over principal *relationships* ("a model principal may not delegate a capability broader than its own"), which is the rule multi-agent systems actually need and which is unstatable if principals are just strings.

That one change costs little now and makes the second act reachable.

---

# 6. Revised Phase Plan

Changes from the plan in the design document: the kernel calculus and the learnability harness move to the front; native code generation moves earlier; labels move later; the journal is delivered tier by tier rather than whole; the corpus program runs as a parallel track rather than a phase.

| Phase | Delivers | Gate to exit |
|---|---|---|
| **0 — Kernel** | λ-wyrd on paper; parser, canonical form, content-addressed store, types, effect inference, one-shot handlers, interpreter, structured diagnostics **with repairs**, holes, LSP skeleton; WyrdBench v0 | Convergence-under-repair measured and published; diagnostics-with-repair coverage above floor |
| **1 — Authority** | Capabilities, broker, principals with delegation lineage, **T0 Ledger journal**, authorship provenance, `libweft` embedded, Python SDK slice | Flagship demo beats 1–3 and 5 (reject-by-grant, verified accept, recorded run, causal answer); authority-safety theorem on paper |
| **2 — Execution** | Cranelift native codegen, T1 Steps journal, durable functions, actors and supervision, fiber-mode runtime, WASM component target, `weftd` | Codegen performance baseline published; durable resumption across process kill |
| **3 — Assurance** | Structural obligations total; property-test tier; T2 Total journal opt-in; policy engine; `wyrd audit`, `verify`, `why`, `replay` complete | Structural checks total across stdlib; T0 overhead within budget |
| **4 — Flow** | Labels layer (runtime taint, sink enforcement, advisory static, declassification); crypto-shredding and signing in the journal | Label overhead within budget with labels off *and* on; erasure story reviewed by counsel |
| **5 — Solver** | SMT discharge for the arithmetic-shallow class; obligation reports in packages; Lean export experiment | Obligation reports state classes and grades honestly |
| **6 — Tensors** | Symbolic shapes with linear solver, `dyn` boundaries, CPU backend, DLPack, StableHLO/ONNX import-export | Shape errors localize at declared boundaries |
| **7 — Gradients** | Reification-based AD, `custom_grad`, linear tapes, gradient checker | Training run replays under T2 |
| **8 — Scale** | MLIR dialects, GPU via ecosystem, cluster adapters, distributed durable actors | Same program laptop to cluster, journal intact |
| **Track A** (parallel, from Phase 0) | Corpus program: translation bootstrap, expert iteration, self-correction training, public release | WyrdBench improving release over release |
| **Track B** (parallel, from Phase 1) | Specification, conformance suite, consortium formation | Spec normative at 1.0 |

**The MVP is Phases 0–1 plus the Phase 2 codegen slice.** It is smaller than the design document's MVP — no labels, no solver, no tensors — and it still runs a version of the flagship demonstration that nothing else on earth runs, on compiled code, with a published learnability number. That last item is the part no competitor can fake and no marketing department can imitate.

---

# 7. Gates and Kill Criteria

Budgets that were doing unearned work in the design document become numbered gates with consequences. Each has a *falsification condition* — the observation that means the design, not the benchmark, is wrong.

| # | Property | Gate | If it fails |
|---|---|---|---|
| G1 | **Learnability** | Frontier model converges on ≥ 80% of WyrdBench tasks within 5 repair rounds, from spec plus diagnostics only, by end of Phase 1 | The language surface is the defect. Simplify the surface — capability threading sugar, effect inference defaults — before adding features |
| G2 | **Annotation burden** | Stdlib averages below a published ceiling of hand-written effect and capability tokens per definition | Redesign inference defaults and grant contexts before 1.0, not after |
| G3 | **T0 journal overhead** | Low single-digit percent on an I/O-bound agent workload | Reduce what T0 captures; the always-on tier must be affordable or it will be switched off, which forfeits the product |
| G4 | **T1 overhead** | Within the envelope of durable-execution incumbents at comparable step granularity | Restrict `durable` to coarser boundaries and say so |
| G5 | **Label overhead** | Near-zero with labels off; bounded and published with labels on | Labels stay opt-in permanently and are not marketed as always-on |
| G6 | **Authority safety** | Theorem stated and mechanized before 1.0 | Do not ship 1.0 claiming capability security |
| G7 | **Codegen** | Native performance within a published factor of comparable systems languages on non-numeric workloads by Phase 2 | Address before ecosystem growth; the precedent's cautionary note is exactly this |
| G8 | **Second-class references** | Real programs written in Phases 0–2 do not routinely need first-class lifetimes | Design the region-scoped extension on evidence, versioned in |
| G9 | **Diagnostics-with-repair** | Published floor on the fraction of diagnostics carrying machine-applicable fixes | Treat as a bug backlog; G1 depends on it |
| G10 | **SDK conversion** | Measurable conversion from SDK users to language users once Phase 2 ships | Revisit the guarantee ladder; the top rungs may not be compelling enough |

---

# 8. Edits to Fold Into the Design Document

Concrete, section by section, for the next revision.

1. **Add a strata section** (§3 here) as the architectural frame, with the placement table and the elaboration rule. Everything else reorganizes under it.
2. **Add the Checkable Surface Law** (§1.2) to the goals section as the admission criterion for features.
3. **Effects:** state one-shot-only permanently. Replace the claim that AD and inference fall out of handlers with reification and trace-database mechanisms (§4.2), including the honest re-execution cost.
4. **Journal:** replace the single-mechanism framing with the rule ("journal only what cannot be re-derived") and the three tiers with their cost targets (§4.3). Correct the determinism-modes section to match.
5. **Concurrency:** replace "async is not a color" with deployment-selected concurrency — direct mode versus fiber mode — plus the FFI cost note and the WASM dependency (§4.4).
6. **Labels:** move to Stratum 1; adopt the advisory-static, enforced-dynamic design and the explicit-secrecy scope sentence; drop any implied soundness claim (§4.5).
7. **Contracts:** adopt the three obligation classes; make structural checks the headline; rewrite the flagship demo's obligation line to report classes and grades (§4.6).
8. **Add the trust boundary map** as a table, prominently, and adopt the replacement pitch sentence (§4.7).
9. **Add the learnability program** as a first-class section with WyrdBench, the repair law, and the corpus track (§4.8).
10. **Add the guarantee ladder table** to the adoption section; add per-module migration and self-reporting SDK ceilings (§4.9).
11. **Governance:** add the consortium coalition table, the two new cost lines, and compliance-as-funding-vector-not-product-goal (§4.10).
12. **Content addressing:** correct "refactoring is always free" to the boundary-honest version; move codegen earlier (§4.11).
13. **Journal format spec:** add crypto-shredding, tombstones, keyed hashing for low-entropy payloads, and the signing and anchoring model (§4.12).
14. **Correct the replay claims** throughout to "replay of a recorded run," with the portability-and-semantics argument for why that is still novel (§4.12c).
15. **Principals:** promote to first-class values with delegation lineage; add the multi-agent expansion as a named future direction (§5).
16. **Replace the phase plan and the risk register** with §6 and §7.

---

# 9. What Remains Unresolved

Stating these plainly is part of the answer; a resolution document that resolved everything would be lying.

1. **The intent gap.** Wyrd will guarantee bounded, auditable, replayable machine-written code. It will not guarantee correct machine-written code, and no shallow contract system will close that. Accepted as residual risk; the human keeps the specification and the grant.
2. **Corpus program cost.** The method is proven on an analogous language; the price tag for a language with a *partial* oracle is genuinely unknown and could be a multiple of the estimate. This is the project's largest unpriced item.
3. **Grant-context ergonomics.** Whether scoped grant contexts stay convenient without leaking ambient authority is unsettled and only answerable by writing a lot of real code. G1 and G2 will surface it before 1.0.
4. **Second-class borrows.** May not survive contact with real programs (G8). The extension is designed but the evidence does not exist yet.
5. **WASM stack switching.** An external dependency on someone else's standardization timeline. Direct mode is the hedge; the hedge costs the agent story on WASM until the proposal lands.
6. **Consortium assembly.** The model is proven; whether *this* value proposition assembles *this* coalition is unknown until someone tries. Nothing in the technical design can answer it.
7. **T2 at scale.** Total journaling of a large multi-agent system may be economically infeasible at any granularity. If so, T2 stays a debugging and audit-sampling tool and never becomes an always-on production mode — which would weaken, though not eliminate, the reproducibility story.

---

## Sources carried forward

The empirical grounding for these resolutions is in the two review documents' reference lists. Additional sources specific to the resolutions above:

- **Lightweight Metropolis-Hastings** — random choices stored in a database indexed by structural addresses; proposals re-execute the program reusing database values, requiring no continuation capture. Ritchie, Stuhlmüller, Goodman, "C3: Lightweight Incrementalized MCMC," AISTATS 2016. https://arxiv.org/pdf/1509.02151
- **Re-execution cost and its mitigation** — naive lightweight MH re-executes the entire program per proposal; callsite caching plus CPS recovers 20–100× on common models. Same source; see also https://proceedings.mlr.press/v51/ritchie16.html
- **Trace-based inference in practice** — memoized `sample` return values, re-execution from the modified choice, resampling only where control flow diverges. "Probabilistic Programming with CuPPL," https://arxiv.org/pdf/2010.08454
- **Compiler-as-verifier training loops for low-resource formal languages** — expert iteration, synthetic corpora, verifier-guided self-correction. DeepSeek-Prover, https://openreview.net/pdf?id=TPtXLihkny ; "Compile to Compress," https://arxiv.org/pdf/2604.18587

---

*End of resolutions. Open items in §9 are the honest residue; gates in §7 are how the rest gets falsified.*

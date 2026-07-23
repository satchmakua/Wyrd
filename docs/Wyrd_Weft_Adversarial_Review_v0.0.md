# WYRD + WEFT — Adversarial Design Review

**Reviewer stance:** Read as a compiler/runtime lead being asked to greenlight a decade of headcount. The job is to find the load-bearing claims that are weaker than the prose admits, and the feature interactions where soundness or performance dies. Grounded in the current state of every system the design leans on (see References).

**Bottom line:** Nothing here is fatal to the *thesis* — "language- and runtime-level trust for machine-authored code" is a real, unoccupied, increasingly urgent position. Several things are fatal to the *document as written*. Four structural threats, six over-claimed technical pillars, a set of sharp line-level items, and a smaller buildable version that survives the review.

---

## Tier 1 — Structural threats to the thesis

### 1. The "small core one engineer can hold" claim is not credible, and there is no metatheory

The deepest problem, and self-inflicted. Goal G4 promises a core an engineer can hold; §6–§8 then specify: row-polymorphic algebraic effects with handlers, an object-capability system that is linear + attenuable + metered + revocable, an information-flow lattice with hybrid static/dynamic checking and declassification, contracts with four discharge mechanisms, ownership with moves/borrows/regions/affine resources/second-class references, symbolic shape types with a constraint solver, content-addressed definitions, journaled execution, structured concurrency, and actor supervision. Each is individually a multi-year research program. Rust's borrow checker *alone* took roughly five years and a research phase, and remains the number-one thing people cite when they bounce off the language. This proposes Rust's single hardest feature plus five more systems of comparable depth, plus their pairwise interactions.

The interactions are where the bodies are buried. Combining type-system features is exactly where soundness holes appear — the entire reason the POPL 2025 "Affect" paper exists is that naively combining one-shot effects with mutable references is *unsound*, and recovering soundness requires affine typing of continuations. Multi-shot effects break key rules of reasoning and render standard optimizations unsound, especially in languages with mutable references — precisely the OCaml 5 setting and precisely this setting. The document asserts these mechanisms compose cleanly and provides no core calculus, no soundness sketch, and no statement of which interactions are known-hard. A reviewer at this level will not accept "they compose" on faith; the field's track record is that they frequently don't.

**Ask:** Where is the minimal formal core, and which features can be cut or deferred to shrink the metatheory to something one team can prove sound? Likely at least labels, shape types, and contracts must leave the *core* and become checkers layered on top, or the "small stable core" framing is marketing.

### 2. The bootstrapping paradox: designing for machine authors while building the one artifact machine authors are worst at

The irony at the center of the project, empirically grounded. The thesis is "design for the world where models write the code." But a brand-new language with novel semantics and zero training corpus is the exact category where LLM code generation is weakest, and there is no cheap fix. The definitive recent study is titled, literally, *"Enhancing Code Generation for Low-Resource Languages: No Silver Bullet"* — fine-tuning, in-context learning, and translation objectives each help somewhat, none close the gap, and fine-tuning is capped in size by the scarcity of training data (chicken-and-egg: no corpus without adoption, no good generation without corpus).

The situation here is *more* severe than the languages that study measured. Languages "traditionally labeled low-resource" like Lua and R still sit in massive pretraining corpora due to their long history; a genuinely new language has none of that, which is why researchers use nascent languages (e.g., Cangjie, released mid-2025) as leakage-free test beds. Even Excel formulas — used by millions — get poor generation from top models for lack of natural training data.

The document's mitigations (canonical form, boring syntax, structured diagnostics, holes) address *style transfer and the feedback loop*, not the fact that the novel *semantics* — the effect/capability/label discipline that is the entire point — has no analog in the training distribution. A model can guess Wyrd's syntax from Rust. It cannot guess Wyrd's capability-threading discipline, because nothing in the corpus works that way.

This produces a design tension the document must name and resolve: **maximum trust novelty in the semantics fights maximum learnability, which wants maximum familiarity.** The constructive reframe strengthens the project: the diagnostics-as-data / holes / repair-loop machinery is not developer-experience polish — it is *the load-bearing mechanism by which the language becomes writable at all*, because for the first several years the model's knowledge of Wyrd will come almost entirely from inference-time feedback, not pretraining. That mandates falsifiable commitments:

- The compiler must be a closed-loop teacher — every rejection carries a machine-applicable repair.
- A synthetic-corpus pipeline (Rust/Python→Wyrd translation, MultiPL-T style) must be a funded day-one workstream, not a footnote.
- The real MVP metric becomes: *can a frontier model, given only the spec and the compiler's feedback, converge to correct Wyrd within N repair iterations?* The current document doesn't state it.

### 3. The capability guarantees dissolve at the FFI boundary — exactly where the AI compute lives

§6.6 claims "unsafe code does not escape the capability broker." Not true in the way that matters. The entire AI numeric stack is C/C++/CUDA/Python: libtorch, cuDNN, cuBLAS, the CUDA driver. The moment Wyrd calls into libtorch, that native code holds raw pointers and runs with the full ambient authority of the OS process. The broker can gate *the call* at the boundary, but cannot constrain what libtorch does with a buffer once it has it, cannot prevent a CUDA kernel from touching device memory it wasn't "granted," and cannot track information flow through a foreign matmul. So expression-granularity enforcement holds for pure Wyrd code and collapses to coarse OS/process-level enforcement exactly where 99% of the FLOPs happen. This is the same coarse regime the microVM sandbox industry already occupies, and for the same reason.

Survivable only if scoped honestly — and the honest scope is a *strong* story currently being muddied: the fine-grained guarantees apply to **orchestration and glue** — the agent loop, tool dispatch, prompt assembly, data plumbing — which is *exactly where prompt-injection, over-broad authority, and PII-leak bugs actually occur*. Nobody's threat model is "libtorch exfiltrates data through a covert channel"; everybody's threat model is "the agent helpfully emailed the customer database to a third-party model." Wyrd defends the second beautifully and the first not at all. Say that. The current framing implies uniform expression-level enforcement and will be dismantled in five minutes by anyone who has shipped CUDA code.

### 4. The Python SDK cannibalizes the language, and permanent neutrality has no funding thesis

Two go-to-market problems the document waves at.

**Cannibalization.** The Trojan horse (§4.2) is clever but has a known failure mode: the SDK succeeds so completely it removes the reason to adopt the language. If Weft's Python SDK gives teams journaling, capability-brokering, and replay at process granularity, and that's 80% of the felt value, why pay the (unusually high — see #2) cost to learn a zero-corpus language for the last 20%? You must name the capability that is *only* available in Wyrd-the-language and worth that price. Expression-level labels and per-effect replay are the honest answer, but the document must argue they're worth the adoption tax rather than assume it.

**Funding.** A permanently vendor-neutral trust substrate has no obvious decade-long funder. The document correctly identifies neutrality as a structural advantage and reads the Mojo lesson — but draws the wrong operational conclusion. Mojo got a ~$3.9B home *because* it's a strategic asset a chipmaker wanted; its neutrality is now the thing the market frets about. Wyrd's neutrality means no chipmaker, cloud, or model vendor has a reason to write the check, and neutral infrastructure is chronically underfunded (the OpenSSL/log4j pattern). Rust survived on Mozilla, then a foundation backed by AWS/Google/Microsoft, all of whom had strategic reasons to want a Rust they didn't control. What's the analogous coalition for Wyrd, and what do they get? "A neutral trust layer benefits everyone" is a public-goods argument, and public goods are exactly what markets underfund. Needs a real answer before "C/Linux-tier substrate" is anything but aspiration.

---

## Tier 2 — Pillars weaker than the prose claims

### 5. PPL and reverse-mode autodiff both need multi-shot continuations, which collide with the effects-over-mutation model

The sharpest technical contradiction, between §8.3, §9.2, and §9.3. §9.3 says inference "falls out" of effect handlers — MCMC, SMC, importance sampling "as library handlers over the same model code." But those algorithms *resume the captured continuation many times* (once per particle, per sample, per proposal): multi-shot resumption. Reverse-mode autodiff is the same shape — the backward pass is morally a second resumption of the forward computation. The research is unambiguous that multi-shot + mutable references is the unsound, expensive case: OCaml 5 ships **one-shot only**, because one-shot continuations are far cheaper (no stack-frame copying) and because multi-shot breaks optimizations under mutation. The ownership system (§8.3) is *built on* mutation. So the two flagship AI capabilities layered on handlers are exactly the two that break the handler story.

The fix is known: real systems implement AD and PPL via *tracing and reification*, not multi-shot handler resumption. JAX traces the program to an explicit graph and differentiates the graph; it does not capture-and-resume continuations. The correct claim is "effects give us a clean, checkable pure region that we *reify* into a graph, over which AD and inference are graph transformations" — true and strong — not "AD and PPL fall out of the handler mechanism," which is false and will be caught. Restrict the core to one-shot effects (OCaml's choice, for OCaml's reasons); get AD/PPL from reification. This also shrinks the metatheory from #1.

### 6. The journal conflates three mechanisms with a 100–1000× cost spread, and journals finer than anyone who has built this

"One mechanism, three products" (§7.1) is elegant and hides a brutal cost reality. Provenance/audit wants a *coarse* causal record. Durable execution wants *coarse* step journaling. Bit-exact deterministic replay wants *total* nondeterminism capture. Three cost regimes, not one. The durable-execution industry has measured the coarse end precisely: Temporal adds ~120ms per activity, has ~100ms minimum step latency, caps event history at 50MB, and its own docs concede there are valid objections to being in the hot path for interactive transactions. The overhead is only negligible when activities run ten-plus seconds — i.e., when journaling amortizes over real work.

Wyrd journals *every effect performance* — every filesystem read, network call, **clock read, and RNG draw**. Clock and random fire constantly in real code. This is a granularity dramatically finer than Temporal's activity boundary, at agent scale (§18 posits 10k actors), and "pure regions are free" doesn't rescue an I/O- and clock-heavy agent workload, which is the target. The bit-exact end is worse: total deterministic record/replay is what Mozilla's `rr` does, and it pays by serializing execution onto a single core with real slowdown. The "published overhead budget as a release gate" is doing enormous unearned work; a decade of durable-execution and record/replay engineering suggests the budget isn't achievable at this granularity.

Honest design: a **tiered journal** — coarse-and-always-on (causal + durable) versus total-and-opt-in (bitwise replay). One conceptual mechanism, three exposed cost knobs. Unify the *concept*, expose the *regimes*; don't let the elegant unification imply the fine tier is as cheap as the coarse one.

### 7. The colorless-concurrency / embeddable / no-GC trilemma, aggravated by WASM timing

§8.6's "async is not a color" is the single sentence most likely to be wrong. Colorless concurrency isn't free; it relocates cost into a runtime. Go achieves it with green threads and a scheduler — and pays with slow cgo (stack switching at every FFI crossing) and a mandatory GC'd runtime. OCaml achieves it with effects and heap-allocated fibers — and has a GC and runtime. Rust chose colored async/await *specifically* to stay embeddable and GC-free. Wyrd wants colorless (effects/fibers) *and* embeddable-as-a-library (`libweft` in a host process) *and* no mandatory GC. That's the trilemma; you get two. Fibers need growable heap stacks and a scheduler — a runtime that fights "embed me in a host process" — and stack-switching across the C FFI is the cgo tax, inherited exactly where the ML libraries live (see #3).

WASM makes the timing concrete. The design leans on both the Component Model and effect-based concurrency, but the WASM stack-switching proposal (WasmFX / typed continuations) that would let you compile effect handlers efficiently only reached phase 3 in the past year, with Wasmtime prototypes to track in 2026 — not shipped or standardized. Until it lands, effect-based concurrency compiled to WASM requires whole-program CPS/Asyncify transformation, carrying the exact code-size and performance costs the proposal exists to eliminate. WASI sockets/HTTP are still in development for possible 2026 standardization, so "capabilities gate network access, portably, on WASM" has no stable API to gate against yet.

Resolution: a *layered* concurrency model — a colored, runtime-free core for embedded/kernel use, with the colorless fiber/actor tier as an opt-in runtime for the agent story — not one uniform model. The document presents it as uniform.

### 8. Verification's solver tier discharges only trivial obligations; for numeric code the vision degrades to "machine runs tests"

§5.4's graded contracts are honest to *have* the property-test fallback, but the solver tier is oversold for AI/numeric code. The decidable fragment named (linear arithmetic, ADTs, arrays) excludes almost everything interesting about the target code. Numerical formulas involving multiplication are undecidable in general — and the moment two tensor dimensions multiply (any `reshape`, `view`, `flatten`, `broadcast`), the *shape solver itself* (§9.1) is in nonlinear territory, not just user contracts. Floating point is worse: verification tools mostly model it as ideal reals, which does not capture IEEE-754, and real FP verification is a specialist discipline. Even where the solver could work, it frequently needs human help — VCs outside decidable theories require hand-written `assert`/lemma hints.

Fatal to the machine-authorship framing twice: the model must write proof lemmas (in a zero-corpus language it barely knows — #2), or everything real drops to property-testing (tests with a formal-sounding label). Keep the graded model; it's the right design. But state plainly that for numeric/tensor code the solver tier covers boring obligations (`amount > 0`, `from != to`, index-in-bounds) and the interesting properties live in property-tests and runtime checks. The Appendix A demo's "2 solver-discharged" beat is the one a competitor can most easily match with marketing, because for a network-fetch function the real obligations are either trivial or undecidable.

### 9. Labels are the least-proven of the three pillars and carry equal billing

Effects (Koka, OCaml) and capabilities (Capsicum, Fuchsia) have production lineage. Information-flow control does not — one of the longest-running research programs in PL with essentially no at-scale production success, for reasons that will bite here. Soundness is punishing: a sound, security-critical IFC system needed ~60 annotations per KLoC. Implicit flows (control-flow leaks) are the killer — an interprocedural Jif extension found ~93% of its warnings were false alarms. Porting real programs to Jif often requires significant effort.

The design correctly retreats to the pragmatic position — dynamic taint at sinks, ignore implicit flows, honest scope of "mistakes and drift, not covert channels" — but that retreat *is* the field's admission that sound IFC is unusable, and the weakened version gives a correspondingly weak guarantee (the literature calls it "explicit secrecy," not noninterference). The 2026 work applying this to agent loops is *research from this year*, not settled engineering. So the label pillar is a research bet wearing the same suit as two production-grade mechanisms. Don't demote it — the agent-PII use case is real and the pragmatic version genuinely useful — but rank it honestly as highest-risk, and consider shipping capabilities first with labels as a later, clearly-experimental layer, rather than presenting all three as coequal foundations.

### 10. Content-addressing is validated only by a language that, after six years and a 1.0, admits its runtime is slow and remains niche

Unison is the proof-of-payability leaned on. It hit 1.0 in November 2025 after six years, the first content-addressed language to reach production — and the honest assessment in the same breath is that adoption remains limited to the team and a small FP community, the "code in database" paradigm is too foreign for most teams, and the team admits runtime performance isn't great, ruling out high-throughput systems. That's not proof the cost is payable; it's evidence the cost gates adoption for a decade, from a team that did it about as well as it can be done.

Content-addressing is the right *mechanism* for the provenance and caching story — not arguing against it — but two caveats belong in the document. First, the renames-are-free / no-merge-conflicts benefits stop at the Wyrd boundary: FFI symbols, WASM component exports, published package APIs, and wire protocols are all name-based, so "refactoring is always free" is false at exactly the interop surface that is the adoption strategy. Second, the runtime-performance story is being bet against a precedent whose main cautionary note *is* runtime performance, so the codegen path (Cranelift→LLVM) must be first-class from Phase 1, not deferred.

---

## Tier 3 — Sharp line-level items

- **Append-only journal vs. data-erasure law** is a real collision, not a footnote. "The record of removal survives the removal" (§10.1) does not satisfy a deletion right if the PII payload's content hash still resolves. Specify tombstoning / crypto-shredding (store payloads encrypted, delete keys) before this reaches a compliance officer.

- **Hash-chaining gives tamper-*evidence*, not tamper-*resistance*,** and the document never says who signs the chain or holds the keys. For a "court of one kind or another" (§7.2) the provenance is only as good as the signing story, which is unspecified.

- **"Bit-for-bit replay" is trivially true** because model outputs are *recorded* as journaled effects — replaying a recording is what `rr` does, not re-derivation. Even greedy, temperature-zero LLM decoding is nonreproducible across hardware and batch sizes due to floating-point non-associativity in reductions. So `strict` mode's claim of bitwise reproducibility *across machines* (§7.3) overreaches for anything touching GPU FP; the achievable guarantee is "replay of the recorded run," and the document should not let a reader infer "re-derivation from scratch."

- **The name.** The etymology is defensible and the aesthetic is good — but for a substrate whose market position is *seriousness, trust, auditability*, a name homophonic with "weird" is real go-to-market friction, in a way Rust's decay metaphor never was (decay is apt and doesn't undercut the pitch; "weird software" actively does). Not disqualifying; don't wave it away as pure upside. Worth a quiet A/B with the Loam fallback in front of actual enterprise buyers before it's load-bearing.

- **One thing the design gets right and should lean into:** the WebAssembly Content Security Policy proposal will let operators whitelist specific Wasm binary hashes; hash-pinned, capability-gated execution is where that ecosystem is heading. The content-addressed + capability model is skating to that puck — third-party validation that the substrate's shape is correct even if the language is hard.

---

## What survives, and the smaller thing that's actually buildable

The wedge is still right. "Language- and runtime-level trust for machine-authored code" is a real, unoccupied, increasingly urgent position, and none of the above changes that. What the research changes is the *shape and size* of what to build first, and how honestly to describe it.

- **Cut the core to what can be proven sound:** one-shot effects, capabilities, ownership. Push labels, contracts, and shape types out of the core into *layered checkers* that can be experimental and can fail without taking the language down. Fixes the credibility of "small stable core" (#1) and de-risks the least-proven pillar (#9).

- **Get autodiff and PPL from *reification*, not multi-shot handlers,** and stop claiming they fall out of the handler mechanism (#5).

- **Make the journal *tiered*** — coarse-and-always-on vs. total-and-opt-in — and stop implying the fine tier is cheap (#6).

- **Layer the concurrency model** — colored/runtime-free core, colorless/actor tier as opt-in runtime — instead of one uniform colorless model that fights embeddability and doesn't compile efficiently to today's WASM (#7).

- **Scope the capability guarantee honestly** to orchestration and glue, where the real agent-trust bugs live, and concede the FFI/numeric boundary (#3). It's a *stronger* pitch because it's the true one.

- **Confront the paradox at the center (#2)** by making it the project's defining metric rather than its buried contradiction: the language is only as good as a model's ability to write it from the compiler's feedback alone, so the diagnostics-as-teacher loop and a synthetic-corpus pipeline are the actual product, and "can a frontier model converge to correct Wyrd within N repair iterations, given only spec + compiler" is the benchmark that decides whether any of this works.

**The buildable MVP** is narrower than even the re-aimed one: the trust *kernel* (capabilities + coarse journal + replay + authorship provenance) delivered first as a Python/TS-embeddable library, with a tiny one-shot-effects Wyrd core whose sole early job is to *demonstrate the closed-loop learnability metric* on the flagship demo. Everything numeric, everything multi-shot, everything sound-IFC, everything bit-exact — later, layered, and honestly labeled as the harder tier. That version survives this review. The document as written does not, because it claims a small core it doesn't have, uniform guarantees it can't keep, and cheap unification of costs that differ by three orders of magnitude.

**Triage:** The four Tier-1 items change the project's scope, not just its wording — react to those first. Tier 2 is hard-but-addressable with the reframes above. Tier 3 is cleanup.

---

## References

1. Unison 1.0 — content-addressed code reaches production after six years; adoption still niche; team concedes runtime performance limits. *byteiota*, Nov 2025. https://byteiota.com/unison-1-0-content-addressed-code-hits-production/ ; Unison repo, https://github.com/unisonweb/unison
2. OCaml 5 effect handlers — one-shot continuations only; ~1% ambient overhead; multi-shot unsound under mutation. OCaml Manual §Effects, https://ocaml.org/manual/5.4/effects.html ; "Retrofitting Effect Handlers onto OCaml," PLDI 2021, https://dl.acm.org/doi/10.1145/3453483.3454039
3. "Affect: An Affine Type and Effect System" — affine typing of one-shot continuations to combine effects with mutable references soundly. POPL 2025, https://iris-project.org/pdfs/2025-popl-affect.pdf
4. Dafny — nonlinear arithmetic undecidable; quantifiers undecidable; auto-active proof requires human lemmas/asserts. Dafny FAQ, https://github.com/dafny-lang/dafny/wiki/FAQ ; "On the Impact of Formal Verification on Software Development," OOPSLA 2025, https://dl.acm.org/doi/10.1145/3763181
5. Floating-point / reals in verification — real-typed models do not capture IEEE-754. "DafnyMPI," https://arxiv.org/pdf/2512.18842 ; "On Sound Compilation of Reals," https://arxiv.org/pdf/1309.2511
6. Temporal durable execution — ~100ms min step latency, ~120ms/activity overhead, 50MB event-history cap, not for hot-path interactive transactions. Ably, "Durable sessions for Temporal workflows," Jun 2026, https://ably.com/topic/ai-stack/temporal-realtime-transport ; Spheron, Jun 2026, https://www.spheron.network/blog/ai-agent-workflow-orchestration-temporal-inngest-restate-gpu-cloud/
7. Low-resource / new-language code generation — no silver bullet; new languages are leakage-free precisely because models fail on them; even Lua/R retain corpus advantages a new language lacks. "No Silver Bullet," https://arxiv.org/pdf/2501.19085 ; CangjieBench, https://arxiv.org/pdf/2603.14501 ; LRPL survey (TOSEM), https://arxiv.org/abs/2410.03981 ; Excel-formula LRPL study, https://arxiv.org/pdf/2503.18760
8. Information-flow control — Jif requires significant effort; sound IFC ~60 annotations/KLoC; implicit-flow analysis ~93% false alarms; pragmatic "explicit secrecy" is weak. "Practical Type-Based Taint Checking," https://arxiv.org/pdf/2504.18529 ; "Implicit Flows in Malicious and Nonmalicious Code," https://www.cse.chalmers.se/~andrei/mod09.pdf ; Co-Inflow, Oakland 2021, https://people.seas.harvard.edu/~chong/pubs/oakland21_coinflow.pdf ; FIDES/LLMbda (agent IFC, 2026), https://arxiv.org/pdf/2602.20064
9. WebAssembly stack switching — WasmFX / typed continuations reached phase 3; Wasmtime prototypes tracked for 2026; not standardized; WASI sockets/HTTP still in development. "State of WebAssembly 2025/2026," https://platform.uno/blog/the-state-of-webassembly-2025-2026/ ; State of WebAssembly 2026, https://devnewsletter.com/p/state-of-webassembly-2026/ ; stack-switching explainer, https://github.com/WebAssembly/stack-switching/blob/main/proposals/stack-switching/Explainer.md ; WasmFX, http://wasmfx.dev/
10. Mojo / Modular acquired by Qualcomm (~$3.9B) — the neutral-platform paradox for a vendor-owned language. NAND Research, https://nand-research.com/qualcomm-acquires-modular-for-its-hardware-agnostic-ai-software-layer/ ; Modular blog, https://www.modular.com/blog/qualcomm-to-acquire-modular
11. Agent code-execution sandboxes — coarse VM/microVM isolation because agent code cannot be fully reviewed before running. Bunnyshell, https://www.bunnyshell.com/guides/coding-agent-sandbox/ ; Northflank, https://northflank.com/blog/best-code-execution-sandbox-for-ai-agents

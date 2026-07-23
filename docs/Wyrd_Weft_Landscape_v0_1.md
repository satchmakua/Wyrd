# WYRD + WEFT — Landscape

### Related projects, prior art, active research, and market context

**Version:** 0.1
**Purpose:** The context you should be carrying around this project — who is nearby, what they proved, what they failed at, what to steal, and what would constitute an early warning that someone is closing the gap.
**Companion:** the Technical Primer explains the concepts named here.

---

## How to read this

There are roughly a hundred projects in this document. You do not need to know all of them. Triage:

**If you read five things, read these.** They are the five nearest neighbors — the projects that either validate the thesis or could consume it.

1. **CaMeL** (Google DeepMind, 2025) — the thesis, proven in miniature, at interpreter level.
2. **Golem Cloud** — the Weft runtime layer, already shipping, at WebAssembly component level.
3. **Austral** — the Wyrd language design, already built, by one person, largely unadopted.
4. **MoonBit** — the "AI-native language" position, occupied and funded.
5. **Unison** — content-addressed code, six years in, 1.0 reached, still niche.

**The one-sentence version of the competitive situation:** every individual mechanism Wyrd proposes exists somewhere and works; nobody has combined them; and two projects (CaMeL, Golem) have independently arrived at pieces of the combination from different directions, which is simultaneously the strongest validation available and the clearest signal that the window is open but not indefinitely.

Sections: §1 nearest neighbors, §2 languages by mechanism, §3 runtime and infrastructure, §4 the AI-side research, §5 regulatory and market context, §6 gap analysis, §7 prioritized reading list, §8 threat board.

---

# 1. The Five Nearest Neighbors

## 1.1 CaMeL — the thesis in miniature

**What it is.** *Defeating Prompt Injections by Design* (Google DeepMind + ETH Zurich, March 2025). CaMeL stands for CApabilities for MachinE Learning. It defends LLM agents against prompt injection not by detecting attacks but by changing the architecture: a **privileged** model converts the trusted user request into a program in a Python-like language, a **quarantined** model processes untrusted data with no tool access, and a **custom Python interpreter** executes the program while tracking the provenance of every value and enforcing capability policies before each tool call.

**Why it matters more than anything else in this document.** CaMeL is Wyrd's thesis, validated, by a credible team, with a benchmark result. Read the mechanism list: capabilities as metadata on values, data-flow provenance tracking, control flow extracted from the trusted request so untrusted data cannot influence it, policy checked at the sink. That is §9.4 (capabilities), §11.3 (labels), §11.4 (policy), and §12 (the trust boundary) of the design document — arrived at independently, from the security side rather than the language side.

The framing in the surrounding commentary is the one Wyrd should adopt wholesale: this is the SQL-injection story repeating. The industry did not defeat SQL injection with better detection; it defeated SQL injection with **prepared statements** — an architectural change that made the attack unexpressible. Simon Willison's line about detection-based defenses is the sharpest articulation of why: in application security, 99% detection is a failing grade, because the attacker's job is to find the 1%.

**What it proves.** The market wants this. The mechanism works. Capability plus data-flow tracking is the right shape of answer.

**What it doesn't do, and where Wyrd's opening is.** CaMeL is a research artifact, explicitly labeled as such — the repository warns the interpreter likely contains bugs and is not maintained. It is an *interpreter for a restricted Python-like DSL*, not a systems language: no compilation, no performance story, no ownership, no static effects, no journal, no durability, no content-addressed code, no authorship provenance. It defends one agent loop; it is not a substrate. And its reported result — solving about 67% of tasks with provable security on the AgentDojo benchmark — is a research number, not a production guarantee.

**Practical consequence for Wyrd.** Cite CaMeL constantly. It is third-party proof that the diagnosis is right, from a team nobody can dismiss. And treat it as the strongest available argument for the *urgency* framing: the security community has independently converged on the answer and is currently implementing it as a bolt-on interpreter, which is exactly the position C occupied before it became a language.

- Paper: https://arxiv.org/abs/2503.18813
- Code: https://github.com/google-research/camel-prompt-injection
- Willison's analysis: https://simonwillison.net/2025/Apr/11/camel/

## 1.2 Golem Cloud — the runtime, already shipping

**What it is.** A durable agent runtime built on WebAssembly. Programs written in TypeScript, Rust, Scala, or MoonBit compile to WASM components and run on Golem's engine, which snapshots execution state with instruction-level precision and maintains an **oplog** (operation log) so a worker can be restored on another machine at the point it left off. Founded 2023 by John De Goes (creator of ZIO, the Scala effect system); runtime source-available under BUSL-1.1 transitioning to Apache-2.0; cloud service in developer preview with paid GA planned Q3 2026.

**Why this is the uncomfortable one.** Read their marketing copy next to the Wyrd design document. Golem promises: durable execution across crashes, exactly-once tool calls, per-agent WASM sandboxing with its own filesystem and environment, tools and network and files as **explicit grants**, quotas enforced at runtime, **every grant journaled**, and prompt injection that cannot escalate. Their tagline is "trust by construction." That is Weft's §15.1 kernel — artifact isolation, capability brokering, journaling, replay — shipping now, on existing languages, from a team with distributed-systems credibility.

This is the SDK-cannibalization risk (design document §5.2, §18 G10) made concrete and given a name. If Golem delivers 80% of Weft's felt value using languages people already know, the marginal case for a new language has to be made on the remaining 20%.

**Where the difference actually lies, and it is real.** Golem's guarantees stop at the component boundary, because that is where WASM's isolation model operates. A Golem worker gets a sandbox, grants, and an oplog; *inside* the worker, the code is ordinary TypeScript or Rust with ordinary ambient authority over everything the sandbox permits. It cannot express "this function may spend five dollars," cannot track a PII label through a computation, cannot reject a patch at compile time for exceeding its caller's grant, and has no notion of which model authored which definition. Golem is process-granular; Wyrd is expression-granular. That is precisely the guarantee-ladder argument, and Golem is the concrete opponent it must beat.

**Also note:** Golem supports MoonBit as a compilation target and observes it produces compact WASM. The two nearest neighbors are already interoperating with each other.

**Practical consequences.** Study the oplog design in detail — it is the closest existing thing to the journal, and their published experience with recovery latency is data Wyrd needs. Consider Golem an *adapter target* rather than a competitor at the infrastructure tier (design document §15.2): a Wyrd component running on Golem is a coherent product. And watch their agent-runtime positioning closely; if they move up into per-value policy, the gap narrows.

- https://golem.cloud/ · https://golem.cloud/blog/the-rise-of-the-agent-runtime/

## 1.3 Austral — the language, already built

**What it is.** A systems programming language by Fernando Borretti with **linear types** and **capability-based security**, designed around a "fits-in-head" principle — simple enough for one person to hold the entire specification in their head, with simplicity measured explicitly as Kolmogorov complexity. Compiles to C. Small, coherent, thoroughly documented, and largely unadopted.

**Why it matters.** Austral is the closest existing implementation of Wyrd's Stratum 0. Its capability model is nearly identical to §9.4: capabilities are linear values, they cannot be duplicated, they cannot be forged, they cannot be acquired from thin air — they must be passed by the client. Its `main` takes a `RootCapability` and everything downstream receives authority as arguments, which is exactly the design document's `fn main(root: RootCaps)`. It explicitly frames ambient authority and global state as the enemies of security, and it applies the model to supply-chain defense: a third-party dependency can only touch what it was handed.

**What it validates.** The design is coherent and implementable by one person. That is not a small thing to know before starting.

**What it warns.** Austral has been available for years, is well-argued and well-written, and has minimal adoption. Correctness of design is not sufficient for adoption. Whatever Wyrd adds beyond Austral's core — the journal, machine authorship, provenance, the runtime — has to carry the adoption weight, because "capabilities and linear types, done well" has already been tried at this scale and did not by itself move the market.

**What to steal.** The linearity checker walkthrough is genuinely useful implementation guidance. The design rationale document is the best available argument for the whole approach. And its error philosophy — terminate on contract violation rather than unwind — is worth weighing against the design document's `abort`-to-supervision model.

- https://austral-lang.org/ · https://github.com/austral/austral · https://borretti.me/article/introducing-austral

## 1.4 MoonBit — the position, occupied

**What it is.** An "AI-native" language and toolchain out of Shenzhen (IDEA Research), compiling to WebAssembly, JavaScript, and native. Designed from the start around the premise that models write code: flat program structure, mandatory top-level type annotations, very fast compile feedback, a `declare` construct for specification-first AI workflows, and a design rationale paper on what makes a language friendly to autoregressive generation.

**Why it matters.** MoonBit occupies the "language designed for AI authorship" *market position* — the sentence, the pitch, the conference slot. If Wyrd is described carelessly, people will hear "MoonBit, but from someone else."

**The distinction that must be crisp.** MoonBit optimizes for how pleasantly a model can *write* code. Wyrd optimizes for whether machine-written code can be *trusted to run*. MoonBit has no capability model, no information flow, no journal, no provenance, no principals. The two are complementary rather than competing — and note that MoonBit compiles to WASM components, which means a MoonBit component could run under a Weft broker. That is a partnership shape, not a war.

**What to steal.** Their language-design-for-generation research is directly applicable, and their compile-speed obsession is correct: in a repair loop, compiler latency is the dominant cost of the entire development experience.

- https://www.moonbitlang.com/

## 1.5 Unison — content addressing, six years on

**What it is.** A functional language where every definition is stored by the hash of its syntax tree, names are metadata, and the codebase is a database rather than a pile of text files. Also carries an effect system ("abilities"). Reached 1.0 in November 2025 after roughly six years of development — the first content-addressed language to reach production status.

**What it proves.** The paradigm works. Renames are free, dependency identity is exact, incremental builds and caching fall out, and distributed execution becomes tractable in ways it otherwise isn't.

**What it warns, and this is the important half.** Adoption remains limited to the core team and a small functional-programming community. The team's own honest assessment is that "code in a database" is too foreign for most teams and that runtime performance is not competitive, ruling out high-throughput systems. Six years, a 1.0, excellent execution — and the paradigm's strangeness plus the performance gap still gated adoption.

**Practical consequences, both already folded into the design document.** Content addressing is retained for the four benefits that are load-bearing (exact dependency identity, free caching, in-flight version pinning, per-definition authorship) and the broader "code in a database" rhetoric is dropped. Native code generation moves early in the phase plan specifically because Unison's cautionary note is performance. And the names-presentation layer is budgeted as a product, because Unison demonstrates that the paradigm's foreignness is a tooling problem before it is a concept problem.

- https://www.unison-lang.org/ · https://github.com/unisonweb/unison

---

# 2. Languages, by Mechanism

## 2.1 Effect systems

The academic lineage behind §9.3. Effects let a function's type say *what it interacts with*, and handlers let a caller decide what that interaction means.

**Koka** (Microsoft Research, Daan Leijen). The reference design for row-polymorphic algebraic effects with handlers. If you read one thing about effect systems, read Koka's documentation — the design of effect rows, the inference story, and the handler semantics are all here, and Wyrd's §9.3 is essentially Koka's model with capabilities bolted alongside. Koka also has the most honest treatment of the annotation-burden problem, which is the failure mode most likely to kill Wyrd's effect design.

**OCaml 5** (2022–present). The most important data point in the whole effects space, because it is effects **in production, in a mainstream language, at scale**. Two things to internalize: OCaml 5 ships **one-shot continuations only**, deliberately, because one-shot avoids stack copying and because multi-shot resumption breaks standard reasoning and optimization in the presence of mutable state; and the ambient overhead of the effect machinery is small enough that it shipped in a general-purpose language. Wyrd's one-shot decision (§9.3) is OCaml's decision, for OCaml's reasons.

**Effekt** (Tübingen). Research language exploring effects with *second-class* effect handlers and lexical effect scoping — closer to what you want if effect polymorphism's annotation burden is the thing you fear most. Worth reading for the alternative design point.

**Flix**. A JVM language with a genuinely practical effect system, region-based memory, and Datalog embedded in the language. The most "engineering" of the effect languages; its effect-inference ergonomics work is directly relevant to Wyrd's G2 gate.

**Unison abilities.** Effects under a different name, in a content-addressed language — the two mechanisms Wyrd combines, already combined, by someone else. Worth studying specifically for how the two interact.

**Roc.** Takes a different route to the same goal: no effect system in the language, instead a "platform" supplies all effectful operations and the application is pure. This is the *radically simpler* alternative to Wyrd's design and deserves a serious hearing — the question it poses is whether you need effect rows at all if the platform boundary is the only place effects live.

**Scala ZIO / Cats Effect.** Effect systems as libraries on a mainstream runtime, in production for a decade at real companies. Relevant partly as engineering precedent, partly because Golem's founder built ZIO — the durable-agent-runtime pitch comes directly out of that tradition.

## 2.2 Linearity, ownership, and capabilities

**Rust.** The proof that a hard type-system discipline can win mainstream adoption, and the source of Wyrd's ownership model. Also the cautionary data point: the borrow checker took years to get right and remains the most-cited reason people bounce off the language, which is why §9.2 starts with second-class borrows and no lifetime annotations.

**Austral.** See §1.3 — linear capabilities, the direct precedent.

**Hylo (formerly Val).** The origin of Wyrd's second-class-references simplification. Hylo's thesis is *mutable value semantics*: you get memory safety without lifetime annotations by restricting references to being non-storable. If §9.2's simplification is going to survive or fail, Hylo's experience is where the evidence will come from first.

**Pony.** Reference capabilities (`iso`, `val`, `ref`, `box`, `trn`, `tag`) plus actors plus a runtime, all designed together for data-race-free concurrency. The most complete existing marriage of a capability-flavored type system with an actor runtime — relevant to §13.6.

**E, and its descendant Monte.** The origin of the object-capability model, and the source of most of the vocabulary: attenuation, revocation, the confused deputy problem. Mark Miller's dissertation, *Robust Composition*, is the foundational text for §9.4 and remains the clearest statement of why ambient authority is the root problem.

**Ada / SPARK.** The long-running proof that industrial safety-critical software will accept heavy formal discipline when the domain demands it. The relevant lesson for Wyrd is about market shape more than technique: SPARK's adopters are the same regulated industries §19.3 names as the funding coalition.

## 2.3 Verification

**Dafny** (Microsoft Research). The most usable auto-active verifier — write pre/postconditions and invariants, an SMT solver discharges them. It is also the clearest evidence for §11.1's caution: nonlinear arithmetic is undecidable in general, quantifiers cause instability, real floating-point semantics are largely unmodeled, and complex programs require hand-written `assert` hints to guide the solver. Everything Wyrd promises about contracts has to be calibrated against Dafny's real-world experience.

**F\*** (Microsoft Research / Inria). Dependent types plus effects plus SMT, used to build verified cryptographic code (HACL\*, EverParse) that ships in Firefox and Linux. The existence proof that verified systems code can reach production — and a reminder of the effort ratio it takes.

**Lean 4.** Both a proof assistant and a real programming language, and the single most important verification project for Wyrd's purposes — not because Wyrd needs theorem proving, but because Lean is the empirical case study for §7: a low-resource formal language that models were taught to write via synthetic corpora and compiler-as-verifier loops. Wyrd's learnability program is the Lean playbook.

**Liquid Haskell, Idris, ATS, Cogent.** The refinement-types and dependent-types spectrum. Useful mainly to calibrate how much static expressiveness costs in usability. Idris in particular is the honest lesson that dependent types are wonderful and that almost nobody ships production systems in them.

**ESBMC, CBMC, Frama-C.** Bounded model checking and static analysis for C. Relevant as the tooling regulated industries already use, and hence as the incumbent Wyrd's obligation reports would be compared against.

## 2.4 Array languages and shape types

**Dex** (Google Research). Typed array programming with index sets — the direct ancestor of §11.2's shape types and the cautionary tale attached to them. Dex demonstrated the idea is beautiful and that the full version runs into type-level arithmetic problems that make it impractical for general use. §11.2's `dyn` escape hatch exists because of Dex.

**Futhark.** A purely functional array language that compiles to efficient GPU code. Narrower scope, more practical outcomes; good study for what a realistic array-language niche looks like.

**JAX.** The most important non-competitor in the document. JAX is where the *reification* strategy in §14.2 comes from: it traces a Python function into an explicit graph and transforms the graph, rather than capturing continuations. `grad`, `jit`, `vmap` composing as program transformations is the target ergonomics for Wyrd's autodiff, and JAX's purity discipline — enforced by convention, not by types — is exactly what Wyrd proposes to enforce with a checked boundary.

**Triton, Halide, TVM, MLIR.** The kernel-authoring and compiler-infrastructure layer. Wyrd's stated position (§1.6, §14.1) is to stand on this rather than compete: import StableHLO and ONNX, exchange tensors via DLPack, lower through MLIR eventually.

**Julia.** Instructive failure mode: Julia's autodiff ecosystem (Zygote, Enzyme) fought mutation for years, which is precisely the collision §14.2 is designed to avoid by restricting the differentiable fragment.

## 2.5 AI-era language projects

**Mojo** (Modular, acquired by Qualcomm June 2026 for roughly $3.9B). Python-syntax systems language targeting kernel performance and hardware portability. Chris Lattner's third major compiler project. Wyrd does not compete with it (§1.6) and should interoperate with it. Watch the neutral-platform tension: a hardware-agnostic language owned by a chipmaker is a structural contradiction the market has noticed, and it is Wyrd's clearest argument for the value of independence.

**MoonBit.** See §1.4.

**Verse** (Epic Games, Simon Peyton Jones et al.). A functional logic language with transactional memory, aimed at the metaverse. Relevant as a study in *ambition versus adoption*: enormous talent, real novelty, tied to a platform, minimal uptake outside it. The lesson is about distribution, not design.

**Zig, Odin, Nim, V.** The current wave of C-replacement languages. Mostly orthogonal to Wyrd's thesis, but useful for observing what actually drives adoption in systems languages: toolchain quality, compile speed, C interop, and a single compelling flagship use case — none of which are type-system features.


---

# 3. Runtime and Infrastructure

## 3.1 Durable execution

The category that proved journaled execution has a market, and the category that repositioned around agents during 2025–2026.

**Temporal.** The incumbent. Workflows are journaled step by step; crash and resume from history. The critical numbers for §13.3's T1 tier: roughly 120 ms of overhead per activity, a minimum step latency around 100 ms, a 50 MB event-history cap, and their own documentation conceding that being in the hot path of interactive transactions is a valid objection. Overhead is negligible only when activities run seconds. Temporal's model requires *hand-partitioning* code into deterministic workflow and effectful activity, with violations failing at runtime — which is exactly the discipline Wyrd's effect system makes checkable rather than conventional.

**Restate, Inngest, Trigger.dev, DBOS.** The rest of the cohort, all publicly repositioned as the durable layer beneath agent SDKs. DBOS is the most architecturally interesting — durable execution implemented on top of a database, from Michael Stonebraker's lineage — because it takes the "the log is the system" idea furthest.

**Golem.** See §1.2.

**Why the whole category moved to agents at once.** Agents are long-running, crash-prone, expensive to restart, and increasingly subject to logging mandates. That is the durable-execution value proposition verbatim. Wyrd's §13 is entering a category with real incumbents, and the differentiator is that Wyrd's partition is *compiler-checked* and its record serves audit and replay from the same mechanism.

## 3.2 Record, replay, and deterministic simulation

**rr** (Mozilla). Record-and-replay debugging for Linux: capture nondeterminism at the syscall level, replay exactly. The precedent for §13.7 — and the source of the "just rr" objection the design document answers by noting that rr requires ptrace and hardware performance counters, is effectively single-platform, and works at syscall granularity. Getting the same guarantee portably and semantically from the effect system is the contribution.

**Pernosco.** Commercial omniscient debugging built on rr traces. Worth studying as the UX target for `wyrd why` — it is the best existing demonstration of what a queryable execution record feels like to use.

**Antithesis.** Deterministic simulation testing as a product: run the whole system in a deterministic hypervisor, inject faults, and when a bug appears, replay it exactly. This is the commercial validation that *deterministic replay is worth paying for*, which is a market signal for T2.

**FoundationDB and TigerBeetle.** Both built their reliability reputation on deterministic simulation testing — single-threaded deterministic execution of the entire distributed system with randomized fault injection. FoundationDB's approach is the canonical case study; TigerBeetle's is the most accessible modern writeup. Directly relevant to §13's design and to the argument that determinism is an engineering asset rather than an academic nicety.

## 3.3 Sandboxing and isolation

**Firecracker** (AWS) and **gVisor** (Google). The microVM and user-space-kernel approaches that underpin the agent sandbox industry.

**E2B, Modal, Daytona, Northflank, and peers.** Agent code-execution sandboxes as a product category. The relevant fact for §1.1 of the design document: this industry exists because agent-generated code cannot be reviewed before it runs, and its security model is quarantine. Growth here has been the steepest in infrastructure. These are Wyrd's *complements* — the isolation backends beneath the broker (§15.1) — not competitors.

**WebAssembly Component Model, WASI, wasmtime.** The portable sandbox target. Two live dependencies to track: the **stack-switching proposal** (WasmFX / typed continuations), at phase 3 with runtime prototypes, which is what would let effect handlers compile efficiently to WASM (§9.6); and **WASI sockets/HTTP**, still stabilizing, which is what capability-gated networking would gate against. Also worth tracking: the WebAssembly Content Security Policy work, which would let operators whitelist specific binary hashes — hash-pinned capability-gated execution, which is the direction §16.4 says Wyrd is already skating toward.

## 3.4 Capability systems, from OS to silicon

**Capsicum** (FreeBSD). Capability mode for a real Unix: once entered, a process can only use file descriptors it already holds. The most successful *practical* ocap retrofit, and the model for what "no ambient authority" means at the OS level.

**Fuchsia** (Google). Handle-based capability model in a modern OS; every resource is a handle, and you have only what was passed to you. The largest-scale capability OS in existence.

**seL4.** The formally verified microkernel — machine-checked proof of functional correctness and security properties, with a capability-based access-control model. The gold standard for "capabilities plus proofs," and the design shape the design document's §15.6 gestures at.

**Genode.** A capability-based OS framework with a component architecture; less famous, very relevant if the OS question is ever revisited.

**CHERI.** Capabilities *in hardware*. Pointers carry bounds, permissions, and a validity tag; violations trap. Deployed experimentally in Arm's Morello board, with RISC-V International aiming to ratify a CHERI extension in early 2026, and Linux and seL4 ports in progress. Why it matters for Wyrd: it means capability-based security is becoming a hardware primitive on a decade timescale, which validates the model and offers a long-term enforcement substrate beneath the language. A CHERI-aware Weft broker is a natural future direction.

**Cap'n Proto.** Capability-based RPC — the distributed extension of the object-capability model, with promise pipelining. The reference for what §22's multi-agent capability passing looks like across a network.

## 3.5 Provenance, supply chain, and reproducibility

This is the ecosystem Wyrd's §6.5 and §13 plug into, and it is more mature than most language designers realize.

**Sigstore** (with Rekor, its transparency log) and **in-toto**. Signing and attestation for software artifacts, with a public append-only log. This is the existing answer to "who signed this chain" (§13.4), and Wyrd should anchor into it rather than invent.

**SLSA.** The supply-chain integrity framework — levels of build provenance guarantees. The vocabulary regulated buyers already use, and therefore the vocabulary Wyrd's provenance claims should map onto.

**SBOM formats (SPDX, CycloneDX).** Machine-readable inventories of what is in a build. Wyrd's package manifest (§16.1) is adjacent, and interoperating with these is cheap credibility.

**Nix and Guix.** Content-addressed, reproducible builds at ecosystem scale. The largest real-world demonstration that hash-identified dependency graphs work in practice, and the best available evidence for the operational costs of that model.

**W3C PROV.** The standard data model for provenance — entities, activities, agents, and their relationships. Directly relevant if the journal is ever to be exported for third-party consumption in a recognized vocabulary.

**OpenLineage / Marquez, MLflow, DVC, Weights & Biases.** Data and ML lineage tooling. These are §15.2's adapter targets and the incumbents Wyrd's journal must interoperate with rather than replace.

**OpenTelemetry, and its GenAI semantic conventions.** The tracing standard, now with agent-specific conventions stabilizing. The journal maps onto spans; exporting to OTel is the cheapest possible integration with every existing observability stack.

---

# 4. The AI-Side Research That Matters

## 4.1 Machine authorship: can a model write a new language?

**The pessimistic evidence.** The low-resource code-generation literature — most pointedly a paper titled *Enhancing Code Generation for Low-Resource Languages: No Silver Bullet* — finds that fine-tuning, in-context learning, and translation objectives each help and none closes the gap, with fine-tuning capped by the scarcity of training data. Note the aggravating detail: languages usually called "low-resource," like Lua and R, still appear in massive pretraining corpora because they are old. A genuinely new language has none of that, which is why researchers use recently released languages as leakage-free benchmarks.

**The optimistic evidence, and it is stronger.** The Lean 4 theorem-proving ecosystem faced exactly this problem — a formal language with a corpus under a gigabyte, which the literature calls insufficient for conventional fine-tuning — and solved it with: large-scale **synthetic data generation** via autoformalize–prove–refine loops (DeepSeek-Prover), **the compiler as reward signal and environment**, **expert iteration**, **subgoal decomposition**, and **verifier-guided self-correction** (Goedel-Prover-V2, InternLM-StepProver). This is the §7.2 corpus track, and it works.

**MultiPL-E and MultiPL-T.** Benchmark and training-data translation for less-common languages — the concrete method behind §7.2's translation bootstrap: translate from high-resource languages, keep only what compiles and passes tests.

**Type-constrained decoding** (ETH Zurich, PLDI 2025) — *the most actionable single result for Wyrd, and not yet in the design document.* The finding: syntax-only constrained generation is nearly worthless, because only about 3.5% of functional errors and 6% of compilation errors in LLM-generated code are syntactic. But constraining generation so that only **well-typed** completions are sampled resolves roughly 50% more compilation errors than unconstrained decoding, at moderate runtime cost. The implication for Wyrd is direct and large: the compiler's checks need not only *reject after the fact* — they can **constrain generation token by token**, so a model literally cannot emit a capability violation or an effect-row violation. Wyrd has more static structure to constrain against than any mainstream language. This deserves to be a named workstream alongside §7.

## 4.2 Agent security

**Prompt injection.** The foundational problem: trusted instructions and untrusted data share one token stream, so any data source can issue commands. Simon Willison's writing is the best entry point and coined much of the working vocabulary.

**The Dual LLM pattern** (Willison, 2023). Separate the privileged model that can act from the quarantined model that reads untrusted data. The direct ancestor of CaMeL's architecture.

**CaMeL.** See §1.1.

**AgentDojo** (NeurIPS 2024). The benchmark for agent security under injection attacks — the evaluation harness a Wyrd security claim would be measured against.

**FIDES and related 2026 work.** Information-flow control applied specifically to agent loops. This is the research frontier §11.3 sits on, and the honest framing is that it is *research from this year*, not settled engineering.

**Multi-agent security surveys** (e.g. *Open Challenges in Multi-Agent Security*). The literature converging on §22's expansion: what happens when agents of differing trust interact.

## 4.3 Agent identity and delegation — a fast-moving standards fight

Highly relevant to §9.5's first-class principals and §22, and moving quickly:

- **OAuth 2.0 Token Exchange (RFC 8693)** has become the de-facto primitive for agent delegation: short-lived, audience-bound tokens carrying an `act` claim that identifies the acting agent while the subject identifies the user, so downstream services see the full delegation chain. Microsoft, Okta, and AWS have converged here.
- The governing rule the industry has arrived at is the **identity intersection**: an agent's effective authority is the intersection of its own permissions and the requesting user's — never the union. That is attenuation, rediscovered under a different name.
- **Known weakness:** delegation-chain splicing in RFC 8693, documented by the IETF OAuth working group in early 2026 — a compromised intermediary can combine tokens to forge a chain. Directly relevant to how Wyrd's delegation lineage should be bound.
- **Biscuit tokens** — attenuable authorization tokens with embedded Datalog policies, designed for multi-hop delegation. The closest existing distributed analog to Wyrd's capability attenuation.
- **SPIFFE/SPIRE** for workload identity; **OPA** for policy. The CNCF-blessed stack for service-to-service authorization, and therefore the adapter surface for a Weft broker in a Kubernetes world.
- **OpenID Foundation** has published consensus work on agentic identity; expect standardization pressure through 2026–2027.

**Strategic read.** The industry is building Wyrd's capability model *at the token layer*, without language support, and hitting exactly the problems the language layer would solve: chain splicing, revocation latency, scope granularity, and provenance of delegation. Wyrd's §9.5 should be designed to *interoperate* with RFC 8693 delegation chains — a principal value that can serialize to and from a token chain is an obvious bridge and an obvious adoption hook.

## 4.4 Search, evolution, and code

**FunSearch** and **AlphaEvolve** (DeepMind). Models used as mutation operators inside evolutionary loops over code, with an automated evaluator selecting survivors. This is precisely §14.4's workload — population-scale execution with lineage — and the strongest existing argument that the runtime primitives matter more than the syntax.

**SWE-bench, HumanEval, and the agentic-coding benchmark ecosystem.** How machine authorship gets measured today. WyrdBench (§7.1) should be legible to people who know these, while measuring something none of them measure: convergence under repair in a language the model has never seen.


---

# 5. Regulatory and Market Context

This is the §19.3 funding case, in the form of facts rather than assertions.

**EU AI Act, Article 12.** High-risk AI systems must support **automatic recording of events (logs)** over the system's lifetime. That is a legal mandate for the journal. Wyrd does not need to be a compliance product (§4, item 6) to benefit: the artifact the law demands is the artifact the substrate produces for free.

**NIST AI Risk Management Framework.** Treats traceability as a first-class control. The vocabulary US enterprise buyers use.

**OpenTelemetry GenAI semantic conventions.** Began stabilizing in late 2025 — the emerging standard shape for agent telemetry, and therefore the export format the journal should speak.

**Market structure signal.** The entire durable-execution category repositioned around agents in 2025–2026, and the sandbox category grew explosively over the same window. Two mature infrastructure categories converging on the same customer at the same time is the strongest available evidence that the layer Wyrd targets is real and currently unserved by anything with language support.

**Security incident data.** Reported agentic-AI vulnerability counts rose sharply through 2025, with most incidents traced to credentials that were too broad, too long-lived, or impossible to revoke cleanly. That sentence is a three-item list of exactly what capability attenuation, metering, and revocation address.

---

# 6. Gap Analysis

## 6.1 What is occupied

| Position | Held by | Verdict |
|---|---|---|
| Kernel performance / hardware portability | Mojo (Qualcomm), Triton, XLA | Closed. Interoperate. |
| Pleasant language for AI authorship | MoonBit | Occupied. Differentiate on trust, not ergonomics. |
| Durable execution for agents | Temporal, Restate, DBOS, Golem, Inngest | Crowded and consolidating. Wyrd's edge is the *checked* partition. |
| Agent sandboxing | E2B, Modal, Daytona, Firecracker/gVisor | Complementary. These are backends beneath the broker. |
| Agent identity and delegation | RFC 8693, Biscuit, SPIFFE, OpenID | Standardizing now. Interoperate, do not compete. |
| Prompt-injection defense | CaMeL, dual-LLM, guardrail vendors | Validated the diagnosis. Nobody has a substrate. |
| Content-addressed code | Unison | Proven, niche, performance-gated. |
| Capabilities + linear types in a language | Austral | Built, coherent, unadopted. |
| Verification | Dafny, F\*, Lean, SPARK | Mature, narrow, expensive. |
| Supply-chain provenance | sigstore, SLSA, in-toto, Nix | Mature. Anchor into it. |

## 6.2 What is empty

Nobody has combined **capability-secure language semantics** with **journaled execution that serves audit, replay, and durability from one mechanism**, **per-definition authorship provenance for machine-written code**, and **a compiler treated as a teaching environment with a measured learnability metric**. Each ingredient exists; the composition does not.

Two more specific gaps worth naming, because they are the sharpest:

1. **Nobody is doing semantic constrained generation.** Type-constrained decoding exists in research for TypeScript. No language has been *designed* so that its static structure — effects, capabilities, shapes, contracts — can constrain a model's decoding. Wyrd has more constrainable structure than any mainstream language and could make "the model cannot emit a capability violation" literally true at the sampling layer.
2. **Nobody has language-level delegation lineage.** The identity world is building attenuable delegation chains in tokens and hitting chain-splicing and revocation-latency problems. A language whose principals are first-class values with derivation lineage, that can serialize to and from those token chains, sits in an unoccupied position between the two layers.

## 6.3 Where Wyrd actually sits

Honestly stated: **Wyrd is CaMeL's architecture, made into a language, with Golem's runtime guarantees pushed down from the component boundary to the expression, using Austral's capability model, Unison's storage model, Koka's and OCaml's effect model, and Lean's learnability playbook.**

That is not a criticism. Rust was ML's type system plus region-based memory management plus C++'s performance goals plus a decade of practical toolchain work. Novelty in language design is almost always recombination, and the recombination here is defensible precisely because each component is independently validated. What must be original is the *composition* and the *execution*.

---

# 7. Prioritized Reading List

If you read in this order, each item makes the next one more useful.

1. **CaMeL paper** — the thesis, validated. https://arxiv.org/abs/2503.18813
2. **Willison on CaMeL** — the clearest explanation of why architecture beats detection. https://simonwillison.net/2025/Apr/11/camel/
3. **Austral: Introducing / Capability-Based Security tutorial** — the language design, already written down. https://borretti.me/article/introducing-austral · https://austral-lang.org/tutorial/capability-based-security
4. **Golem's "Rise of the Agent Runtime"** — the competitive framing, from the competitor. https://golem.cloud/blog/the-rise-of-the-agent-runtime/
5. **Type-Constrained Code Generation** (PLDI 2025) — the actionable opportunity. https://arxiv.org/pdf/2504.09246
6. **Koka documentation on effect handlers** — the mechanism, explained by its designer. https://koka-lang.github.io/
7. **OCaml 5 effects manual + "Retrofitting Effect Handlers onto OCaml"** — effects in production, and why one-shot. https://ocaml.org/manual/5.4/effects.html · https://dl.acm.org/doi/10.1145/3453483.3454039
8. **Mark Miller, *Robust Composition*** — the object-capability foundations. Long, worth it for §9.4.
9. **DeepSeek-Prover** — the learnability playbook. https://openreview.net/pdf?id=TPtXLihkny
10. **Unison's 1.0 retrospective material** — content addressing, six years of honest lessons. https://www.unison-lang.org/
11. **Dafny FAQ on what SMT can and cannot do** — calibration for §11.1. https://github.com/dafny-lang/dafny/wiki/FAQ
12. **C3 / Lightweight MH** — why §14.3 works without multi-shot continuations. https://arxiv.org/pdf/1509.02151

---

# 8. Threat Board

What would tell you someone is closing the gap, in rough order of probability.

**Highest probability — Golem moves up the stack.** They have the runtime, the WASM isolation, the oplog, the grants, and the agent positioning. If they add per-value policy or a language with capability semantics, the differentiator narrows to expression-granularity and provenance. *Early warning:* Golem shipping a policy language, or deepening MoonBit integration into something semantics-aware.

**High probability — CaMeL productizes.** DeepMind has the credibility, the paper, and a working artifact. If Google ships a capability-and-provenance interpreter as part of an agent platform, the "nobody is doing this" claim weakens overnight. *Early warning:* CaMeL moving from research artifact to supported product, or its ideas appearing in a major agent SDK.

**Medium — the identity standards absorb the model.** If RFC 8693 delegation chains plus Biscuit-style attenuation plus OPA policy become the default agent stack, "capabilities" becomes a solved infrastructure problem in the market's mind, and a language-level version has to argue against a working incumbent. *Early warning:* OpenID agentic identity reaching standards-track with broad vendor adoption.

**Medium — a mainstream language adds effects and capabilities.** Effect systems are moving toward the mainstream. If a major language gains an effect system plus a capability-passing standard library convention, most of the static half is commoditized. *Early warning:* effect proposals maturing in a language with real adoption.

**Lower but severe — a frontier lab builds it internally.** The organizations with the strongest incentive to make machine-written code auditable are the ones producing the most machine-written code. *Early warning:* research publications on capability-secure execution substrates from a lab rather than a security team.

**Structural, not competitive — nobody builds it and the market stays at the sandbox boundary.** The genuine risk is not being out-competed but being unnecessary: quarantine plus token scoping might be *good enough* for long enough that language-level trust never becomes urgent. The counter-evidence is the regulatory logging mandates and the incident data in §5, which both push toward per-action provenance that quarantine cannot supply.

---

## References

Nearest neighbors: CaMeL https://arxiv.org/abs/2503.18813 · https://github.com/google-research/camel-prompt-injection · https://simonwillison.net/2025/Apr/11/camel/ | Golem https://golem.cloud/ · https://golem.cloud/blog/the-rise-of-the-agent-runtime/ · https://golem.cloud/about/ | Austral https://austral-lang.org/ · https://github.com/austral/austral · https://borretti.me/article/introducing-austral · https://borretti.me/article/how-australs-linear-type-checker-works | MoonBit https://www.moonbitlang.com/ | Unison https://www.unison-lang.org/ · https://github.com/unisonweb/unison

Effects and types: Koka https://koka-lang.github.io/ | OCaml 5 https://ocaml.org/manual/5.4/effects.html · https://dl.acm.org/doi/10.1145/3453483.3454039 | Affect (affine continuations) https://iris-project.org/pdfs/2025-popl-affect.pdf | Effekt https://effekt-lang.org/ | Flix https://flix.dev/ | Roc https://www.roc-lang.org/

Verification: Dafny FAQ https://github.com/dafny-lang/dafny/wiki/FAQ | OOPSLA 2025 impact study https://dl.acm.org/doi/10.1145/3763181 | Lean https://lean-lang.org/

Capabilities and hardware: CHERI https://www.cl.cam.ac.uk/research/security/ctsrd/cheri/ · https://cheri-alliance.org/ · https://cheri-linux.org/ | seL4 https://sel4.systems/ | Capsicum, Fuchsia, Cap'n Proto https://capnproto.org/

Runtime: Temporal https://temporal.io/ | DBOS https://www.dbos.dev/ | rr https://rr-project.org/ | Antithesis https://antithesis.com/ | WASM stack switching https://github.com/WebAssembly/stack-switching · http://wasmfx.dev/

AI research: No Silver Bullet https://arxiv.org/pdf/2501.19085 | Type-constrained generation https://arxiv.org/pdf/2504.09246 · https://github.com/eth-sri/type-constrained-code-generation | DeepSeek-Prover https://openreview.net/pdf?id=TPtXLihkny | Compiler-as-reward https://arxiv.org/pdf/2604.18587 | Multi-agent security https://arxiv.org/pdf/2505.02077 | Authorization propagation in multi-agent systems https://arxiv.org/pdf/2605.05440 | Lightweight MH / C3 https://arxiv.org/pdf/1509.02151

Supply chain and provenance: sigstore https://www.sigstore.dev/ | SLSA https://slsa.dev/ | in-toto https://in-toto.io/ | Nix https://nixos.org/ | W3C PROV https://www.w3.org/TR/prov-overview/ | OpenTelemetry https://opentelemetry.io/

---

*End of landscape document. §8's early-warning signals are worth re-checking quarterly; §6.2's two named gaps are the sharpest current openings.*

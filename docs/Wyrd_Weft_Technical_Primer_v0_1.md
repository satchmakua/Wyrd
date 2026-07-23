# WYRD + WEFT — Technical Primer

### Every concept the design and review documents assume, explained

**Version:** 0.1
**Assumed background:** a CS degree. You know what a compiler, a type, a pointer, a thread, a hash, and asymptotic complexity are. You have written real software.
**Not assumed:** programming-language theory, formal verification, capability security, compiler internals, or ML systems internals.
**How each entry works:** what it is → a small concrete example → why it matters for this project.

---

## How to read this

You do not need to read this linearly. The three parts that carry the most weight for understanding the design are **Part 3 (effects and control flow)**, **Part 4 (security models)**, and **Part 7 (execution, determinism, concurrency)**. Part 1 and Part 2 are foundations those three build on. Parts 5, 6, 8, and 9 are reference material for specific sections of the design document.

If you want the shortest path to being able to argue about the design with a compiler person: Part 3 → Part 4 → Part 2. That is roughly 40 minutes and covers effects, handlers, one-shot continuations, capabilities, information flow, and linearity — which is most of the vocabulary in the reviews.

Part 10 is a one-page cheat sheet.

---

# Part 1 — Type Systems

## 1.1 What a type system is actually doing

A type system is a lightweight, automatic proof system. It proves one narrow theorem about your program before you run it: *no operation will ever receive a value of the wrong shape.* Everything else in type-system design is an argument about how much more than that you can prove without making the language unusable.

Two terms you will see constantly:

- **Soundness** — the type system never says "fine" about a program that then goes wrong in the way the system claims to prevent. No false negatives.
- **Completeness** — the type system never rejects a program that would actually have been fine. No false positives.

Real type systems are **sound but incomplete**: they reject some correct programs, which is why you sometimes have to restructure code to satisfy the compiler. Every type-system design decision is a trade of expressiveness (fewer false rejections) against tractability (checking terminates quickly and the rules stay simple enough for humans to hold).

*Why it matters here:* the whole Checkable Surface Law in the design document (§2.2) is a statement about where on that trade-off curve a feature sits. Features that require giving up soundness or blowing up checking time get pushed out of the kernel.

## 1.2 Static versus dynamic, inference, and annotation burden

**Static** checking happens at compile time; **dynamic** checking happens at runtime. Most interesting systems are hybrid: Java checks most things statically and casts dynamically; Wyrd checks effects and capabilities statically and labels dynamically.

**Type inference** is the compiler figuring out types you did not write. The classic algorithm is **Hindley–Milner** (ML, Haskell, and in weakened forms most modern languages): it collects constraints from how values are used and solves them. Full HM inference means you can write almost no annotations; adding features (subtyping, effects, dependent types) tends to break full inference and force you to annotate more.

**Annotation burden** is the practical metric: how many type-ish tokens must a human (or model) write per unit of real code? This is the number that kills language features. Java's checked exceptions are the canonical failure — a sound, well-intentioned static mechanism that generated so much mandatory annotation that the ecosystem revolted and now routinely defeats it.

*Why it matters here:* the design document's G2 gate is literally an annotation-burden ceiling, and the risk register lists "checked-exceptions fatigue" as the top-ranked way the effect system dies (§20.1).

## 1.3 Algebraic data types and pattern matching

**Product types** ("and") — a struct: a `Point` has an `x` *and* a `y`.
**Sum types** ("or") — a tagged union: a `Shape` is a `Circle` *or* a `Square`. Also called variants or enums (Rust's `enum`, not C's).

Together these are **algebraic data types** (ADTs). The reason they matter is **exhaustiveness checking**: when you `match` on a sum type, the compiler verifies you handled every case. Add a new variant, and every incomplete match becomes a compile error, so the compiler hands you a to-do list.

```
enum Risk { Low, Elevated, Severe }

match risk {
    Low      -> ...
    Elevated -> ...
    // compile error: non-exhaustive, missing Severe
}
```

*Why it matters here:* exhaustiveness is one of the "structural obligations" in §11.1 that are checked totally and for free — the broad-and-shallow category the design deliberately prioritizes.

## 1.4 Parametric polymorphism and traits

**Parametric polymorphism** (generics): one implementation, many types. `List[T]`, `fn first[T](xs: List[T]) -> Option[T]`. The key property is **parametricity** — because `first` knows nothing about `T`, it cannot inspect it, so there is a limited set of things it could possibly be doing. Types constrain behavior even without proofs.

**Traits** (Rust) / **typeclasses** (Haskell) / **interfaces** (Java, loosely): a named bundle of operations a type can implement, used to bound a generic. `fn sort[T: Ord](xs: List[T])` says "any `T`, as long as it can be ordered."

**Coherence** is the rule that there is at most one implementation of a trait for a type, globally. Without it, two libraries can define conflicting behavior and which one you get depends on link order. Rust enforces coherence; Haskell mostly does; C++ does not, and the resulting ambiguity is a known source of pain.

## 1.5 Refinement types, dependent types, and where the cliff is

Ordinary types describe *shape*. Two stronger families describe *values*:

- **Refinement types**: a type plus a predicate. `{ n: Int | n > 0 }`. Checking usually reduces to queries against an automated solver (Part 5). Practical, and the basis of Wyrd's contract system.
- **Dependent types**: types that can *contain* values. `Vector(n)` where `n` is a term-level number, so `append: Vector(n) -> Vector(m) -> Vector(n+m)` is checkable. Maximally expressive; used in Lean, Idris, Agda, F\*.

**The cliff:** as soon as types contain arithmetic, type checking involves *solving equations*. Linear arithmetic (`n + m`, `2n`) is decidable and fast. Nonlinear arithmetic (`n * m` where both are variables) is undecidable in general. So the moment you write a `reshape` on a tensor and multiply two symbolic dimensions, your type checker is in territory where no algorithm can always give an answer.

*Why it matters here:* this is exactly §11.2. Wyrd's shape types stay in the linear fragment and provide a `dyn` escape hatch for everything else, and the promise is "shape errors localize at declared boundaries," not "no shape errors." Dex is the cautionary tale of trying for more.

## 1.6 Row polymorphism

A **row** is an extensible record of labeled fields — `{ name: String, age: Int | r }` where `r` is a **row variable** standing for "whatever other fields are present." A function typed over that row works on any record that has at least `name` and `age`, and the row variable carries the rest through without naming it.

Now replace "fields" with "effects" and you have the mechanism Wyrd uses to type `map`:

```
fn map[T, U, e](xs: List[T], f: fn(T) -> U uses e) -> List[U] uses e
```

Read: `map` performs whatever effects `f` performs, whatever those are. The `e` is a row variable. Without row polymorphism, every higher-order function needs a separate version for every effect combination, which is unusable.

*Why it matters here:* row polymorphism is what makes §9.3's effect system survive contact with real code, and the design's "row variables are invisible by default" rule is what keeps them out of the programmer's face.

---

# Part 2 — Memory, Resources, and Linearity

## 2.1 The three memory strategies

1. **Manual** (C, C++): you call free. Fast, and the source of use-after-free, double-free, and leaks.
2. **Garbage collection** (Java, Go, Python, OCaml): a runtime traces reachability and reclaims. Safe and easy; costs a runtime, memory overhead, and pauses. Crucially it also makes the language hard to embed inside another process and unsuitable for some systems niches.
3. **Ownership** (Rust): the *type system* tracks who owns what and inserts frees at compile time. Safety without a runtime, at the cost of a genuinely hard type-system feature.

*Why it matters here:* Wyrd wants embeddability and no mandatory GC (§9.2), which forces strategy 3. That choice is also what makes the concurrency trilemma in §9.6 real — most colorless-concurrency designs get their ergonomics from having a runtime.

## 2.2 Ownership, moves, and borrows

The rules, in Rust's formulation, are three sentences:

1. Every value has exactly one owner.
2. When you assign or pass it, ownership **moves**; the old binding becomes unusable.
3. You may instead **borrow** a reference — either any number of shared `&T`, or exactly one mutable `&mut T`, never both at once.

That last rule ("aliasing XOR mutability") is what eliminates data races and iterator invalidation: if nobody else can see it, mutation is safe; if everybody can see it, nobody can mutate.

**Lifetimes** are the compiler's tracking of how long a borrow is valid, so a reference can never outlive what it points to. Rust makes you annotate these in hard cases (`fn longest<'a>(x: &'a str, y: &'a str) -> &'a str`) and this is the single most commonly cited reason people find Rust hard.

## 2.3 Second-class references — the simplification Wyrd takes

A **first-class** value can be stored in data structures, returned from functions, and captured in closures. A **second-class** reference cannot: it can be passed *down* into a function but never stored or returned *up*.

That restriction sounds severe and buys something large: if a reference can never outlive the call that received it, you never need lifetime annotations, because the lifetime is always "this call." The Hylo (formerly Val) language is built on this idea, under the banner of mutable value semantics.

*Why it matters here:* §9.2 adopts second-class borrows and no lifetime syntax in the surface language, explicitly to reduce the teaching and inference burden — which, per the coupled spine in §2.1 of the design, is also a learnability decision. G8 is the gate that tests whether real programs can live with it.

## 2.4 Linear and affine types

A **linear** type must be used **exactly once**. An **affine** type must be used **at most once** (so it may be dropped). Neither can be duplicated.

Why this is powerful: it lets the type system model *physical* things. A file handle, a database connection, a network socket, a one-time token, a GPU buffer — all are objects that behave badly when copied. Ordinary types let you copy a handle and close it twice; a linear type makes double-close a compile error.

```
let f = open("data.txt")   // f: linear FileHandle
close(f)                   // f is consumed here
close(f)                   // compile error: f already used
```

*Why it matters here, in four places at once:*

- **Capabilities** are affine values (§9.4) — you cannot accidentally duplicate authority.
- **Autodiff tapes** are affine (§14.2), which gives checkpointing a principled home.
- **One-shot continuations** are affine (§9.3) — resumed at most once, which is what makes effects sound alongside mutable state.
- **Device buffers and handles** generally.

One mechanism, four payoffs. This is why linearity is in the kernel rather than a checker.

## 2.5 Regions and arenas

A **region** (or arena) is a block of memory you allocate into freely and free all at once when the scope ends. Great for phase-structured workloads — parse a request, allocate everything into a region, respond, drop the region. Cheap allocation, no per-object bookkeeping. Regions also show up in type systems as a way to bound how long references live without full lifetime analysis.

---

# Part 3 — Effects, Handlers, and Control Flow

This is the conceptual center of the design. It is also the part most likely to be unfamiliar even to strong engineers, because algebraic effects have only recently escaped academia.

## 3.1 What "effect" means

An **effect** is anything a function does beyond computing a return value from its arguments: reading a file, sending a packet, reading the clock, generating a random number, mutating global state, throwing, printing.

A **pure** function has none. `fn add(a, b) -> a + b` is pure: same inputs, same outputs, no trace left behind. Pure functions are trivially testable, cacheable, parallelizable, and reorderable. Effectful functions are none of those things automatically.

**An effect system puts that distinction into the type.**

```
fn add(a: Int, b: Int) -> Int                        // pure
fn fetch(u: Url) -> Response uses { io.net }         // performs network I/O
```

Now the type signature is a *contract about interaction*, and the compiler can enforce it: a function declared pure cannot call one that performs `io.net`.

*Why it matters here:* this is the foundation of the whole trust story. If interaction is visible in types, the compiler can tell you what a piece of machine-written code could possibly touch — before it runs, without executing anything.

## 3.2 Why not just monads

If you know Haskell, this is the obvious comparison. Monads (`IO`, `State`, `Either`) do encode effects in types. The problem is **composition**: combining several monads requires monad transformer stacks, which are notoriously awkward, order-sensitive, and hostile to newcomers. Algebraic effects solve the same problem with a flat set of effect labels that compose without ceremony — `uses { io.net, clock, random }` rather than a nested tower.

## 3.3 Algebraic effects and handlers, concretely

Here is the whole idea in three steps.

**Step 1: declare an operation abstractly.** You say the operation exists and what its type is. You do not say what it does.

```
effect Random {
    fn next_u64() -> u64
}
```

**Step 2: use it in ordinary code.** The code performs the operation without knowing its implementation.

```
fn roll_dice() -> Int uses { Random } {
    (random.next_u64() % 6) as Int + 1
}
```

**Step 3: a handler, somewhere up the call stack, decides what it means.**

```
handle roll_dice() {
    random.next_u64() -> resume(seeded_rng.next())    // deterministic
}
```

The key mechanic: performing an operation is like throwing an exception that **can be resumed**. Control jumps up to the nearest enclosing handler, the handler computes a value, and `resume(v)` sends `v` back down to exactly where the operation was performed, continuing as if the operation had simply returned `v`.

Think of it as: *exceptions that can return*. Or: *dependency injection built into control flow, with no interfaces to thread by hand*.

## 3.4 Why this is such a big deal

Because one mechanism replaces a pile of unrelated features. All of these become "install a different handler around the same unmodified code":

| What you want | The handler does |
|---|---|
| Mock the network in tests | Return canned responses |
| Deterministic tests | Answer `random` from a fixed seed, `clock` from a fixed time |
| Sandbox untrusted code | Refuse or check operations before performing them |
| Record an execution | Perform the operation, then log the result |
| Replay an execution | Return the logged result without performing it |
| Trace for autodiff | Record the operation into a graph instead of executing it |
| Probabilistic inference | Interpret `sample` as forward sampling, or importance weighting, or MCMC |

*Why it matters here:* the design document's claim that journaling is *total rather than best-effort* rests on this. Weft is the outermost handler for every external effect, so there is no path around it — no `getenv` to sneak through, because there is no `getenv`, only the effect and whoever answers it.

## 3.5 Continuations, and the one-shot/multi-shot distinction

A **continuation** is "the rest of the computation" reified as a value. If you are at a point in a program and you capture the continuation, you have captured a function representing everything that would have happened next.

When a handler calls `resume(v)`, it is invoking that captured continuation. The critical question is: **how many times may it do that?**

- **One-shot**: at most once. The handler answers, control returns, the computation proceeds. This covers exceptions, generators, async/await, dependency injection, and everything in the table above.
- **Multi-shot**: many times. The handler can resume the *same* captured continuation repeatedly, effectively forking the computation and exploring several futures from one point.

Multi-shot is what you want for backtracking search, nondeterminism, and — importantly for this project — particle-based inference algorithms, where you want to run the rest of the program many times from one observation point.

**Why one-shot won.** Two reasons, both decisive:

1. **Cost.** One-shot resumption can hand the stack back directly. Multi-shot requires *copying* the captured stack for each resumption, since each future mutates it independently.
2. **Soundness with mutable state.** If the continuation captures a reference to mutable memory and you resume twice, both resumptions see mutations from the other. Standard reasoning and compiler optimizations break. Recovering soundness requires typing continuations affinely — the "use at most once" discipline from §2.4.

OCaml 5 shipped **one-shot only**, deliberately, for exactly these reasons.

*Why it matters here:* this was the single sharpest technical catch in the adversarial review. Wyrd's kernel is built on mutation and ownership, so multi-shot is off the table — and the design document originally implied autodiff and probabilistic programming would "fall out of handlers," which are precisely the two things that want multi-shot. §14.2 and §14.3 fix that; see Part 9.

## 3.6 CPS, and why WebAssembly comes up

**Continuation-passing style** is a program transformation where no function returns; instead each takes a "what to do next" function and calls it. Every compiler that implements coroutines or effects on a platform without native stack switching does some version of this — it makes the continuation an explicit value the runtime can store and resume.

The cost is real: CPS-transforming a whole program bloats code size and defeats some optimizations. **Asyncify** is the well-known tool that does this for WebAssembly.

*Why it matters here:* WebAssembly currently has no native stack switching. The proposal that would add it (WasmFX / typed continuations) reached phase 3 with prototypes in progress but has not shipped. Until it does, compiling effect handlers to WASM means paying the CPS/Asyncify tax — which is why §9.6 offers direct mode as the recommended WASM path and tracks the proposal as an external dependency.

## 3.7 Function coloring

Bob Nystrom's "What Color Is Your Function?" names a pain everyone has felt: in a language with `async`/`await`, functions come in two incompatible colors. Async functions can only be called from async functions; making one function async forces its callers async, and the change ripples through the codebase. Blocking and non-blocking worlds duplicate libraries.

**Colorless** approaches avoid this. Go does it with green threads and a scheduler. OCaml does it with effects and heap-allocated fibers. Both pay with a mandatory runtime.

*Why it matters here:* §9.6's resolution is that the *color lives in the handler*. A function's type says what it performs, never how it waits. Install a blocking handler and you get direct mode with no runtime; install the scheduler handler and the same source runs on fibers. The honest cost, stated in the design, is that fiber mode requires the runtime and direct mode does not.

---

# Part 4 — Security Models

## 4.1 Ambient authority and the confused deputy

**Ambient authority** is authority a program has simply by existing, without being handed anything. In every mainstream language, any code — including a transitive dependency you have never read — can call `open("/etc/passwd")` or make a network connection, because the authority comes from the *process*, not from any value the code was given.

This produces the **confused deputy**: a privileged program is tricked into misusing its authority on someone else's behalf. The classic 1988 example is a compiler with permission to write to a billing file, asked by a user to write output there. Modern example: your build script's dependency reads your `~/.aws/credentials`, because nothing stopped it.

**Prompt injection is the confused deputy problem in a new costume.** An agent has authority (tools, credentials, network) and takes instructions from untrusted text. The attack is not on the model's weights; it is on the fact that the model's authority is ambient relative to the instructions it reads.

*Why it matters here:* this is the root cause the whole design targets. Every "least privilege" mechanism below is an answer to ambient authority.

## 4.2 Access control lists versus capabilities

Two ways to answer "may X do Y to Z?"

- **ACL model** (Unix permissions, IAM policies, RBAC): the *resource* holds a list of who may touch it. When a request arrives you look up the requester's identity and check the list. Authority is **ambient** — the requester just needs to be who they are.
- **Capability model**: authority is a **value** you hold. Holding it *is* permission; not holding it means you cannot even name the resource. Authority is **explicit** — it must be passed to you.

The Unix file descriptor is the capability everyone already uses. Once you have an open fd, you use it without re-checking permissions; you can pass it to another process; you cannot forge one.

**Object capabilities** (ocap) take this all the way: no ambient authority anywhere, everything by reference, and three operations that make it governable:

- **Attenuation** — derive a weaker capability from a stronger one. Given `Net`, produce a `Net` restricted to one host. The derived one cannot be widened.
- **Revocation** — invalidate a derived capability, immediately, along with everything derived from it.
- **Delegation** — pass a capability to someone else, usually attenuated first.

```
let api = root.net.narrow(hosts: ["api.weather.gov"])
                  .metered(requests: 50.per(Hour), budget: Money.usd(1.00))
run_agent(api)     // the agent can do exactly this and nothing more
```

*Why it matters here:* capabilities lead the design (§2.4) because they score high on all three axes of the Checkable Surface Law — decidable (do you hold the value or not), learnable (the *shape* is dependency injection, which is everywhere in the training corpus; only the enforcement is new), and purchasable (over-broad agent authority is the failure enterprises are paying to prevent).

**The industry is rediscovering this right now** under different names: OAuth token exchange with delegation chains, Biscuit tokens with attenuation, the "identity intersection" rule that an agent's authority is the intersection of its own and the user's permissions. That last one is attenuation with different vocabulary.

## 4.3 Information-flow control

Capabilities answer "may you *do* this?" Labels answer "may this *data* go there?" They are genuinely different questions: an agent may legitimately hold both a database capability and an email capability, and still must not put customer records into an outbound message.

**Labels** are tags on data — `public`, `internal`, `secret`, or provenance tags like `pii`. They form a **lattice**: a partial order with well-defined joins, so combining a `public` value and a `secret` value yields `secret`. Labels **propagate** through computation: a summary of PII is PII.

**Noninterference** is the strong formal property: nothing observable at a low label depends on anything at a high label. It is the "right" definition and it is brutally expensive.

**Explicit versus implicit flows** — the distinction that breaks everything:

```
y = x                          // explicit flow: obvious, easy to track
if secret_bool { y = 1 }       // implicit flow: y now leaks information
                               // about secret_bool via control flow
```

Tracking implicit flows soundly requires reasoning about every branch, and the false-positive rate is catastrophic — an interprocedural analysis in this lineage reported roughly 93% of its warnings were false alarms, and sound systems in the Jif tradition have needed on the order of 60 annotations per thousand lines of code. This is why, after decades of research, no mainstream system does sound IFC.

**The pragmatic version** — track explicit flows dynamically, check at sinks, ignore implicit flows — is what actually ships. The literature calls the weaker property **explicit secrecy** rather than noninterference.

**Declassification** is the escape hatch: an explicit, audited act of lowering a label ("this aggregate over 50+ records may go out as `internal`"). Every practical IFC system needs one, because otherwise labels only ever ratchet up and the system seizes.

*Why it matters here:* §11.3 adopts exactly the pragmatic position and says so in writing — advisory static checks, dynamic enforcement at sinks, explicit secrecy not noninterference, no covert-channel defense. The reviews ranked labels as the highest-risk of the three trust mechanisms for precisely this reason, and the resolution was to keep labels in the surface language but out of the metatheory.

## 4.4 Sandboxing, and what it cannot do

**Process isolation, seccomp, containers, gVisor, Firecracker microVMs** — the spectrum from cheap-and-weak to expensive-and-strong. All of them enforce at a *boundary*: the code inside is opaque, and the boundary constrains what crosses it.

This is why the design says the broker is the **semantic** boundary and the sandbox is the **blast-radius** boundary, and why both are needed. A sandbox cannot express "this function may spend five dollars"; a type system cannot contain a memory-corrupting exploit in a C library. Defense in depth means both.

*Why it matters here:* §12's trust boundary map is the honest statement of where each applies — and the concession that once execution enters foreign code (libtorch, CUDA), only the sandbox is doing any work.

## 4.5 CHERI — capabilities in silicon

Worth knowing because it changes the ten-year picture: CHERI extends a processor's pointers with bounds, permissions, and a validity tag enforced in hardware. Out-of-bounds access or forging a pointer traps. Arm built the Morello demonstrator; RISC-V International has been working toward ratifying a CHERI extension; Linux and seL4 ports exist. The capability model is becoming a hardware primitive, not just a language idea.

---

# Part 5 — Verification

## 5.1 The vocabulary

**Hoare logic** is the framework underneath all of it: a **precondition** (what must be true on entry), a **postcondition** (what will be true on exit), and an **invariant** (what stays true throughout a loop or across a data structure's lifetime).

```
fn transfer(from, to, amount)
    requires amount > 0
    requires from != to
    ensures  balance(from) == old(balance(from)) - amount
```

**Verification condition (VC) generation** turns those annotations plus the code into a logical formula whose validity implies the code is correct. Then something has to decide whether the formula is valid.

## 5.2 SMT solvers, and where they stop

**SAT** is the problem of deciding whether a boolean formula can be satisfied. **SMT** (Satisfiability Modulo Theories) extends this with theories the solver understands natively — integers, reals, arrays, bitvectors, uninterpreted functions. Z3 is the best-known solver.

SMT solvers are astonishing at what they do. The catch is what they do not do:

- **Linear integer arithmetic** (`2x + 3y ≤ 10`): decidable, fast, reliable.
- **Nonlinear arithmetic** (`x * y > z` with both variables): **undecidable in general**. The solver may return an answer, may time out, may be unstable release-to-release.
- **Quantifiers** (`forall x. P(x)`): undecidable in general; solvers use heuristic instantiation triggers, which are famously brittle.
- **Floating point**: most verification tools model floats as ideal reals, which is *wrong* — real IEEE-754 has rounding, non-associativity, NaN, and signed zero. Genuine FP verification is a specialist discipline.

**Auto-active verification** is the practical middle ground (Dafny, F\*): you write the annotations, the solver does the proof, and when it fails you add hint assertions to guide it. That last part is the rub — hint-writing is a skill, and it is the step that does not automate.

*Why it matters here:* this is the entire basis for §11.1's three obligation classes. For numeric and tensor code, the interesting properties land in the undecidable regions, so the design puts its weight on **structural** obligations — effect rows, capability sufficiency, shape agreement, exhaustiveness, affinity — that are total, free, and hint-less, and honestly labels everything deeper as property-tested or runtime-checked. And note the second-order problem: if the model must write proof hints in a language it barely knows, the verification story collides with the learnability story.

## 5.3 Property-based testing

Instead of writing examples, you write a *property* (`reverse(reverse(xs)) == xs`) and the framework generates hundreds of thousands of random inputs, then **shrinks** any failure to a minimal counterexample. QuickCheck is the original; Hypothesis and proptest are modern descendants.

This is statistical evidence, not proof. It is also extremely good value per unit of effort, and it is what §11.1's "deep" obligation class actually uses.

## 5.4 Proof assistants

**Lean 4, Coq/Rocq, Isabelle, Agda.** Interactive systems where a human (or increasingly a model) constructs a proof that a small trusted kernel checks. Much stronger than SMT and much more labor-intensive.

*Why it matters here twice over:* §10 proposes mechanizing the kernel's soundness theorems in one of these — a bounded, one-time cost that buys the "small provable core" claim. And Lean specifically is the empirical case study behind §7's learnability program.

## 5.5 What "mechanized soundness" actually involves

When the design says "mechanize the authority-safety theorem," concretely:

1. Write a **core calculus** — a minimal formal language with just the features in question (λ-wyrd: affine lambda calculus, one-shot handlers, capability values, second-class references).
2. Define its **operational semantics** — formal rules for how a program steps.
3. State the theorems: **progress** (a well-typed program is either a value or can take a step — it never gets stuck) and **preservation** (stepping preserves well-typedness). Together these are type soundness.
4. State the domain-specific ones: effect safety, authority safety, pure-fragment determinism.
5. Encode all of it in a proof assistant and prove it.

This is months of specialist work, not years — *provided the calculus stays small*. That proviso is why the four-strata architecture exists.

---

# Part 6 — Compilers, IRs, and Targets

## 6.1 The pipeline

```
source → lexer → parser → AST → name resolution → type checking
       → HIR (high-level IR) → MIR (mid-level IR) → backend IR → machine code
```

An **intermediate representation** is the program in a form that is easier to analyze and transform than source. Each lowering step discards information you no longer need and makes some optimization easier. **SSA** (static single assignment) is the workhorse form in most backends: each variable is assigned exactly once, which makes dataflow analysis simple.

*Why it matters here:* Wyrd's MIR (§16.2) explicitly marks pure versus effectful regions. That is what makes the differentiable fragment identifiable and journal elision safe — the IR design carries the trust properties, not just performance.

## 6.2 LLVM, Cranelift, MLIR

**LLVM** — the industry-standard backend. Excellent code, enormous, C++, slow to compile with.

**Cranelift** — a Rust-native code generator built for the Wasmtime project. Simpler and faster to compile with, generating somewhat less optimal code. The right first choice for a new language: you get native execution early without absorbing LLVM's complexity.

**MLIR** — "multi-level IR," an LLVM-project framework for defining *your own* IRs (called **dialects**) and the lowering passes between them. This is the substrate of essentially every modern ML compiler. The value is that you can define a high-level dialect (`wyrd.tensor`), lower it to a standard mid-level dialect (`linalg`), and reuse an enormous amount of existing machinery to reach GPUs and accelerators.

*Why it matters here:* the phase plan uses Cranelift early and MLIR late, because MLIR is where the AI hardware ecosystem lives but also where the complexity and the C++ dependency arrive.

## 6.3 WebAssembly, WASI, and the Component Model

**WASM** is a portable binary instruction format with a sandboxed execution model — no ambient access to anything, only what the host explicitly provides. **WASI** is the standard interface for giving WASM modules access to system resources, and it is *capability-oriented by design*: a module gets pre-opened file descriptors, not a filesystem.

**The Component Model** adds typed, language-agnostic interfaces so components written in different languages compose safely, with a shared interface description language (WIT).

*Why it matters here:* WASM is simultaneously Wyrd's portable sandbox backend, its plugin ABI, and the platform where Golem already built a competing runtime. Also relevant: the WebAssembly Content Security Policy work would let operators whitelist specific *binary hashes* — hash-pinned, capability-gated execution, which is exactly the direction content-addressed definitions plus capability grants point.

## 6.4 ABI and FFI

**ABI** (application binary interface) is the machine-level contract: how arguments are passed in registers, how the stack is laid out, how names are mangled. The **C ABI** is the lingua franca — every language can speak it, which is why "stable C ABI early" is a design commitment.

**FFI** (foreign function interface) is calling across a language boundary. The costs people underestimate: marshalling data, ownership ambiguity (who frees this?), and — for languages with green threads or fibers — **stack switching** at every crossing, which is the well-known cgo tax in Go.

*Why it matters here:* §12 exists because FFI is where guarantees stop. Once you call into libtorch, that code has raw pointers and full process authority; the broker gates the call but not the callee.

## 6.5 Incremental compilation

Recompiling everything on every keystroke is not viable for an IDE, and it is even less viable when a model is doing repair loops. The modern approach is a **query-based** architecture (Rust's salsa, Roslyn): the compiler is a memoizing database of queries like "what is the type of X," and changing one definition invalidates only what depends on it.

*Why it matters here:* content-addressed definitions give this for free at the identity level — unchanged hash means unchanged result — and compiler latency is the dominant cost in a repair loop, which makes it a learnability concern, not just a comfort one.

---

# Part 7 — Execution, Determinism, Concurrency

## 7.1 Determinism, and why it is harder than it sounds

A **deterministic** program produces identical output for identical input. Sources of nondeterminism, roughly in order of how often people forget them: the clock, random number generators, environment variables, filesystem and network responses, thread scheduling, hash-map iteration order, memory addresses (pointer values, ASLR), and — the one that surprises everyone — **floating-point reduction order**.

That last one deserves a sentence. Floating-point addition is **not associative**: `(a + b) + c` can differ from `a + (b + c)` in the last bits. So a parallel sum that splits work differently across runs produces different results. On GPUs, with atomics and varying batch shapes, this is routine. It is why even greedy, temperature-zero LLM decoding is not bitwise reproducible across hardware or batch sizes.

*Why it matters here:* §13.7 names three determinism modes with explicit costs rather than claiming determinism as a flag, and the design is careful to claim **replay of a recorded run** rather than re-derivation from scratch.

## 7.2 Record and replay

**Record**: run the program, capture every nondeterministic input. **Replay**: run it again, feeding the recorded values instead of performing the operations. If you captured everything, execution is identical.

`rr` does this at the syscall level on Linux, using hardware performance counters to get deterministic instruction counting; it is powerful, platform-specific, and fragile in the ways low-level tools are.

*Why it matters here:* Wyrd gets record/replay from the effect system instead. Every external interaction is already an effect performance passing through a handler, so recording is a handler that logs and replay is a handler that answers from the log. Portable, semantic, no ptrace, no hardware counters. The mechanism is not novel; getting it for free and portably is the contribution.

## 7.3 Event sourcing and durable execution

**Event sourcing** stores the *sequence of events* rather than current state; state is a fold over the log. **Durable execution** applies this to program control flow: journal each step, and after a crash, replay the journal to reconstruct where you were, then continue live.

Temporal is the reference implementation. Its model requires you to hand-partition code into deterministic "workflow" and effectful "activity," with violations failing at runtime. The economics are worth memorizing because they bound what is possible: roughly 120 ms overhead per activity, ~100 ms minimum step latency, a 50 MB history cap, and negligible relative overhead only when steps take seconds.

*Why it matters here:* §13's central claim is that the effect system makes that partition **compiler-checked** rather than conventional. And §13.3's tiering exists because audit, durability, and bit-exact replay have wildly different costs — with the key optimization being §13.2's rule, *journal only what cannot be re-derived*: record the RNG **seed**, not every draw.

## 7.4 Structured concurrency

The observation that unstructured task spawning is the `goto` of concurrency: tasks outlive their creators, errors vanish, cancellation is unreliable, and nobody knows what is still running.

**Structured concurrency** requires every task to be owned by a lexical scope that cannot exit until its children are joined or cancelled.

```
scope s {
    let a = s.spawn(fetch(one))
    let b = s.spawn(fetch(two))
    merge(a.await?, b.await?)
}   // cannot exit until both are done or cancelled
```

Errors propagate to the parent, cancellation flows down, nothing leaks. Trio popularized it; Kotlin, Swift, and Java's structured concurrency work all adopted it.

## 7.5 Actors and supervision

An **actor** is state plus a mailbox plus a behavior, processing messages one at a time, sharing nothing. Erlang/OTP added the part that made it famous: **supervision trees**. A supervisor watches children and, on failure, restarts them according to a policy — restart this one, restart all siblings, back off exponentially, escalate to the parent.

The philosophy is "let it crash": rather than defensively handling every error in-line, let the process die and let a supervisor restore a known-good state.

*Why it matters here:* agents are the Erlang problem statement almost word for word — many unreliable, communicating, restartable processes. §13.6 makes an agent a durable supervised actor holding its own grants, which is where all the pieces meet: budgets from metering, boundedness from capabilities, resumability from the journal, traceability from the record.

## 7.6 Deterministic simulation testing

Worth knowing because it is the most impressive engineering payoff of determinism. Run an entire distributed system single-threaded and deterministically, with a simulated network and clock, and inject randomized faults. When a bug appears, you have a seed that reproduces it exactly. FoundationDB built its reputation this way; TigerBeetle and Antithesis productized the idea.

---

# Part 8 — Content Addressing

## 8.1 The idea

Identify a thing by the **hash of its contents** rather than by a name or location. Git does this for commits, trees, and blobs; IPFS for files; Nix for build outputs; Docker for layers.

Properties that fall out for free:
- **Immutability** — the content cannot change without changing the identity.
- **Deduplication** — identical content stored once.
- **Verification** — recompute the hash to check integrity.
- **Exact dependency identity** — "depends on hash abc123" has no version-resolution ambiguity.

A **Merkle tree** is content addressing applied recursively: each node's hash covers its children's hashes, so one root hash commits to an entire structure. A **hash chain** is the linear case: each entry includes the previous entry's hash, so tampering with any entry invalidates everything after it.

## 8.2 Content-addressed code

Unison's move: store each *definition* by the hash of its name-erased syntax tree. Names become metadata in a separate namespace layer.

The consequences are strange and mostly good. Renaming is a metadata edit, so it cannot break callers. Two identical functions written independently are literally the same object. Dependencies are exact. Test results and compilation output can be cached forever against a hash. Concurrent edits to different definitions cannot conflict.

The costs are real: it is unfamiliar, tooling must reconstruct name-based views, and the definition store becomes critical infrastructure.

*Why it matters here:* §6.2 keeps four benefits and drops the rhetoric — exact dependency identity, free caching, in-flight version pinning for durable execution, and per-definition authorship provenance. And it states the boundary honestly: renames are free *inside* the language, but C ABI symbols, WASM exports, published APIs, and wire protocols are all name-based contracts.

## 8.3 Tamper evidence versus tamper resistance

A hash chain proves that a log *has not been altered since the hashes were computed*. It does not prevent someone who controls the system from rewriting the whole chain. To get third-party verifiability you need **signatures** (who attests to this) and ideally **anchoring** to an external append-only log (sigstore's Rekor is the reference).

*Why it matters here:* §13.4 specifies signing and anchoring precisely because "hash-chained" alone is a weaker claim than it sounds.

## 8.4 Crypto-shredding

The tension: an append-only, content-addressed journal versus a legal right to erasure.

The resolution: store payloads **encrypted**, reference them by hash, and erase by **destroying the key**. The record's structure, causal position, and chain integrity survive; the content becomes unrecoverable.

One subtlety that is easy to miss: a raw content hash of a low-entropy value is reversible by enumeration. Hashing an email address does not anonymize it — an attacker hashes every candidate address until one matches. So references to sensitive payloads need **keyed** hashing (an HMAC-style construction), so that destroying the key destroys the correlation too.

## 8.5 Reproducible builds

Same source in, bit-identical binary out. Requires eliminating timestamps, paths, environment leakage, and nondeterministic ordering from the build. Nix and Guix build entire operating systems this way; Debian has a long-running reproducibility effort.

*Why it matters here:* §9.8's prohibition on I/O at compile time exists for exactly this reason — build-time effects are how ecosystems lose reproducibility.

---

# Part 9 — The AI Stack

## 9.1 Tensors, shapes, dtypes, layout

A **tensor** is an n-dimensional array. Four things describe one:

- **Shape** — dimensions, e.g. `[batch=32, seq=512, hidden=768]`.
- **dtype** — element type: `f32`, `bf16`, `f8`, `int8`.
- **Device** — CPU, GPU 0, TPU.
- **Layout** — how it is arranged in memory (row-major, column-major, tiled, strided).

**Shape errors are the dominant bug class in ML code**, and they typically surface deep in a training run, minutes or hours after the mistake. That is why shape types are attractive.

**Broadcasting** is the implicit expansion of dimensions to make operations compatible (`[32, 1, 768] + [32, 512, 768]`). Convenient, and one of the main reasons shape checking is harder than it looks — the rules are subtle, and they interact badly with symbolic dimensions.

**DLPack** is the standard for zero-copy tensor exchange between frameworks — PyTorch, JAX, NumPy, and CuPy all speak it. It is how you hand a tensor across a language boundary without copying gigabytes, and it constrains your buffer-ownership design.

**StableHLO / ONNX** are portable operation sets for exchanging *models* between frameworks and compilers.

## 9.2 Automatic differentiation

Training requires gradients. Three ways to get them:

1. **Numeric** — finite differences. Simple, inaccurate, O(n) evaluations. Only for checking.
2. **Symbolic** — differentiate the formula. Blows up on real programs.
3. **Automatic** — decompose into primitives with known derivatives, apply the chain rule mechanically. This is what everyone does.

AD has two modes:

- **Forward mode** — propagate derivatives alongside values, one input direction at a time. Cheap when inputs are few.
- **Reverse mode** (backpropagation) — run forward recording operations onto a **tape**, then walk the tape backward accumulating gradients. Cost is roughly independent of the number of inputs, which is why it is what neural networks use (millions of parameters, one scalar loss).

**Why reverse mode is hard for a language designer.** The backward pass revisits the forward computation. If the forward computation mutated state, the backward pass sees the mutated version, not what was there at the time. This is why JAX demands purity, and why Julia's AD ecosystem fought mutation for years.

**Checkpointing / rematerialization** is the standard memory trade: instead of storing every intermediate, store some and recompute the rest during the backward pass.

*Why it matters here:* §14.2 defines AD over a **pure region** identified in the IR, gets the graph by **reification** (a tracing handler that records instead of executing, and resumes once), and makes the tape an affine resource so checkpointing has a typed home.

## 9.3 Reification, and why it replaces multi-shot

**Reification** means turning a computation into an inspectable data structure.

JAX is the canonical example: call `jax.grad(f)`, and JAX runs `f` with special tracer objects instead of real arrays. The operations `f` performs get recorded into a graph. Then `grad` transforms the graph. `f` ran **once**; everything after that is graph manipulation.

This is why Part 3's one-shot restriction is not a problem for AD: you never resume a continuation twice, you record once and transform the recording.

## 9.4 Probabilistic programming

A **probabilistic program** is ordinary code with two extra operations: `sample` (draw from a distribution) and `observe` (condition on data). Running it forward generates samples from the prior; **inference** means computing the posterior — what the parameters probably are given the observations.

Inference algorithms you will see named:

- **Importance sampling** — run many times, weight the results.
- **MCMC / Metropolis–Hastings** — random walk over parameter space that converges to the posterior.
- **Sequential Monte Carlo (particle filtering)** — maintain a population of hypotheses, resample at each observation.
- **Variational inference** — fit a simple distribution to approximate the posterior; uses gradients.

**Why these seem to need multi-shot continuations.** MCMC changes one random choice and needs "the rest of the program" to run again. SMC wants to fork the computation at each observation. Both look like resuming a captured continuation many times.

**Why they do not, actually.** The established **Lightweight Metropolis–Hastings** technique gives each random choice a structural **address**, stores drawn values in a database keyed by address, and — to make a proposal — changes one value and **re-executes the program**, looking up the other choices from the database and reusing them where control flow still reaches them. No continuation capture anywhere.

The honest cost, from that same literature: naive re-execution reruns the whole program per proposal. The known fix is **call-site caching** (the C3 work reports 20–100× improvements on common models by caching function-call results and skipping unchanged subtrees).

*Why it matters here:* §14.3 uses exactly this, and content-addressed definitions supply the cache key for free. SMC's forking uses the journal's checkpoint mechanism — forking a particle is replaying a prefix. Three mechanisms (journal, checkpoint, replay) end up serving durability, audit, and inference.

## 9.5 Machine authorship: what the research actually says

**The problem.** Models write mainstream languages well because those languages saturate the training corpus. A brand-new language has no corpus. The low-resource code-generation literature is blunt that there is no cheap fix — fine-tuning, in-context learning, and translation each help partially, and fine-tuning is capped by the very data scarcity you are trying to fix.

**The proven workaround, from theorem proving.** Lean 4's corpus is under a gigabyte, which is too small for conventional fine-tuning. The ecosystem solved it anyway with: synthetic data generation at scale via autoformalize–prove–refine loops, **the compiler as the reward signal**, expert iteration (sample → verify → train on what verified → repeat), subgoal decomposition, and verifier-guided self-correction. This is the playbook §7.2 adopts.

**The technique nobody has applied to a language designed for it: constrained decoding.** Grammar-constrained generation masks the sampler so only tokens that keep the output syntactically valid can be emitted. The important 2025 finding is that syntax is nearly irrelevant — only about 3.5% of functional errors and 6% of compilation errors in generated code are syntactic. But constraining on **types** — sampling only tokens that keep the partial program completable to a well-typed one — resolves roughly 50% more compilation errors than unconstrained decoding.

The implication for a language with effects, capabilities, shapes, and contracts is large: those are all constrainable structure. In principle the sampler can be prevented from *ever emitting* a capability violation. That is the sharpest unexploited opening in the landscape.

## 9.6 Agents, tools, and protocols

**Agent** — a model in a loop with tools, taking actions and observing results. **Tool** — a function the model can call, described by a schema. **MCP** (Model Context Protocol) — an open protocol for exposing tools to models. **A2A** — agent-to-agent communication.

**Prompt injection** — the security problem underneath all of it: trusted instructions and untrusted data share a token stream, so any text the agent reads can issue commands. There is no known reliable detection-based defense; the credible approaches are architectural (see Part 4.1).

---

# Part 10 — Cheat Sheet

| Term | One line |
|---|---|
| **ADT** | Struct ("and") or tagged union ("or"), with exhaustive matching |
| **Affine type** | Value usable *at most* once; can be dropped, not copied |
| **Algebraic effect** | An operation declared abstractly, given meaning by an enclosing handler |
| **Ambient authority** | Power code has by existing rather than by being handed something |
| **Attenuation** | Deriving a strictly weaker capability from a stronger one |
| **Auto-active verification** | You write annotations, a solver does the proof, you add hints when it fails |
| **Capability (ocap)** | An unforgeable value that both names a resource and authorizes its use |
| **Confused deputy** | Privileged code tricked into misusing its authority — prompt injection's ancestor |
| **Content addressing** | Identity = hash of contents |
| **Continuation** | "The rest of the computation," reified as a value |
| **CPS** | Program transformation where functions take "what to do next" instead of returning |
| **Crypto-shredding** | Erasure by destroying the key, keeping the record's shape |
| **Declassification** | Explicit, audited lowering of a data label |
| **Dependent types** | Types that contain values — maximal power, maximal cost |
| **Determinism** | Same input, same output; broken by clocks, RNG, scheduling, FP reduction order |
| **DLPack** | Zero-copy tensor exchange standard between ML frameworks |
| **Durable execution** | Journal each step so a crash resumes rather than restarts |
| **Effect row** | The set of effects a function performs, with a variable for "plus whatever my argument does" |
| **Explicit secrecy** | The weaker IFC property you get when implicit flows are out of scope |
| **FFI** | Calling across a language boundary; where guarantees usually stop |
| **Function coloring** | The async/sync split that infects every caller |
| **Handler** | Code that gives an effect operation its meaning; can mock, seed, record, replay |
| **Hash chain** | Each entry commits to the previous — tamper *evidence*, not resistance |
| **IFC** | Information-flow control: labels on data, propagated, checked at sinks |
| **Implicit flow** | Leaking via control flow (`if secret { y = 1 }`) — the thing that makes sound IFC impractical |
| **Linear type** | Value usable *exactly* once |
| **MLIR** | Framework for defining your own compiler IRs (dialects) and lowering between them |
| **Noninterference** | The strong IFC property: low outputs never depend on high inputs |
| **One-shot continuation** | Resumable at most once — cheap and sound with mutable state |
| **Ownership** | Compile-time tracking of who owns memory; safety without a GC |
| **Parametricity** | A generic function can't inspect its type parameter, so its behavior is constrained |
| **Reification** | Turning a computation into a data structure you can transform (how JAX does AD) |
| **Row polymorphism** | "These fields/effects, plus whatever else is there" |
| **Second-class reference** | Can be passed down, never stored or returned up — kills the need for lifetimes |
| **SMT** | Solver for logic with built-in theories; great at linear arithmetic, undecidable on nonlinear |
| **Soundness** | The checker never wrongly says "fine" |
| **SSA** | Each variable assigned once; the standard backend IR form |
| **Structured concurrency** | Tasks owned by scopes that can't exit until children finish |
| **Supervision tree** | Erlang's "let it crash": supervisors restart, back off, escalate |
| **Type inference** | The compiler deducing types you didn't write |
| **WASI / Component Model** | Capability-oriented system interface / typed cross-language WASM composition |

---

*End of primer. For where each concept lands in the design, the foundational document's section numbers are cross-referenced throughout.*

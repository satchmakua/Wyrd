# 22. Build the Weft kernel, on one machine (§20.2.8)

- **Status:** Accepted
- **Date:** 2026-11-20

## Context

The foundational design leaves one strategic fork open and says it must not be defaulted
past (§20.2.8). One branch is to build the Weft kernel, with the language and the runtime
designed together so the journal is complete. The other is to ride an existing durable
runtime: compile Wyrd to WebAssembly components, let that runtime make runs durable, and
turn the kernel's services (§15.1) into adapters. The decision was put at the start of
Phase 2, after the codegen work both branches need (M19–M20.6). That work found:

- **The kernel exists.** All four services work end to end in embedded form:
  - the content-addressed store and the authorship log;
  - the journal: chain, record, replay, redaction, preview and execute;
  - the broker: attenuation, metering, revocation, narrowing, and principals;
  - the replay engine, with divergence reported as a diagnostic.

  The build that §20.2.8 priced from nothing is mostly done.
- **What compiled code needs from a runtime** (M20.6, ADR-0021) is two things. It needs
  something that evaluates what it does not do itself, given the expression, its scope,
  and its call chain. And it needs a record of what it was answered. The second is also
  what durable resumption needs: the prefix answered from the record, pure code run again,
  then live (§13.5).
- **Compiling buys speed only for computation.** The integer core runs 224–358 times
  faster than the interpreter, values 2.2–5.9 times, and code that is mostly effects
  0.7–0.9 times, which is slower. For runs that wait seconds on a model, none of this
  decides the fork.
- **Riding keeps effect-by-effect replay, but not Weft's record.** A durable component
  runtime such as Golem replays a worker by answering each imported call from its oplog,
  and a call that does not match the record fails the worker. That is the model of Weft's
  own `Replay`. If the `Host` trait's calls became a component's imports, the oplog would
  record Weft's interactions one to one, so effect-by-effect replay survives. What does
  not survive is Weft's record: the principal, the capability's lineage, `calls`, `ran`,
  and the format that `why`, preview and execute, and redaction read. Keeping that means a
  second record inside the component.
- **G10, the other evidence §20.2.8 expected, cannot be measured yet.** There are no SDK
  users.
- **The runtimes to ride, as of November 2026:**
  - Golem 1.6 completed its turn to agents in October. Its runtime is BUSL-1.1, moving to
    Apache 2.0, and its cloud is still a developer preview past the general availability
    planned for Q3.
  - Obelisk is AGPL-3.0 and pre-release.
  - Restate's server is under the BSL.

## Decision

**Build the Weft kernel, scoped to one machine.**

- **Durability is Weft's.** Durable functions (T1, §13.5) run on Weft's own journal: kill
  a run anywhere, and its prefix is answered from the record, its code pinned by hash,
  and then it goes on live. This is the next milestone, and the second half of Phase 2's
  gate.
- **The WebAssembly component target comes next, as a deployment shape (§15.3), not as
  the runtime.** The pure crates — interpreter, broker, journal — become a component
  whose imports are the `Host` trait. That serves hosts that run components, and it is
  the bridge to riding if riding is ever wanted, with Weft's record still inside.
- **Distribution is not built.** Cluster scheduling and hosted operation stay adapters
  (§15.1). For runs across machines, a durable component host is the first candidate,
  with Weft's journal carried inside the component.
- **Actors and supervision come after durable functions.** Fiber mode and `weftd` wait
  until something needs them. Fiber mode inside a component waits on stack switching
  in any case, which is at Phase 3 (§20.2.5).

## Alternatives considered

- **Ride now.** It would hand off durability, actors, and distribution. But it moves the
  canonical record into another system's format, leaves Weft's tools reading a second
  record, and rests the project on a runtime that is in preview, or under a license that
  limits it. It also needs a WebAssembly backend before anything runs. The component
  target in this decision keeps the option open without paying for it now.
- **Build everything, distribution included.** That is the contested tier — hosted,
  distributed durable execution — and years of work at one person's scale. §15.1 already
  scopes the kernel to one machine.

## What would reopen this

- Needing hosted, multi-machine durable runs within Phase 2.
- Capacity that cannot carry actors, fibers, and `weftd`.
- A durable component runtime, permissively licensed and generally available, with host
  interfaces Wyrd's effects can be met through.

## Consequences

- ROADMAP: M21 is decided. M22 is durable functions, M23 the WebAssembly component target,
  then one experiment riding a durable host, then actors and supervision. Fiber mode,
  `weftd`, and distribution are deferred until they are needed.
- The `Host` trait stays the only way a run reaches the world. The authority-safety scan
  holds the pure crates to it, so the component target and any later adapter stand behind
  the same interface.
- G10 stays unmeasured. The milestones after M22 should end in something a person outside
  the project can use.

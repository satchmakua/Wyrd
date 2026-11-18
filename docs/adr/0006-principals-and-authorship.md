# 6. Principals as values, grants as elaboration, authorship as a log

- **Status:** Accepted
- **Date:** 2026-11-13

## Context

M10 brings in three things the design asks for together, because each needs the others
to mean much:

1. **Principals (§9.5)** — every execution runs as one; they are values, not string
   tags; they can be derived, carry their lineage, can be revoked with their subtree,
   and their derivation must be *bound* to the parent so a chain cannot be spliced.
2. **Authorship provenance (§6.5)** — every definition records, in the store, who
   authored it, the instruction it was written against, and its verification status at
   admission; history is immutable.
3. **Scoped grant contexts (§9.4)** — a construct that makes capabilities available
   to a subtree without threading them, desugaring to explicit passing, and forbidden
   across principal boundaries.

The constraints that shape the answer: nothing above the kernel may extend the
metatheory (§8.1), every rejection carries a repair (§6.3), no claim may outrun what
is checked (§11.1), and Phase 4 — not this one — owns signing.

## Decision

**A principal is a value with a hash-bound lineage.** `wyrd-store` holds the type:
a link (`human:` / `service:` / `agent:` name, or `model:name@version`) and the
principal it was derived from. Its id is BLAKE3 over a domain tag, the parent's id, and
the link's fields, each length-prefixed — so the id commits to the whole ancestry, the
same agent under another person is another principal, and a recorded chain that was
edited no longer derives its recorded id. A chain is written root first, `/`-joined:
`human:satchel/agent:patchbot`.

**The runtime mints a run's principal; a program derives the rest.** The operator
names it with `--as` (unnamed: `human:operator`), and an entry-point parameter of type
`Principal` receives it — the same route by which capabilities arrive, so a program
cannot write a principal from text. `p.derive("agent:x")` makes a child; `as p { … }`
runs a block as `p`; `p.revoke()` revokes `p` and everything derived from it. Two rules
make delegation one-way: code acts only as its own principal or a descendant, and only
a strict ancestor may revoke. The interpreter keeps an acting stack and a revoked set,
and checks revocation again before every interaction with the world. `as` is dynamic in
extent, as handlers are: a function called inside it runs as its principal, and a
handler arm runs as the principal that performed the operation it answers.

**Every journaled interaction names its principal.** `Provenance` gained the acting
chain, the journal header records the run's principal (chain and id), and replay
compares it with the rest of an interaction's provenance — moving work from a person to
an agent is a divergence even when the work is identical. A journal without principal
fields replays as the operator and compares none.

**A grant context is an elaboration in the checker.** `grant { k: v, … } in { body }`
becomes a block that binds each value once (a name is used as it is; anything else is
bound to a fresh local), with each direct call of a module function in `body` given its
missing trailing capability-typed parameters by name from the context. `wyrd elaborate`
prints the result, and `run_in_world` runs it. Inside `as p { … }` the outer context is
suspended: a call that would have been filled from it is `W2109`, whose repair writes
the argument out as the grant wrote it. A grant inside the `as` block works normally.

**Authorship is an append-only, hash-chained log.** `wyrd.store.v0`, chained exactly
like the journal (ADR-0005), with two entries: `text` (content kept by its BLAKE3
hash: a definition's canonical text, an instruction) and `admitted` (definition hash,
name, module, text hash, author chain and id, instruction hash, verification classes
checked and not checked, `patch` or `adopted`, what it replaced, when). `wyrd admit`
applies a patch by splicing each definition in by span, checks the result, and — only
if it passes — appends the admissions and then writes the module. `wyrd authors`
follows names from an entry point and reports each reachable definition's latest
admission for its current hash.

## Alternatives considered

- **Principals as strings.** §9.5 rules it out: policy over relationships ("may not
  delegate more than its own") is unstatable, and nothing binds a chain.
- **Signing each derivation now** (Ed25519 per principal). It is what makes a chain
  *authentic*, not just *bound*, and it needs key custody — whose key signs
  `human:satchel`, held where, rotated how — which belongs with journal signing in
  Phase 4 (§17). A hash binding is what §9.5's anti-splicing point asks of the
  serialized chain, and it is stated as no more than that.
- **A grant context resolved at run time** (a dynamic environment of capabilities).
  Smaller, and a new semantic primitive above the kernel: §8.1 forbids it, and the
  elaborated form would not exist to audit.
- **Grant contexts that flow into `as` blocks**, or into callees. Convenient, and
  exactly the implicit authority transfer §9.4 forbids where trust changes hands.
- **Authorship in the journal**, or in git metadata. The journal records runs, not
  code; git records commits, not definitions, and knows nothing of principals or
  instructions. A definition's hash is the key the design attaches provenance to.
- **Rewriting the module through `fmt` on admission.** Simpler, and `fmt` drops
  comments; splicing keeps everything around the patched definitions as it was.

## Consequences

- `wyrd run --as`, `wyrd elaborate`, `wyrd admit`, `wyrd authors`; schemas
  `wyrd.elaborate.v0`, `wyrd.admit.v0`, `wyrd.authors.v0`; `wyrd.run.v0` and
  `wyrd.journal.show.v0` gained `principal` fields, with nothing removed. One new
  diagnostic, `W2109`, which WyrdBench now exercises.
- The flagship's second beat runs: an accepted patch is on the record with its model,
  the agent it worked for, the person who delegated to the agent, and its instruction.
- **Boundaries, stated plainly.** A chain is bound, not signed: it shows how a
  principal was derived, not that its root consented, and an author is the operator's
  word, recorded faithfully and not verified. Authorship exists only for what came in
  through `wyrd admit`; a definition edited outside it shows as not on the record.
  `authors` follows names, so a local sharing a module item's name counts as a use.
  A grant fills only trailing capability-typed parameters of direct calls to module
  functions. Verification status at admission is the structural checks — names,
  effects, capabilities, handlers, grant contexts — and, since static types (ADR-0010),
  the types a change states. It says plainly that the types it does not state, and
  contracts, are not checked.

# 13. Preview and execute

- **Status:** Accepted
- **Date:** 2026-11-18

## Context

A grant says what a run *may* do. A person approving an agent's plan wants to know what
it *will* do: which comments it will post, which files it will write. Reeve's loop is
built on that ([`docs/reeve.md`](../reeve.md)): the person approves a warrant, a
preview shows exactly what the plan will do, and it then does exactly that and nothing
else.

Wyrd already has what makes this cheap. A run reaches the world only through its host
(§9.4, ADR-0004), a run is deterministic given what the world answers (§13.2), and the
journal records every interaction with its payloads (ADR-0005). So a preview is a
host that does not act, and an execution is a host that acts only as recorded.

## Decision

**Interactions are observations or acts.** An *act* changes the world: a file written,
or an HTTP request that is not a GET. Everything else observes it: where a path leads,
a file read, a directory listed, a GET, a model's answer, an environment variable, the
clock. A model call is an observation: it costs money and changes nothing.

**`wyrd run … --preview <journal>` makes the observations and none of the acts.** The
run goes through a host that passes observations to the world, as a recording does,
and records each act as the program asked for it without performing it
(`weft_journal::Preview`). The act is answered as though it had succeeded — a write as
done, a request as `200` with no body — so the program goes on to whatever it would do
next. A file the preview "wrote" reads back as what was written, and exists, for the
rest of the preview. The report lists the acts, each with what it would send or write;
the journal says in its header that it is a preview, and marks each interaction that
was not made.

**`wyrd run --execute <preview>` does what was previewed, or stops.** The program runs
again under what the preview ran under — its grants, environment, seed, clock, and
principal come from the preview's header, and the flags that would set them are refused
beside `--execute`. Every observation is answered from the preview's record, so the run
sees what the preview saw however the world has changed. Every act is compared with
the next interaction the preview recorded — the same operation, on the same path or
URL, with payloads of the same hashes, under the same authority — and performed only
if it is that one (`weft_journal::Execute`). At the first interaction that is not, the
run is stopped before anything is done.

What an act really answers is handed to the program, and may not be what the preview
assumed. A program that takes another path because of it parts from the record at its
next interaction and is stopped there. So **what is performed is always a prefix of
what was previewed, in order**: an execution can fall short of its preview and cannot
go beyond it.

**The program is the preview's, unless another is named.** `wyrd run --execute p.wyj`
runs the source the preview recorded. `wyrd run edited.wy --execute p.wyj` holds another
program to the same preview: it is stopped where it first differs, and not started at
all if it asks for a capability the preview was not granted.

**Credentials are named, not kept.** A preview's header lists the credentials the host
attached, by header, authority, and variable (ADR-0007). An execution reads the same
variables again; if one is not set, it does not start.

**Only a preview that finished is executed.** A journal that is not a preview is the
record of acts already made, and is refused. A preview of a run that was stopped — by a
refusal, an error, a limit — says nothing of what the run would have gone on to do, and
is refused. A preview whose chain does not hold is refused.

**It is all the same journal.** A preview verifies, shows, replays, and answers `wyrd
why` like any journal; `show` and `why` say `would …` for an act. A recording's bytes
are unchanged: the two marks a preview carries are absent everywhere else. An execution
can be recorded with `--record`, and that record is of what happened: the acts made,
with what was really answered.

## Alternatives considered

- **A dry-run flag each operation checks.** Every operation, and every one added later,
  would have to remember it. One host that does not act cannot be forgotten.
- **Answer a previewed act with an error.** Then a program that checks its results —
  as it should — stops at its first act, and the preview shows one act of ten.
- **Track which later steps use an act's answer**, and mark the preview inexact from
  there. It needs every value to carry where it came from, which is the label system
  of Phase 4. Until then the preview states its assumption in every report, and the
  execution enforces the part that matters: nothing that was not previewed is done.
- **Re-observe at execution and compare.** An execution that reads the world again acts
  on something the person did not see. One that stops whenever the world has changed
  would rarely run. Answering from the preview makes the approved run the run.
- **Mark a preview as used once executed.** The journal is immutable by its chain, so
  "used" would be state somewhere else. Executing twice makes the acts twice, and is
  the operator's to decide; Reeve's approvals are where a one-time rule belongs.

## Consequences

- Reeve's preview and execute steps are these two commands (M18).
- `wyrd.run.v0` gains the status `previewed` with a `preview` object (the acts, each
  with its payload), and, for an execution, the statuses `stopped` and `not-executed`
  with an `execution` object. A journal header may carry `preview`, and an event
  `previewed`; both are absent from a recording.
- The description of a request in `journal show`, `why`, and a divergence now includes
  the size and hash of what it sends, so two requests to one URL can be told apart.

**Boundaries, stated plainly.**

- **A preview is exact up to the first act whose answer the program uses.** Each act is
  assumed to succeed with nothing in its answer. A program that reads an answer — the
  id of what it just created — is previewed as though there were none, and what it
  does after is not what it will do. Executed, it performs the acts up to there and is
  stopped before the first that was not previewed. Every report of a preview says
  this; no report can say which step it applies to.
- **A GET is taken as an observation.** One with side effects is made during a preview.
  A `Net` meant only to read should be narrowed to GET, and one meant to act should
  not be handed code that is only being previewed with more than it needs.
- **A model call is made during the preview and paid for then.** The execution has its
  answer and asks no one.
- **An execution acts on what the preview saw.** That is what makes it the approved
  run. It also means it acts on a world as it was: how long a preview stays worth
  executing is a judgment the toolchain does not make.
- **A file "written" in a preview reads back and exists**, and is not in a listing of
  its directory. Requests have no such memory: a GET after a previewed POST sees the
  world as it is.
- **A preview can be executed more than once**, and makes its acts each time.
- **The preview's journal is tamper-evident, not signed** (ADR-0005): an execution
  trusts the file it is given, having checked its chain.
- **Runs only.** A process using Weft through a session has no preview: the code
  between its calls is its own, and may act any way it likes.

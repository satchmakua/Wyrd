# 23. Durable runs: intents, a synced journal, and resumption on pinned code

- **Status:** Accepted
- **Date:** 2026-11-20

## Context

A `durable fn` runs under T1 (§13.5). Kill the process at any point, start it again where
the journal is, and the run replays its prefix, with effects answered from the record and
pure code run again, then continues live, on the code it started with. ADR-0022 chose to
build this on Weft's own journal.

Most of what it needs exists:

- **A recording holds every interaction with its answer** (ADR-0005), written before the
  program is handed the answer.
- **Replay answers a run from that record** and stops at the first divergence.
- **Answering a re-run from a record keeps work from happening twice** (ADR-0021). The
  hand-back in compiled code already relies on it.

A recording still cannot be resumed safely, for four reasons:

- **It cannot say whether an act was made.** An event is written after its answer. A
  process killed between making a write or a POST and writing its event leaves a journal
  without the act, though the act may have happened.
- **It is not on the disk.** A record handed to the operating system survives the process
  being killed, but not the machine losing power.
- **Its last line can be torn.** A kill during a write leaves part of a record, and
  `wyrd journal verify` calls a journal with part of a record broken.
- **The program's file can change.** A resume that read the file on disk would finish a
  run on code it did not start with.

## Decision

**A durable run is a recording that makes two further promises, and resuming it is a
replay that goes on live in the same journal.**

- **`durable fn` marks a function whose runs must be durable.** It is a Stratum 2
  requirement on how a run is made, not a semantic primitive. The kernel never sees it.
  It is part of the definition, so it changes the definition's hash. `wyrd run` refuses
  an entry point that reaches one unless the run is durable (`W5001`, repair:
  `--durable run.wyj`). A preview is allowed, since it makes no acts. Any run can be made
  durable; the mark only makes it required. `durable` was already a reserved word.
- **`wyrd run --durable J` records the run into `J`**, as `--record` does, with
  `durable: true` in its header. Two things differ:
  - **Before each act** (a file write, or a request other than GET), an `intent` record
    names its operation and its arguments, with payloads by hash. The act is made only
    once the intent is on the disk. An intent with no event after it is an act **in
    doubt**: it may or may not have been made.
  - **Each record is synced to the disk** (`sync_data`) before the run goes on, so the
    journal survives the machine, not only the process.
- **`wyrd durable resume J` goes on with a run that stopped.**
  - It reads `J` and drops a last line that does not end, which is a record that was
    being written when the process died. A journal that ends before its header belongs to
    a run that never began. It did nothing, and is run again.
  - It runs the **source the journal holds**, never the file on disk. It checks that
    source again and holds its definitions to the hashes in the header. A toolchain that
    hashes them differently is refused rather than trusted.
  - The program runs from its start. Every interaction the journal holds is answered from
    it, and pure code is run again. From the first interaction past the record, the run
    is live and appends to the same journal. A `resumed` record says at which event, when,
    and with which toolchain.
  - It runs in the directory the run started in, since paths resolve against it
    (`W5003`, repair: that directory). Its credentials are read again from the
    environment variables the header names.
- **What happens to an act in doubt depends on its kind.**
  - **A file write is made again.** The same text written to the same path twice leaves
    what one write leaves. The `resumed` record notes it, and the run goes on.
  - **A request is sent again only when the operator says so** (`--again`), because a
    POST sent twice may be two comments. Without the flag, the resume stops with `W5002`,
    whose repair is to check the far side and resume with `--again`. With it, the
    `resumed` record says what was sent again.
- **The journal stays one chain, and verification holds it to these rules.**
  - An intent appears only in a durable journal, one at a time, at the next event's
    index.
  - The record after an intent is the act it named, or a resumption.
  - An act with no intent before it is a break, and so is an end while an act is in
    doubt.

  `wyrd replay` replays a resumed journal as one run. `wyrd journal redact` keeps intents
  and resumptions.
- **A resumed run is held to the same grants.** It runs under the configuration its
  header records, and the whole program runs again. Every operation, whether answered
  from the journal or made live, passes the broker as it did the first time.

## Steps, and what T1 is here

§13.3 describes T1 as T0 plus full step results at declared boundaries. Here:

- **A step is an interaction**, the finest granularity there is. A resumed run re-derives
  everything else as replay does: pure code, the seed's draws, the virtual clock.
- **The journal holds every interaction with its answer**, which is what a recording
  holds (ADR-0005). T1 here is a recording, plus intents and syncs. There is no T0 tier
  of hashes only beneath it.
- **There are no checkpoints.** A resume runs again from the start. That is cheap for
  runs whose time goes to waiting, but a run with long pure stretches repeats them at
  each resume.

## G4: what a step costs

Measured by `crates/weft-journal/tests/durable_cost.rs`: release build, 200 steps, seven
rounds with three arms in rotating order, each cost the median of a round's difference
from its plain run, one sitting on this machine, 2026-11-20:

| 200 steps | plain, per step | recorded, + per step | durable, + per step |
|---|---|---|---|
| writes (acts) | 877.1 µs | 38.4 µs | 2,360.5 µs |
| reads (observations) | 364.5 µs | 61.6 µs | 1,682.0 µs |

A write step syncs three records: the path's resolution, the write's intent, and its
event. A read step syncs two. That is about 0.8 ms a sync on this machine's disk, and it
is nearly all of the cost. Recording alone costs 38–62 µs a step.

The incumbents' figures are each the vendor's own, measured on its own workload and not
side by side with these:

- **DBOS:** 1–2 ms a step, one Postgres write
  ([comparison](https://dbos.dev/compare/dbos-vs-temporal)).
- **Temporal Cloud:** about 50 ms of scheduling round trip for each Activity
  ([documentation](https://docs.temporal.io/design-patterns/performance-latency-patterns)).
- **AWS Step Functions:** 201 ms for one step whose Lambda ran in about 20 ms, in DBOS's
  benchmark ([post](https://dbos.dev/blog/dbos-vs-aws-step-functions-benchmark)).

A durable step here costs 1.7–2.4 ms. That is DBOS's level, and one to two orders of
magnitude below the hosted engines. The step is also finer than any of theirs: each
interaction here, where their step is a function. **By those published figures, G4 is
met, on one machine's disk.** A slower disk moves the number, because the cost is the
sync. G4's fallback (§18), restricting `durable` to coarser boundaries, is not needed.

## Alternatives considered

- **Resume from the file on disk.** That finishes a run on code it did not start with,
  the versioning trap that pinning hashes avoids (§13.5). Moving a run to new code is
  `wyrd durable migrate`, an audited act, and it is not built.
- **No intents, so that an act without an event counts as not made.** A write made just
  before a kill would be made again, which does no harm. A POST would be made again too,
  and nothing would say that it might be a duplicate.
- **Always send a request in doubt again, or never.** Always risks a duplicate nobody
  chose. Never strands a run whose request never left. A flag puts the operator's choice
  on record.
- **Idempotency keys**, the incumbents' answer for requests in doubt. They need the far
  side's cooperation. They are a later step, for a declared capability that can carry one.
- **Checkpoint the interpreter's state.** It would bound replay, but it ties the journal
  to the interpreter's internals and to compiled frames. Replay from the start needs
  nothing but the record. `journal.checkpoint(state)` (§13.5) stays for later, as a value
  the program chooses.
- **Sync less often, committing records in groups.** Fewer syncs, but an act could be
  made while its intent was still in the operating system's buffers, and a power loss
  would then lose the doubt.

## Consequences

- `durable fn` parses, formats, and hashes as part of its definition. `FnSig.durable` is
  new, and is left out of the JSON when false, so earlier parse output is unchanged.
- The journal gains `Header.durable`, `Record::Intent`, `Record::Resumed`,
  `Journal.in_doubt`, and `Journal.resumptions`. All are additive and left out when
  absent. A recording's bytes are unchanged, and earlier journals read as before.
  `read_tail` reads a journal whose last line was cut off. `Writer::continuing`,
  `Recorder::resume`, and `Resume` (a host that answers from the record, then goes live)
  are new.
- The CLI gains `wyrd run --durable` and `wyrd durable resume [--again] [--compiled]`. A
  resumed run's report in `wyrd.run.v0` carries a `durable` object, and a refusal has the
  status `not-resumed`, both additive. `wyrd journal show` and `verify` say what a
  durable journal holds: where it was resumed, and what is in doubt. New codes are
  `W5001`–`W5003`.
- Two resumes of one journal at once are not prevented, since nothing locks the file.
- Preview and execute, and sessions (the Python SDK), are not durable.
- A model call or a GET in flight at a kill is an observation, not an act. It is made
  again, and a model call lost that way is paid twice, though only the second counts
  against the run's budget.
- A resume uses the default network and model timeouts, not those the run was given.
- There is no structured concurrency to journal, since a run has none.
- The journal is still tamper-evident, not signed, and it holds the secrets replay needs.
  A durable run resumes only on the operating system that recorded it.

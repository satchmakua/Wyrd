# 29. The T0 ledger, always on

- **Status:** Accepted
- **Date:** 2026-11-28

## Context

§13.3 tiers what a run's record holds by what it costs. T2, *Total*, is every external
effect with its payload, enough to replay the run exactly, and it is opt-in. T1, *Steps*,
adds what crash resumption needs, inside `durable` scopes only. T0, *Ledger*, is "causal
edges only: code hashes, principals, capability grants and consumption, declassifications,
model calls, external I/O as (args-hash, result-hash), cost", with a cost target of "low
single-digit percent on I/O-bound agent workloads", and it is **always on**. §13.3 is
blunt about why: T0 "must stay cheap enough to leave on in production forever, or it will
be switched off and the product is forfeit (§18, G3)".

Weft had T2 (`--record`, M9) and T1 (`--durable`, M22), and no T0. Nothing was written
down unless the operator asked first, so `wyrd why` could answer only for a run someone
had chosen to record before they knew they would want to ask. G3 had been measured only
against T2, which keeps every payload. It missed for sub-millisecond local I/O (+7.6% on
HTTP over loopback, +23% on 2 KiB file reads) and was met, by arithmetic, wherever an
interaction takes a millisecond or more. Phase 3's gate asks for "T0 overhead within
budget", and the roadmap names the workload: Reeve's.

## Decision

**Every `wyrd run` writes a T0 ledger unless told not to. It is a journal in which every
payload is named by its BLAKE3 hash and none is written, and a secret payload by nothing
at all. It answers `wyrd why`, which, with no journal named, now asks the ledgers. It
does not replay, and nothing executes or resumes from one.**

- **What a ledger holds.** The same header and events a journal holds, in the same
  hash-chained format, with `ledger: true` in its header:
  - **Kept as they are:** the program's path, its definitions and their hashes, the
    entry point, the seed and clock policy, the grants as written, the principal and its
    lineage, the names of the environment variables given, and for each interaction its
    operation and provenance. Provenance is the calls that led to the interaction, the
    definitions that ran before it, the capability lineage it went through, the actor,
    and the target.
  - **Kept as they are, too:** what an interaction touched and how it went: a path, a
    URL (query included), a method, a status, a model's id, its token counts and cost,
    a clock value, an error.
  - **By hash only:** the payloads. That is a file's text read or written, the names a
    directory listed, a request's body, a response's headers and body, a prompt and its
    system text, a model's answer, the run's value, and what it printed. The program's
    source is kept by hash too, as a journal's header already names it.
  - **Not at all:** a secret payload, which is an `--env` value or the headers a program
    sends. It is written `"secret"`, so not even its hash is kept.

  A journal names a payload by the hash it keeps the payload under. So the ledger and the
  journal of one run correspond event by event, hash by hash, and `show`, `verify`, and
  `why` read both. A ledger that holds a blob, or that begins after one, is broken.
- **Where it goes.** By default the next `run-<n>.wyl` in `.wyrd/ledger/`, in the
  directory the run is made from, beside the store `wyrd admit` keeps there. The file is
  created exclusively, so two runs at once never share one. `--ledger FILE` names the file
  and `--no-ledger` writes none. A run that cannot create its ledger does not start.
  Nothing prunes the ledgers: a ledger is a record, and deleting one is the operator's
  decision.
- **Where it sits among the hosts.** Beneath every other host, next to the real world,
  for a plain run, a recorded one, a durable one, and a preview. A preview's acts, which
  the preview answers itself, never reach it, so a preview's ledger holds what the
  preview observed of the world and says in its header that it is a preview's. For an
  execution it sits above `Execute`, where `--record`'s journal does. There it holds the
  run as the run met it: the observations its preview answered, and the acts it
  performed.
- **What ran, carried.** An operation a preview answers never reaches a ledger beneath
  it. What ran before that operation is carried to the next interaction that does reach
  the ledger, or to its end, so `why` over a ledger still lists everything that ran.
  Without the carry, a definition that ran only before a previewed act would be missing,
  and the answer would no longer be an upper bound.
- **When it reaches the disk.** A journal flushes after every interaction. A ledger
  flushes before and after whatever reaches past the run, an act or a model call, and at
  the end. So an act is not made unless what led to it is written, and the program goes
  on only once the act is written too. Observations wait in between. A run that stops on
  its own loses at most the observations after its last act, which led to nothing in the
  world. A ledger that cannot be written stops the run, as a journal does.
- **Faces.**
  - `wyrd run` adds `ledger <path>: N interactions` to its report. `--json` adds a
    `ledger` object (`path`, `records`, `events`, `head`, `run_us`, `ledger_us`), or
    `{path, error}` when the ledger could not be completed after the run was made.
  - `wyrd journal verify` and `show` say what a ledger is (`ledger` in their JSON). They
    show a result and an output by hash, and tell a `()` result by its known hash.
  - `wyrd replay` refuses a ledger with status `ledger`. `wyrd run --execute` and `wyrd
    durable resume` refuse one too, each saying what to use instead.
  - `wyrd why` takes a journal or a ledger, and the journal is now optional. Left out,
    `--output F` searches `.wyrd/ledger/`, newest first, for the run whose last write of
    `F` holds what `F` holds now, by hash. If `F` has changed since every run that wrote
    it, the answer comes from the newest run that wrote it and says so. `--event` and
    `--result` answer from the newest run. The JSON gains `ledger` and, from a search,
    `found` (`ledgers`, `file`: `as-written`, `changed`, or `missing`).
- **Reeve** writes each run's ledger beside its journal (`preview-001.wyl` beside
  `preview-001.wyj`), and reports what the ledger cost beside what the journal did.

## Alternatives considered

- **A format of its own, with `args_hash` and `result_hash` per event as §13.4 sketches
  it.** That would need a second reader for every tool. The journal's format already
  names payloads by hash. A ledger is that format with the blobs left out, and the two
  records of one run line up event by event.
- **A ledger above every host, mirroring the journal.** For a preview, its acts would
  read as made. The preview marks more than its acts as previewed (a read of a file it
  "wrote", a wait), which a host above it cannot tell. For an execution, a ledger
  beneath would miss the observations the preview answered, and with them `why`'s
  answer. Each sits where what it holds is true.
- **Flushing after every interaction, as a journal does.** Each flush is a write call,
  about 28 µs on this machine. On a 1.5 ms run of local file reads that was 15% of the
  run, for observations whose loss on a crash explains nothing. Writing out around what
  reaches past the run keeps the guarantee that matters: no act is made unrecorded.
- **Off by default, or a flag to turn on.** A tier that has to be asked for is not an
  audit trail. `--no-ledger` exists for the cases that need it: tests that run inside a
  source tree, and a run that must leave no trace.
- **Keyed hashes now.** §13.4 warns that "raw content hashes of low-entropy values are
  reversible by enumeration". Keyed hashing needs key custody, and labels to say which
  data warrants it, which is Phase 4's. Until then the ledger says so.
- **A ledger inside the WebAssembly component.** The component's boundary carries no
  provenance (`weft:run@0.1.0`'s `host` interface is the eleven calls), so a ledger
  outside it would know what each call did but not what it was for or what ran before it.
  Writing it inside needs a second sink in the world's `journal` interface. A run inside
  the component writes no ledger yet, and `--ledger` with `--component` is refused.

## Consequences

- Every run `wyrd run` makes outside the component, interpreted or compiled, plain,
  recorded, durable, previewed, or executed, writes a ledger. A native run (`--native`)
  performs nothing and writes none.
- The flagship transcript gains one line, on its recorded run. Tests that run from the
  source tree pass `--no-ledger`, and comparisons of two runs' reports leave out each
  run's own ledger.
- **G3, measured.**
  - On Reeve's workload, a read-only plan run under its warrant against the real GitHub
    API (8 GETs a run, about 2.4 s), over 20 rounds in a release build: the ledger took a
    median 0.47 ms (0.42–1.79 ms), **0.020%** of the run (at most 0.079%). G3 is met by
    two orders of magnitude. The wall clock cannot resolve it: without a ledger the same
    run took 2.30–2.99 s ([crates/reeve/results](../../crates/reeve/results/README.md)).
  - On the benchmark's pessimistic workloads (`crates/weft-journal/tests/overhead.rs`,
    release): 2.8–3.9 µs a call with no I/O underneath, against the journal's 7.4–7.5 µs,
    and 0.30 ms a run against 3.1 ms. On 2 KiB local file reads, 0.09 ms each, it is
    +8.4% (the journal +20.5%), so T0 still misses low single digits for sub-millisecond
    local I/O. HTTP over loopback, 0.33 ms a request, was within the sitting's noise
    (runs of 568–1,050 ms; the ledger +1.2%).
- **What it is not.**
  - Not signed, as no journal is: tamper-evident by its chain, not tamper-resistant.
  - The hash of a short payload can be found by trying values: keyed hashing is Phase
    4's. A URL is kept as written, so a secret a program puts in a query string is in
    the ledger. So is one it prints, by hash.
  - Not enough to replay, execute, or resume. That is the journal's job, at the
    journal's cost.
  - A preview's ledger holds what it observed, not what it would have done. Its acts are
    in the preview's journal.
  - An execution's ledger holds the observations its preview answered as the run met
    them; that they came from the preview is in the execution's report, not in the
    ledger's header.
  - No ledger is written for a run inside the component, a resumed durable run (its
    journal is the record), a session or the Python SDK, or the toolchain's own
    `wyrd.run`.
  - Nothing prunes, rotates, or compresses ledgers.
  - Its writes are on the run's path, as a journal's are, so a disk that stalls stalls
    the run. It was seen once: a preview made seconds after a large build finished
    writing spent 0.5 s in its ledger's write, where the two after it spent 0.4–0.5 ms.
  - `wyrd why` over ledgers is run-level, as over a journal: an upper bound.

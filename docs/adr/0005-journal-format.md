# 5. The journal: one file, hash-chained, payloads beside their events

- **Status:** Accepted
- **Date:** 2026-11-13

## Context

M9 records a run so that it can be audited, checked, and replayed offline (§13). The
design sketches the event (§13.4) and says the journal format is a versioned
interchange format, treated like a wire protocol. It leaves five things open for this
phase:

1. **Where payloads live.** §13.4 references them by hash "into the artifact store",
   which so far is only the content-addressed primitive.
2. **What is chained**, and how a reader checks it.
3. **How secrets are kept.** Replay needs a value given with `--env` back; nothing
   that displays a journal may print it.
4. **How a wrapper sees authority and stops a run.** ADR-0004 put recording and
   replay in `Host` wrappers, but a host sees only the call, not the capability it was
   made through, and has no way to stop the interpreter at a divergence.
5. **Ledger or replay.** §13.3's always-on T0 ledger keeps argument and result
   *hashes*, which cannot replay anything offline; the roadmap asks for an audit
   ledger and offline replay both.

## Decision

**One file per run, one record per line.** The first line is the format's name,
`wyrd.journal.v0`. Each later line is a 64-hex-digit link, a space, and a JSON record.
It is text, so the tools an auditor already has can read it; and it is a line per
record, so a journal cut short by a crash is a readable prefix.

**The chain.** A line's link is BLAKE3 over the previous link's 32 bytes followed by
the record's bytes exactly as written; the first record chains from BLAKE3 of the
format's name. Changing, dropping, inserting, or reordering anything breaks every link
after it, and `verify` names the first record that no longer fits. The last link, the
head, names the whole journal.

**Four kinds of record.**

- `run`, the header: the toolchain version; when; the program — its path, its source
  by hash, and each definition's content hash; the entry point; the grants as the
  operator wrote them; each environment variable's name, with its value by hash, or
  none when it passes through; the seed; the step limit; the clock policy; and the
  working directory.
- `event`, one per external interaction: its index; microseconds since the run began;
  the operation (`fs.resolve`, `fs.read`, `fs.write`, `fs.list`, `fs.exists`, `http`,
  `env`, `clock`); its provenance — the capability operation, its target, and the
  capability's lineage back to the grant it came from; its arguments; and its result.
- `blob`, a payload: keyed by the BLAKE3 hash of its text, written once however often
  it recurs, and always before the first record that refers to it.
- `end`: how the run finished — status, value or error, its printed output by hash,
  how many events, how long.

Events therefore have T0's shape — arguments and results with payloads by hash
(§13.4) — and the blob records carry the payloads T0 leaves out. Without them, a
journal is a T0-shaped ledger; with them, replay needs nothing but the file.

**Only what cannot be re-derived is recorded** (§13.2). The seed and the virtual clock
are in the header, and draws and virtual readings are re-derived. Where a path points
as written is recomputed from the recorded working directory. What is recorded is what
the world answered: where a path really leads, a file's text, a response, a
passed-through variable, a real-clock reading.

**Secrets.** A value given with `--env NAME=VALUE`, the value of a variable passed
through with `--env NAME`, and the headers a program sends are stored as blobs marked
secret. Replay needs them; nothing else does. `show` and a replay's report print a
secret's size and nothing else — not its text, and not its hash, since the hash of a
short secret can be reversed by guessing.

**Recording and replay are hosts** (ADR-0004). `weft_journal::Recorder` wraps the
real host and writes each interaction before handing its answer back, flushing once per
interaction, so the record never trails what the program acted on and a run that dies
leaves a verifiable prefix. `weft_journal::Replay` answers from the record, comparing
each call's operation, arguments (payloads by hash), and provenance with the recorded
one; at the first difference it notes a divergence and stops the run. After a run it
compares the printed output and the result too.

**Two interpreter hooks.** ADR-0004 expected neither wrapper to need the interpreter
to change; two small hooks were needed, both with no-op defaults on `Host`.
`provenance` tells the host which capability operation, on what target, through which
lineage of capabilities, the next call is made for. `halted` is asked after each call,
so that a replay can stop at a divergence and a recording can stop a run whose journal
can no longer be written. The broker gained `lineage`, which renders a capability's
chain back to its grant.

## Alternatives considered

- **Payloads in the artifact store, events alone in the journal** — §13.4's eventual
  shape. Not yet: the store is a primitive, and a one-file journal can be copied and
  replayed anywhere with no second artifact to bring. The blob record is the seam where
  a reference into the store can later replace the inline text.
- **A binary encoding** (CBOR, length-prefixed frames). Smaller and faster to write,
  and opaque to every tool an auditor already has. The chain covers the exact bytes,
  so a binary encoding would be a new format name, never a silent change.
- **Chaining over canonical JSON** rather than the bytes written. It would let a
  reader re-serialize and still verify, at the price of a canonicalization every
  implementation must agree on. Chaining the bytes as written makes checking a link a
  byte comparison.
- **Signing each journal now.** §13.4 is plain that a chain is tamper evidence and
  evidence needs a signer. A signature needs a runtime key and a custody story
  (principals, M10; journal signing, Phase 4). Not built, and stated as a boundary.
- **Recording every random draw and clock reading.** Exact, and O(draws): ruled out by
  §13.2.
- **Replay by running live again and comparing.** It needs the world to still be
  there; replaying offline is the point.

## Consequences

- `wyrd run --record`, `wyrd replay` (with `--program`, an edited program against the
  recorded world), and `wyrd journal verify|show`, each with a `--json` face
  (`wyrd.replay.v0`, `wyrd.journal.verify.v0`, `wyrd.journal.show.v0`). A `--json`
  run report names its journal and head.
- A faithful replay reproduces the output exactly. One that is not names the first
  interaction that differs and the definitions whose hashes changed. A refactor that
  behaves the same replays as `matched`.
- **Cost (G3).** About 8 µs per interaction with no I/O underneath, 16–24 µs alongside
  real I/O, and about 3 ms per recorded run, measured by
  `crates/weft-journal/tests/overhead.rs`: +7.6% on HTTP over loopback and +23% on
  reading 2 KiB local files, the pessimistic cases. Because payloads are kept, these
  bound a hash-only ledger's cost from above. If the always-on tier proves too costly,
  the design's answer — record less (§18, G3) — needs no new format: a ledger that
  leaves out blob records.
- **Boundaries, stated plainly.** Tamper-evident, not signed. The file holds the
  secrets replay needs, so it is as sensitive as they are, and `*.wyj` is ignored by
  git. A secret a program puts in a URL, a request body, or its own output is recorded
  as ordinary text: only `--env` values and request headers are marked secret. Payload
  hashes are unkeyed; §13.4's keyed hashing belongs with labels (Phase 4). Real paths
  are recorded as the operating system gave them, so a journal replays on the
  operating system that recorded it. Provenance is per run and per interaction, not
  per value: per-value causality needs labels (Phase 4).

## Amendments

**2026-11-13 (M13).** Three additions. All are additive: a journal written before them
reads, verifies, and replays as before.

- An event `sleep`, with arguments `{"ms": N}`: a real wait, asked for with
  `clock.sleep(N)` under `--real-clock`. It is recorded after the wait, and replay
  answers it at once, so a replay does not wait again. On the run's own clock a wait
  only moves that clock, and is re-derived like any virtual reading.
- The header lists the credentials the host attached (ADR-0007): each one's header,
  authority, and environment variable name, never its value.
- A journal can be *derived* from a recording, to publish it: `wyrd journal redact`
  leaves named headers out of every recorded response — a model service names the
  account that made each request in two of them — writes the kept headers as new blobs,
  and links the chain again. The copy's header carries `redacted`: the recording's head
  and the headers left out. It is a different journal with a different head, and
  `verify` and `show` say so; replay answers with a response and never compares one, so
  the copy replays as the recording does, unless the program read a header that was
  left out.

**2026-11-17 (M11).** Two more, both additive. A `tool` event: a process's own tool,
called through a session (ADR-0008) — its name, and its arguments and answer as blobs;
replay answers it from the record without running it. And the header's `process` note,
on a process's journal and absent on a run's: the SDK that recorded it, the ceiling of
what the journal guarantees, row by row of §5.2's ladder, and the request budget the
session's network had.

**2026-11-17 (M12).** What ran, for `wyrd why`. An event's provenance carries `calls` —
the calls that led to the operation, outermost first, a function literal named for the
definition it is written in — and `ran`, the definitions that ran since the operation
before, so the definitions that ran before any interaction are the union of `ran` up to
it. The end record's `ran` holds the ones that ran after the last interaction. All three
are additive and empty in an older journal, and replay does not compare them: a refactor
that behaves the same still replays as matched.

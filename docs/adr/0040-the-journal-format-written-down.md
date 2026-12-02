# 40. The journal format, written down

- **Status:** Accepted
- **Date:** 2026-12-01

## Context

Weft is meant to seal an agent run so that anyone can check offline what it was allowed to
do and did (ROADMAP, "Weft in the toolkit"). Until now the journal's format was written
down only as code: the crate docs of `weft-journal` sketched it, and the reader in
`chain.rs` was the only complete statement of what a valid journal is. Checking a record
meant trusting the program that wrote it. §19.1 asks for a journal format specification and
a conformance suite built for a second implementation, begun early and normative at 1.0.

This record decides M31.8: what the specification says, how a verdict is stated so that two
readers can be held to the same one, what the corpus holds, and how the specification, the
corpus, Weft's code, and a second reader are kept from drifting apart.

## Decision

1. **The specification is `docs/spec/journal.md`, a draft.** It describes what Weft writes
   and how a reader checks it: the file and its lines, the chain and what each link hashes,
   payloads and how a reader parses them, every kind of record and every field, each
   operation's arguments and answers, blobs, secrets and references, ledgers, durable
   journals, previews, processes, derived journals, evidence, the rules of verification in
   order, versions and compatibility, and what a journal does not promise. It is normative
   at 1.0, and the journal's wire format joins the 3.0-class commitments (§19.1). The format
   line stays `wyrd.journal.v0`: no byte Weft writes changed.
2. **A verdict is a record and a rule.** The reader's checks are 22 named rules (`utf8`,
   `format`, `line`, `link-form`, `link`, `record`, `after-end`, `before-header`,
   `second-header`, `ledger-blob`, `blob-hash`, `missing-blob`, `event-index`,
   `intent-mismatch`, `no-intent`, `not-durable`, `intent-pending`, `intent-index`,
   `resumed-index`, `end-count`, `end-in-doubt`, `no-header`), checked in an order the
   specification states, the first broken one reported. An intact journal's verdict is what
   it holds: its records, events, head, and whether it is complete, durable, or a ledger,
   the act in doubt, its resumptions, and the recording it was derived from. The rule names
   are a compatibility surface, as diagnostic codes are: none is removed, renamed, or given
   another meaning. `weft_journal::Rule` holds them, `Broken` gains `rule`, and `wyrd
   journal verify --json` gains `broken.rule`. The text output is unchanged. Adding a field
   keeps `wyrd.journal.verify.v0`.
3. **One rule made uniform.** An intent or a resumption before the header used to break
   `not-durable`, since no header had yet said the run was durable. Now every record but a
   blob that comes before the header breaks `before-header`, as an event and an end always
   did. Only the reason given for a journal already broken changes.
4. **The reader's tolerance is specified as it is.** A field the specification does not
   name is ignored, though its link covers it, so a journal from a newer writer still
   verifies under an older reader unless it holds a kind the older one does not know. A
   field of a record named twice is refused. An integer is a number with no fraction or
   exponent in the 64-bit range, and `-0` is a double. A payload nests at most 127 deep. A
   `\u` escape of a lone surrogate is not JSON. A CR before the LF is not part of a line,
   and a verifier accepts a last record without its LF. These are what the reference
   reader, built on serde_json, already does. A second reader written to the text agreed
   with it on 4,600 journals made by mutating the corpus and linking each again, with no
   difference.
5. **The corpus is what Weft writes.** `conformance/journal/` holds 48 journals and ledgers
   and `verdicts.json`. The 16 valid ones are written by Weft's own writers (the recorder,
   the ledger, a durable run, its resumption, a preview, a session's journal, and
   `redact`) from a scripted world that answers every operation the same way each time,
   with times fixed. So they hold every kind of record, every operation, and every field,
   and are the same bytes on every machine. The 32 broken ones are made from valid ones a
   rule at a time. Some are changed byte by byte. Others are rewritten with every link
   computed again, so only the rules catch them. `blake3.json` holds BLAKE3 known answers
   at 25 lengths, from the `blake3` crate. The test that makes the corpus holds the files
   to it byte for byte, and `WYRD_BLESS=1` makes them anew.
6. **The tables are read by tests, both ways.** Each table in the specification follows a
   comment naming it. Weft's tests fail when a record kind, a field, or an operation Weft
   writes is not in a table: every operation a host answers is driven through every kind of
   writer, and every record kind is written once with every field set. A new kind of host
   call stops a match in `encode.rs`'s tests compiling until it is made there. An event's
   blob references are held to the `references` table. The other way, the corpus must hold
   everything the tables name, and the specification's rules must be `Rule::ALL`, in order.
7. **The second verifier is in the Python SDK, in the standard library alone.**
   `weft.journal` was written from the specification. `verify(bytes)` and
   `verify_file(path)` give a `Verdict`, and `python -m weft.journal verify [--json]` prints
   it, its JSON named as `wyrd journal verify`'s are, with the schema
   `weft.journal.verify.v0`. `weft.blake3` is BLAKE3's default hash, written out to be
   read against the BLAKE3 specification rather than to be fast. It runs at about 2 MB a
   second, so a 12 MB journal takes 13 seconds. The tables it checks payloads against are
   held to the specification's by its tests.
8. **Where the two are held to each other.** The SDK's tests hold the Python verifier to
   every verdict in the corpus, and `wyrd-cli`'s hold `wyrd journal verify` to the same.
   Both run on the published journals, and the verdicts must match: the ten planner runs,
   the Golem run, and the first G1 run in every `cargo test`, and the five larger G1 runs,
   50 MB that takes the Python verifier a minute, on demand.

## Alternatives

- **A JSON Schema beside the prose.** It cannot say what the chain hashes, the order of
  records, or what a reference must name, and it would be a second text to keep in step.
  The prose's own tables are what the tests read. Rejected.
- **Verdicts as reasons in words.** Two implementations cannot be held to the same
  sentence, and serde's messages are not a reader's to copy. Named rules instead.
- **A stricter reader**, refusing a field it does not know. An older toolchain would then
  refuse every journal a newer one writes with a new optional field, and the reference
  reader would change under the journals already written. Rejected.
- **A fast BLAKE3 for Python**, the `blake3` package or a C extension. Then the hash would
  not be the standard library's, and a check could no longer be audited by reading one
  file. Rejected. The verifier is slow and says so.
- **A corpus recorded from real runs.** Times, paths, and the machine would differ on every
  recording, and a Wyrd program cannot make a session's tool calls or citations. The
  scripted world drives every operation and gives the same bytes everywhere.
- **Moving to `wyrd.journal.v1`** to tidy the format, for example by dropping the CR
  tolerance or ordering every object's names. Every journal written since M9 is `v0`, and
  every one must go on verifying. Nothing in this milestone needs a new version.

## Consequences

- A journal, or a ledger, can be checked offline with Python and nothing else, against a
  written description, by code that never ran inside Weft.
- Changing what Weft writes now means changing the specification and making the corpus
  anew, or tests fail. A change to an existing corpus file is a change to the format.
- The rule names join the compatibility surfaces.
- A verdict is not trust. A journal is unsigned, and a rewrite that computes every link
  again verifies, with another head: the corpus holds one (`rewritten.wyj`). Signing is
  M36.
- The second verifier checks form, not meaning. It does not replay, does not hold a
  principal's chain to its id, and does not hash cited evidence again.
- No diagnostic changes, so no G1 measurement is owed. The sixth G1 run's published journal
  replays as before.

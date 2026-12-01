# 38. Evidence cited by hash

- **Status:** Accepted
- **Date:** 2026-11-30

## Context

Weft is meant to be the layer under the other verification tools (ROADMAP, "Weft in the
toolkit"): it seals an agent run so anyone can check offline what the run was allowed to
do and did. Those tools write files of their own: Kinescope a bundle of a Python
program's recorded calls, gatecheck a report of a suite's grades, Manifold a coverage
trace. Until now a run could not say on its record that it had one of these. A session
could read a file, but a read keeps the file's text in the journal, takes only UTF-8 text,
and says nothing about what the file was. A Kinescope bundle is a zip.

This record decides M31.6: how a run cites a file as evidence, what the record keeps, and
how a citation is checked later.

## Decision

1. **A citation is an observation made through the broker.** `Session::cite(path, kind)`
   reaches the file as `Session::read` does: checked as written, then as it resolves, under
   the same grants, before the file is opened. A citation the grants do not cover is
   refused with the same denial a read gets, and the session ends. Its provenance is
   `Fs.cite`, under the `Fs` capability's lineage.
2. **A new host call, `Host::cite`, with no default.** The real host reads the file in
   64 KiB pieces and hashes them, so a file of any size and any bytes can be cited. The
   recorder writes the citation down, a replay answers it from the record and reads
   nothing, and a resumed run, a preview, and an execution treat it as the observation it
   is. Every host decides what a citation is, as for a model call.
3. **What the record keeps.** An event with the op `cite`, its arguments the kind, the path
   as the process wrote it, and where the file really was; its answer the size and the
   BLAKE3 and SHA-256 hashes of the bytes, in lower-case hex. No blob: the journal never
   holds the file. A ledger keeps the same event, since it holds no payload to leave out.
   SHA-256 sits beside BLAKE3 so a tool with only a standard library, Python's `hashlib`
   for one, can check a citation today.
4. **A kind is a name**: letters, digits, `.`, `-`, and `_`, at most 64 characters, such as
   `kinescope.bundle` or `gatecheck.report`. Nothing else is held to it, since what a kind
   means is for the tools that read the citation. Starting strict keeps loosening it later
   from breaking a reader. A bad kind, or a file that is not there, is a failure the
   process may handle. The session goes on.
5. **`wyrd journal verify --evidence <dir>`** hashes each cited file again. `<dir>` stands
   where the run's directory stood: a path written relative is looked for under it, and
   one written absolute where it names. Each file is hashed once, however often it was
   cited. Each citation then matches, has changed, or is missing. A changed file fails the
   check (exit 1, `"ok": false` with `"broken": null`), and the report names the citation.
   A missing file is reported and does not fail the check: it contradicts nothing in the
   record, it only leaves it unconfirmed. A gate that wants every file present reads
   `missing` from `--json`. Without `--evidence`, `verify` says how many files the journal
   cites and how to check them.
6. **`wyrd journal show`** lists a journal's evidence with each hash in full, so it can be
   checked by hand. **`wyrd why`** counts a citation as an observation and names the
   evidence cited before the output asked about.
7. **`wyrd session --ledger <file>`**, and the SDK's `ledger=`: a session can write a T0
   ledger beneath its journal, or alone, as `wyrd run` does, so a record of hashes alone
   holds the citations too. It is asked for, never written by default.
8. **Only a session cites.** A Wyrd program gets no `cite`: that would be language surface,
   which waits for a host that needs it and for a G1 measurement. The interpreter never
   calls the host's `cite`, and a run inside the component answers that it cites nothing.
9. **The formats.** A journal header gains no field, so a journal that cites nothing keeps
   its bytes. `wyrd.session.v0` gains the request `cite` `{path, kind}`, answered
   `{size, blake3, sha256}`. `wyrd.journal.verify.v0` gains `citations` and `evidence`,
   `wyrd.journal.show.v0` and `wyrd.why.v0` gain `evidence`. Each addition is a new field
   or request, so the `v0` schemas stay.

## Alternatives

- **Cite with a read.** The journal would keep the bytes: a bundle can be large and is not
  text, and the other tool already keeps the file. Rejected.
- **Hash in the process and record it as a tool call.** The hash would be the process's
  word, made by code the broker cannot see, rather than Weft's. Rejected.
- **BLAKE3 alone.** BLAKE3 is the journal's own hash everywhere else, but a Python
  checker would need it written out first (M31.8 does that). **SHA-256 alone** would
  leave the one place in a journal that does not use its own hash. Both, then.
- **Keep the cited bytes in a store of Weft's own**, so `verify` needs no directory. Weft
  would become a second keeper of the other tools' files. It cites them, and they keep
  them. Rejected.
- **Fail `verify` on a missing file.** A journal sent on without its evidence would fail
  where nothing contradicts it. Rejected: missing is reported, and the gate decides.
- **A ledger for every session by default**, as `wyrd run` writes. It would put files in
  the directory of every program that uses the SDK. Asked for, for now.

## Consequences

- A Python agent can put another tool's output on its record. The record says what the
  run had, and `verify --evidence` says whether the file in hand is that file.
- A session replays where its evidence is gone.
- The journal names where each cited file was, as it names every path a run touched.
- The hashes are not keyed. A small file's hash can be found by trying files, as for a
  ledger's payloads (ADR-0029).
- Weft checks bytes, never meaning. Whether a bundle replays, or a report's grades are
  right, is the other tool's to say.
- No diagnostic changes, so no G1 measurement is owed.

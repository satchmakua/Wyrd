# 8. Weft for processes: `libweft`, the session protocol, and the Python SDK

- **Status:** Accepted
- **Date:** 2026-11-17

## Context

Phase 1 delivers Weft embedded in a process — `libweft`, direct mode (§9.6, §15.3) — and
a Python SDK slice (§17). The adoption sequence leads with it (§5.3): teams running agents
today get journaled, replayable, brokered execution of their existing tool code, at
process granularity. The design is just as clear about the hazard (§5.2, §15.4): the SDK
must be labeled as coarser than the language, report its own ceiling in its traces, and
never blur its guarantees with the language's.

The constraints: no `unsafe` in the workspace; a lean dependency set; bindings of the
PyO3 class belong to a later phase (§16.2); one enforcement path, not two — a process's
calls held by the same broker, recorded by the same journal, as a Wyrd run's.

## Decision

**`libweft`: a session is a run without a program.** `libweft::Session<H: Host>` mints
`Fs` and `Net` from the operator's grants exactly as a run does — a granted directory is
resolved through the host, so a recording holds where it really was — and holds every
call to the same `Broker` with the same `Access` checks, in the same order: a path as
written before the filesystem is asked anything, then where it really is. It tells the
host on whose authority each call is made (`Provenance`), as the interpreter does. The
host is whatever the embedder gives it: the real one, the journal's recorder around it,
or a replay of a journal. A session answers file reads, writes, lists, and checks;
HTTP `GET` and `POST`, with a redirect answered as it came rather than followed, so that
requesting where it points is another call, authorized like one; the environment the
operator named; the real clock and a real wait; and the process's own tools.

**A tool call is a host call.** `Host` gains `tool(name, args, run)`. A live host runs the
process's code; the recorder writes the call and its answer down; a replay answers from
the record and never runs it. The journal's event is `tool`, its arguments and answer
stored as blobs.

**A denial ends the session, as it ends a run** (§9.7). A failure the world answers — no
such file, a refused connection — is the process's to handle, and the session goes on.
A replay that parts from its record stops the session at that call.

**The journal says what it is.** A session's header carries `process`: the SDK that
recorded it, the ceiling — the rows of §5.2's ladder a session reaches, written by the
session, not claimed by the client — and the request budget its network had, so a replay
is held to the same. `journal show` prints the ceiling; `wyrd replay` replays a Wyrd
run, and for a process's journal says how it replays instead: by running the program
again under the SDK.

**The wire: `wyrd session`, JSON lines.** `wyrd session` serves one session over standard
input and output, `wyrd.session.v0`: a greeting that names the schema, the mode, the
principal, and the ceiling; then one answer per request. Live, recorded (`--record`), or
replayed (`--replay`, under the journal's own grants, environment, principal, and budget,
and no others). A tool call has two steps when it runs — the session asks, the process
runs its tool and answers — and one when it is replayed.

**The Python SDK** is the standard library and nothing else: a `Session` that starts
`wyrd session`, a `@session.tool` decorator, and the session's ceiling as a dictionary.
`Denied` and `Stopped` derive from `BaseException`, so `except Exception` does not swallow
a refusal; `Failed` is an ordinary exception. Tool arguments and results are JSON values,
written canonically, so a replay compares and returns them exactly.

## Alternatives considered

- **PyO3 bindings, or a C ABI with `ctypes`.** In-process, and faster per call — but a
  later phase's tooling (§16.2), and FFI needs `unsafe` behind a wrapper crate with
  declared obligations (§12), which this slice does not need. A process boundary costs a
  pipe and a JSON line per call, which a tool call dwarfs; and any language can speak it.
- **The broker reimplemented in Python.** Two enforcement paths that would drift; the
  credibility of the fine-grained claims depends on one (§15.4).
- **A daemon (`weftd`) serving many processes.** Phase 2's shape, with fiber mode. One
  session per process is the direct-mode shape this phase owes.
- **Following redirects in the session.** A Wyrd run follows them, authorizing each hop.
  A session leaves that to the process, which sees each hop and asks again — the same
  authorization, one call per hop, every hop in the journal.

## Consequences

- A Python process records a run of its calls and replays it offline, its tools answered
  from the record and not run; `crates/wyrd-cli/tests/python_sdk.rs` runs the SDK's own
  tests and a triage example, recorded and then replayed with its inputs deleted. CI
  installs Python for it; elsewhere it is skipped, with a notice, when none is found.
- **Boundaries, stated plainly.** Everything the process does other than through the
  session is outside Weft: Python's own file and network calls are not brokered and not
  recorded, and a tool's inside is the process's own. Replay is per call: the code between
  calls runs again and must make the same calls in the same order. Code identity is the
  main file's hash; what it imports is not recorded. `Net` is `GET` and `POST` until M16.
  One session per process; no fiber mode.

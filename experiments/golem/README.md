# Weft's run as a Golem agent

An experiment from the roadmap's "Later in Phase 2": ride a durable component host,
Golem first, with Weft's journal inside the component, to see what the host's oplog adds,
and whether its replay agrees with Weft's ([ADR-0022](../../docs/adr/0022-build-the-kernel-on-one-machine.md)).

**Status (2026-11-21): run once, with Golem v1.6.3 on Linux (WSL 2).**
- Golem's replay of the agent rebuilt Weft's journal byte for byte.
- That journal equals a native run's.
- Weft's own replay accepts it.

Golem's Windows build could not start an agent (below).

## The design

Golem 1.6 documents components that define agents with its SDK. It documents no way to
deploy a plain component, nor one that imports an interface Golem does not provide, and
Weft's component (`crates/weft-component`) imports `weft:run/host`. So this agent links
Weft's run as a library instead.

- [`src/lib.rs`](src/lib.rs) is the agent, built for `wasm32-wasip2`. It links the
  parser, checker, interpreter with its broker, and journal. Built for a WASI target,
  `weft-component` leaves out its own component bindings.
- The run's `Host` is answered with WASI: the agent's filesystem, environment, and
  clocks. Golem records those calls in its oplog. A run made here is therefore recorded
  twice:
  - by Weft, as the operations its broker authorized, with their provenance;
  - by Golem, as the calls the agent made to its host.
- `WeftRun(name)` has two methods:
  - `run(request)` takes a `weft.run.v0` request and answers as the component does;
  - `journal()` returns the journal the last run recorded.
- [`request.py`](request.py) makes a request from a native journal's header: the same
  program, grants, environment, seed, budget, clock, and principal, with the agent's root
  as the working directory.
- [`golem.yaml`](golem.yaml) gives the agent the flagship's observations, read-only, at
  `/data`.
- [`compare.py`](compare.py) compares two journals of one run made in two places: each
  journal's granted directories read as the same names, times aside.
- [`oplog.py`](oplog.py) summarizes an oplog.
- [`result.py`](result.py) takes a method's return value out of Golem's JSON output.

## What happened

Golem v1.6.3's Linux build ran under WSL 2 (Ubuntu, kernel 6.18). The agent was built and
deployed with Golem's own pipeline from Windows (`golem build`, `golem deploy`).

- **The run.** The flagship's routine, run in the agent, answered `PDX: freezing (4
  readings)` with two effect performances, as it does natively. It recorded 12 records
  and 6 interactions.
- **Weft's journal from the agent equals the native run's** (`compare.py`). The two have
  the same header and the same six interactions, with the same provenance: principal,
  capability lineage, `calls`, and `ran`. The payloads match, and so does the end. Only
  where the granted directories live (`/data` against `C:\…\data`) and the times
  differ.
  - The native `wyrd journal verify` reads it as intact.
  - `wyrd replay` on Windows replays it as "the same 6 interactions, output, and result
    as the recorded run".
- **Golem's oplog for the same run** has 79 entries ([summary](results/oplog.txt)):
  - the agent's creation, and the invocations with their inputs and results;
  - the run's 32 host calls: 24 readings of the monotonic clock (the recorder's own
    timing), 7 filesystem permission checks, and 1 output-stream write check;
  - in the agent's initialization, the standard library's hash seed and its
    environment.

  It holds no bytes the run read or wrote, and nothing of Weft's provenance.
- **A simulated crash proved nothing.** The agent was idle when
  `golem agent simulate-crash` reached it, and the server logged "Attempted interrupting
  worker which is idle". The journal asked for after it was the same, but its memory had
  not been lost.
- **A server restart did force a replay.** The server was stopped and started again on
  its data directory. Then, with the agent's memory gone, it was asked for its journal:
  - **The journal Golem rebuilt was byte for byte the one the run recorded**: 5,279
    bytes, every time included. The oplog answered the recorder's clock readings, so the
    replayed run timed itself as the first did.
  - The oplog has no snapshot entries, so the agent's state was rebuilt by running it
    again.
  - **The replay wrote the forecast again**: `/out/forecast.txt` was modified at the
    replay's time, not the run's. Its contents were the same 27 bytes as the native
    run's.
  - So Golem treats an agent's files as state it rebuilds by re-executing, not as
    answers it replays. Weft's resume never repeats a write its journal records as made.
- [`results/flagship.golem.wyj`](results/flagship.golem.wyj) is the journal the agent
  recorded. It holds no secret: no environment values and no credentials.

## What it shows

- **What the oplog adds.** It makes the agent durable below Weft. The whole process is
  rebuilt by re-execution: Weft's own bookkeeping, the clock the recorder reads, and the
  standard library's seeds. Golem does this itself, restarting and recovering the agent.
- **What the oplog lacks.** It does not say what a run read or wrote: those are the
  agent's files, rebuilt by running again. Nor does it say on whose authority anything
  was done. The principal, the capability and the grant behind each operation, and the
  code that led to it, are in Weft's journal and nowhere in the oplog. The two records
  answer different questions. Weft's is the one an auditor reads.
- **Replay agrees, both ways, for this run.** Golem's replay rebuilt Weft's journal
  exactly. Weft's replay reproduced the run from the journal recorded inside Golem.

## What it does not show

- It is one run of one routine: a read and a write, with no network and no model.
  `wasi:http` and the replay of a request were not exercised.
- No crash landed mid-run. The run takes about 13 ms, and the crash reached an idle
  agent.
- Divergence was not tried: no changed component was replayed against an old oplog.
- Golem v1.6.3 only, on one machine, under WSL 2.

## On Windows

Golem v1.6.3's Windows build deploys the agent but starts no agent at all. Every
invocation fails with `failed to open fresh runtime directory at …: Access is denied.
(os error 5)`.

- The executor creates each agent's directory, then opens it with `std::fs::File::open`
  to hold it as a `cap_std` directory. This is `finish_creation` in
  `golem-worker-executor/src/filesystem/sandbox/host_adapter/directory_provisioning/mod.rs`.
- Windows cannot open a directory that way without `FILE_FLAG_BACKUP_SEMANTICS`.
- Both storage modes available off macOS reach that line, so no configuration avoids
  it.

The Windows CLI also cannot turn a local path into the URL it uploads initial files from
(`Failed to convert local IFS file path to URL: /C:/…`). The manifest therefore names
the file by URL, served over loopback while deploying.

## Running it

The server runs under Linux or macOS. Here it ran in WSL 2, and the Windows CLI reached
it on `localhost`.

```bash
golem server run --data-dir ./golem-data            # in its own terminal
python -m http.server 8765 --bind 127.0.0.1 --directory ../../examples/flagship/data &
golem build --yes && golem deploy --yes              # then stop the file server
python request.py native.wyj > request.json          # native.wyj: the flagship, recorded natively
golem --format json agent invoke 'WeftRun("flagship")' run "$(cat request.json)"
golem --format json agent invoke 'WeftRun("flagship")' journal | python result.py > golem.wyj
golem --format json agent oplog 'WeftRun("flagship")' > oplog.jsonl && python oplog.py oplog.jsonl
python compare.py native.wyj golem.wyj && wyrd journal verify golem.wyj && wyrd replay golem.wyj
```

To see the replay, stop the server and start it again on the same data directory. Then
ask for the journal again and `cmp` it with the first.

On every build, Golem's CLI writes guides for coding tools beside the application, in
`.agents/` and elsewhere. They are Golem's, not this project's: delete them after
building.

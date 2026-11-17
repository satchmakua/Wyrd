# weft — Weft for Python

Brokered, journaled, replayable calls for a Python process: the slice of Weft a process
can have without being a Wyrd program (design §15.4,
[ADR-0008](../../docs/adr/0008-weft-for-processes.md)).

A `Session` runs `wyrd session` beside your process. Every call you make through it is
held to the grants you gave it, recorded to a journal when you ask, and answered from
that journal when you replay — files, HTTP, the environment, the clock, and your own
tools:

```python
import weft

with weft.Session(grants=["fs.read=issues", "fs.write=out"],
                  principal="human:operator/agent:triage",
                  record="triage.wyj") as session:
    @session.tool
    def label(text):
        return "bug" if "crash" in text.lower() else "question"

    for name in session.list("issues"):
        print(name, label(session.read(f"issues/{name}")))
```

Run the same code with `weft.Session(replay="triage.wyj")`: every call is answered from
the journal, `label` is not run, and nothing is read or written.
[`examples/triage.py`](examples/triage.py) does exactly this.

## What it guarantees, and what it does not

The SDK is coarser than the language, and says so — in `session.ceiling`, and in every
journal it records (`wyrd journal show`):

| Guarantee | Through this SDK | In Wyrd |
|---|---|---|
| Journaled interactions | Per call through the session | Per effect performance |
| Capability enforcement | Per process: each call is brokered; the process is not confined | Per operation, with attenuation and revocation at every delegation |
| Budgets | Per session: a request budget on its network | Per capability, per delegation subtree |
| Replay | Per call: the code between calls runs again | Per effect, exact |
| Code identity | The main file, by hash | Every definition, by content hash |

Python's own `open` or `urllib` is not brokered and not recorded: only what goes through
the session is. A tool's inside is your code, and Weft does not see it.

## The API

- `Session(grants=…, env=…, credentials=…, principal=…, record=…, net_requests=…)`, or
  `Session(replay=…)` — the replay runs under the journal's own grants.
- Files: `read(path)`, `write(path, text)`, `list(path)`, `exists(path)`.
- HTTP: `get(url, headers=None)`, `post(url, body, headers=None)` → `Response`
  (`status`, `headers`, `body`, `header(name)`). A redirect is answered as it came.
- `env(name)`, `now()`, `sleep(ms)`.
- `@session.tool` — journal a function's calls; arguments and results are JSON values.
- `session.ceiling`, `session.mode`, `session.principal`; after `close()`,
  `session.summary` — the journal's head, or whether a replay matched its record.
- Errors: `Failed` (an ordinary `Exception`: the world said no, or a tool failed);
  `Denied` and `Stopped` (not `Exception`s: the broker refused and the session ended, or a
  replay parted from its record).

It needs Python 3 and nothing else (it is tested on 3.11), and a `wyrd` binary on `PATH` or named by
the `WYRD` environment variable. The protocol it speaks, `wyrd.session.v0`, is described
in [`crates/libweft/src/protocol.rs`](../../crates/libweft/src/protocol.rs); any language
can speak it.

Its tests run against a real `wyrd session`:
`WYRD=path/to/wyrd python -m unittest discover -s tests` from this directory.

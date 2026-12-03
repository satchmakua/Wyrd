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

- `Session(grants=…, env=…, credentials=…, principal=…, record=…, ledger=…,
  net_requests=…)`, or `Session(replay=…)` — the replay runs under the journal's own
  grants. `ledger=` writes a T0 ledger, every call by the hash of what passed.
- Files: `read(path)`, `write(path, text)`, `list(path)`, `exists(path)`.
- Evidence: `cite(path, kind)` → `Evidence` (`path`, `kind`, `size`, `blake3`, `sha256`).
  It cites a file another tool made, such as a Kinescope bundle (`kinescope.bundle`) or a
  gatecheck report (`gatecheck.report`), read under the grants as `read` is. The journal
  keeps its hashes, never its bytes, and `wyrd journal verify <journal> --evidence <dir>`
  hashes it again later. `hashlib.sha256(data).hexdigest() == evidence.sha256` checks one
  with the standard library, and so does `weft.blake3.hexdigest(data) == evidence.blake3`.
- HTTP: `get(url, headers=None)`, `post(url, body, headers=None)` → `Response`
  (`status`, `headers`, `body`, `header(name)`). A redirect is answered as it came.
- `env(name)`, `now()`, `sleep(ms)`.
- `@session.tool` — journal a function's calls; arguments and results are JSON values.
- `session.ceiling`, `session.mode`, `session.principal`, `session.wyrd` (the binary it
  runs); after `close()`, `session.summary` — the journal's head, or whether a replay
  matched its record.
- Errors: `Failed` (an ordinary `Exception`: the world said no, or a tool failed);
  `Denied` and `Stopped` (not `Exception`s: the broker refused and the session ended, or a
  replay parted from its record).

## Checking a journal with nothing but Python

`weft.journal` checks a journal, or a ledger, without `wyrd` and without any code from
Weft. It was written from the format's specification,
[`docs/spec/journal.md`](../../docs/spec/journal.md), in the standard library alone, and
`weft.blake3` is BLAKE3 written out in Python. A journal anyone sends you can be checked
without trusting the program that wrote it.

```python
from weft import journal

verdict = journal.verify_file("triage.wyj")
if verdict.intact:
    print(verdict.records, "records, head", verdict.head)
else:
    print("broken at record", verdict.record, "by rule", verdict.rule)
```

From a shell, `python -m weft.journal verify triage.wyj` prints the verdict, and `--json`
prints it as `wyrd journal verify --json` does (schema `weft.journal.verify.v0`). The exit
status is 1 when a journal is broken. It gives the same verdict as `wyrd journal verify`
on every journal of the conformance corpus
([`conformance/journal/`](../../conformance/journal/README.md)) and on every journal this
repository publishes. It checks the chain, every record and its fields, their order, and
every payload a record refers to. It does not replay the run or hash cited evidence again.
Its BLAKE3 is slow, about 2 MB a second: a 12 MB journal takes about 13 seconds.

A journal that keeps its labeled payloads sealed under a key is checked the same way,
with no key. The verdict says which key the file names (`verdict.key`), how many payloads
it refers to by a keyed name (`verdict.sealed`), and whether a tombstone says the key was
destroyed (`verdict.shredded`). The verifier opens no sealed payload: whether one is what
its name says is checked by `wyrd journal verify`, with the key.

## Installing it

The package is `wyrd-weft`. A release's wheel for x86-64 Windows or Linux carries the
`wyrd` binary built for it, and pip puts it among the environment's scripts:

```bash
pip install wyrd_weft-0.1.0-py3-none-win_amd64.whl   # or the manylinux wheel
```

That is all a Python program needs, and `wyrd journal verify` works from the
environment too. To build a wheel from this repository, after
`cargo build --release --locked -p wyrd-cli`, from its root:
`python -I scripts/package.py wheel x86_64-pc-windows-msvc dist` (or
`x86_64-unknown-linux-gnu`). On other platforms, the `any` wheel (`wheel any`) has no
binary: name a built `wyrd` with `WYRD`, or put one on `PATH`.

A session runs `wyrd=` if one is given, else `WYRD`, else the `wyrd` its own wheel
installed, else `wyrd` on `PATH`, and `session.wyrd` says which
([ADR-0037](../../docs/adr/0037-the-sdk-as-a-wheel.md)).

It needs Python 3.11 or later and nothing else. The protocol it speaks,
`wyrd.session.v0`, is described in
[`crates/libweft/src/protocol.rs`](../../crates/libweft/src/protocol.rs); any language
can speak it.

Its tests run against a real `wyrd session`:
`WYRD=path/to/wyrd python -m unittest discover -s tests` from this directory.

# Wyrd + Weft

> Wyrd is the language machines write and humans trust; Weft is the loom it runs on.

**Wyrd** is a systems programming language designed on the premise that *machines
write the code* — where authority, behavior, data flow, and history are typed,
granted, labeled, and journaled, so machine-written software is **bounded, auditable,
replayable, and resumable by construction.** **Weft** is the runtime that executes
Wyrd programs as journaled, replayable, capability-brokered computation.

It does not try to make machine-written code *correct* — that stays a human judgment.
It makes machine-written code *trustworthy*: what a function can attempt is in its
type, what an execution may actually do is bounded by explicit capabilities, and
every external interaction lands in a replayable journal.

**Status:** **Phase 0 complete** (M0–M5); **Phase 1's gate is met, on the interpreter**
(M6–M14.5) — capabilities and the broker (M6), a language you can write real programs in (M7), honest effect rows with
a compiler that answers other languages' habits (M7.5), function literals (M7.6),
operator-granted authority with real file and network I/O (M8), the journal (M9),
principals with authorship on the record (M10), Weft for processes in any language —
`libweft` and a Python SDK (M11) — the causal answer, `wyrd why` (M12), the first
learnability measurement (M13), the repairs it called for, measured again (M13.5),
static types, checked gradually and measured a third time (M13.6), the
authority-safety theorem, on paper with its evidence (M14), and the flagship
demonstration end to end (M14.5) have shipped. A Wyrd
program reads files
and makes HTTP requests only through capabilities, and a run gets only the capabilities
its operator grants on the command line: nothing by default. A run can be recorded to a
hash-chained journal of every external interaction, checked link by link, and replayed
offline with the server gone and the files deleted. Every run acts as a principal —
`human:satchel`, `agent:patchbot` acting for them, a model acting for that — and every
interaction it records says which; and a change enters a codebase through `wyrd admit`,
which checks it and records who wrote it, against what instruction. Wyrd
has control flow, records, enums, `Result`/`Option` with `?`, maps, function literals
(`xs.map(fn(x) { x * 2 })`), and a standard library; effects are answered by one-shot
handlers that resume or abort; a function's effect row counts everything it performs,
including through function values, and the runtime holds a run to its entry point's
row; integer arithmetic is checked; types are checked wherever a program states them,
and what it leaves unstated is checked as it runs; and every rejection, at compile time
or at run time, carries a code and, wherever one can be named, a machine-applicable
repair — WyrdBench publishes **100% diagnostics-with-repair coverage** over 69 tasks,
gated in CI, and 52 of those tasks converge only when the repaired program also returns
what it should.
What that number does not show is whether a *model* can write Wyrd from diagnostics
alone, so M13 measured it, with a Wyrd program that puts a model in the repair loop and
records the run so the number can be replayed. **G1 is met**, measured three times with
`claude-opus-5-5`. The first two runs each found where the model got stuck, and the
milestone after repaired it. In the third, cold, all 69 WyrdBench tasks are repaired in
the first round
from the compiler's diagnostics, and all 12 authoring tasks reach the right answer
within three rounds, where the second run needed five and the first left two that never
did. With a one-page card, everything is right the first time. One model, one run each,
and a suite near its ceiling — [the results](bench/results/README.md) say what that does
and does not show, and each journal replays offline, with the toolchain that recorded
it, to the same report.
What all of that is for is stated as one theorem, [authority
safety](docs/authority-safety.md): everything a run asks of the world is contained in
what its operator granted, done as the principal it was started as or one derived from
it, and within its entry point's effect row. It is on paper, not mechanized: each lemma
names the code that enforces it and the tests that exercise it, and a test fails the
build if a citation stops being true.
And all of it runs as one demonstration, [the flagship](examples/flagship/README.md):
a change that reaches for the network is rejected because its routine was handed only a
filesystem, revised from the diagnostic, admitted on the record with its author's chain,
run recorded, replayed offline, and explained by `wyrd why` — with a transcript CI holds
it to, and tests for each way of skipping a beat. It is the interpreter's version, with
the model's turns scripted, and says so.
Next comes the first
application built on Wyrd: [Reeve](docs/reeve.md), an agent that acts in a person's
accounts under a warrant they approve.
See [ROADMAP.md](ROADMAP.md) for the plan and what has shipped. The authoritative
design is
[`docs/Wyrd_Weft_Foundational_Design_v0_2.md`](docs/Wyrd_Weft_Foundational_Design_v0_2.md).

---

## Run it

**Prerequisites:** Rust 1.96 (via [rustup](https://rustup.rs); the exact toolchain is
pinned in `rust-toolchain.toml`). Check: `rustc --version`.

```bash
cargo build --all                                   # once
cargo run -q --bin wyrd -- version                  # try it
```

The `wyrd` toolchain is an API for agents first and a CLI for humans second, so every
subcommand takes `--json`. What works today:

```bash
cargo run -q --bin wyrd -- run    examples/wordfreq.wy        # a complete program: loops, a map, sorting
cargo run -q --bin wyrd -- run    examples/report.wy          # refused: it asks for files, and none were granted
cargo run -q --bin wyrd -- run    examples/report.wy --grant fs.read=examples/data --grant fs.write=out
cargo run -q --bin wyrd -- run    examples/broker.wy --grant net=*   # a narrowed capability, refused past its limit
cargo run -q --bin wyrd -- run    examples/report.wy --grant fs.read=examples/data --grant fs.write=out --record run.wyj
cargo run -q --bin wyrd -- journal show run.wyj               # what that run did, and under which grant
cargo run -q --bin wyrd -- replay run.wyj                     # do it again offline: same output, nothing touched
cargo run -q --bin wyrd -- run    examples/delegate.wy --grant fs.read=examples/data --as human:satchel
cargo run -q --bin wyrd -- elaborate examples/delegate.wy     # the grant context, written out as arguments
cargo run -q --bin wyrd -- check  examples/capability.wy      # every diagnostic, each with a repair
cargo run -q --bin wyrd -- tokens examples/forecast.wy         # lex the canonical example
cargo run -q --bin wyrd -- parse  examples/forecast.wy         # parse it to a module AST
cargo run -q --bin wyrd -- fmt    examples/forecast.wy         # render the canonical form (§6.1)
cargo run -q --bin wyrd -- defs   examples/forecast.wy         # per-definition content hashes (§6.2)
cargo run -q --bin wyrd -- effects examples/forecast.wy        # inferred/declared effect rows (§9.3)
cargo run -q --bin wyrd -- hash   examples/forecast.wy         # content address (BLAKE3)
cargo run -q --bin wyrd -- run    examples/dice.wy --seed 3    # run it (§9.3 handlers)
cargo run -q --bin wyrd -- holes  examples/dedupe.wy          # open holes + obligations (§6.6)
cargo run -q --bin wyrd -- bench                              # WyrdBench: repair coverage (§7.1)
sh examples/flagship/flagship.sh                              # the flagship demonstration, end to end
```

Lexing and parsing both recover from errors, and every diagnostic carries a
machine-applicable repair (the *repair law*, design §6.3) — feed it a truncated file
and you'll get a structured `W0100 expected }` with a suggested edit and exit code 1.
`fmt` is idempotent on canonical code; `defs` hashes each definition by its
name-erased canonical tree, so a local rename never changes a definition's hash. `run`
checks before it runs, and answers `clock` / `random` / `io.print` through installed
handlers rather than ambient globals — so the same `--seed` reproduces a run exactly.

### Commands

| Command | What it does |
|---|---|
| `cargo run --bin wyrd -- version` | Print version and current phase |
| `cargo run --bin wyrd -- tokens <file>` | Tokenize a `.wy` source file |
| `cargo run --bin wyrd -- parse <file>` | Parse a `.wy` file to a module AST |
| `cargo run --bin wyrd -- fmt <file>` | Render a `.wy` file in canonical form |
| `cargo run --bin wyrd -- elaborate <file>` | The program as it runs: each grant context written out as explicit arguments |
| `cargo run --bin wyrd -- defs <file>` | List per-definition content hashes |
| `cargo run --bin wyrd -- effects <file>` | Show each function's effect row |
| `cargo run --bin wyrd -- check <file>` | Report every diagnostic with its repair, and how many expressions were typed; exits 1 if there is a diagnostic |
| `cargo run --bin wyrd -- run <file>` | Run a program (`--grant`, `--env`, `--credential`, `--as`, `--real-clock`, `--record`, `--net-timeout`, `--entry`, `--seed`, `--max-steps`); a runtime error is reported with its code and, where one can be named, its repair |
| `cargo run --bin wyrd -- replay <journal>` | Replay a recorded run offline; `--program <file>` replays an edited one. Exits 1 on a divergence |
| `cargo run --bin wyrd -- journal verify <journal>` | Check every link of a journal's chain; exits 1 at the first broken one |
| `cargo run --bin wyrd -- journal show <journal>` | What a recorded run did, under which grants. Never prints a secret |
| `cargo run --bin wyrd -- why <journal> --output <file>` | Why an output is what it is: the code that ran before it and who wrote it, the authority, every observation before it (`--event N`, `--result`; `--store`) |
| `cargo run --bin wyrd -- journal redact <journal> --drop-response-header <name> --out <copy>` | A copy fit to publish: those response headers left out, the chain linked again, the recording named. It replays as the recording does |
| `cargo run --bin wyrd -- session` | Serve Weft to a process in any language over JSON lines (`wyrd.session.v0`): its calls brokered under `--grant`, recorded with `--record`, or replayed with `--replay` |
| `cargo run --bin wyrd -- admit <file> --author <principal>` | Admit a change on the record (`--patch`, `--instruction`, `--store`); exits 1 if it does not check |
| `cargo run --bin wyrd -- authors <file>` | Who wrote each definition an entry point reaches (`--by`, `--entry`, `--store`) |
| `cargo run --bin wyrd -- holes <file>` | List open holes and their obligations |
| `cargo run --bin wyrd -- bench` | Run WyrdBench; exits 1 below the repair floor |
| `cargo run --bin wyrd -- hash <file>` | Content hash of a file |
| `cargo test --all` | Run the tests (465 passing) |
| `cargo clippy --all-targets -- -D warnings` | Lint (warnings are errors) |
| `cargo build --release` | Optimized build |

### What a run may touch

The operator decides, not the program. A program reaches the filesystem only through
an `Fs` value and the network only through a `Net` value, and the only place those
come from is the entry point's parameters — which the runtime fills from `--grant`
flags, and from nothing else:

```wyrd
fn main(fs: Fs, net: Net) uses { io.fs.read, io.net } { … }
```

| Flag | Grants |
|---|---|
| `--grant fs=<path>` | Reading and writing beneath that directory (or that one file) |
| `--grant fs.read=<path>`, `--grant fs.write=<path>` | One or the other |
| `--grant net=<host>`, `--grant net=<host>:<port>` | HTTP to that host (any port, or that one) |
| `--grant net=*` | HTTP to any host — it has to be written out to mean it |
| `--env NAME`, `--env NAME=VALUE` | One environment variable, passed through or set. The program sees no others |
| `--credential HEADER@HOST[:PORT]=ENV` | Nothing the program can see: the host sends that variable's value as that header on requests to exactly that authority, over HTTPS (or loopback). The program never has it, and the journal names only the variable ([ADR-0007](docs/adr/0007-credentials-held-by-the-host.md)) |
| `--real-clock` | `clock.now()` reads the real clock, and `clock.sleep(ms)` really waits, rather than a virtual clock fixed at 0 that only a wait moves |

Nothing is granted by default. An entry point that asks for a capability no flag
supplies **does not start**, and the refusal names the flag (`W2108`). Once running,
every operation is checked by the broker before anything happens:

- A path has to be beneath a granted directory both as written and as it really
  resolves, so `..` and symbolic links that lead out are refused — and a path outside
  the grant on its face is refused without the filesystem being asked about it at all.
- A request goes to the host in its URL and nowhere else. A redirect is a new request,
  authorized like one, so a granted host cannot bounce a request to one that was not;
  a program cannot set `Host` or the headers that frame a request.
- A program can narrow what it was handed before passing it on —
  `net.narrow(hosts: ["api.example.com"])`, `fs.narrow(dir: "out/reports")`,
  `fs.read_only()`, `net.metered(requests: 20)` — and can never widen it.

A denial stops the run, and when it was the operator's grant that refused, says which
grant was missing: `repair: … grant it: --grant fs.read=data/in.json`. Whether to give
it is the operator's decision. `--json` reports carry the same information, along with
the grants a run ran under.

### Every run, on the record

`--record` writes a journal of everything a run did to the world outside it: each path
it resolved, each file it read, wrote, or listed, each HTTP request and response, each
environment variable, real-clock reading, and real wait — and, for each, the capability
it went through and the grant that capability came from.

```bash
wyrd run job.wy --grant fs.read=data --grant net=api.example.com --env TOKEN --record run.wyj
wyrd journal verify run.wyj              # is every link intact?
wyrd journal show run.wyj                # what did the run do, and on whose authority?
wyrd replay run.wyj                      # again, offline: the same output, nothing touched
wyrd replay run.wyj --program job.wy     # an edited program against the recorded world
```

- **Hash-chained.** Each line is a record and its link: BLAKE3 over the previous link
  and the record's own bytes. Changing, dropping, or reordering anything breaks the
  chain there, and `verify` names the first record that no longer fits. That is tamper *evidence*, not tamper
  resistance: whoever can rewrite the file can rewrite the whole chain. Nothing signs
  a journal yet.
- **Replay is offline.** Every interaction is answered from the record: no file is
  read, no request sent, nothing written. What the program asks for is compared with
  what it asked for when recorded, so a faithful replay reproduces the output exactly,
  and one that is not stops at the first interaction that differs, says what was
  recorded and what was asked instead, and names the definitions whose hashes changed.
  A refactor that behaves the same replays as `matched`.
- **Only what cannot be re-derived is recorded** (design §13.2): the seed and the
  virtual clock are in the header, and where a path points as written is recomputed.
- **Secrets stay out of sight.** A value given with `--env`, and the headers a program
  sends, are kept only because replay needs them, and are marked secret: `show` prints
  their size and nothing else — not their text, not their hash. The file itself does
  hold them, so treat a journal like the credentials in it (`*.wyj` is ignored here).
  A credential the host attaches with `--credential` is not in the journal at all: the
  program never had it, and the header names only the variable it came from.
- **A copy fit to publish.** A recorded response keeps everything the server sent,
  including any identifiers of the account that made the request.
  `wyrd journal redact run.wyj --drop-response-header <name> --out public.wyj` writes
  the same run without those headers, links the chain again, and names the recording's
  head in its header, so `verify` and `show` say it is derived. Replay answers with a
  response and never compares one, so the copy replays exactly as the recording does.

**What recording costs (G3).** Measured by
[`crates/weft-journal/tests/overhead.rs`](crates/weft-journal/tests/overhead.rs) in a
release build on Windows 11: about **8 µs per interaction** with no I/O underneath, and
**16–24 µs** alongside real I/O, plus about 3 ms per recorded run. On the pessimistic
workloads measured — HTTP over loopback, 0.3 ms a request, and reading 2 KiB local
files, 0.07 ms each — that is **+7.6%** and **+23%**. A request to a real service takes
tens or hundreds of milliseconds, against which the same cost is well under 1% — but
that is arithmetic from the measured cost per interaction, not a measurement, since the
tests never touch the public internet. The journal keeps every payload so that replay
can run offline, which is more than the always-on ledger of design §13.3 keeps (hashes
only), so these figures bound that ledger's cost from above.

### Why is this output what it is?

`wyrd why` answers it from a run's journal, for a file the run wrote, any interaction, or
its result:

```bash
wyrd admit report.wy --author human:satchel          # who wrote the code, on the record
wyrd run report.wy --grant fs.read=examples/data --grant fs.write=out --record run.wyj
wyrd why run.wyj --output out/report.txt
```

```text
why `out/report.txt` — written at interaction 5, in run.wyj (head 98953ce72c88fef2)

the interaction
    5  write 130 bytes (41c76411) to …\out\report.txt → done
       for Fs.write `out/report.txt` under #0 `Fs` granted for examples/data (read), out (write) as human:satchel

the code
  called from  main
  5 definitions before it:
    fn     load               5442470a8ec3ac00  by interaction 2           adopted by human:satchel
    fn     main               d2d30b18322ae7f9  by interaction 2           adopted by human:satchel
    fn     line               da8717cff1b64bf6  by interaction 4           adopted by human:satchel
    fn     summarize          40f7eedbd68bea05  by interaction 4           adopted by human:satchel
    fn     temperature        ddd60d724a63e917  by interaction 4           adopted by human:satchel

the authority
  #0 `Fs` granted for examples/data (read), out (write)
  as human:satchel

what it observed before it
    3  read …\examples\data\observations.json → 204 bytes (daebcc89)

pinned
  program report.wy (source 096b6086dbc5dbf4), entry main, seed 0, a virtual clock at 0 ms
  granted fs.read=examples/data, fs.write=out
  authors from the store at .wyrd (head 191c3a4696168ecb, 5 admissions)
```

- **The code is what ran, not what could be reached.** The journal records, with each
  interaction, the calls that led to it and the definitions that ran since the one
  before — so `temperature`, which only `sorted_by` calls, is named, and a function an
  edited program no longer calls is not.
- **Run-level, and it says so.** Everything listed *could* have contributed: an upper
  bound. Which of it actually did is a question about values, and needs labels
  (Phase 4); the report states that in every answer.
- **An output the run never produced is refused,** with the outputs it did produce as
  the repair. A journal with a changed byte is refused. A process's journal answers at
  its own granularity: its code is its main file. `--json` is `wyrd.why.v0`.

### Who did what: principals and authorship

Every run acts as a **principal** — a human, a service, an agent, or a model — and the
operator says which: `--as human:satchel`, or `--as human:satchel/agent:patchbot` for an
agent acting for a person. Unnamed, a run is `human:operator`. A program gets its
principal the way it gets authority, as an entry-point parameter, and can derive others
from it and run code as them ([`examples/delegate.wy`](examples/delegate.wy)):

```wyrd
fn main(me: Principal, fs: Fs) uses { io.fs.read } {
    let analyst = me.derive("agent:analyst")
    as analyst {
        // everything done here is done as human:satchel/agent:analyst
    }
    analyst.revoke() // and everything derived from it: none of them acts again
}
```

- **Delegation runs one way.** Code acts only as its own principal or one derived from
  it — an agent cannot act as the person it acts for, nor as a sibling — and only a
  principal's ancestors can revoke it, which takes its whole subtree with it.
- **The lineage is bound into the identity.** A principal's id is a hash over its
  parent's id and its own name, so the same agent under another person is another
  principal, and a chain edited after it was recorded no longer derives its id. Nothing
  signs a chain yet: it shows how a principal was derived, not that its root agreed.
- **The journal says who.** Every recorded interaction names the principal it was done
  as, and replay holds a run to it: moving a read from the person to the agent is a
  divergence.

**Grant contexts** save threading capabilities through every call:
`grant { fs: readable } in { load("a.txt") }` passes `fs: readable` to each call that
leaves it off. It is surface syntax — `wyrd elaborate` prints the explicit passing it
stands for, and that is what runs — and it stops at an `as` block: code running as
another principal is handed what it uses, in plain sight. A call there that leans on a
grant from outside is rejected (`W2109`), with the argument written out as the repair.

**Authorship.** A change enters a codebase on the record through `wyrd admit`:

```bash
wyrd admit weather.wy --author human:satchel                  # adopt the module as it stands
wyrd admit weather.wy --patch fix.wy --instruction ticket.md \
    --author human:satchel/agent:patchbot/model:claude-x@2026-05
wyrd authors weather.wy --by model:claude-x                   # what that model wrote, reachable from main
```

A patch is a file of definitions, each replacing the module's of the same name or
added. The patched module is checked: rejected, nothing changes, and the diagnostics say
why, each with its repair. Accepted, the store (`.wyrd/store.wys`, hash-chained like the
journal) records for each definition that changed its content hash, its author's chain,
the hash of the instruction it was written against, what was checked and what was not
(types and contracts are not, yet), and what it replaced — and then the module is
written, with the patch spliced in where the old definition was. `wyrd authors` follows
what an entry point reaches and says who wrote each definition; one edited outside
`wyrd admit` is reported as not on the record. The author is whoever the operator
names: the store keeps that claim faithfully, and does not verify it.

### Weft from Python

A process in any language can have the slice of Weft a process can have: its calls held
to grants, journaled, and replayed — at call granularity, and saying so (design §5.2,
§15.4). `wyrd session` serves one session over JSON lines, and
[`sdk/python`](sdk/python) is a client of it, with nothing but the standard library:

```python
import weft

with weft.Session(grants=["fs.read=issues", "fs.write=out"],
                  principal="human:operator/agent:triage", record="triage.wyj") as session:
    @session.tool
    def label(text):
        return "bug" if "crash" in text.lower() else "question"

    for name in session.list("issues"):
        print(name, label(session.read(f"issues/{name}")))
```

`weft.Session(replay="triage.wyj")` runs the same code from the journal alone: every call
answered from the record, `label` not run, nothing read or written.

- **One enforcement path.** A session is a run without a program (`libweft`): the same
  broker holds each call to the same grants, in the same order, and the same journal
  records it — tool calls included, which replay answers without running.
- **A refusal ends the session**, as it ends a run, and is not an ordinary exception in
  Python: `except Exception` does not swallow `weft.Denied`.
- **It says what it is.** The session's greeting, `session.ceiling`, and every journal it
  records state its ceiling row by row: per call, per process, the main file by hash.
  Python's own `open` is not brokered; only what goes through the session is.
  `wyrd journal show` prints the ceiling, and `wyrd replay` explains that a process
  replays by running again under the SDK.

[ADR-0008](docs/adr/0008-weft-for-processes.md) has the design;
[`sdk/python/README.md`](sdk/python/README.md) the API.

### Can a model write Wyrd? (G1)

The design's kill criterion (§18, G1): at least 80% of tasks reach a program that
checks within five rounds of the compiler's diagnostics, cold. If not, the surface is
the defect, and it is simplified before anything is added to it.
[`bench/learnability.wy`](bench/learnability.wy) measures it, and is itself a Wyrd
program. For each task in [`bench/learnability-tasks.json`](bench/learnability-tasks.json)
— WyrdBench's 69 programs (68 broken, one already right), and 12 holes to fill from a
specification — it asks
the model for a whole program, checks it with `wyrd.check`, runs it with `wyrd.run` in a
world that grants nothing, and sends back what is still wrong, repairs included, for up
to five rounds. A repair has to do more than check: 52 of the 69 tasks state what `main`
returns once the program is right, and converge only when it does. Each task runs
twice: cold, and with a one-page [language card](bench/learnability-card.md).

```bash
wyrd run bench/learnability.wy --as service:wyrdbench --real-clock \
    --grant fs.read=bench --grant fs.write=bench/results \
    --grant net=api.anthropic.com \
    --credential x-api-key@api.anthropic.com=ANTHROPIC_API_KEY \
    --env LEARN_CONFIG=bench/learnability-config.json \
    --net-timeout 600 --max-steps 100000000 --record bench/results/learnability-3.wyj
```

- **The key never enters the run.** The host attaches it; the program never has it,
  and the journal names only the variable. So the journal can be published, and anyone
  can `wyrd replay` it offline to the same report: no key, no model, no spending.
- **It stops itself.** It never starts a request that could take its spending past the
  budget in [`bench/learnability-config.json`](bench/learnability-config.json) or its
  requests past the meter the broker holds it to, and it waits out a busy service with
  `clock.sleep`, honoring `retry-after`.
- **Its report** (`bench/results/learnability.md` and `.json`, schema
  `wyrd.learnability.v0`) states the model that answered, the date, the suite's and
  card's BLAKE3 hashes (`wyrd.hash`; the journal names the same bytes by the same
  hashes), the share converged within 1, 3, and 5 rounds for each condition, the rounds
  distribution, each category's results, how many answers the output limit cut off, and
  what it spent. A task an API error cut short counts as unfinished, not failed, and
  leaves G1 without a verdict.

The whole loop runs in CI against a scripted model on a loopback port
([`crates/wyrd-cli/tests/learnability.rs`](crates/wyrd-cli/tests/learnability.rs)).
**Three real runs** (2026-11-17 and -18, `claude-opus-5-5`, $1.61, $1.63, and $1.80):
**G1 met** each time. The first: 38 of 38 WyrdBench tasks within five rounds, cold;
authoring 10 of 12 cold, 12 of 12 with the card. After M13.5's repairs: 49 of 49 within
three; authoring 12 of 12 within five, cold. After M13.6's types and repairs: 69 of 69
in the first round, 52 of them held to what the program returns; authoring 12 of 12
within three, cold; everything first time with the card. On the 12 authoring tasks,
which never changed, cold took 38 requests, then 30, then 26.
[`bench/results/README.md`](bench/results/README.md) has the numbers, what they do and do
not show, an audit of every converged repair, what is still found, and the journals:
`wyrd replay bench/results/learnability-3.public.wyj` replays the third with this
toolchain, which recorded it.

### A taste of the language

```wyrd
fn count_words(text: Str) -> Map {
    var counts = Map.new()
    for raw in text.words() {
        let word = clean(raw)
        if word.is_empty() {
            continue
        }
        counts.set(word, counts.get_or(word, 0) + 1)
    }
    counts
}
```

From [`examples/wordfreq.wy`](examples/wordfreq.wy). Bindings are immutable unless
declared `var` — `let counts = Map.new()` followed by `counts.set(…)` is rejected at
compile time with a repair that changes `let` to `var`. Values have value semantics,
so passing `counts` elsewhere never lets another name see this function's writes.

Code is mostly going to be written by models that learned other languages first, so
the compiler recognises their habits and answers each with one exact repair rather than
a cascade of parse errors: `let mut x` becomes `var x`, `=>` in a match arm becomes
`->`, `Map::new()` becomes `Map.new()`, `{"a": 1}` becomes `Map.from([["a", 1]])`,
`|x| x * 2`, `x => x * 2`, `lambda x: x * 2`, and `fn(x) => x * 2` become
`fn(x) { x * 2 }`, a body written `= x * 2` becomes `{ x * 2 }`, a `;` is dropped,
`xs[0]` becomes `xs.get(0).unwrap()` and `xs[i] = v` becomes `xs.set(i, v)`, a `match`
on `[]` and `[x, ..rest]` becomes the `is_empty` test and the `get` and `skip` it stands
for, `print(…)` becomes `io.print(…)`, `null` becomes `None`, `len(xs)` becomes
`xs.len()`, `Str.from(n)` and `int.to_string(n)` become `n.to_str()`, `Map.empty()`
becomes `Map.new()`, and `xs.length()` becomes `xs.len()`. A program whose only syntax
mistakes are such habits is checked in the same pass, so they and the checker's findings
come back together. Every name a body uses must resolve; a call to a helper nothing
defines is repaired by declaring it as a hole to implement.

**Types are checked where the program states them, and only there.** A parameter may
say `n: Int`, `xs: List[Int]`, or nothing at all. The checker types what it can from
what is stated — literals, declared parameters and results, struct fields, the
prelude's signatures — and reports only what those types make certain to go wrong,
each with its fix:

```wyrd
module shop

fn restock(stock: Map) -> Int {
    stock.get("figs") + 1
}

fn greet(name: Str) -> Str {
    "hello, " + name
}

fn any(xs: List) -> Bool {
    if xs.len() { true } else { false }
}
```

```
error[W0212]: `stock.get("figs")` is an `Option`, and `+` needs the value inside it
  --> 4:5
  repair: take the value out with `.unwrap()`, which stops the run if there is none (`.unwrap_or(default)` gives a default instead): `stock.get("figs").unwrap()`
error[W0213]: cannot apply `+` to a `Str` and a `Str`
  --> 8:5
  repair: join with `++`, which renders either side as text
error[W0215]: a condition is a `Bool`, and `xs.len()` is an `Int`
  --> 12:8
  repair: test what was meant: `xs.len() != 0`
```

So are a value where another type is declared (`W0214`), a `for` over a number
(`W0216`, `range(n)`), a call with the wrong number of arguments (`W0217`), a field a
struct does not have (`W0218`), `sort` on a value nothing holds (`W0219`, `sorted`), a
method the receiver's type does not have (`W0208`: a map's `insert` is `set`; a fold
over a list becomes the `var` and `for` it means), `m = m.set(k, v)` (`W0210`), and
`m.get(k).to_str()` (`W0211`). What the program does not state is left to the run, which
checks every operation as it always has, and a run that stops says how to fix it where
it can. `wyrd check` says how much it typed:

```
examples/wordfreq.wy: ok, no diagnostics
types: 101 of 109 expressions typed; the rest are checked as they run
```

That figure is a count, not a proof: nothing is checked where a value of unknown type
meets a declared one, so a program that checks can still stop with a type error
([ADR-0010](docs/adr/0010-gradual-static-types.md)).

**Known gaps, stated plainly:** types are gradual and make no soundness claim; patterns
are not typed and `match` is not checked for exhaustiveness; a module's own functions
cannot take type parameters, and a function's type cannot be written; `wyrd fmt`
drops comments, so print to stdout rather than overwriting a file; and strings have no
interpolation, so build them with `++`. At the boundary: HTTP is GET and POST of text
only; a `net` grant names an exact host, with no wildcard for subdomains; proxies are
not supported; and HTTPS is built in but the tests, which never touch the public
internet, do not verify a real certificate chain. File confinement holds against the
program — it has no way to make a link or move a directory — and not against another
process racing it inside a granted directory. A journal is tamper-evident, not signed;
it holds the secret values replay needs; and it replays on the operating system it was
recorded on, since the real paths it records are that system's. Principal chains are
bound by hashes, not signed, and an author is the operator's word. Authorship is on the
record only for what came in through `wyrd admit`.

---

## How to report an issue

A good report includes:

- What happened, in plain language, and the command you ran.
- Any errors pasted verbatim (the single most useful thing) — and the `--json` output
  where relevant, since it's the stable interface.

Every milestone in [ROADMAP.md](ROADMAP.md) ends with explicit **Test** steps.

---

## Project docs

| Doc | What's in it |
|---|---|
| [DESIGN.md](DESIGN.md) | Build-facing orientation; points into the foundational spec. |
| [`docs/Wyrd_Weft_Foundational_Design_v0_2.md`](docs/Wyrd_Weft_Foundational_Design_v0_2.md) | **The authoritative design** — the full thesis, kernel, strata, runtime, phases, gates. |
| [ROADMAP.md](ROADMAP.md) | The milestone plan, each milestone's acceptance test, and what has shipped. |
| [`docs/authority-safety.md`](docs/authority-safety.md) | The authority-safety theorem, on paper: what a run's interactions with the world are contained in, a proof sketch per lemma, and the code and tests behind each. |
| [`examples/flagship/`](examples/flagship/README.md) | The flagship demonstration: reject, revise, admit, record, replay, explain — one script, its transcript, and what it is not. |
| [`docs/reeve.md`](docs/reeve.md) | Reeve, the first application to be built on Wyrd: its loop, architecture, guarantees, and success criteria. |
| [`docs/`](docs/) | The foundational design suite and the architecture decision records (`docs/adr/`). |

## Tech stack

**Rust** (edition 2021, pinned 1.96) Cargo workspace. `clap` for the CLI, `blake3` for
content addressing and the journal's chain, `serde`/`serde_json` for the `--json` faces
and the journal, `ureq` with `rustls` for HTTP, `thiserror`/`anyhow` for errors. Cranelift, wasmtime, and PyO3-class bindings enter in later phases
(design §16.2). See [DESIGN.md §5](DESIGN.md).

## License

**Apache-2.0** — see [LICENSE](LICENSE) and [NOTICE](NOTICE). The patent grant matters
at this layer, and the substrate is designed to be vendor-neutral (design §19.2).

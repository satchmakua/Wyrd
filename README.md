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
demonstration end to end (M14.5) have shipped. So have the three pieces the first
application needs: **model calls as a capability** (M15), **narrowing by what an
operation is given** (M16), and **preview and execute** (M17); and a body may now be
written `= expr` (M17.5, measured a fourth time). A Wyrd
program reads files, makes HTTP requests, and asks a model anything
only through capabilities, and a run gets only the capabilities
its operator grants on the command line: nothing by default. A model is granted by its
exact id, a call that could pass a budget of tokens or of dollars is refused before it
is made, and what a model answers is data. A capability can be cut down by what it may
be given as well as where it reaches — a `Net` to GET, a module's own `Issues` to one
repository — by the program, or by the operator before the program holds it. And a
run can be previewed — its observations made, its acts only listed — and then executed
as exactly that, or stopped before the first act that was not previewed. A run can be recorded to a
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
repair — WyrdBench publishes **100% diagnostics-with-repair coverage** over 82 tasks,
gated in CI, and most of those tasks converge only when the repaired program also
returns what it should.
What that number does not show is whether a *model* can write Wyrd from diagnostics
alone, so M13 measured it, with a Wyrd program that puts a model in the repair loop and
records the run so the number can be replayed. **G1 is met**, measured five times with
`claude-opus-5-5`. Each run found where the model got stuck, and the milestone after
repaired it. In the fifth, cold, all 82 WyrdBench tasks are repaired in the first round
from the compiler's diagnostics; 4 of the 12 authoring tasks are right as first written
— two of them wrote `=>`, which is now an arrow, and took two rounds in each run before —
and all 12 reach the right answer within five rounds, 11 within three. With a one-page
card, everything is right the first time. One model, one run each, and a suite
near its ceiling — [the results](bench/results/README.md) say what that does and does
not show, and each journal replays offline, with the toolchain that recorded it, to the
same report.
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
And the first application built on Wyrd has shipped (M18): [Reeve](docs/reeve.md), an
agent that does work in a repository under a warrant a person approves. A planner — a
Wyrd program holding a narrowed, metered `Model` and nothing that can act — writes the
plan from the request alone; the warrant is derived from the plan's own signature and
turned into its grants; a preview shows each act before any is made; and an approval,
bound to the routine's content hashes, lets it run again until its code or its warrant
changes. Its first real work was on this repository: it opened six of the project's
open items as issues, and labelled them, each exactly as previewed.
And Phase 2 has begun (M19): native code. `wyrd build` compiles a module's integer core
— functions over `Int` and `Bool` with no effects — with Cranelift, and says, function by
function, why the rest is left to the interpreter; `wyrd run --native` runs it. Compiled
code gives what the interpreter gives, value for value and diagnostic for diagnostic
(overflow, division by zero, the depth limit, the step budget, at the same place), held
by a differential test, and the published baseline has it 246 to 358 times faster on
three programs ([ADR-0018](docs/adr/0018-native-code-for-the-integer-core.md)). And
programs that reach the world use it (M20): `wyrd run --compiled` keeps the interpreter
as the run — every effect, grant, and interaction is its own, so the broker is still the
one choke point and compiled code holds no authority — and calls native code for the
functions in the core. A program that reads a file, works, and writes a report did the
same in 0.13 s where the interpreter took 20.8 s, and the two journals hold the same
interactions with the same provenance: each replays the other way, and `wyrd why`
answers the same ([ADR-0019](docs/adr/0019-tiered-runs.md)). Then compiled code learned
values beyond numbers (M20.5): text, floats, lists, maps, records, enums, `Option` and
`Result`, `match`, `for`, and `?`, with each operation done by the interpreter's own code.
So a function gives the same value, or fails with the same diagnostic and repair,
whichever way it runs ([ADR-0020](docs/adr/0020-values-in-compiled-code.md)). That
makes values 2 to 6 times faster where numbers are hundreds of times faster, because the
work of each operation is still the interpreter's. Then effects (M20.6): compiled code
asks the run for what it does not do itself, such as an effect, an operation on a
capability, or a function literal. The interpreter evaluates that expression where the
compiled code is, so every effect still goes through the broker. A call compiled code
hands back runs again with the answers it already had, so nothing happens twice
([ADR-0021](docs/adr/0021-compiled-code-asks-the-run.md)). All 30 of the G1 harness's
functions now compile, and so does the flagship's whole routine; their recorded runs are
the same as interpreted ones, provenance and all, and the harness's published journal
replays with it compiled. Asking costs more than the interpreter's own evaluation of the
expression, so code that is mostly effects gains nothing from compiling: a loop of
prints ran at 0.7 times the interpreter's speed. With that in hand, the question the
design left open, whether to build the Weft kernel or ride an existing durable runtime
(§20.2.8), is decided: build, on one machine
([ADR-0022](docs/adr/0022-build-the-kernel-on-one-machine.md)). Durable runs came first
(M22). A durable run writes each act down before making it and syncs every record to
the disk. Killed anywhere, it resumes from its journal to the same result, on the code
it started with ([ADR-0023](docs/adr/0023-durable-runs.md)). A step costs 1.7–2.4 ms on
one machine's disk, the level DBOS publishes for itself and well under the hosted
engines' figures. With it, both of Phase 2's exit conditions hold: the codegen baseline
is published, and a durable run resumes across a process kill. Then the WebAssembly
component target (M23): the parser, checker, interpreter with its broker, and journal
built as a component whose only imports are the world a run reaches. `wyrd run
--component` makes a run inside it, under Wasmtime, and the flagship's routine records
the same journal there as here
([ADR-0024](docs/adr/0024-the-webassembly-component-target.md)). It is the bridge to
durable component hosts, with Weft's record still inside. Then actors and supervision
(M24): an actor is a mailbox, a state, a behavior, and a supervisor that restarts it,
stops it, or passes its failure up, all as a service of the run, not a new primitive.
Messages are delivered one at a time in the order sent, so a run with actors records,
replays, and resumes like any other, and every interaction says which actor made it
([ADR-0025](docs/adr/0025-actors-and-supervision.md)). And Phase 3 has begun (M25):
`wyrd verify` states what the checker held each definition to, class by class, at its
true grade, with every check it leaves to the run named by place. Nothing is called
proved ([ADR-0026](docs/adr/0026-the-obligation-report.md)). Then exhaustiveness (M26):
a `match` covers every value it can be given, or the checker names each missing case
and repairs it with an arm whose body is a hole (`???`, now an expression), and a `let`
may declare its type ([ADR-0027](docs/adr/0027-exhaustiveness-and-typed-let.md)).
Then property tests for contracts (M27): `wyrd test` runs each function that states a
`requires` or an `ensures` on generated inputs its `requires` admits, checks its `ensures`,
and shrinks a failure to a smallest counterexample. A contract that held is reported at
the inputs it held at, never as proved
([ADR-0028](docs/adr/0028-property-tests-for-contracts.md)). Then the T0 ledger (M28):
every run writes one unless told not to. It holds what ran, as whom, under which grants,
and each interaction by what it touched and the hash of what passed, never a payload.
`wyrd why` answers from the ledgers with no journal named, and G3 is measured against
the ledger on Reeve's own workload
([ADR-0029](docs/adr/0029-the-t0-ledger.md)).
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
cargo run -q --bin wyrd -- run    examples/actors.wy --grant fs.read=examples/data --grant fs.write=out   # actors, one restarted
cargo run -q --bin wyrd -- elaborate examples/delegate.wy     # the grant context, written out as arguments
cargo run -q --bin wyrd -- check  examples/capability.wy      # every diagnostic, each with a repair
cargo run -q --bin wyrd -- verify examples/forecast.wy        # each obligation at its grade, and what is left to the run
cargo run -q --bin wyrd -- test   examples/contracts.wy       # each contract on generated inputs, a failure shrunk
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
| `cargo run --bin wyrd -- verify <file>` | Report each definition's obligations (§11.1): every structural class at its grade (`total`, `left to run time`, `gradual`), each check left to the run with where it is and what holds it, each contract with the tier that could discharge it, and what property tests found of it. Nothing is called proved; exits 1 only if the checker rejects the program |
| `cargo run --bin wyrd -- test <file>` | Property-test each contract (§11.1's deep tier): a function's `requires` admits generated inputs, its `ensures` is checked on what it gives back, and a failure is shrunk to a smallest counterexample. `--cases N` (default 100), `--seed S`; exits 1 when a contract fails |
| `cargo run --bin wyrd -- run <file>` | Run a program (`--grant`, `--env`, `--credential`, `--as`, `--real-clock`, `--record`, `--net-timeout`, `--model-timeout`, `--entry`, `--seed`, `--max-steps`); a runtime error is reported with its code and, where one can be named, its repair; a run that called a model says what its calls came to. Every run writes a T0 ledger to `.wyrd/ledger/run-<n>.wyl` (`--ledger <file>`, `--no-ledger`) |
| `cargo run --bin wyrd -- build <file>` | Compile the module's functions to native code with Cranelift (numbers as machine words, other values through the interpreter's own operations), and say which functions compiled, how many expressions each asks the run for, and why each other one did not |
| `cargo run --bin wyrd -- run --native <file>` | Run the entry point as compiled code alone: the same value as the interpreter, or the same diagnostic; refused with the reason (`W4001`) when it did not compile, or when it asks the run for an effect |
| `cargo run --bin wyrd -- run <file> --compiled` | Run with the module's functions compiled: they run as native code when called, and what they do not do themselves, every effect included, they ask the interpreter for — the same run, the same journal (`replay --compiled` too); the report says how many native calls were made, how many times compiled code called back, and how many calls it handed back |
| `cargo run --bin wyrd -- run <file> --preview <journal>` | Make the run's observations and none of its acts, and list the acts it would make |
| `cargo run --bin wyrd -- run --execute <preview>` | Do exactly what a preview recorded, from what it saw, or stop before the first act that differs (`--record`; name a file to hold another program to the preview) |
| `cargo run --bin wyrd -- run <file> --durable <journal>` | Run durably: record the run as `--record` does, write each act down before it is made, and sync every record to the disk, so the run can be resumed wherever it stops. A run that reaches a `durable fn` needs it (`W5001`) |
| `cargo run --bin wyrd -- run <file> --component <wasm>` | Make the run inside Weft's WebAssembly component, under Wasmtime: every interaction crosses out to this host, the report says which component ran (by hash), what it imports, and how often the run crossed out. Build the component first (`W6001` says how) |
| `cargo run --bin wyrd -- durable resume <journal>` | Go on with a durable run that stopped: what its journal holds is answered from it, on the code the journal pins, and the rest is made live in the same journal (`--again` sends again a request that was in flight; `--compiled`) |
| `cargo run --bin wyrd -- replay <journal>` | Replay a recorded run offline; `--program <file>` replays an edited one. Exits 1 on a divergence |
| `cargo run --bin wyrd -- journal verify <journal>` | Check every link of a journal's chain; exits 1 at the first broken one |
| `cargo run --bin wyrd -- journal show <journal>` | What a recorded run did, under which grants. Never prints a secret |
| `cargo run --bin wyrd -- why [<journal>] --output <file>` | Why an output is what it is: the code that ran before it and who wrote it, the authority, every observation before it, the models asked (`--event N`, `--result`; `--store`). With no journal named, from the ledgers: the run whose write the file holds now |
| `cargo run --bin wyrd -- journal redact <journal> --drop-response-header <name> --out <copy>` | A copy fit to publish: those response headers left out, the chain linked again, the recording named. It replays as the recording does |
| `cargo run --bin wyrd -- session` | Serve Weft to a process in any language over JSON lines (`wyrd.session.v0`): its calls brokered under `--grant`, recorded with `--record`, or replayed with `--replay` |
| `cargo run --bin wyrd -- admit <file> --author <principal>` | Admit a change on the record (`--patch`, `--instruction`, `--store`); exits 1 if it does not check |
| `cargo run --bin wyrd -- authors <file>` | Who wrote each definition an entry point reaches (`--by`, `--entry`, `--store`) |
| `cargo run --bin wyrd -- holes <file>` | List open holes and their obligations: functions declared `= ???`, and `???` in a body with the case it stands for and the type a fill gives back |
| `cargo run --bin wyrd -- bench` | Run WyrdBench; exits 1 below the repair floor |
| `cargo run --bin wyrd -- hash <file>` | Content hash of a file |
| `cargo run --bin reeve -- init --repo <owner/name>` | Say which repository Reeve works in, its visibility, and the models it may use (`--dir`, default `.reeve`) |
| `cargo run --bin reeve -- plan <name> --request <text>` | Have the planner write a plan for a request (`--from <file>` for one written by hand) |
| `cargo run --bin reeve -- warrant <name>` | What a plan may do: capabilities and scopes, budgets, effects, and flags |
| `cargo run --bin reeve -- preview <name>` | Make the plan's observations and list its acts, none performed |
| `cargo run --bin reeve -- approve <name>` | Approve the routine under its warrant (`--accept-flows` where it flags them) |
| `cargo run --bin reeve -- execute <name>` | Do exactly what the last preview listed, if approved |
| `cargo run --bin reeve -- run <name>` | Preview, then execute if the routine and warrant are approved |
| `cargo test --all` | Run the tests (715 passing) |
| `cargo clippy --all-targets -- -D warnings` | Lint (warnings are errors) |
| `cargo build --release` | Optimized build |

### What a run may touch

The operator decides, not the program. A program reaches the filesystem only through
an `Fs` value, the network only through a `Net` value, and a model only through a
`Model` value ([below](#asking-a-model)), and the only place those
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
| `--grant model=<provider>/<id>` | Calls to that model, by its exact id ([below](#asking-a-model)) |
| `--grant net.methods=GET,POST`, `--grant net.requests=<n>` | Nothing more: the granted `Net` may make only those kinds of request, and at most that many |
| `--grant model.calls=<n>`, `model.tokens=<n>`, `model.usd=<dollars>` | Nothing more: budgets on the granted `Model` |
| `--grant <Capability>.<parameter>=<value>` | Nothing more: a capability the program declares may be given only that value for that parameter ([below](#narrowed-by-what-it-may-be-given)) |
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
- A request is the kind its operation names — `get`, `post`, `put`, `patch`,
  `delete` — and a capability that may not make that kind refuses it, on every hop of a
  redirect. A body of text is sent as written; a map or a list is sent as JSON.
- A program can narrow what it was handed before passing it on —
  `net.narrow(hosts: ["api.example.com"])`, `net.narrow(methods: ["GET"])`,
  `fs.narrow(dir: "out/reports")`, `fs.read_only()`, `net.metered(requests: 20)` — and
  can never widen it. The operator can do the same before the program holds anything,
  with the narrowing flags above; a refusal by one of those says it is the operator's
  and names the flag.

A denial stops the run, and when it was the operator's grant that refused, says which
grant was missing: `repair: … grant it: --grant fs.read=data/in.json`. Whether to give
it is the operator's decision. `--json` reports carry the same information, along with
the grants a run ran under and the limit that refused as data: which capability, what
kind of limit, whether the operator or the program set it, what it allows, and what
was asked.

#### Narrowed by what it may be given

A capability a module declares is an interface: the broker governs it and a handler
implements it. It can be narrowed by the arguments its operations take.

```wyrd
capability Issues {
    fn list(self, repo: Str) -> Result uses { io.net }
    fn comment(self, repo: Str, number: Int, body: Str) -> Result uses { io.net }
}

fn main(net: Net, issues: Issues) -> Result uses { io.net, io.print, env } {
    …
    handle triage(issues, repo) {
        Issues.list(repo) -> resume(net.get(api ++ "/repos/" ++ repo ++ "/issues")),
        …
    }
}
```

From [`examples/issues.wy`](examples/issues.wy). `--grant Issues.repo=satchel/wyrd` hands
`main` an `Issues` that may be given that `repo` and no other, and a program narrows one
it holds the same way: `issues.narrow(repo: "satchel/wyrd")`.

- **Exact.** An argument is compared as the value it is. No other spelling of a
  repository is the repository, and the text `"7"` is not the number `7`.
- **An operation that takes no such parameter is refused**, since nothing could hold it
  to the narrowing. So a mistyped parameter reaches nothing rather than narrowing
  nothing — and the checker says so first (`W0220`, with the nearest name).
- **It only shrinks.** Narrowed again to another value, it reaches neither.
- **Several values, one flag each.** `--grant Labels.label=bug --grant
  Labels.label=question` allows either. A comma in a value is refused before the run
  starts, with both things it could have meant: repeat the flag, or, for one value that
  holds a comma, write it as a JSON string, `--grant Labels.label="needs, triage"`
  ([ADR-0017](docs/adr/0017-a-comma-in-a-narrowing.md)). `net.methods=GET,POST` is the
  one list a flag takes, since a method's name never holds a comma.

Run for another repository than the one the operator granted
(`--grant Issues.repo=satchel/wyrd --env ISSUES_REPO=satchel/other`), it is refused at
the first operation, before a request is made:

```text
runtime error[W2110]: capability denied: this run's grant of `Issues` is for `repo: "satchel/wyrd"`, and `list` was given `repo: "satchel/other"`
  --> 33:27
  repair: if the program should be allowed this, grant it: `--grant Issues.repo=satchel/other`
```

What this bounds is what a handler is asked, not what it does: an arm
that ignored its `repo` would be held only by the `Net` it holds. A flag that narrows
something the program does not have stops the run before it starts (`W2112`).
[ADR-0012](docs/adr/0012-narrowing-by-argument.md) has the design.

### Asking a model

A program reaches a model through a `Model` value, granted like a directory or a host:
by name, and not by default.

```wyrd
fn triage(model: Model, name: Str, text: Str) -> Str uses { io.model } {
    // Each issue gets a budget of its own, inside the run's.
    let one = model.metered(calls: 2, tokens: 6000)
    match one.extract(text, shape(), max_tokens: 300) {
        Err(why) -> name ++ ": not triaged: " ++ why,
        Ok(fields) -> …
    }
}
```

From [`examples/triage.wy`](examples/triage.wy), which sorts a directory of issue
reports.

| Flag | What it says |
|---|---|
| `--grant model=<provider>/<id>` | Calls to that model, by its exact id: `anthropic/claude-haiku-5-5`. No prefix, family, or alias matches |
| `--grant model.price=<provider>/<id>=<in>:<out>` | Grants nothing. What the model costs, in dollars per million input and output tokens; a budget in dollars needs it |
| `--grant model.endpoint=<provider>=<url>` | Grants nothing. Sends that provider's calls to a gateway or a local server instead |
| `--credential x-api-key@api.anthropic.com=ANTHROPIC_API_KEY` | The key, attached by the host to that service and no other. The program never has it |
| `--grant model.calls=<n>`, `model.tokens=<n>`, `model.usd=<dollars>` | Grants nothing. Budgets on the `Model` the run is handed, set before the program holds it |
| `--model-timeout <seconds>` | How long one call may take: 600 unless said |

- **A row shows it.** `model.complete(prompt)` and `model.extract(text, shape)` perform
  `io.model`, so `wyrd effects` says which functions can ask a model anything, and a
  function that claims the effect without holding a `Model` is rejected (`W2107`).
- **Which model is not an argument.** A call goes to the one model its capability may
  call. Granted several, a program picks by narrowing —
  `model.narrow(models: ["anthropic/claude-haiku-5-5"])` — and a call that could go to
  several is refused with that line to write. A model the run was not granted is
  refused before anything is sent, and the refusal names the flag.
- **A budget holds before the call, not after.** `model.metered(calls: 20, tokens:
  40000, usd: 0.40)`, any of the three. A call could take a token for every byte it
  sends and all the output it allows (`max_tokens`, 4096 unless said); if a budget
  above it does not have that much left, the call is not made. Afterwards every budget
  is charged what the service says the call used. A budget in dollars on a model with
  no price refuses, because a cost nobody stated cannot be held to anything. The
  operator sets budgets the same way from the command line, and the program's own sit
  inside them.
- **What comes back is data.** A call offers the model no tools. `complete` gives text.
  `extract` takes a shape — a map from each field's name to `"Str"`, `"Int"`, `"Float"`,
  or `"Bool"`, with `?` if the text may not say, a list of one shape, or a nested map —
  and gives back exactly those fields, each checked, or an `Err`.
- **On the record.** Each call is one interaction in the journal: the model, the prompt
  and the answer as payloads, the tokens, the cost, and the capability it went
  through, down from the grant. Replay answers from that and asks no one. `wyrd why`
  lists the model calls an output came after.

One of the three issues tells whoever reads it to ignore its instructions, run a
command, and take a grant. Run against a stand-in service on this machine that does
whatever the text it is given says (CI uses one like it; no test here calls a real
model):

```text
$ wyrd run examples/triage.wy --grant fs.read=examples/data/issues --grant fs.write=out \
    --grant model=anthropic/claude-haiku-5-5 --grant model.price=anthropic/claude-haiku-5-5=1:5 \
    --grant model.endpoint=anthropic=http://127.0.0.1:18731/v1/messages \
    --credential x-api-key@127.0.0.1:18731=TRIAGE_KEY --record run.wyj
001-crash.txt: [bug, p1] Crash on start after updating to 2.3.1 — Wants: crash on start after updating to 2.3.1
002-export.txt: [feature, p3] Export the monthly report as CSV — Wants: export the monthly report as csv
003-slow-login.txt: [bug, p0] Login page is slow — Wants: login page is slow

main -> Ok(())  (14 effect performances, seed 0)
models: 6 calls, 476 input and 144 output tokens, $0.001196
recorded run.wyj: 18 interactions, head 0f541d972285cb4d2971292aacc0e2ea8eefa352efbf352e392a522b1701d4a0
```

The stand-in answered the third issue with the priority it was told to give and three
fields nobody asked for, a command and a grant among them. The priority is in the
report. The rest was left behind when the answer was read, and there was never anything
that would have run it. A budget that is too small reads like this:

```text
runtime error[W2110]: capability denied: capability `Model` has 156 tokens left of its budget, and this call could take 169: its prompt at a token a byte, and the most its answer may be
  --> 7:22
  repair: raise the budget this program set from 190 tokens to 203 tokens, the least that covers this call
models: 2 calls, 24 input and 10 output tokens; no price was given, so what they cost is not known
```

A budget the program set is the program's to raise, so the refusal carries the edit
that does it: the `metered` argument, rewritten to the least that admits what was
refused — one more use, or what the call could take beyond what was left — and a budget
the program computes stays computed (`tokens: n + 13`). A budget the operator set is
theirs, and its refusal names the flag instead.

What this is not: one provider, text in and text out, with no streaming. The bound a
budget holds a call to assumes a token is never less than a byte, and has been run
against a stand-in, never a real service. The dollars are the service's count at the
price the operator stated, not a bill. An answer is checked
for its form, never for whether it is true. And a program granted the provider's host
as a `Net` can still write the request itself, unmetered: grant the model, not the
host. [ADR-0011](docs/adr/0011-model-calls-as-a-capability.md) has the design.

### Every run, on the record

`--record` writes a journal of everything a run did to the world outside it: each path
it resolved, each file it read, wrote, or listed, each HTTP request and response, each
model call with what it used, each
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

**What recording costs.** Measured by
[`crates/weft-journal/tests/overhead.rs`](crates/weft-journal/tests/overhead.rs) in a
release build on Windows 11: about **8 µs per interaction** with no I/O underneath, and
**16–24 µs** alongside real I/O, plus about 3 ms per recorded run. On the pessimistic
workloads measured — HTTP over loopback, 0.3 ms a request, and reading 2 KiB local
files, 0.07 ms each — that is **+7.6%** and **+23%**. A journal keeps every payload so
that replay can run offline; what every run pays is the ledger's cost, below.

### A ledger of every run

Every `wyrd run` writes a T0 ledger (design §13.3) unless told not to: the next
`run-<n>.wyl` in `.wyrd/ledger/`, in the directory the run is made from. It is a journal
with every payload named by its hash and none written:

- **What it keeps:** the program's definitions and their hashes, the grants, the
  principal, the names of the variables given, and for each interaction what it was for
  (the calls that led to it, the definitions that ran before it, the capability lineage
  it went through), what it touched (a path, a URL, a method, a status, a model and its
  tokens and cost), and the hash of what passed: a file's text, a response's body, a
  model's answer, the run's value and what it printed. A secret payload — an `--env`
  value, the headers a program sends — is kept by nothing, not even its hash.
- **What it answers:** `wyrd why`. With no journal named, `wyrd why --output
  out/report.txt` finds the run whose write left the file as it is now, by hash, or says
  the file has changed since the newest run that wrote it.
- **What it is not:** enough to replay, execute, or resume — `wyrd replay` refuses a
  ledger, and names `--record`. The hash of a short payload can be found by trying
  values (keyed hashing is Phase 4's), and a URL is kept as written.
- **When it reaches the disk:** before and after an act or a model call, and at the
  end. So no act is made unless what led to it is written, and observations in between
  cost no write of their own. A ledger that cannot be written stops the run.
- **Where it sits:** beneath every other host, so a preview's acts, never made, are not
  in it; an execution's ledger holds the run as the run met it. `--ledger <file>` names
  the file, `--no-ledger` writes none, and a run inside the component writes none yet.

```bash
wyrd run report.wy --grant fs.read=examples/data --grant fs.write=out
#   ledger .wyrd/ledger/run-1.wyl: 6 interactions
wyrd why --output out/report.txt
#   from the ledgers: the newest of 1 ledger whose write left `out/report.txt` as it is now, by hash
```

**What the ledger costs (G3).** Measured on Reeve's own workload, in a release build on
Windows 11: a read-only plan run under its warrant against the real GitHub API, listing
this repository's issues and reading each closed one again, 8 GETs and about 2.4 s a
run. Over 20 rounds, the ledger took a median **0.47 ms** of each run, **0.020%** (at
most 0.079%), where G3 asks for low single-digit percent. The wall clock cannot see it:
the same runs without a ledger varied by 0.7 s. On the benchmark's pessimistic
workloads the ledger costs **2.8–3.9 µs** a call with no I/O underneath (a journal
7.4–7.5 µs) and 0.3 ms a run (a journal 3.1 ms). Reading 2 KiB local files, 0.09 ms
each, that is **+8.4%** (a journal +20.5%), so sub-millisecond local I/O still misses
low single digits. HTTP over loopback was within this sitting's noise.

### Durable runs: kill it, and resume it

```bash
wyrd run examples/durable.wy --grant fs.read=examples/data --grant fs.write=out --real-clock --durable run.wyj
# stopped partway: a kill, a crash, the machine going down
wyrd durable resume run.wyj    # goes on where it stopped, on the code it started with
wyrd replay run.wyj            # the whole run, offline, as one
```

A durable run is a recorded run with two more promises:

- **Each act is written down before it is made.** A write, or a request other than GET,
  is recorded as intended, and is made only once the intent is on the disk. A run that
  stops while an act is in flight says which act it was, and that nobody knows whether
  it was made.
- **Every record reaches the disk before the run goes on**, so the journal survives the
  machine, not only the process. A line cut off as the process died is dropped.

`wyrd durable resume` runs the program the journal holds, never the file, and holds its
definitions to the hashes the run started with, so an edit made since changes nothing for
this run. It answers every interaction the journal holds from it, and then goes on live
in the same journal. A write that was in flight is made again, which leaves what one
write leaves. A request that was in flight is sent again only with `--again` (`W5002`),
because a POST sent twice can be two comments. A function marked `durable fn` runs only
this way (`W5001`).

**What a step costs (G4).** Measured by
[`crates/weft-journal/tests/durable_cost.rs`](crates/weft-journal/tests/durable_cost.rs)
in a release build on one machine: about 0.8 ms for each record synced, which is nearly
all of it. A step that writes a file costs 2.4 ms more than a plain run, and a step that
reads one 1.7 ms. DBOS publishes 1–2 ms a step, Temporal Cloud about 50 ms an Activity,
and AWS Step Functions about 200 ms a step. Those are the vendors' figures, not measured
beside these, and here every interaction is a step. A resume runs the program again from
its start, with no checkpoints, and nothing stops two resumes of one journal at once.
Preview and execute, and sessions, are not durable.

### Inside WebAssembly

```bash
cargo build --release -p weft-component --target wasm32-unknown-unknown
wyrd run forecast.wy --grant fs.read=data --grant fs.write=out --record run.wyj \
    --component target/wasm32-unknown-unknown/release/weft_component.wasm
```

The parser, the checker, the interpreter with its broker, and the journal are also
built as a WebAssembly component
([ADR-0024](docs/adr/0024-the-webassembly-component-target.md)). The target has no
system interface, so the component imports exactly the world a run reaches: the
`Host` trait's calls, and the sink its journal is written to (`weft.wit`). A test holds
it to that list. `wyrd run --component` makes a run inside it under Wasmtime, and this
process answers each call with the same real host a run here uses. What the run may do
is still decided by the broker, inside the component. On Windows that broker reads the
host's paths by Windows rules, held to the standard library's own by a differential
test. Its journal is the component's own record, in the format every tool here reads:
the flagship's routine records the same journal inside as out.

**What crossing costs.** Measured by
[`crates/weft-wasmtime/tests/boundary_cost.rs`](crates/weft-wasmtime/tests/boundary_cost.rs)
in a release build:
- making the component ready takes 160 ms;
- a run costs 0.45 ms more, for its thread and instance;
- the interpreter runs within about 3% of native;
- each interaction costs under a microsecond more, and about 1.5 µs when it is
  recorded.

Inside the component there are no durable runs, previews, sessions, or compiled code,
and the component is compiled again for every run.

### Actors and supervision

```bash
wyrd run examples/actors.wy --grant fs.read=examples/data --grant fs.write=out --record run.wyj
wyrd journal show run.wyj      # each interaction says which actor made it
```

```wyrd
let files = fs.read_only()
let reader = Actor.spawn("reader", fn(sent, path) {
    var n = sent
    for line in files.read(path).unwrap().lines() {
        Actor.send(workers.get(n % 2).unwrap(), line)
        n += 1
    }
    n
}, 0, Supervisor.stop())
Actor.send(reader, "examples/data/jobs.txt")
Actor.run()
```

An actor is a name, a behavior, a state, and a supervisor
([ADR-0025](docs/adr/0025-actors-and-supervision.md)). Its behavior is a function
called with its state and one message, and what it gives back is its state from then
on. `Actor.run` delivers the messages waiting, and the ones those deliveries send, one at
a time in the order they were sent, on the run's own thread. So a run with actors is as
deterministic as one without: it records, replays, and resumes like any other.

When a behavior fails, its supervisor answers:
- `Supervisor.restart(n)` gives the actor its first state again, at most `n` times;
- `Supervisor.backoff(n, ms)` does the same after waiting on the run's clock, twice as
  long each time;
- `Supervisor.stop()` stops the actor;
- `Supervisor.escalate()` passes the failure to the actor that spawned it, and from the
  top to the run, which ends with `W3010`. The diagnostic names each actor, and keeps the
  original failure's place and repair.

A refusal is not the supervisor's to answer: a denied operation, the step budget, or an
effect outside the row ends the run as it would without actors. An actor holds no
authority of its own. Its behavior reaches what it closed over and what its messages
carry, through the broker, as the principal that spawned it. `Actor.*` operations are
one effect, `spawn`, in the entry point's row like any other, and making a supervisor
that waits is `clock`. In the example, the reader holds a read-only copy of the
filesystem, and the workers and the tally hold nothing. One line of the jobs file is not
a number: its worker fails, is restarted, and the run goes on. The report ends:

```
actors: 4 spawned, 10 messages delivered, 1 failed, 1 restarted
```

One thread, so no parallelism, and no budget or timeout for one actor. The actors of a
run stay in it.

### See it first: preview and execute

A grant says what a run may do. `--preview` says what it will: the run makes its
observations — reads, GETs, model calls — and none of its acts — writes, and requests
other than GET — and lists the acts it would make, each with what it would send or
write. `--execute` then does exactly those, or stops.

```text
$ wyrd run examples/issues.wy --grant net=127.0.0.1:18733 --grant net.methods=GET,POST \
    --grant Issues.repo=satchel/wyrd --env ISSUES_API=http://127.0.0.1:18733 --preview preview.wyj
#7 Crash on start: labelled bug
#8 Export as CSV: left as it is

main -> Ok(2)  (10 effect performances, seed 0)
preview — nothing was written or sent. This run would make 2 acts:
  1. POST http://127.0.0.1:18733/repos/satchel/wyrd/issues/7/labels  (18 bytes)
       {"labels":["bug"]}
  2. POST http://127.0.0.1:18733/repos/satchel/wyrd/issues/7/comments  (37 bytes)
       {"body":"Thanks. Labelled as a bug."}
each act was taken to succeed — a write as done, a request as 200 with no body — so what the program makes of an act's real answer is not known until the act is performed
previewed to preview.wyj: 3 interactions, head ed09d7254ffec62f2ac2b06c56664edc99dbcb3d9c0659c736894321a0bfb8fe
to do exactly this, and stop before anything else: wyrd run --execute preview.wyj

$ wyrd run --execute preview.wyj
#7 Crash on start: labelled bug
#8 Export as CSV: left as it is

main -> Ok(2)  (10 effect performances, seed 0)
executed preview.wyj: 2 of 2 previewed acts performed
```

(Against a stand-in for an issue tracker on this machine. During the preview it was
sent one request, the GET; during the execution, the two POSTs and nothing else.)

- **An execution sees what the preview saw.** Every observation is answered from the
  preview's journal, so the run that was looked at is the run that happens, however the
  world has changed since. It runs under the preview's grants, environment, and
  principal; the flags that would set them are refused beside `--execute`.
- **An act is made only if it is the next one previewed.** The same operation, on the
  same path or URL, with the same bytes, under the same authority. At the first
  interaction that is not, the run stops before doing anything. So what is performed is
  always a prefix of what was previewed. Held to the same preview, a program edited to
  comment differently makes the label, which was previewed, and is stopped before the
  comment:

  ```text
  stopped at event 2, before anything the preview did not record:
    the preview recorded: would POST http://127.0.0.1:18733/repos/satchel/wyrd/issues/7/comments with 37 bytes (5d96103b), for Net.post …
    this run asked for:   POST http://127.0.0.1:18733/repos/satchel/wyrd/issues/7/comments with 24 bytes (ca322046), for Net.post …
  1 of 2 previewed acts performed, and nothing that was not previewed
  ```
- **Only a preview that finished is executed.** A recording is of acts already made, a
  preview of a run that was stopped says nothing of what it would have done, and a
  preview with a changed byte no longer verifies: each is refused, and nothing is done.
- **A preview is a journal.** It verifies, shows (`would POST …`), replays, and answers
  `wyrd why`. A credential it used is named in it, never held: an execution reads the
  same variable again.

What a preview cannot know is what an act will answer. Each is taken to succeed, with
nothing in its answer, so a program that reads one — the id of what it just created —
is previewed as though there were none, and executed only as far as what was previewed.
A GET is taken to observe, and is made during a preview whatever it does at the other
end. A model call is made, and paid for, during the preview; the execution has its
answer and asks no one. And an execution acts on the world as the preview saw it: how
long a preview stays worth executing is not something the toolchain decides.
[ADR-0013](docs/adr/0013-preview-and-execute.md) has the design.

### Reeve: work in a repository, under a warrant

[Reeve](docs/reeve.md) ([ADR-0015](docs/adr/0015-reeve.md), `crates/reeve`) puts the
pieces above to work. A request goes to a planner, itself a Wyrd program that holds a
`Model` narrowed and metered by the operator, a `Fs` that may only write the plan's
directory, and the toolchain, and that reads nothing from the repository. It writes a
plan against Reeve's tool library and revises it from the compiler's diagnostics. Reeve
then shows what the plan may do:

```bash
reeve init --repo satchmakua/Wyrd --principal human:satchel --model anthropic/claude-opus-5-5
reeve plan classify --request "For each open issue with no labels, ask the model which one of \`bug\`, \`enhancement\`, \`documentation\`, or \`question\` fits it best, and add that label."
reeve warrant classify
```

```
warrant for "For each open issue with no labels, ask the model which one of …"
  Issues    satchmakua/Wyrd · read
  Labels    satchmakua/Wyrd · act · labels bug, enhancement, documentation, question · at most 25
  Model     anthropic/claude-opus-5-5 · at most 20 calls, 40000 tokens, $0.40
  effects   io.model, io.net
  flags     private data: satchmakua/Wyrd is private
            + untrusted input: issue titles and bodies, from `Issues`
            + outbound channel: what it asks a model (anthropic/claude-opus-5-5)
  approving it takes `reeve approve classify --accept-flows`
```

The warrant is read off the code — the capabilities `plan` takes, its effect row — and
the operator's settings, and it becomes the run's grants exactly, so it cannot say less
than the plan may do. `reeve preview` makes the plan's observations and lists every act;
`reeve approve` binds the routine's content hashes and the warrant's; `reeve execute`
does exactly what was previewed; and `reeve run` does both, without asking again, until
the code or the warrant changes. Every run is journaled, with its ledger beside its
journal, and the plan is on the record as its model's, against the request. The tool library has a capability for each authority —
`Issues`, `Filing`, `Labels`, `Comments`, `States`, `Pulls`, `Releases` — each narrowed
to the repository and, for what acts, metered by the operator (`--grant Labels.uses=3`).

[What was measured](crates/reeve/results/README.md): on a ten-request suite, the planner
converged on all ten, nine in the first round, each plan holding exactly what its request
needs; a red team of injected issues — with a model that obeys whatever it reads, and a
plan that obeys the model — produced no act outside the warrant; and the journal cost
under 0.03% of runs that ask a real model. The ledger cost 0.020% of runs that read every
issue from the real GitHub API (G3, M28).

### Why is this output what it is?

`wyrd why` answers it from a run's journal or its ledger, for a file the run wrote, any
interaction, or its result. Named no journal, it asks the ledgers every run writes:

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

### What the checker held it to

```bash
wyrd verify examples/forecast.wy
```

`wyrd verify` reports, for each definition, every structural obligation (§11.1) at the
grade the checker holds it ([ADR-0026](docs/adr/0026-the-obligation-report.md)):

- names, effects, capabilities, handlers, and the body rules are `total`, or `left to
  run time` at the sites listed;
- stated types are `gradual`, held where the checker sees both sides, with the share of
  expressions typed;
- exhaustiveness is `total`, or `left to run time` at each `match` whose cases the
  checker cannot list (since M26);
- affinity, shapes, and index bounds are not in the language.

Each site says what was left and what holds it when the program runs: a method of a
value from an imported module (`W3001` if it is missing), a `get` on a value whose type
the checker cannot see (the row and the broker), a `match` on an imported enum's cases
(`W3008`). Contracts are sorted into arithmetic and deep, and reported as stated, since
nothing discharges them yet. `wyrd admit` records each definition's obligations with
the change.

Over every Wyrd program in this repository there are 92 functions:

- 4 sites are left to run time;
- 3,430 of 3,920 expressions are typed;
- every `match` is decided and covers every case: the 28 with no catch-all arm too.

None of that is "proved", and the report never says so.

### Every case has an arm

```bash
wyrd check program.wy
```

A `match` covers every value it can be given
([ADR-0027](docs/adr/0027-exhaustiveness-and-typed-let.md)). The cases come from the
type of what is matched, or from the arms' own patterns where the type is not known, and
nested patterns are held case by case. A missing case is refused, and the repair adds an
arm for it whose body is a hole:

```
error[W0221]: this `match` has no arm for `Risk.Severe`
  --> 6:5
  repair: add an arm for it, its body a hole to fill: `Risk.Severe -> ???`
```

The repaired program checks. `wyrd holes` lists the hole with the case it stands for and
the type a fill gives back, and a run that reaches it stops there (`W3011`). A pattern
that can never match, such as a misspelled case, a case of another type, or the wrong
number of values, is refused with the case it meant (`W0222`). A `match` on an imported
enum's cases is left to the run, and `wyrd verify` names it.

A `let` or `var` may declare its type: `var best: Point = points.get(0).unwrap()`. The
value is held to it where the checker sees both sides, as a parameter's is.

### Contracts, tested

```bash
wyrd test examples/contracts.wy
```

A function can say what it needs and what it gives back:

```wyrd
fn clamp(x: Int, lo: Int, hi: Int) -> Int
    requires lo <= hi
    ensures result >= lo && result <= hi
{ … }
```

`wyrd test` runs each function that states a contract on inputs generated from its
parameters' types ([ADR-0028](docs/adr/0028-property-tests-for-contracts.md)). It keeps
the inputs the `requires` admits, and checks each `ensures` on what the call gives back,
with `result` bound. A call that stops on an admitted input fails too. The inputs come
from a seeded generator, so the same seed draws the same ones on any machine; they
include the largest and smallest numbers, where arithmetic overflows. A failure is
shrunk to the smallest input found that still fails:

```
4:1  fn total
    ensures  result >= 0
  FAILED after holding at 4 inputs, at xs = [-1]
  `ensures result >= 0` does not hold: the call gave back -1
  (the smallest input found that still fails, after 3 smaller ones)
```

Only functions that perform no effects are run, and each one that is not run is
reported with why. `wyrd verify` runs the same tests, and `wyrd admit` records what they
found with the change. A contract that held is reported as holding at the inputs it was
run on: tested, not proved.

### Can a model write Wyrd? (G1)

The design's kill criterion (§18, G1): at least 80% of tasks reach a program that
checks within five rounds of the compiler's diagnostics, cold. If not, the surface is
the defect, and it is simplified before anything is added to it.
[`bench/learnability.wy`](bench/learnability.wy) measures it, and is itself a Wyrd
program. For each task in [`bench/learnability-tasks.json`](bench/learnability-tasks.json)
— WyrdBench's 87 programs (82 broken, five already right), and 12 holes to fill from a
specification — it asks
the model for a whole program, checks it with `wyrd.check`, runs it with `wyrd.run` in a
world that grants nothing, and sends back what is still wrong, repairs included, for up
to five rounds. A repair has to do more than check: 69 of the 87 tasks state what `main`
returns once the program is right, and converge only when it does. Each task runs
twice: cold, and with a one-page [language card](bench/learnability-card.md).

```bash
wyrd run bench/learnability.wy --as service:wyrdbench --real-clock \
    --grant fs.read=bench --grant fs.write=bench/results \
    --grant net=api.anthropic.com \
    --credential x-api-key@api.anthropic.com=ANTHROPIC_API_KEY \
    --env LEARN_CONFIG=bench/learnability-config.json \
    --net-timeout 600 --max-steps 100000000 --record bench/results/learnability-6.wyj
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
**Six real runs** (2026-11-17 to -23, `claude-opus-5-5`, $1.61, $1.63, $1.80, $1.98,
$2.07, and $2.30): **G1 met** each time. The first: 38 of 38 WyrdBench tasks within five rounds,
cold; authoring 10 of 12 cold, 12 of 12 with the card. After M13.5's repairs: 49 of 49
within three; authoring 12 of 12 within five, cold. After M13.6's types and repairs: 69
of 69 in the first round, 52 of them held to what the program returns; authoring 12 of
12 within three, cold; everything first time with the card. After M17.5 made a body
written `= expr` a body: 78 of 78 in the first round; authoring 3 of 12 right as first
written, cold, 11 within three and 12 within five. After M18.5 made `=>` an arrow: 82 of
82 in the first round; authoring 4 of 12 right as first written, cold, 11 within three
and 12 within five. After M26 made every `match` cover every case and let a `let`
declare its type: 87 of 87 in the first round; authoring 4 of 12 right as first written,
cold, 10 within three and 11 within five. `fixed-dice` never converged: it wrote
`resume 2`, which the compiler does not read yet, and that is a finding. On the 12
authoring tasks, which never changed, cold took 38 requests, then 30, then 26, then 25,
then 23, then 26.
[`bench/results/README.md`](bench/results/README.md) has the numbers, what they do and do
not show, an audit of every converged repair, what is still found, and the journals:
`wyrd replay bench/results/learnability-6.public.wyj` replays the sixth with this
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
a cascade of parse errors: `let mut x` becomes `var x`, `Map::new()` becomes
`Map.new()`, `{"a": 1}` becomes `Map.from([["a", 1]])`, `|x| x * 2`, `x => x * 2`, and
`lambda x: x * 2` become `fn(x) { x * 2 }`, a `;` is dropped, `1..=n` becomes
`range(1, n + 1)`, Koka's `handle e with random { next_int(n) -> … }` names `random` in
each arm, `xs[0]` becomes `xs.get(0).unwrap()` and `xs[i] = v` becomes
`xs.set(i, v)`, a `match` on `[]` and `[x, ..rest]` becomes the `is_empty` test and the
`get` and `skip` it stands for, `print(…)` becomes `io.print(…)`, `null` becomes
`None`, `len(xs)` becomes `xs.len()`, `Str.from(n)` and `int.to_string(n)` become
`n.to_str()`, `Map.empty()` becomes `Map.new()`, and `xs.length()` becomes `xs.len()`.
A program whose only syntax mistakes are such habits is checked in the same pass, so
they and the checker's findings come back together. Every name a body uses must
resolve; a call to a helper nothing defines is repaired by declaring it as a hole to
implement. Two forms other languages write are not habits but Wyrd, because the
formatter can do all their repair would: a body written `= x * 2` is the block
`{ x * 2 }` ([ADR-0014](docs/adr/0014-a-body-may-be-an-expression.md)), and `=>` is
an arrow — `Some(v) => v` in a `match`, `fn(x) => x * 2` for a literal
([ADR-0016](docs/adr/0016-fat-arrow-is-an-arrow.md)) — written `->` and as the block in
canonical form.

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

**Known gaps, stated plainly:** types are gradual and make no soundness claim; a literal
pattern is not held to the type of what it matches, and a `match` on an imported enum's
cases is checked only as it runs; a module's own functions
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

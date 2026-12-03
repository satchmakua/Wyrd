# The Wyrd guide

The manual: how to build and run the toolchain, every command, and what each part of
Wyrd and Weft does, with the examples to try it on. The [README](../README.md) is the
front page, with what has been shown and how to start; the
[changelog](../CHANGELOG.md) says what changed, release by release.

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
`fmt` keeps every comment and is idempotent on canonical code
([ADR-0030](../docs/adr/0030-comments-beside-the-tree.md)): a comment stays above what it
precedes or at the end of the line it was on, and one inside an expression or a
declaration moves to the nearest line the canonical form has. `defs` hashes each
definition by its name-erased canonical tree, so a local rename never changes a
definition's hash. `run`
checks before it runs, and answers `clock` / `random` / `io.print` through installed
handlers rather than ambient globals — so the same `--seed` reproduces a run exactly.

### Commands

| Command | What it does |
|---|---|
| `cargo run --bin wyrd -- version` | Print version and current phase |
| `cargo run --bin wyrd -- tokens <file>` | Tokenize a `.wy` source file |
| `cargo run --bin wyrd -- parse <file>` | Parse a `.wy` file to a module AST |
| `cargo run --bin wyrd -- fmt <file>` | Render a `.wy` file in canonical form, its comments kept; `--write` writes it back to the file |
| `cargo run --bin wyrd -- elaborate <file>` | The program as it runs: each grant context written out as explicit arguments, and each `declassify(…)` as the capability operation it stands for |
| `cargo run --bin wyrd -- defs <file>` | List per-definition content hashes |
| `cargo run --bin wyrd -- effects <file>` | Show each function's effect row |
| `cargo run --bin wyrd -- check <file>` | Report every diagnostic with its repair, and how many expressions were typed; exits 1 if there is a diagnostic. Advice (`W8004`, a declared label passing a bound) is printed after them as a warning and does not change the exit code. `--policy <file>` holds the module to a policy file too |
| `cargo run --bin wyrd -- policy <file>` | Read a policy file: each policy in canonical form, its hash, and where each rule is held (`wyrd.policy.v0`). `run`, `check`, and `admit` take `--policy <file>` |
| `cargo run --bin wyrd -- audit <file>` | Before anything runs (§16.1): the most an entry point can perform and the authority it takes, every definition it reaches and who wrote it (`--store`), what the checker held it to, and, under `--grant`, `--as`, and `--policy`, whether a run would start. Where the module declares labels or `--label` / `--clear` name one: its labeled fields, bounds, declassifications, and sinks, and how each label stands at each place the grants allow. Under a policy with flow rules: what each bears on, and which deny a label where. Runs nothing; exits 1 when the run given would be refused (`wyrd.audit.v0`) |
| `cargo run --bin wyrd -- verify <file>` | Report each definition's obligations (§11.1): every structural class at its grade (`total`, `left to run time`, `gradual`), each check left to the run with where it is and what holds it, each contract with the tier that could discharge it, and what property tests found of it. Nothing is called proved; exits 1 only if the checker rejects the program |
| `cargo run --bin wyrd -- test <file>` | Property-test each contract (§11.1's deep tier): a function's `requires` admits generated inputs, its `ensures` is checked on what it gives back, and a failure is shrunk to a smallest counterexample. `--cases N` (default 100), `--seed S`; exits 1 when a contract fails |
| `cargo run --bin wyrd -- run <file>` | Run a program (`--grant`, `--env`, `--credential`, `--as`, `--real-clock`, `--record`, `--net-timeout`, `--model-timeout`, `--entry`, `--seed`, `--max-steps`); a runtime error is reported with its code and, where one can be named, its repair; a run that called a model says what its calls came to. Every run writes a T0 ledger to `.wyrd/ledger/run-<n>.wyl` (`--ledger <file>`, `--no-ledger`) |
| `cargo run --bin wyrd -- run <file> --label <l>=<place> --clear <l>=<place>` | Label what a source answers, and say where labeled data may go: a value keeps its labels through what the program computes, and an operation that would send it where they are not cleared is refused before anything is sent (`W8001`, with the `--clear` that would allow it) |
| `cargo run --bin wyrd -- run <file> --grant declassify=<label>` | Let the program take that label off values, through the `Declassify` it is handed: `declassify(value, to: {…}, using: d, reason: "…")`. Each declassification is in the journal and the ledger with its reason, and `journal show` and `why` list it |
| `cargo run --bin wyrd -- build <file>` | Compile the module's functions to native code with Cranelift (numbers as machine words, other values through the interpreter's own operations), and say which functions compiled, how many expressions each asks the run for, and why each other one did not |
| `cargo run --bin wyrd -- run --native <file>` | Run the entry point as compiled code alone: the same value as the interpreter, or the same diagnostic; refused with the reason (`W4001`) when it did not compile, or when it asks the run for an effect |
| `cargo run --bin wyrd -- run <file> --compiled` | Run with the module's functions compiled: they run as native code when called, and what they do not do themselves, every effect included, they ask the interpreter for — the same run, the same journal (`replay --compiled` too); the report says how many native calls were made, how many times compiled code called back, and how many calls it handed back |
| `cargo run --bin wyrd -- run <file> --preview <journal>` | Make the run's observations and none of its acts, and list the acts it would make |
| `cargo run --bin wyrd -- run --execute <preview>` | Do exactly what a preview recorded, from what it saw, or stop before the first act that differs (`--record`; name a file to hold another program to the preview) |
| `cargo run --bin wyrd -- run <file> --durable <journal>` | Run durably: record the run as `--record` does, write each act down before it is made, and sync every record to the disk, so the run can be resumed wherever it stops. A run that reaches a `durable fn` needs it (`W5001`) |
| `cargo run --bin wyrd -- run <file> --component <wasm>` | Make the run inside Weft's WebAssembly component, under Wasmtime: every interaction crosses out to this host, the report says which component ran (by hash), what it imports, and how often the run crossed out. Build the component first (`W6001` says how) |
| `cargo run --bin wyrd -- durable resume <journal>` | Go on with a durable run that stopped: what its journal holds is answered from it, on the code the journal pins, and the rest is made live in the same journal (`--again` sends again a request that was in flight; `--compiled`) |
| `cargo run --bin wyrd -- run <file> --record <journal> --keys <dir>` | Where the run keeps its key, if it records a payload that carried a label: `<dir>/<id>.key`, in `.wyrd/keys` unless `--keys` names another directory. Such a payload is sealed in the journal and named by a keyed hash in the journal and the ledger. `replay`, `journal verify`, `journal show`, `why`, `run --execute`, and `durable resume` take `--keys <dir>` to read what was sealed |
| `cargo run --bin wyrd -- replay <journal>` | Replay a recorded run offline; `--program <file>` replays an edited one. Exits 1 on a divergence, and where it stops at a sealed payload it has no key for |
| `cargo run --bin wyrd -- journal verify <journal>` | Check every link of a journal's chain and every rule of its format ([docs/spec/journal.md](spec/journal.md)); exits 1 at the first record that breaks one, and `--json` names the rule. `--evidence <dir>` also hashes each file the run cited again, and exits 1 if one changed. With a sealed record's key at hand it opens every sealed payload and exits 1 if one does not open; without it the record is still checked, and the report says what was not opened |
| `cargo run --bin wyrd -- journal show <journal>` | What a recorded run did, under which grants. Never prints a secret, or a sealed payload's text |
| `cargo run --bin wyrd -- journal shred <journal> --as <principal> --authority <text>` | Destroy the key a record's sealed payloads are under, and append a tombstone saying who did, when, and under what authority (`wyrd.journal.shred.v0`). The record still verifies, and what was sealed is not read again. Does nothing, and says why, where there is no key to destroy |
| `cargo run --bin wyrd -- why [<journal>] --output <file>` | Why an output is what it is: the code that ran before it and who wrote it, the authority, every observation before it, the models asked (`--event N`, `--result`; `--store`). With no journal named, from the ledgers: the run whose write the file holds now |
| `cargo run --bin wyrd -- journal redact <journal> --drop-response-header <name> --out <copy>` | A copy fit to publish: those response headers left out, the chain linked again, the recording named. It replays as the recording does |
| `cargo run --bin wyrd -- session` | Serve Weft to a process in any language over JSON lines (`wyrd.session.v0`): its calls brokered under `--grant`, recorded with `--record`, or replayed with `--replay`, with a T0 ledger if `--ledger <file>` names one. A process can cite another tool's file as evidence, by hash |
| `cargo run --bin wyrd -- lsp` | Serve an editor over the Language Server Protocol: `check`'s diagnostics as the code changes, each repair as a quick fix, formatting, an outline, and hover ([editors](../editors/README.md)) |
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
| `cargo test --all` | Run the tests (956 passing) |
| `cargo clippy --all-targets -- -D warnings` | Lint (warnings are errors), documentation lints included |
| `RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --workspace` | Build the API docs; a broken link fails |
| `ruff check <paths> && pydoclint <paths> && mypy` | The Python's docstrings and types; CI names the paths |
| `npm ci --prefix lint && npm run --prefix lint lint` | The VS Code client's JSDoc and its types |
| `cargo build --release` | Optimized build |

### In an editor

`wyrd lsp` speaks the Language Server Protocol on standard input and output, so an editor
shows each diagnostic `wyrd check` would give, where it would give it, as the code is
written, and applies the diagnostic's repair as a quick fix. Advice is shown as a
warning, with its repair offered the same way. It also formats a document
in canonical form, with its comments, and outlines its definitions
([ADR-0031](../docs/adr/0031-editor-support.md)). Hovering a function shows its signature
and, when its row is not written, what the checker found it may perform:

```text
fn greet(name: Str)

performs `io.print` (inferred)
```

A struct, an enum, a trait, or a capability shows its declaration.

[`editors/vscode`](../editors/README.md) is the VS Code extension: a client with no
dependencies that starts `wyrd lsp` and connects all of this, and a grammar whose
keywords a test holds to the lexer's
([ADR-0032](../docs/adr/0032-the-vscode-client-and-hover.md)). A release carries it as
`wyrd-vscode-<version>.vsix`, for `code --install-extension`, and `python
scripts/package.py vsix dist` packs it from a checkout. It finds `wyrd` on `PATH`, or
wherever the setting `wyrd.path` says. [`editors/`](../editors/README.md) also has the
settings for Neovim and Helix.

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
| `--grant declassify=<label>` | Taking that label off values, through a `Declassify` value ([below](#declassifying-taking-a-label-off)). One label to a flag |
| `--grant net.methods=GET,POST`, `--grant net.requests=<n>` | Nothing more: the granted `Net` may make only those kinds of request, and at most that many |
| `--grant model.calls=<n>`, `model.tokens=<n>`, `model.usd=<dollars>` | Nothing more: budgets on the granted `Model` |
| `--grant <Capability>.<parameter>=<value>` | Nothing more: a capability the program declares may be given only that value for that parameter ([below](#narrowed-by-what-it-may-be-given)) |
| `--env NAME`, `--env NAME=VALUE` | One environment variable, passed through or set. The program sees no others |
| `--credential HEADER@HOST[:PORT]=ENV` | Nothing the program can see: the host sends that variable's value as that header on requests to exactly that authority, over HTTPS (or loopback). The program never has it, and the journal names only the variable ([ADR-0007](../docs/adr/0007-credentials-held-by-the-host.md)) |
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

From [`examples/issues.wy`](../examples/issues.wy). `--grant Issues.repo=satchel/wyrd` hands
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
  ([ADR-0017](../docs/adr/0017-a-comma-in-a-narrowing.md)). `net.methods=GET,POST` is the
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
[ADR-0012](../docs/adr/0012-narrowing-by-argument.md) has the design.

### Rules across runs: policy

A grant is one run's. A policy is a rule an operator holds every run to, written once in
a file of its own beside the grants ([`examples/policies.wyp`](../examples/policies.wyp),
[ADR-0034](../docs/adr/0034-policy.md)):

```text
policy ModelSpend {
    require model.usd <= 5 when principal.kind == "model"
}

policy AgentsReadOnly {
    deny effect io.fs.write when principal.kind == "agent"
}

policy TestedContracts {
    deny admit when contracts.failed > 0
}
```

A rule is `deny effect <effect>`, `require <condition>`, `deny admit`, or `deny flow`
([below](#flow-rules-where-labeled-data-may-not-go)), each with an optional `when`. A
condition compares one fact with a literal, or tests a set with
`within [ … ]` or `contains "…"`, combined with `&&`, `||`, and `!`. The facts are a
fixed table:
- of the principal acting: `principal.kind`, `principal.depth`, `principal.chain`;
- of what was granted: `net.hosts`, `net.methods`, `net.requests`, `fs.read`,
  `fs.write`, `model.ids`, `model.calls`, `model.tokens`, `model.usd`,
  `declassify.labels`;
- of an admission: `contracts.failed`, `contracts.held`, `contracts.untested`, `holes`,
  `author.kind`, `author.chain`.

A budget the operator did not set is unbounded, so a model granted with no dollar budget
fails `model.usd <= 5`. A policy is its hash, taken over its canonical text, so comments
and layout change nothing: `wyrd policy <file>` prints both.

`wyrd check`, `wyrd run`, and `wyrd admit` take `--policy <file>`, repeatably:

```text
$ wyrd run examples/broker.wy --grant net=* --policy examples/policies.wyp
not run — a policy the run is held to refuses it:
error[W7003]: policy `GitHubOnly` (cdaf0515a204) refuses the run: the run does not meet `net.hosts within ["api.github.com"]`
  rule: require net.hosts within ["api.github.com"]
  repair: run with `--grant net=api.github.com` in place of `--grant net=*`
```

- **`wyrd check --policy`** reports a function that performs an effect a policy denies
  outright (`W7002`).
- **Before a run** (`W7003`): every `require`, and every `deny effect` whose effect the
  entry point's row holds, for the run's principal. Where a flag can meet the rule, the
  repair is that flag.
- **As it runs** (`W7004`): every effect it performs, for the principal acting then, so
  the agent inside `as analyst { … }` is held to its own rules.
- **At each sink** (`W7006`): every `deny flow`, for data carrying a label it denies,
  before the clearances are asked.
- **`wyrd admit --policy`** (`W7005`): a `deny admit` that holds refuses the admission,
  and nothing is written to the store.

A run held to policies has a journal and a ledger that name each one, with its hash and
its text: `journal show` and `why` say `held to ModelSpend@8e891b48d779, …`. Replay, an
execution, and a resumption are held to the recorded policies, and a journal with no
policy has no `policies` field at all. A policy can only refuse, never grant. A denied
effect, a principal, and an admission carry no machine-applicable repair: the remedy is
a change to the code or to the policy, which is a person's call.

### Labels: what data may go where

A grant says where a run may reach. A label says what a value is, and so where it may go
([ADR-0036](../docs/adr/0036-labels-on-values.md), §11.3). A struct field declares one,
as the north-star example does:

```wyrd
struct Site { id: Str, name: Str @ {internal} }
```

Whatever is stored in `name` carries `internal`, and so does everything computed from
it: `site.name.upper()`, `"Site: " ++ site.name`, a list of names once it is joined into
text. The `id` carries nothing, so a program can send a site's id where its name may not
go.

The operator labels sources, and says where labeled data may go:

- `--label <label>=<place>`: what the place answers carries the label. A place is
  `fs:<path>` (a file, or a directory and everything beneath it, by its real path),
  `net:<host>`, `model:<provider>/<id>`, or `env:<NAME>`.
- `--clear <label>=<place>`: data carrying the label may be sent there: `fs:<path>`,
  `net:<host>`, or `model:<provider>/<id>`. Nothing is cleared by default.

One label to a flag; repeat the flag for more. An operation that sends data out of the
run is held to the clearances before anything is sent: `Fs.write`, every request `Net`
makes (a redirect is a new request, held again), and a model call. Everything it is
given counts: the path, the URL, the body and headers, the prompt and the system text.

```text
$ wyrd run examples/labels.wy --grant fs.read=examples/data --grant fs.write=out

runtime error[W8001]: `Fs.write` would send data labeled `internal` to `fs:out/site-names.txt`, and no clearance lets it go there
  --> 37:5
  repair: if this data may go there, clear it: `--clear internal=fs:out/site-names.txt`
```

The ids were written and the names were not. Given the repair, the run writes both, and
its value shows what it carries: `main -> "Portland\nSeattle\nBoise\n" @ {internal}`.
In `--json`, a labeled value has `labels` beside its `kind`, and a refusal has a `flow`
naming the operation, the labels, the place, and the flags that would clear it.

How labels move:

- **Computing carries them.** An operator, or a prelude method or function that reads
  what it is given, gives a result carrying every label it was given, the labels inside
  a list or a record it reads included.
- **Moving keeps them.** A list, a map, a record, or a variant holds each value with its
  own labels. What is taken out, by an index, a key, a field, a pattern, `?`, or a `for`
  loop, also carries the labels of what held it. The prelude methods that only move
  values (`get`, `first`, `slice`, `push`, `unwrap`, and the rest) or read only a shape
  (`len`, `is_empty`) leave each value's labels as they were.
- **A map key holds no labels:** a labeled key's labels go to the map.
- **What a service answers** carries the labels of what it was sent, as well as the
  ones the operator put on the service.
- **Control flow carries none.** The branch an `if` takes, the arm a `match` chooses,
  how often a loop runs: labels follow explicit flows only, and nothing claims
  noninterference.

A handler that answers an operation in the world's place is not a sink, because nothing
leaves the run. A preview is held at the same point, so a refused flow stops it before
any act. The run's own output, its value and what it prints, goes to the operator and is
not held.

On the record, each event says what it sent and what its answer carries (`journal show`
prints `Fs.write `out/site-names.txt` … sending {internal}`; the journal and the ledger
hold `labels_in` and `labels_out`), and the header holds the operator's labels and
clearances, so replay, execute, and resume hold the run to them. A run without labels
records exactly what it did before. Labels are on for a run whose module declares a
labeled field, whose operator labels a source, or which is granted a `Declassify`; with
them off, an operation tests one flag. Compiled code does not carry labels: `--native`
and `--compiled` refuse a module that declares them, and `--compiled` refuses a run
granted a `Declassify` (`W4001`). `--label` and `--clear` cannot be given with
`--native`, `--compiled`, `--component`, or `--execute`.

What it is not, yet: nothing static refuses a flow, so one is found when the run reaches
the sink, or by a preview (the checker's advice at a bound,
[below](#bounds-what-a-signature-says-of-labels), refuses nothing). A clearance is
one run's. A rule about labels that holds across runs is a policy's
[flow rule](#flow-rules-where-labeled-data-may-not-go). A payload that carried a label
is recorded sealed, under a key kept apart from the record
([below](#sealed-payloads-and-erasing-them)).

### Declassifying: taking a label off

Labels only accumulate: a count of labeled records is labeled. A clearance lets a label
go to a place, the records with the count. To let the count go and not the records, the
program takes the label off the count, and that needs a capability the operator grants
for that label, and a reason ([ADR-0041](../docs/adr/0041-declassification.md), §11.3):

```wyrd
use std.labels.{declassify}

fn main(fs: Fs, governance: Declassify) -> Str
    uses { declassify, io.fs.read, io.fs.write }
{
    …
    let total = names.lines().len().to_str() ++ " sites"
    let why = "a count of sites, with no name in it"
    let count = declassify(total, to: {}, using: governance, reason: why)
    fs.write("out/site-count.txt", count)?
    fs.write("out/site-names.txt", names)?
    count
}
```

`declassify(value, to: {…}, using: d, reason: "…")` gives back the value with every
label taken off, wherever in it one was, and the labels in `to` put on the whole of it:
`to: {}` for none, `to: {internal}` for data that is internal from here on, whatever it
carried before. What comes off is every label the value carried that `to` does not
keep, and `using:` has to cover each one. Putting a label on needs nothing.

```text
$ wyrd run examples/declassify.wy --grant fs.read=examples/data --grant fs.write=out --grant declassify=internal

runtime error[W8001]: `Fs.write` would send data labeled `internal` to `fs:out/site-names.txt`, and no clearance lets it go there
  --> 45:5
  repair: if this data may go there, clear it: `--clear internal=fs:out/site-names.txt`
  or: declassify it there, by the `Declassify` this code holds, and state why: `declassify(names, to: {}, using: governance, reason: ???)`
declassified: 1 value, taking off {internal}
```

The count was written and the names were not. The refusal names two repairs. The first
is the operator's, as before. The second is an edit to the program, offered where the
code at the sink holds a `Declassify` that covers the labels refused: it declassifies
there, with a hole (`???`) for the reason. A run that reaches the hole stops (`W3011`)
until someone writes why. In `--json` the edit is `declassify`, beside `repair`.

- **The capability is the operator's to grant, by label.** `--grant declassify=pii`, one
  label to a flag. Nothing is granted by default: an entry point that asks for a
  `Declassify` no flag supplies does not start (`W2108`), and `root.declassify` in a
  `RootCaps` covers nothing. A label the grant does not cover stays on, and the refusal
  names the flag (`W2110`).
- **It is narrowed like any other:** `d.narrow(labels: ["pii"])` keeps fewer labels,
  `d.metered(times: 3)` bounds how often it is used, and `d.revoke()` ends it.
- **It is in the effect row.** A function that declassifies performs `declassify`, and
  has to hold a `Declassify` to do it (`W2107`). A policy can deny it to a principal
  (`deny effect declassify when principal.kind == "model"`), or bound what may be granted
  (`require declassify.labels within ["internal"]`).
- **The reason is text, is not empty, and carries no label.** It is written in the
  clear, so a reason built from the data it is about is refused (`W8003`). Nothing
  checks that a reason is true: that is for whoever reads the record.
- **The call is surface syntax.** It elaborates to the capability's one operation,
  `governance.declassify(total, {}, why)`, which `wyrd elaborate` prints and a program
  may write itself, with the labels as a list worked out as it runs. `{internal, pii}`
  is read as a set of labels only among `declassify`'s arguments. A call not written as
  one is refused by `wyrd check` (`W8002`), with the missing part as the repair, and
  `declassify` with no `use std.labels.{declassify}` is not defined (`W0207`, whose
  repair is the import).

Each declassification is an event of the run, in its journal and its ledger: the labels
it took off, the labels the result carries, the reason, what was declassified (sealed
in the journal; by its keyed hash in the ledger), the capability it was made under,
from the operator's grant down, and the principal that made it.

```text
$ wyrd journal show run.wyj
  …
  Declassify.declassify under #1 `Declassify` granted for internal
     4      +1.2 ms  declassify 54 bytes (sealed, keyed:7791a8ed), taking off {internal}, leaving no label, because "a count of sites, with no name in it" → done
```

`wyrd why` lists every declassification a run made before the output it is asked about,
under "what it declassified before it" (`declassifications` in `--json`), and `wyrd run`
says how many values a run declassified and which labels came off. A replay, an
execution of a preview, and a resumed run are held to the declassifications recorded:
another reason, other labels, or another value parts from the record there. It is not an
act, so a preview makes it and a durable run writes no intent for it. A journal and a
ledger both write it out as it is made, so the record holds it before the program has
what it released.

What it is not: a judgment that the reason holds; a static check (a label the capability
does not cover is refused when the run reaches the call); a rule about which sink
declassified data may reach; or available to a process's session or a run inside the
component, which refuse the grant.

### Bounds: what a signature says of labels

A field's `@ {…}` puts a label on what is stored in it. A signature can write the same
thing after the type of a parameter or of its result, and there it is a limit, not a
source ([ADR-0042](../docs/adr/0042-labels-at-declared-boundaries.md), §11.3):

```wyrd
// Every name, one to a line. The bound says what the result carries.
fn roster(sites: List[Site]) -> Str @ {internal} { … }

// What is published carries no label.
fn publish(fs: Fs, path: Str, text: Str @ {}) -> Str
    uses { io.fs.write }
{ … }
```

A bound is the most the value may carry, on it or anywhere inside it. `@ {}` says it
carries no label, and writing no bound says nothing. It can be written on a function, on
an operation of a capability, and on a method of a trait. A bound does nothing in a run:
the interpreter does not read it, and the same program with every bound taken out runs
the same. `wyrd fmt` prints it, and a definition's hash covers it.

`wyrd check` follows the labels a program declares, and says where one passes a bound:

```text
$ wyrd check examples/bounds.wy
warning[W8004]: this argument is declared to carry `{internal}`, which the bound of `publish`'s parameter `text` does not admit (`@ {}`); advice: a run holds labels at its sinks, not here
  --> 64:39
  repair: widen the bound of `text` to `@ {internal}`

examples/bounds.wy: ok, nothing rejected; advice at 1 place (1 with a machine-applicable repair)
types: 60 of 63 expressions typed; the rest are checked as they run
```

That is **advice**. It rejects nothing: the check exits 0, `wyrd admit` admits the
program, and `wyrd run` runs it. In `--json` the advice is under `advisories`, a key that
is there only when there is some, and `diagnostics` holds rejections alone, as before. An
editor shows it as a warning, with the repair as a quick fix. Two places are checked:

- **An argument**, where a call names a function of the module, or an operation of a
  capability the module declares, and the parameter has a bound.
- **What a function gives back**, where its result has a bound: the last expression,
  branch by branch, each `return`, and what a `?` passes up. Inside a function literal a
  `return` and a `?` leave the literal, so what they give is the literal's result, and
  no bound is held there.

The repair widens the bound. The other ways out are a person's: do not pass the value, or
declassify it there.

What the checker sees is what the program declares, and no more:

- a field's labels, on what is read from the field and inside any value of that type;
- a bounded parameter's, inside its function, and a bounded result's, where it is called;
- the `to:` of a declassification.

It follows them as a run moves them (computing joins, moving keeps, a branch gives
nothing), by the same table of methods the interpreter reads. It does **not** see a label
the operator puts on a source (`--label`), what a function with no bound on its result
gives back beyond what its type declares, a function called as a value, or a value whose
type it does not know. Where it cannot tell the items of a collection apart, which
assignment to a `var` came last, or which side of a `Result` holds a label, it says more
than a run carries. So a program with no advice can still be refused at a sink, and one
with advice can run clean: the check that holds is the run's.

`wyrd audit` puts what a module says of labels beside what the run named would allow. It
takes `--label` and `--clear` as a run does:

```text
$ wyrd audit examples/bounds.wy --grant fs.read=examples/data --grant fs.write=out --grant declassify=internal
…
labels (§11.3): what is declared, and where the checker sees it go
  field      Site.name @ {internal}
  bound      roster's result @ {internal}
  bound      publish's parameter `text` @ {}
  declassify main 62:17, keeping {}
  sink       publish 50:5 Fs.write: no declared label seen arriving
  advice     W8004 at 1 place: a declared label passes a bound there, so what is seen beyond that bound leaves it out; `wyrd check` gives the repair
  under the flags given
    sends to   fs:out
    internal   declared on Site.name
               admitted by roster's result
               seen arriving at no sink
               may be taken off (`--grant declassify=internal`)
               fs:out: not cleared, so a run refuses it there (W8001); `--clear internal=fs:out` clears it
  this rests on declared labels, and on places as written: a run holds every sink, at the real path
```

- **What is declared**: each labeled field, each bound, each declassification with the
  labels it keeps, and each call that sends data out of the run (a file written, a
  request, a model call) in a definition the entry point reaches, with the declared
  labels the checker sees arrive there.
- **Under the flags given**: the places the grants let the entry point send to, and for
  each label how it stands at each: cleared, cleared in part (a clearance covers some of
  what the grant allows), not comparable as written (a path that goes up through `..`,
  or differs only in case or in being rooted), or not cleared, with the flag that would
  clear it. Places are compared as they are written. A run resolves real paths.
- **A label from `--label`** is on values the checker cannot follow, so the audit takes
  it to reach every sink and lists it against every place.

The labels section never changes the audit's verdict or its exit code. In `--json` it is
the `labels` object of `wyrd.audit.v0`, present only where the module declares a label,
a bound, or a declassification, or a flag names a label.

### Flow rules: where labeled data may not go

A clearance is one run's: `--clear internal=fs:out` says where `internal` may go this
time. A flow rule is a policy's rule about labels, so it holds every run named with the
file ([`examples/flows.wyp`](../examples/flows.wyp),
[ADR-0043](../docs/adr/0043-flows-in-policy.md), §11.4):

```text
policy NoPiiToModels {
    deny flow {pii} to model
}

policy InternalStaysHome {
    deny flow {internal} to fs except ["fs:out/reports"]
    deny flow {internal} to net
}

policy AgentsSendHome {
    deny flow to net except ["net:api.example.com"] when principal.kind == "agent"
}
```

After `deny flow` come up to four parts, each of which may be left out:

- **`{pii, internal}`**: the labels it denies. Data carrying any one of them is denied.
  With no set, every label is: `deny flow to net` lets nothing labeled go to any host.
- **`to fs`**, **`to net`**, or **`to model`**: the kind of sink it covers: a file
  written, a request made, a model called. With none, all three.
- **`except [ … ]`**: the places it lets data go, each written as `--clear` writes one:
  `"fs:out/reports"`, `"net:api.example.com"`, `"model:anthropic/claude-opus-5-5"`. A
  path is held to where it really is, as a clearance's is.
- **`when <condition>`**, as any rule may have, judged for the principal acting.

A rule that does not read is refused when the file is read (`W7001`), and no run starts
under it. The refusal carries the edit that makes the rule read wherever only one reading
is plain: `deny flow pii to model` is answered with `{pii}`, `to Model` with `model`, and
`except "fs:out"` with `["fs:out"]`. Where two readings are open it says what is expected
and leaves the choice to its writer, as for a place of another kind than the rule's.

Data that carries no label is no flow, and no rule bears on it. A run asks the flow rules
at each sink before it asks the clearances, so what a rule denies is refused whatever was
cleared:

```text
$ wyrd run examples/labels.wy --grant fs.read=examples/data --grant fs.write=out --clear internal=fs:out --policy examples/flows.wyp

runtime error[W7006]: `Fs.write` would send data labeled `internal` to `fs:out/site-names.txt`, and policy `InternalStaysHome` (260b8b7bd352) denies that to `human:operator`: `deny flow {internal} to fs except ["fs:out/reports"]`; no clearance lets it go there, and the remedy is a declassification, or a change to the code or to the policy
  --> 37:5
```

The clearance lets `internal` go anywhere beneath `out`, and the policy only beneath
`out/reports`. The ids carry no label and were written. The names were not.

- **An exception is not a clearance.** Where a rule lets a label go, the label still
  needs its `--clear`, and a run without one is refused as before (`W8001`). A policy can
  only refuse.
- **No flag is the repair**, since none helps. Where the code at the sink holds a
  `Declassify` that covers the labels denied, the repair is the edit that declassifies
  there, with a hole for the reason, as [above](#declassifying-taking-a-label-off). It is
  not offered where a policy denies `declassify` to the principal acting. Otherwise the
  refusal carries no edit: the remedy is a change to the code or to the policy, and it
  names the policy, its hash, and the rule.
- **It ends the run**, and an actor's supervisor does not retry it.
- **In `--json`** the refusal has a `denied` object: `operation`, `labels`, `place`,
  `policy`, `hash`, `rule`, and `principal`. The `hash` is the policy's whole hash, as the
  report's `policies` list gives it; the message shows its first twelve characters.
- **On the record** a flow rule is part of its policy's text, which the journal and the
  ledger already hold, so a replay, an execution, and a resumption are held to it again.
  A path a rule excepts is resolved as the run starts, with the clearances' paths.

Nothing is refused before the run: whether labeled data reaches a sink is known at the
sink. `wyrd audit` says beforehand what each rule bears on:

```text
$ wyrd audit examples/labels.wy --grant fs.read=examples/data --grant fs.write=out --clear internal=fs:out --policy examples/flows.wyp
…
policies
  NoPiiToModels (a736bf074f35)
    deny flow {pii} to model
      does not apply here
      `pii` is named by no field, bound, declassification, or `--label` here
      under the grants given, nothing lets the entry point send where it covers
  InternalStaysHome (260b8b7bd352)
    deny flow {internal} to fs except ["fs:out/reports"]
      held at each sink it covers: data carrying a label it denies is not sent
      fs:out: denied, but for fs:out/reports
      the checker sees `{internal}` arrive at Fs.write in main 37:5: a run that sends it where the rule denies is refused (W7006)
  …
labels (§11.3): what is declared, and where the checker sees it go
  …
    internal   declared on Site.name
               seen arriving at Fs.write in main
               fs:out: cleared (`--clear internal=fs:out`)
               fs:out: denied by policy `InternalStaysHome` (`deny flow {internal} to fs except ["fs:out/reports"]`), but for fs:out/reports: elsewhere there no clearance lets it go (W7006)
```

- **How each rule bears**: it refuses flows; it refuses them when its `when` holds (said
  where no run is named to judge it by); or it does not apply, because the entry point
  can reach no sink it covers or its `when` leaves out the run's principal.
- **A label it names that nothing declares**, which is most likely a misspelling.
- **Each place the grants allow** that it covers: denied, denied but for what it
  excepts, not comparable as written, or let go.
- **Each call where the checker sees a label it denies arrive.** That rests on declared
  labels, with the limits [above](#bounds-what-a-signature-says-of-labels).
- **In the labels section**, each place says which rules deny the label there, and no
  `--clear` flag is offered for a place a policy denies whole.

In `--json`, a flow rule's entry in `policies` has a `flow` object (`labels`, `to`,
`except`, `applies`, `undeclared`, `seen`, `places`), and a place in `labels.by_label`
has `denied_by` where a rule denies the label there. Both are present only where there is
a flow rule. `wyrd policy --json` lists a flow rule with the kind `deny-flow` and its
`flow` parts.

What it is not: static (`wyrd check --policy` says nothing of flows); a rule that can
name one place to deny and allow the rest; a rule about who declassified a value, since
a rule sees only the labels the data carries at the sink; or held where values carry no
labels (compiled code, a process's session, the component).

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

From [`examples/triage.wy`](../examples/triage.wy), which sorts a directory of issue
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
host. [ADR-0011](../docs/adr/0011-model-calls-as-a-capability.md) has the design.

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
  a journal yet. The format is specified, and checkable without Weft (below).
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
[`crates/weft-journal/tests/overhead.rs`](../crates/weft-journal/tests/overhead.rs) in a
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
  ledger, and names `--record`. The hash of a short payload that carried no label can
  be found by trying values. One that carried a label is named by a keyed hash
  ([below](#sealed-payloads-and-erasing-them)). A URL is kept as written.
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

### Sealed payloads, and erasing them

A journal is append-only, and some of what a run handles has to be erasable: personal
data, a customer's file, anything under a retention rule. Labels say which data that is,
so a recorded run never writes a payload that carried a label in the clear (design §13.4,
[ADR-0044](adr/0044-sealed-payloads-and-erasure.md)):

- **One key for each recorded run,** 32 random bytes, made the first time the run has a
  labeled payload to write down, and kept in a file apart from the record:
  `.wyrd/keys/<id>.key`, or beneath `--keys <dir>`. A run that records nothing labeled
  makes no key, and its record is what it always was.
- **Sealed in the journal, named by a keyed hash in both records.** The journal holds the
  payload encrypted (ChaCha20-Poly1305). The journal and the ledger refer to it by
  `keyed:` and a hash that only the key computes, so a short value cannot be found by
  trying values, and the same text has another name in every run.
- **The record names its key by an id** and never holds it. Whoever has the record and
  the key file reads everything, and whoever has lost the key file reads nothing that was
  sealed. Keep the key directory with the care the journal gets, and apart from it:
  `--keys <dir>` puts it on storage that deletes what it is told to.

```bash
wyrd run examples/labels.wy --grant fs.read=examples/data --grant fs.write=out \
    --label places=fs:examples/data --clear internal=fs:out --clear places=fs:out \
    --record run.wyj
#   recorded run.wyj: 10 interactions, head d7667c0d…
#   ledger .wyrd/ledger/run-1.wyl: 10 interactions
#   sealed: what carried a label is recorded under the key fe7af6ba…, kept in .wyrd/keys/fe7af6ba….key
wyrd journal verify run.wyj
#   run.wyj: intact — 19 records, 10 interactions; the run finished
#   sealed: 5 sealed payloads under the key `fe7af6ba…`; each opens with the key in `.wyrd/keys` and is what its name says
wyrd journal verify run.wyj --keys elsewhere      # a directory that does not hold the key
#   sealed: 5 sealed payloads under the key `fe7af6ba…`, which is not in `elsewhere`: not opened (`--keys <dir>` names the directory that holds it)
wyrd replay run.wyj --keys elsewhere              # exit 1
#   stopped at event 5 of run.wyj, which holds a sealed payload: it is sealed under the key `fe7af6ba…`, which is not in `elsewhere`: `--keys <dir>` names the directory that holds it
#     the 5 interactions before it are the recorded run's; nothing after it was replayed
```

Every command that reads a record takes `--keys <dir>`, and looks in `.wyrd/keys` without
it:

- **`journal verify`** checks the chain and every record's form with or without the key.
  With it, each sealed payload is opened and held to its name, and one that does not open
  fails the check.
- **`journal show`** gives a sealed payload's size and its keyed name, never its text
  (`35 bytes (sealed, keyed:b985e93c)`), and the run's value and output only with the key.
- **`replay`** needs the key for the whole run. Without it, it compares every interaction
  before the first sealed payload and stops there, with exit status 1.
- **`why`** shows a sealed result only with the key. From the ledgers, it holds a file to
  what a run wrote by the keyed hash. Without the key it names the newest run that wrote
  the file, and says it cannot tell whether the file is as that run left it.
- **`run --execute` and `durable resume`** go on only with the key.

A recording is strict about it. Where the key cannot be kept, the run stops at the first
labeled payload, before it is written down and before anything is sent, and the report's
repair is `--keys <dir>`.

**Erasing.** `wyrd journal shred` destroys the key, and says so on the record:

```bash
wyrd journal shred run.wyj --as human:satchel --authority "retention policy 7"
#   run.wyj: the key file .wyrd/keys/fe7af6ba….key was overwritten and deleted
#   tombstone: 5 sealed payloads carrying {internal, places}, under the key `fe7af6ba…`, destroyed 2026-12-03 05:28:13 UTC by human:satchel, under: retention policy 7
#   head b63292c1…
#   .wyrd/ledger/run-1.wyl names the same key and does not say it was destroyed: `wyrd journal shred .wyrd/ledger/run-1.wyl` marks it
wyrd journal verify run.wyj                       # still intact, and one record longer
#   run.wyj: intact — 20 records, 10 interactions; the run finished
#   sealed: 5 sealed payloads carrying {internal, places}, under the key `fe7af6ba…`, destroyed 2026-12-03 05:28:13 UTC by human:satchel, under: retention policy 7. What was sealed cannot be read again
wyrd replay run.wyj                               # exit 1, and nothing repairs it
#   stopped at event 5 of run.wyj, which holds a sealed payload: its key `fe7af6ba…` was destroyed 2026-12-03 05:28:13 UTC by human:satchel, under: retention policy 7. What it sealed cannot be read again
```

- **The tombstone** is the record's last line: the key's id, when it was destroyed, by
  whom (`--as`), under what authority (`--authority`), how many payloads were sealed
  under it, and the labels they carried. Nothing before it is rewritten, the chain covers
  it, and both verifiers still say the record is intact.
- **The run's other record** names the same key. `wyrd journal shred` on it writes its
  tombstone from what was said the first time, and takes no flags.
- **A key that comes back.** Once a tombstone says a key was destroyed, no command looks
  for it. If a file that holds the key turns up in the key directory all the same,
  restored from a backup, say, `journal verify` fails and names it, and `shred` destroys
  it again.
- **It does nothing, and says why,** where either flag is missing, the key is not in the
  directory named, the file is broken, or the file seals nothing.

**What it is not.** It is not proof that a key is gone. Overwriting and deleting a file
does not reach a backup, a synced folder, a snapshot, or the old blocks of a filesystem
or a device that keeps them, and whoever holds a copy of the key reads everything sealed
under it. The tombstone is the operator's statement, unsigned like the rest of the
record. And sealing covers the payloads that carried a label when they were recorded,
nothing else:

- Paths, URLs, hosts, and the names of environment variables stay in the clear, and so
  does data a program writes into one.
- So do the header (the program's source, the grants, each `--env` value as a secret
  payload), label names, a declassification's reason, status codes, times, the size of
  every payload, and error messages.
- Data a program labels only after reading it from an unlabeled place was recorded
  before it carried the label. Label the place it comes from (`--label`).
- Values carry no labels in a session, the Python SDK, or the component, so nothing
  recorded there is sealed.
- A journal recorded before sealing keeps its labeled payloads in the clear, and no
  command seals them afterwards.

One key is a whole run's: no part of a run, and no one label of it, is erased by itself.

### Checking a journal without Weft

The format is written down in [docs/spec/journal.md](spec/journal.md): the lines, every
kind of record and every field it may hold, the chain and what it hashes, blobs and
secrets, ledgers, durable journals, redaction, and the rules a reader checks, in order. A
broken journal's verdict is the record and the rule it breaks, and `wyrd journal verify
--json` gives the rule as `broken.rule` (`link`, `missing-blob`, `no-intent`, …) beside the
reason in words. The specification is a draft until 1.0.

A second verifier reads the same format with nothing from Weft: `weft.journal`, in the
Python SDK, written from the specification in the standard library alone, with BLAKE3
written out in Python (`weft.blake3`). It needs no `wyrd`:

```bash
cd sdk/python
python -m weft.journal verify ../../bench/results/learnability-6.public.wyj
#   ../../bench/results/learnability-6.public.wyj: intact — 1467 records, 622 interactions; the run finished
#   head 13d60fe258d97c80c3ce54371a5e8db21186b4772e27f6e3478a40f33e6cb645
python -m weft.journal verify --json run.wyj   # weft.journal.verify.v0; exit 1 when broken
```

- **Held to each other.** The conformance corpus,
  [conformance/journal/](../conformance/journal/README.md), holds 80 journals and ledgers,
  each with the verdict it must get. The valid ones hold every kind of record, every
  operation, and every field the specification names, with a labeled run in both forms: as
  one was recorded before payloads were sealed, and sealed under a test key the corpus
  publishes. The broken ones break each of its 28 rules: a changed byte, a dropped line, a
  swapped blob, an act with no intent, a labeled payload left in the clear beside a key,
  and a torn last line among them. Both verifiers give every verdict, and the same verdict on every
  journal this repository publishes: the six G1 runs, the ten planner runs, and the Golem
  run.
- **Held to the code.** A test fails when Weft writes a record kind, a field, or an
  operation that the specification's tables do not name, and when the corpus is no longer
  what Weft writes. After a deliberate change to the format,
  `WYRD_BLESS=1 cargo test -p weft-journal --test conformance` makes the corpus anew.
- **What it costs.** The Python BLAKE3 hashes about 2 MB a second, so the sixth G1 journal,
  12 MB, takes 13 seconds, where `wyrd journal verify` takes a quarter of one.
- **What it checks.** The file's form: the chain, every record and its fields, their order,
  and every payload a record refers to. It does not replay the run or hash cited evidence
  again. It takes no key and opens no sealed payload: of a sealed file it says which key
  the file names, how many payloads it refers to by a keyed name, and whether it holds a
  tombstone. Neither does it make the record trustworthy: a journal is unsigned, and a
  rewrite that computes every link again verifies, with another head.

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
[`crates/weft-journal/tests/durable_cost.rs`](../crates/weft-journal/tests/durable_cost.rs)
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
([ADR-0024](../docs/adr/0024-the-webassembly-component-target.md)). The target has no
system interface, so the component imports exactly the world a run reaches: the
`Host` trait's calls, and the sink its journal is written to (`weft.wit`). A test holds
it to that list. `wyrd run --component` makes a run inside it under Wasmtime, and this
process answers each call with the same real host a run here uses. What the run may do
is still decided by the broker, inside the component. On Windows that broker reads the
host's paths by Windows rules, held to the standard library's own by a differential
test. Its journal is the component's own record, in the format every tool here reads:
the flagship's routine records the same journal inside as out.

**What crossing costs.** Measured by
[`crates/weft-wasmtime/tests/boundary_cost.rs`](../crates/weft-wasmtime/tests/boundary_cost.rs)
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
([ADR-0025](../docs/adr/0025-actors-and-supervision.md)). Its behavior is a function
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
[ADR-0013](../docs/adr/0013-preview-and-execute.md) has the design.

### Reeve: work in a repository, under a warrant

[Reeve](../docs/reeve.md) ([ADR-0015](../docs/adr/0015-reeve.md), `crates/reeve`) puts the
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
A list is read to its last page, up to 10,000 entries, and a longer one is refused
rather than cut short. A GET GitHub could not answer (a failed connection, or a 502,
503, or 504) is made again, twice at most, and an act never is. When a plan returns an
error, its preview says so ([ADR-0033](../docs/adr/0033-reeve-reads-every-page.md)).

[What was measured](../crates/reeve/results/README.md): on a ten-request suite, the planner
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
from it and run code as them ([`examples/delegate.wy`](../examples/delegate.wy)):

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
[`sdk/python`](../sdk/python) is a client of it, with nothing but the standard library:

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
- **It installs with pip.** A release's wheel of `wyrd-weft` for x86-64 Windows or Linux
  carries `wyrd`, which pip puts among the environment's scripts, so `wyrd journal
  verify` is there too. A session runs `wyrd=` if one is given, else `WYRD`, else the
  `wyrd` its own wheel installed, else `wyrd` on `PATH`; `session.wyrd` says which. The
  `any` wheel carries no binary. `python -I scripts/package.py wheel <target> <dir>`
  builds one from a release build, and refuses a binary that would not run on a clean
  system ([ADR-0037](../docs/adr/0037-the-sdk-as-a-wheel.md)).

[ADR-0008](../docs/adr/0008-weft-for-processes.md) has the design;
[`sdk/python/README.md`](../sdk/python/README.md) the API.

#### Citing another tool's evidence

A session can cite a file another tool made: a Kinescope bundle, a gatecheck report, a
Manifold trace. The citation is a read under the session's grants, refused where a read
would be, and the journal keeps the file's kind, its path as written, its size, and its
BLAKE3 and SHA-256 hashes, never its bytes
([ADR-0038](../docs/adr/0038-evidence-cited-by-hash.md)):

```python
with weft.Session(grants=["fs.read=examples/evidence", "fs.write=out"],
                  record="out/evidence.wyj") as session:
    report = session.cite("examples/evidence/gatecheck-run.json", "gatecheck.report")
    bundle = session.cite("examples/evidence/kinescope-run.zip", "kinescope.bundle")
    print(bundle.size, bundle.sha256)       # 4020 0fee2d27…
```

`examples/evidence/` holds both files, from one live run of gatecheck recorded by Kinescope,
and `cite.py` beside them is this program. Later, anywhere the files are:

```
wyrd journal show out/evidence.wyj                 # an "evidence" list, each hash in full
wyrd journal verify out/evidence.wyj --evidence .  # hash each cited file again
#   evidence under .: 2 citations — 2 match, 0 changed, 0 missing
#     matches  gatecheck.report  examples/evidence/gatecheck-run.json (event 3): 3140 bytes, blake3 23643b14657d536f
#     matches  kinescope.bundle  examples/evidence/kinescope-run.zip (event 5): 4020 bytes, blake3 dc0242c787569b68
wyrd why out/evidence.wyj --output out/evidence.txt
#   evidence cited: gatecheck.report `examples/evidence/gatecheck-run.json` (blake3 …), …
```

- **`--evidence <dir>`** stands where the run's directory stood: a path the process wrote
  relative is looked for under it, and one it wrote absolute where it names. A file that is
  there and is not what was cited fails the check (exit 1), named by its kind and path. A
  file that is not there is reported missing and does not fail it: it contradicts nothing,
  and a gate that wants every file present reads `missing` from `--json`.
- **Replay needs none of it.** The record answers each citation and nothing is read, so a
  session replays where its evidence is gone.
- **A kind is a name**: letters, digits, `.`, `-`, and `_`. What it means is for the tools
  that read the citation. Weft checks bytes, not what they say.
- **SHA-256 is there for the standard library.** A Python tool checks a citation with
  `hashlib.sha256(data).hexdigest()` against the journal's `cite` event, read as JSON
  lines.
- **A ledger too.** `wyrd session --ledger <file>` (the SDK's `ledger=`) writes a T0 ledger
  beside the journal, or alone: every call by the hash of what passed, the citations
  included, and no payload.
- Only a session cites. A Wyrd program has no `cite` yet.

### Before it runs: the audit

`wyrd audit` is what a person reads before deciding to run code
([ADR-0035](../docs/adr/0035-audit-and-the-phase-3-gate.md), §16.1). It runs nothing and
reaches nothing:

```text
$ wyrd audit examples/delegate.wy
examples/delegate.wy: an audit of `main`, before anything runs (§16.1)

the ceiling
  performs   at most `uses { io.fs.read, io.print }` (declared): a run stops at any other effect
  takes      fs: Fs, supplied by `--grant fs.read=<path>`
             me: Principal, the principal the run acts as (`--as`)
  declares   no capability of its own

what it reaches: 3 definitions
  fn         load                   c87aaccac6f6770e  uses { io.fs.read }
  fn         count_sites            e665e6d33cb1ec47  uses {}
  fn         main                   d925a6ff883fc38e  uses { io.fs.read, io.print }
…
under the grants given
  none given: nothing is granted by default, so a run is refused until it is granted `--grant fs.read=<path>`
```

- **The ceiling** is the entry point's row: the most a run can perform, since the
  interpreter stops any effect outside it. Each capability the entry point takes is
  listed with the least grant that supplies it, so one that only reads is offered
  `fs.read`, not `fs`. The capabilities the module declares are listed with what can
  narrow them.
- **What it reaches**, by hash and row. With `--store`, each shows its author from
  `wyrd admit`, or that it is not on the record.
- **What the checker held it to**: `wyrd verify`'s report, for what it reaches.
- **Under the grants given.** Name the run with `--grant`, `--as`, and `--policy`, as
  `wyrd run` takes them. The audit says what is still ungranted, which policy would
  refuse the run (with the repair the run would give), and whether a run would start.
  Each policy rule is shown with what it does to this entry point.
- **Labels**, where the module declares any or `--label` / `--clear` name one: what is
  declared, the sinks the entry point reaches, and how each label stands at each place
  the grants allow ([above](#bounds-what-a-signature-says-of-labels)).
- **Flow rules**, where a policy has any: what each bears on, and which deny a label at
  which place ([above](#flow-rules-where-labeled-data-may-not-go)).

It exits 1 when the module does not check, or when the run named would be refused, so a
deployment can be gated on it.

### What the checker held it to

```bash
wyrd verify examples/forecast.wy
```

`wyrd verify` reports, for each definition, every structural obligation (§11.1) at the
grade the checker holds it ([ADR-0026](../docs/adr/0026-the-obligation-report.md)):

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
([ADR-0027](../docs/adr/0027-exhaustiveness-and-typed-let.md)). The cases come from the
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
parameters' types ([ADR-0028](../docs/adr/0028-property-tests-for-contracts.md)). It keeps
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
[`bench/learnability.wy`](../bench/learnability.wy) measures it, and is itself a Wyrd
program. For each task in [`bench/learnability-tasks.json`](../bench/learnability-tasks.json)
— WyrdBench's 87 programs (82 broken, five already right), and 12 holes to fill from a
specification — it asks
the model for a whole program, checks it with `wyrd.check`, runs it with `wyrd.run` in a
world that grants nothing, and sends back what is still wrong, repairs included, for up
to five rounds. A repair has to do more than check: 69 of the 87 tasks state what `main`
returns once the program is right, and converge only when it does. Each task runs
twice: cold, and with a one-page [language card](../bench/learnability-card.md).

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
  budget in [`bench/learnability-config.json`](../bench/learnability-config.json) or its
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
([`crates/wyrd-cli/tests/learnability.rs`](../crates/wyrd-cli/tests/learnability.rs)).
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
[`bench/results/README.md`](../bench/results/README.md) has the numbers, what they do and do
not show, an audit of every converged repair, what is still found, and the journals:
`wyrd replay bench/results/learnability-6.public.wyj` replays the sixth with this
toolchain, which recorded it.

#### Beside it: other models, through gatecheck

[`bench/gatecheck`](../bench/gatecheck) asks the same question of other models with the
toolkit's own regression gate ([ADR-0039](../docs/adr/0039-wyrdbench-through-gatecheck.md)).
WyrdBench's twelve authoring tasks are a gatecheck suite, cold and with the card. A
`python:` target holds G1's conversation, judged by [`judge.wy`](../bench/gatecheck/judge.wy),
a Wyrd program holding G1's own judging functions byte for byte. Each model has a row in
the target's table, and its costs come from each response's own usage. One live run, on
2026-12-01, cost $1.42:

| Model | Cold: round 1 | Cold: within 5 | Card: round 1 |
|---|---|---|---|
| Claude Opus 5.5 (Anthropic) | 4/12 | 12/12 | 12/12 |
| GPT-6.2 Sol (OpenAI) | 3/12 | 11/12 | 10/12 |
| Gemini 3.8 Flash (Google) | 1/12 | 10/12 | 12/12 |
| Qwen 2.5 1.5B (local) | 0/12 | 0/12 | 0/12 |

It is recorded with Kinescope and replays offline, with no key, to the same results:

```
cd bench/gatecheck
gatecheck run --suites suites --config gatecheck.config.yaml --replay runs/wyrdbench-1.zip --out /tmp/replayed
```

The suite stands beside G1 and makes no claim for it. [Its README](../bench/gatecheck/README.md)
has the full table, what the run found, and how to record a new one.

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

From [`examples/wordfreq.wy`](../examples/wordfreq.wy). Bindings are immutable unless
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
`{ x * 2 }` ([ADR-0014](../docs/adr/0014-a-body-may-be-an-expression.md)), and `=>` is
an arrow — `Some(v) => v` in a `match`, `fn(x) => x * 2` for a literal
([ADR-0016](../docs/adr/0016-fat-arrow-is-an-arrow.md)) — written `->` and as the block in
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
([ADR-0010](../docs/adr/0010-gradual-static-types.md)).

**Known gaps, stated plainly:** types are gradual and make no soundness claim; a literal
pattern is not held to the type of what it matches, and a `match` on an imported enum's
cases is checked only as it runs; a module's own functions
cannot take type parameters, and a function's type cannot be written; and strings
have no interpolation, so build them with `++`. At the boundary: HTTP is GET and POST of text
only; a `net` grant names an exact host, with no wildcard for subdomains; proxies are
not supported; and HTTPS is built in but the tests, which never touch the public
internet, do not verify a real certificate chain. File confinement holds against the
program — it has no way to make a link or move a directory — and not against another
process racing it inside a granted directory. A journal is tamper-evident, not signed;
it holds the secret values replay needs; and it replays on the operating system it was
recorded on, since the real paths it records are that system's. Principal chains are
bound by hashes, not signed, and an author is the operator's word. Authorship is on the
record only for what came in through `wyrd admit`.

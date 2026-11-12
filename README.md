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

**Status:** **Phase 0 complete** (M0–M5); **Phase 1 under way** — capabilities and the
broker (M6), a language you can write real programs in (M7), honest effect rows with
a compiler that answers other languages' habits (M7.5), function literals (M7.6), and
operator-granted authority with real file and network I/O (M8) have shipped. A Wyrd
program reads files and makes HTTP requests only through capabilities, and a run gets
only the capabilities its operator grants on the command line: nothing by default. Wyrd
has control flow, records, enums, `Result`/`Option` with `?`, maps, function literals
(`xs.map(fn(x) { x * 2 })`), and a standard library; effects are answered by one-shot
handlers that resume or abort; a function's effect row counts everything it performs,
including through function values, and the runtime holds a run to its entry point's
row; integer arithmetic is checked; and every compile-time rejection carries a
machine-applicable repair — WyrdBench publishes **100% diagnostics-with-repair
coverage** over 37 tasks, gated in CI. Next: **M9**, the journal — record a run, replay
it offline, verify it.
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
| `cargo run --bin wyrd -- defs <file>` | List per-definition content hashes |
| `cargo run --bin wyrd -- effects <file>` | Show each function's effect row |
| `cargo run --bin wyrd -- check <file>` | Report every diagnostic with its repair; exits 1 if any |
| `cargo run --bin wyrd -- run <file>` | Run a program (`--grant`, `--env`, `--real-clock`, `--entry`, `--seed`, `--max-steps`) |
| `cargo run --bin wyrd -- holes <file>` | List open holes and their obligations |
| `cargo run --bin wyrd -- bench` | Run WyrdBench; exits 1 below the repair floor |
| `cargo run --bin wyrd -- hash <file>` | Content hash of a file |
| `cargo test --all` | Run the tests (309 passing) |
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
| `--real-clock` | `clock.now()` reads the real clock rather than a virtual one fixed at 0 |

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
`|x| x * 2`, `x => x * 2`, and `lambda x: x * 2` become `fn(x) { x * 2 }`, `print(…)`
becomes `io.print(…)`, `null` becomes `None`, `len(xs)` becomes `xs.len()`, and
`xs.length()` becomes `xs.len()`. Every name a body uses must resolve; a call to a
helper nothing defines is repaired by declaring it as a hole to implement.

**Known gaps, stated plainly:** there is no static type checker yet, so a type mismatch
is a runtime error with a source location rather than a compile-time one; `wyrd fmt`
drops comments, so print to stdout rather than overwriting a file; and strings have no
interpolation, so build them with `++`. At the boundary: HTTP is GET and POST of text
only; a `net` grant names an exact host, with no wildcard for subdomains; proxies are
not supported; and HTTPS is built in but the tests, which never touch the public
internet, do not verify a real certificate chain. File confinement holds against the
program — it has no way to make a link or move a directory — and not against another
process racing it inside a granted directory. Nothing is recorded yet: the journal is
M9.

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
| [`docs/`](docs/) | The foundational design suite and the architecture decision records (`docs/adr/`). |

## Tech stack

**Rust** (edition 2021, pinned 1.96) Cargo workspace. `clap` for the CLI, `blake3` for
content addressing, `serde`/`serde_json` for the `--json` faces, `thiserror`/`anyhow`
for errors. Cranelift, wasmtime, and PyO3-class bindings enter in later phases
(design §16.2). See [DESIGN.md §5](DESIGN.md).

## License

**Apache-2.0** — see [LICENSE](LICENSE) and [NOTICE](NOTICE). The patent grant matters
at this layer, and the substrate is designed to be vendor-neutral (design §19.2).

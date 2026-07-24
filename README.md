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

**Status:** _early scaffold_ — **Phase 0, M0** (walking skeleton) is complete and
verified. See [ROADMAP.md](ROADMAP.md) for the plan and [PROGRESS.md](PROGRESS.md)
for what's shipped. The authoritative design is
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
subcommand takes `--json`. What works today (M0):

```bash
cargo run -q --bin wyrd -- tokens examples/forecast.wy         # lex the canonical example
cargo run -q --bin wyrd -- tokens --json examples/forecast.wy  # machine-readable
cargo run -q --bin wyrd -- hash examples/forecast.wy           # content address (BLAKE3)
```

Lexing recovers from errors and every diagnostic carries a machine-applicable repair
(the *repair law*, design §6.3) — feed it a stray character and you'll get a
structured `W0001` with a suggested edit and exit code 1.

### Commands

| Command | What it does |
|---|---|
| `cargo run --bin wyrd -- version` | Print version and current phase |
| `cargo run --bin wyrd -- tokens <file>` | Tokenize a `.wy` source file |
| `cargo run --bin wyrd -- hash <file>` | Content hash of a file |
| `cargo test --all` | Run the tests (21 passing) |
| `cargo clippy --all-targets -- -D warnings` | Lint (warnings are errors) |
| `cargo build --release` | Optimized build |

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
| [ROADMAP.md](ROADMAP.md) | The milestone checklist (plan + what's done). |
| [PROGRESS.md](PROGRESS.md) | Build log: what shipped each milestone and why. |
| [CLAUDE.md](CLAUDE.md) | Standing build instructions and conventions. |
| [`docs/`](docs/) | The foundational design suite and ADRs. |

## Tech stack

**Rust** (edition 2021, pinned 1.96) Cargo workspace. `clap` for the CLI, `blake3` for
content addressing, `serde`/`serde_json` for the `--json` faces, `thiserror`/`anyhow`
for errors. Cranelift, wasmtime, and PyO3-class bindings enter in later phases
(design §16.2). See [DESIGN.md §5](DESIGN.md).

## License

**Apache-2.0** — see [LICENSE](LICENSE) and [NOTICE](NOTICE). The patent grant matters
at this layer, and the substrate is designed to be vendor-neutral (design §19.2).

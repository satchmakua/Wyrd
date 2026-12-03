<h1 align="center">
  <img src="docs/assets/banner.png" width="880" alt="Wyrd + Weft. Wyrd is the language machines write and humans trust; Weft is the loom it runs on. A hobby project, built for fun and to learn.">
</h1>

<p align="center">
  <a href="https://github.com/satchmakua/Wyrd/actions/workflows/ci.yml"><img src="https://github.com/satchmakua/Wyrd/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-Apache--2.0-2c4a78" alt="License: Apache-2.0"></a>
  <a href="rust-toolchain.toml"><img src="https://img.shields.io/badge/rust-1.96-c8513a" alt="Rust 1.96"></a>
</p>

> **Just for fun and learning.** Wyrd is a hobby project, not production software, and no
> new milestones are planned.

**Wyrd** is a programming language for code that models write and people have to trust.
What a function can attempt is in its type. What a run may actually do is bounded by
capabilities its operator grants, and nothing is granted by default. Every interaction a
run has with the world is written down, so the run can be replayed offline and any
output explained. **Weft** is the runtime that holds a run to all of that. **Reeve**, the
first application built on them, does work in a repository under a warrant a person
approves.

Wyrd does not try to make machine-written code *correct*; that stays a human judgment.
It makes it *accountable*: bounded before it runs, recorded while it runs, and
explainable after.

<p align="center">
  <img src="docs/assets/flagship.svg" width="920" alt="The flagship demonstration: a change that reaches for the network is rejected because its routine holds only a filesystem; it is revised from the diagnostic and admitted on the record with its author's chain; the run is refused until granted, then runs recorded, replays offline to the same result, and wyrd why names the code, the authors, and the authority behind its output.">
</p>

The [flagship demonstration](examples/flagship/README.md), abridged from the transcript
CI holds it to.

## What it has done

- **Reeve worked on this repository, under warrants.** From a list of the project's open
  items it opened six issues. It labelled them by asking a model, then commented on each
  one and closed it. Every act was exactly as its preview showed, under a warrant derived
  from the plan's own signature ([results](crates/reeve/results/README.md)).
- **A model writes Wyrd from the compiler's diagnostics alone (G1).** This was measured
  six times, with one model. In the sixth, cold, all 87 WyrdBench repair tasks converged
  in the first round, and 11 of the 12 authoring tasks reached the right answer within
  five rounds. Each run's journal replays offline, with the toolchain that recorded it,
  to the same report ([results](bench/results/README.md)).
- **Writing every run down costs almost nothing (G3).** The ledger every run writes took
  0.020% of a run reading the real GitHub API
  ([results](crates/reeve/results/README.md#what-the-ledger-costs-g3)).
- **Compiled code is 246 to 358 times faster** than the interpreter on the integer core.
  It gives the same values and the same diagnostics, and every effect still goes through
  the broker ([ADR-0018](docs/adr/0018-native-code-for-the-integer-core.md)).
- **A durable run survives being killed.** Killed anywhere, it resumes from its journal to
  the same result, and a step costs 1.7 to 2.4 ms on one machine's disk
  ([ADR-0023](docs/adr/0023-durable-runs.md)).

<p align="center">
  <img src="docs/assets/g1.png" width="880" alt="G1, measured six times with one model, cold, one run each. Of the same twelve authoring tasks, right in the first round: 1, 0, 0, 3, 4, 4; within three rounds: 8, 9, 12, 11, 11, 10; within five: 10, 12, 12, 12, 12, 11. Repair tasks right in the first round: 35 of 38, 47 of 49, 69 of 69, 78 of 78, 82 of 82, 87 of 87.">
</p>

## How it works

<p align="center">
  <img src="docs/assets/how-a-run-works.svg" width="980" alt="How a run works: a program is checked, and rejected with a code and a repair; the run's every interaction goes through one broker, which holds it to the operator's grants and the principal the run acts as, and denies with a code and a repair; what reaches the world through the host is written down, in the ledger on every run and in the journal with --record, which wyrd why and wyrd replay read.">
</p>

- **Checked before it runs.** Names, effects, capabilities, the types a program states,
  and every case of a `match`. Every rejection carries a code and, wherever one can be
  named, a machine-applicable repair. `wyrd audit` shows, before anything runs, the
  most a program can do, the authority it takes, who wrote it, and whether it would
  start under a deployment's grants.
- **Authority arrives as a value.** A program reaches files, the network, or a model only
  through capability parameters. A run gets only what its operator grants
  (`--grant fs.read=data`). A capability can be narrowed by path, by HTTP method, by
  argument, or by a budget in uses, tokens, or dollars, and never widened.
- **One broker, one principal.** Every interaction goes through the broker as the
  principal the run acts as (`human:satchel/agent:reeve`), and is refused, with a
  repair, when the grant does not cover it.
- **Rules across runs.** A policy file says what every run is held to, such as "no run
  acting as a model spends more than $5" or "nothing failing its property tests is
  admitted". Runs are checked before they start and as they go, and each journal names
  the policies in force by hash ([ADR-0034](docs/adr/0034-policy.md)).
- **Labels on data.** A struct field declared `name: Str @ {internal}`, or a source the
  operator labels (`--label private=net:api.github.com`), labels a value, and everything
  computed from it carries the label. A write, a request, or a model call given labeled
  data is refused before anything is sent, unless the operator cleared that label for
  where it goes ([ADR-0036](docs/adr/0036-labels-on-values.md)). A program takes a label
  off only with a `Declassify` capability the operator granted for that label
  (`--grant declassify=pii`), and each time it does, the journal holds what came off, by
  whose authority, and the reason the program gave
  ([ADR-0041](docs/adr/0041-declassification.md)). A signature can bound the labels a
  parameter accepts and a result gives (`text: Str @ {}`). Where a label the program
  declares passes a bound, the checker says so as advice, with the repair, and rejects
  nothing; `wyrd audit` lists what a module declares of labels and where the flags given
  let each one go ([ADR-0042](docs/adr/0042-labels-at-declared-boundaries.md)). A policy
  can say where a label never goes, whatever a run clears: `deny flow {pii} to model`
  refuses personal data to every model, at the call, for every run held to the file
  ([ADR-0043](docs/adr/0043-flows-in-policy.md)).
- **Written down.** Every `wyrd run` writes a ledger unless told not to: what ran, and
  each interaction by what it touched and the hash of what passed. `--record` writes a
  journal that replays offline. `wyrd why` says what produced an output. `--preview`
  shows a run's acts before any is made, and `--durable` makes a run resumable.
- **Erasable.** A record is append-only, and some of what a run handles has to be
  erasable. So a recorded run keeps every payload that carried a label encrypted, under
  a key of its own held in a file apart from the record, and names it by a hash keyed
  with that key. `wyrd journal shred` destroys the key and appends a tombstone: who
  destroyed it, when, and under what authority. The record still verifies, and what was
  sealed in it is not read again
  ([ADR-0044](docs/adr/0044-sealed-payloads-and-erasure.md)).

<p align="center">
  <img src="docs/assets/audit.png" width="880" alt="wyrd audit on examples/labels.wy, under two grants, a clearance, and a policy file, before anything runs: the most it may do (uses io.fs.read and io.fs.write); that a run of it would start under the grants given; the policy InternalStaysHome denying the label internal to fs:out, so a run that writes it there is refused (W7006); and the label declared on the field Site.name.">
</p>

## Try it

From source, with Rust 1.96 (rustup installs the pinned toolchain); the release build
takes several minutes:

```bash
git clone https://github.com/satchmakua/Wyrd && cd Wyrd
cargo build --release -p wyrd-cli
./target/release/wyrd run examples/report.wy        # refused: nothing is granted by default, and the repair says what to grant
./target/release/wyrd run examples/report.wy --grant fs.read=examples/data --grant fs.write=out
./target/release/wyrd why --output out/report.txt   # what produced that file, from the run's ledger
WYRD="$PWD/target/release/wyrd" sh examples/flagship/flagship.sh   # the demonstration above, end to end
```

A release carries archives for Linux and Windows on x86-64, with `wyrd`, `reeve`, the
examples, and the editor support: unpack one and run the same commands with `./wyrd`.
It also carries the VS Code extension as a `.vsix`, and the
[Python SDK](sdk/python/README.md) as wheels of `wyrd-weft`. On x86-64 Linux and Windows
the wheel carries `wyrd` itself, so `pip install` is all a Python program needs.
Elsewhere the SDK finds `wyrd` through `WYRD` or on `PATH`.

In an editor, `wyrd lsp` shows the checker's diagnostics as the code is written, applies
each repair as a quick fix, and on hover says what a function may perform. In VS Code,
install the release's extension with `code --install-extension wyrd-vscode-0.1.0.vsix`;
[`editors/`](editors/README.md) also has the settings for Neovim and Helix. The
**[guide](docs/guide.md)** covers every command and every part of the runtime.

## A taste of the language

```wyrd
// The loader is handed a filesystem that cannot write: it has no business writing.
fn load(fs: Fs, path: Str) -> Result uses { io.fs.read } {
    let text = fs.read(path)?
    json.parse(text)
}

fn main(fs: Fs) uses { io.fs.read, io.fs.write, io.print } {
    match load(fs.read_only(), "examples/data/observations.json") {
        Err(why) -> io.print("could not load the observations: " ++ why),
        Ok(observations) -> match fs.write("out/report.txt", summarize(observations)) {
            Err(why) -> io.print("could not write the report: " ++ why),
            Ok(written) -> io.print("wrote out/report.txt"),
        },
    }
}
```

From [`examples/report.wy`](examples/report.wy). `main` holds an `Fs` only because its
operator granted one, and hands `load` a copy that can only read. Each function's effect
row (`uses { … }`) says what it may perform, and the checker holds it to that. Code that
models write in the habits of other languages, such as `let mut`, `xs[i]`, `|x| x * 2`,
or `1..=n`, is answered with one exact repair each ([the guide](docs/guide.md#a-taste-of-the-language)).

<p align="center">
  <img src="docs/assets/repairs.png" width="880" alt="wyrd check on a program written in the habits of other languages: nine diagnostics, each W0104 with a machine-applicable repair. let mut becomes var; 0..=xs.len() - 1 becomes range(0, xs.len() - 1 + 1); xs[i] becomes xs.get(i).unwrap(); |x| x * 2 becomes fn(x) { x * 2 }; Map::new() becomes Map.new(); and four semicolons are removed.">
</p>

## What it is not

- **Not a proof.** Types are gradual, with no soundness claim, and contracts are
  property-tested, not proved. The [authority-safety theorem](docs/authority-safety.md)
  is on paper, with every lemma citing the code and tests that hold it, and is not yet
  mechanized.
- **Not signed.** Journals and ledgers are tamper-evident through their hash chains, not
  signed. A ledger keeps hashes, and the hash of a short payload that carried no label
  can be found by trying values.
- **Not proof of erasure.** Destroying a key file does not reach a backup, a synced
  folder, or a snapshot, and whoever kept a copy of the key reads what was sealed under
  it. Only payloads that carried a label when they were recorded are sealed: paths,
  URLs, sizes, times, label names, and error messages stay in the clear, and a journal
  recorded before sealing keeps its labeled payloads in the clear for good.
- **Not noninterference.** Labels follow a value through what a program computes and are
  held where data leaves a run, but control flow carries none: a branch taken on labeled
  data is not labeled. A declassification is granted, recorded, and given a reason, and
  nothing checks that the reason holds. The checker's word on labels is advice: it sees
  only the labels a program declares, at the bounds its signatures state, and refuses
  nothing. The check that holds is the run's, at each sink.
- **One machine,** with learnability measured on one model. Every milestone in the
  [roadmap](ROADMAP.md) says what it is not.

## Documentation

| Doc | What's in it |
|---|---|
| [The guide](docs/guide.md) | Every command, and every part of the language and runtime, with examples. |
| [The foundational design](docs/Wyrd_Weft_Foundational_Design_v0_2.md) | The authoritative design: the thesis, the kernel, the strata, the runtime, the phases and their gates. |
| [DESIGN.md](DESIGN.md) | How the design maps onto this code. |
| [ROADMAP.md](ROADMAP.md) | Every milestone, the test that proves it, and what it is not. |
| [CHANGELOG.md](CHANGELOG.md) | What changed, release by release. |
| [Decisions](docs/adr) | One record for each decision, with the alternatives considered. |
| [Reeve](docs/reeve.md) | The agent that works in a repository under a warrant. |
| [Python SDK](sdk/python/README.md) | Weft for a Python process: brokered, journaled, replayable calls, and a journal checked with nothing but Python. |
| [The journal format](docs/spec/journal.md) | Every record and field of a journal and a ledger, the chain, and the rules a reader checks; a draft until 1.0, with its [conformance corpus](conformance/journal/README.md). |

## Status

**0.1.0**, not yet released. Phases 0 to 3 have met their gates; fiber mode and `weftd`,
from Phase 2, wait until something needs them. Phase 3 (Assurance) brought the
obligation report, exhaustiveness, property tests, the ledger on every run, policy, and
`wyrd audit` ([its gate](ROADMAP.md#phase-3--assurance)). Phase 4 (Flow) has begun:
values carry labels, held where data leaves a run (M31); a label comes off only by a
declassification the operator granted, journaled with its reason (M32); a signature
can bound the labels it accepts and gives, which the checker follows as advice (M33); a
policy can deny a label to a kind of sink across runs, whatever a run clears (M34); and
a record keeps labeled payloads sealed under a key held apart from it, which `wyrd
journal shred` destroys (M35).
[Weft in the toolkit](ROADMAP.md#weft-in-the-toolkit-alongside-phase-4) is done: the
Python SDK installs with pip, and its wheel carries `wyrd` (M31.5). A session cites other
tools' evidence, such as a Kinescope bundle or a gatecheck report, by hash, and `wyrd
journal verify --evidence` checks it again (M31.6). WyrdBench's authoring tasks run as a
gatecheck suite on models from three providers and one local model, judged by G1's own
code and recorded so they replay offline (M31.7; [the results](bench/gatecheck/README.md)).
The journal format is written down ([docs/spec/journal.md](docs/spec/journal.md)), with a
conformance corpus and a second verifier in the Python SDK, in the standard library alone,
that checks a journal without trusting Weft (M31.8). Wyrd is a hobby project, built for
fun and to learn, and no milestone after M35 is scheduled: signed journals (M36) and
Phase 4's gate (M37) are in the roadmap, not built.
Built in Rust: a Cargo
workspace of thirteen crates, with Cranelift for native code and Wasmtime for the
component target.

## How to report an issue

Say what happened and the command you ran, and paste any error verbatim. The `--json`
output helps most, since it is the stable interface.

## License

**Apache-2.0**; see [LICENSE](LICENSE) and [NOTICE](NOTICE).

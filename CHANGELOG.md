# Changelog

What changed in Wyrd, Weft, and Reeve, release by release. Before 1.0 a minor version
may change anything. Diagnostic codes and the `--json` schemas (`wyrd.<cmd>.v0`) are
versioned on their own, and say so when they change.

## 0.1.0 — not yet released

The first version: the language, the runtime it runs on, and the first application
built with them. It is everything through milestone M35 of the
[roadmap](ROADMAP.md): Phases 0 to 3, each with its gate met, the first five milestones of
Phase 4, and the four of Weft in the toolkit. Each milestone's tests and measured results are in the roadmap, and each decision
is in an [ADR](docs/adr).

### Wyrd, the language

- **Programs for real work:** records, enums, lists, maps, `Result` and `Option` with
  `?`, `for` and `while`, function literals, string and integer operations with
  overflow checked, and a standard library (M7, M7.6).
- **Effects in the type.** Each function's effect row is inferred, or stated and
  checked, and counts everything it performs, function values included (M3, M7.5).
  Effects are answered by one-shot handlers that resume or abort (M4, M7).
- **Authority as values.** A program reads files, makes HTTP requests, and asks a
  model only through capability parameters (`Fs`, `Net`, `Model`, or a module's own
  capability declared over them). It can narrow one by where it reaches, by what it
  may be given, and by a budget (M6, M15, M16; ADR-0011, ADR-0012).
- **Gradual static types**, checked wherever a program states them (M13.6,
  ADR-0010); a `let` may state its type (M26).
- **Every `match` covers every case**, or the checker names what is missing and adds
  arms whose body is a hole, `???` (M26, ADR-0027).
- **Contracts** (`requires`, `ensures`), property-tested on generated inputs and
  shrunk to a smallest counterexample when one fails (M27, ADR-0028).
- **`durable fn`**, actors, and supervision (M22, M24).
- **Bounds on labels, checked as advice.** A signature may write `@ {labels}` after the
  type of a parameter or of its result (`text: Str @ {}`, `-> Str @ {internal}`): the
  most the value may carry. The checker follows the labels a program declares and, where
  one passes a bound, gives advice with the repair that widens the bound (`W8004`, new,
  and the first diagnostic of severity `warning`). Advice rejects nothing. `wyrd check`
  prints it after the diagnostics and exits as it did; in `--json` it is under
  `advisories`, a key present only when there is advice, so `wyrd.check.v0` is unchanged
  for every program that writes no bound. A run does nothing with a bound. `wyrd parse
  --json` gains `bound` and `gives`, only where one is written (M33, ADR-0042).
- **Diagnostics are data.** Every rejection, at compile time or at run time, carries a
  code, and a machine-applicable repair wherever one can be named. The compiler also
  reads habits from other languages (Rust ranges, a Koka handler, `=>`, `xs[i]`) and
  repairs them (M7.5 to M18.5).

### Weft, the runtime

- **A broker for every interaction.** Nothing is granted by default. The operator
  grants by flag, a capability can be cut down and never widened, budgets are metered
  in uses, tokens, and dollars, and a credential is attached by the host per authority,
  never seen by the program (M6, M8, M15; ADR-0007).
- **Principals with delegation lineage.** Every run acts as one (`human:satchel`, an
  agent for them, a model for that), and every interaction records which (M10).
- **The journal.** `--record` writes a hash-chained record of every interaction. A run
  replays offline from it, `wyrd why` gives the causal answer for any output, and
  `wyrd journal redact` makes a copy fit to publish (M9, M12, M13; ADR-0005).
- **The T0 ledger, on every run.** The journal's events with each payload named by its
  hash and none written. With no journal named, `wyrd why` asks the ledgers (M28,
  ADR-0029).
- **Policy.** Rules an operator holds every run and admission to, in a file of their
  own: `deny effect`, `require`, and `deny admit`, over the principal acting, what was
  granted, and an admission's property tests. `wyrd check`, `wyrd run`, and
  `wyrd admit` take `--policy`. A run is refused before it starts (with the grant that
  meets the rule, where a flag can) and stopped at an effect denied to the principal
  acting. Its journal names each policy in force by its hash (M29, ADR-0034).
- **Labels on values.** A struct field declared `@ {internal}`, or a source the operator
  labels with `--label`, labels a value. Computing carries labels and moving keeps them.
  `Fs.write`, every `Net` request, and a model call refuse labeled data that no `--clear`
  lets go where it would go, before anything is sent (`W8001`, new). Each event records
  what it sent and what its answer carries, and a run without labels records as before
  (M31, ADR-0036).
- **Declassification.** `declassify(value, to: {internal}, using: d, reason: "…")`, from
  `use std.labels.{declassify}`, gives back the value with every label taken off and the
  labels in `to` put on. It needs a `Declassify` capability, which the operator grants by
  label (`--grant declassify=pii`) and a program can narrow, meter, and revoke like any
  other. The call is surface syntax for the capability's one operation, so it performs an
  effect (`declassify`), `wyrd elaborate` prints the operation, and a policy can deny it
  or bound the grant (`declassify.labels`, new). Each declassification is an event in the
  journal and the ledger: the labels it took off, the labels left, the reason, what was
  declassified, the capability's lineage, and the principal. `journal show` and `wyrd
  why` list it, `wyrd run` counts them, and a replay, an execution, and a resumed run are
  held to it. A reason is text, not empty, and carries no label. A flow refused at a sink
  (`W8001`) now names a second repair where the code there holds a `Declassify` that
  covers it: the edit that declassifies, with a hole for the reason (`declassify` beside
  `repair` in `--json`). New codes: `W8002` (a call not written as one, with the repair)
  and `W8003` (a reason or a set of labels the run will not take). The journal format
  gains the operation `declassify`; `RootCaps` gains the field `declassify` (M32,
  ADR-0041).
- **Flow rules in policy.** A policy gains a fourth kind of rule: `deny flow [{labels}]
  [to fs | net | model] [except ["<place>", …]] [when <condition>]`, as in `deny flow
  {pii} to model`. A run asks the flow rules at every operation that sends data out,
  before the clearances and for the principal acting, so data carrying a label a rule
  denies is refused whatever was cleared (`W7006`, new). An exception is not a clearance,
  so a policy still only refuses. The repair, where the code at the sink holds a
  `Declassify` that covers the labels, is the edit that declassifies there; no flag is
  offered, since none helps, and the edit is no longer offered (for `W8001` either) where
  a policy denies `declassify` to the principal acting. In `--json` the refusal has a
  `denied` object. The rule is in its policy's canonical text, so the journal and the
  ledger hold it and a replay is held to it; the journal format is unchanged. A path a
  rule excepts is resolved as the run starts, with the clearances' paths.
  `wyrd.policy.v0` gains the rule kind `deny-flow` and a rule's `flow` parts. A rule that
  does not read is refused (`W7001`), with the edit that makes it read wherever only one
  reading is plain. A policy with no flow rule has the hash it had, and a run held to
  none records as before (M34, ADR-0043).
- **Sealed payloads and erasure.** A recorded run that writes down a payload carrying a
  label makes one random key and keeps it in a file apart from the record
  (`.wyrd/keys/<id>.key`, or beneath `--keys <dir>`). Every such payload is sealed under
  it: encrypted in the journal with ChaCha20-Poly1305, and named in the journal and the
  ledger by a BLAKE3 hash keyed with the key, so the name of a short value cannot be
  found by trying values. No labeled payload is recorded in the clear: a run that cannot
  keep its key stops there, with `--keys` as the repair. `wyrd journal shred <file> --as
  <principal> --authority <text>` (new, `wyrd.journal.shred.v0`) destroys the key file
  and appends a tombstone that says who did, when, under what authority, and what was
  sealed. The record still verifies, and a replay stops at the first payload it cannot
  read (status `sealed`, exit 1). `replay`, `journal verify`, `journal show`, `why`,
  `run --execute`, and `durable resume` take `--keys <dir>`. With the key at hand
  `journal verify` opens every sealed payload and fails where one does not open, or
  where a copy of a destroyed key is found. `wyrd.journal.verify.v0` gains `key`,
  `sealed`, `shredded`, `tombstone`, `opened`, `unopened`, `key_destroyed`, and
  `key_kept`; the Python verifier's verdict gains the first three. The journal format
  stays `wyrd.journal.v0`, and gains the record kinds `key`, `sealed`, and `tombstone`
  and six rules a reader checks, 28 in all. The corpus holds 80 cases, with a labeled
  run sealed under a published test key. A run that records nothing labeled makes no
  key and records byte for byte as before, and no diagnostic code changed. Destroying a
  key file does not show that no copy of the key is left; paths, URLs, sizes, times,
  and error messages are not sealed; and a journal recorded before this keeps its
  labeled payloads in the clear (M35, ADR-0044).
- **Preview and execute.** A preview makes a run's observations and only lists its
  acts. An execution makes exactly those acts, or stops before the first that differs
  (M17, ADR-0013).
- **Durable runs.** Each act is written down before it is made, and every record is
  synced. A run killed anywhere resumes from its journal on the code it started with
  (M22, ADR-0023).
- **Native code.** Cranelift compiles a module's functions. A tiered run calls them,
  and everything they do not do themselves they ask the interpreter for, so every
  effect still goes through the broker (M19 to M20.6; ADR-0018 to ADR-0021).
- **A WebAssembly component** of the pure crates, importing only the world a run
  reaches, run under Wasmtime (M23, ADR-0024).
- **Weft for any process.** `wyrd session` serves Weft over JSON lines, and a Python
  SDK uses it (M11, ADR-0008). The SDK installs with pip: a release's wheel of
  `wyrd-weft` for x86-64 Windows or Linux carries `wyrd`, and a session runs it with
  nothing named. Windows builds link the C runtime statically, so they run with no Visual
  C++ redistributable installed (M31.5, ADR-0037).
- **Evidence cited by hash.** A session cites a file another tool made, such as a
  Kinescope bundle or a gatecheck report: read under its grants, refused where a read
  would be, and journaled by kind, path, size, BLAKE3, and SHA-256, never its bytes.
  `wyrd journal verify --evidence <dir>` hashes each file again and fails on one that
  changed; `journal show` lists the evidence, `why` names it, and a replay needs none of
  it. A session can write a T0 ledger too (`--ledger`). In the SDK: `Session.cite(path,
  kind)` and `ledger=`. `wyrd.session.v0` gains `cite`; the verify, show, and why schemas
  gain fields (M31.6, ADR-0038).
- **The journal format, written down.** [docs/spec/journal.md](docs/spec/journal.md), a
  draft until 1.0, specifies a journal and a ledger: the lines, every record and field,
  the chain, blobs and secrets, redaction, versions, and the named rules a reader checks
  in order. `wyrd journal verify --json` names the rule a broken journal breaks
  (`broken.rule`). A conformance corpus, `conformance/journal/`, holds journals and
  ledgers with the verdict each must get. A second verifier in the Python SDK,
  `weft.journal`, was written from the specification in the standard library alone, with
  BLAKE3 written out in Python (`weft.blake3`). It gives every verdict in the corpus, and
  the same verdict as Weft on every published journal (M31.8, ADR-0040).

### The toolchain

`wyrd` has `check`, `run`, `build`, `fmt`, `elaborate`, `effects`, `defs`, `holes`,
`policy`, `audit`, `verify`, `test`, `admit`, `authors`, `replay`, `why`,
`journal verify|show|redact|shred`, `durable resume`, `session`, `lsp`, `bench`, `hash`,
`tokens`, `parse`, and `version`.
Each has a `--json` face with a versioned schema, tested by round-tripping it, except
`lsp`, whose interface is the protocol it speaks. `wyrd fmt`
keeps every comment: comments stay beside the tree and are woven back into the
canonical form, so formatting changes no hash and no diagnostic (M28.6, ADR-0030);
`--write` writes the result back to the file.

`wyrd audit` renders, before anything runs, what an entry point can ever do and the
authority it takes, everything it reaches and who wrote it, and what the checker held
it to. Given a run's grants and policies, it says whether the run would start (M30,
ADR-0035). It takes `--label` and `--clear` too, and lists what a module declares of
labels (fields, bounds, declassifications), the calls that send data out of the run, and
how each label stands at each place the grants allow: cleared, cleared in part, not
comparable as written, or not cleared, with the flag that would clear it. That is the
`labels` object of `wyrd.audit.v0`, present only where there is something to say; it
never changes the audit's verdict (M33, ADR-0042). Under a policy with flow rules it says
what each bears on: the labels it names that nothing declares, how it stands at each
place the grants allow (denied, denied but for what it excepts, not comparable as
written, or let go), and each call where the checker sees a label it denies arrive. Each
place in the labels section names the rules that deny the label there, and no `--clear`
is offered for a place a policy denies whole. In `wyrd.audit.v0` that is a `flow` object
on a flow rule's entry in `policies`, `denied_by` on a place, and the bearings
`refuses-flows` and `refuses-flows-when`, each present only with a flow rule (M34,
ADR-0043).

`wyrd lsp` serves an editor over the Language Server Protocol: `check`'s diagnostics as
the code changes, each repair as a quick fix, formatting, an outline, and hover, which
shows what a function may perform (M28.7, M28.8; ADR-0031, ADR-0032). Advice is shown as
a warning, with its repair as a quick fix (M33). `editors/vscode`
is a VS Code extension with no dependencies that connects all of it and highlights
Wyrd. A release carries it as a `.vsix`.

Everything is documented, and CI holds it so: rustdoc on every public item of every
crate (`missing_docs`, and `cargo doc` with warnings as errors, so a broken link
fails), docstrings and full type hints on the Python (ruff, pydoclint, and mypy in
strict mode), and JSDoc on the VS Code client with the types it states checked by
TypeScript. The Python SDK ships `py.typed`, so a type checker reads its hints.

### Reeve

An agent that works in a repository under a warrant a person approves (M18,
ADR-0015). A planner writes the plan from the request alone. The warrant is derived
from the plan's own signature. A preview shows every act before any is made, and an
approval binds the routine's content hashes. On this repository it opened six issues,
labelled them through a model, commented on them, and closed them, each exactly as
previewed (M18, M18.5). It reads a list to its last page, up to 10,000 entries, and
refuses a longer one rather than cut it short. It makes a GET again when GitHub could not
answer it, and never makes an act twice. A preview says what the plan returned, and
when that was an error (M28.9, ADR-0033; `returned` is new in `reeve.preview.v0`). A
plan keeps the library it was made with, so one made before this reads one page until
it is planned again.

### Measured

- **Learnability (G1)**, six times, with one model. In the sixth, cold, every one of
  87 WyrdBench repair tasks converged in the first round, and 11 of 12 authoring tasks
  reached the right answer within five rounds. Each published journal replays offline,
  with the toolchain that recorded it ([results](bench/results/README.md)).
- **Learnability across models, through gatecheck** (M31.7, ADR-0039): the 12 authoring
  tasks as a gatecheck suite, judged by G1's own code. Within five rounds, cold: Claude
  Opus 5.5 12/12, GPT-6.2 Sol 11/12, Gemini 3.8 Flash 10/12; with the card, all three
  12/12; a local 1.5B model, none. One run, $1.42, recorded with Kinescope; it replays
  offline with no key ([results](bench/gatecheck/README.md)).
- **Diagnostics with a repair (G9):** 88 of 88 across WyrdBench, gated in CI.
- **Native code:** 246 to 358 times the interpreter's speed on the integer core.
- **A durable step (G4):** 1.7 to 2.4 ms on one machine's disk.
- **The ledger (G3):** 0.020% of a run on Reeve's own workload, reading the real GitHub
  API ([results](crates/reeve/results/README.md)).
- **Structural checks (Phase 3's gate):** every row of the standard library, the
  prelude, has a signature and an effect class, and Reeve's libraries written in Wyrd
  are total. All 325 functions of the repository's 43 modules are total except four
  sites, each named (M30, ADR-0035).
- **Authority safety (G6):** a theorem on paper, every lemma citing the code and tests
  that hold it ([docs/authority-safety.md](docs/authority-safety.md)). It is not yet
  mechanized.

### Known limits

- Types are gradual, with no soundness claim.
- The journal and the ledger are tamper-evident, not signed.
- Erasure destroys a key file, and nothing shows that no copy of the key is left. Only
  payloads that carried a label when recorded are sealed.
- Labels follow explicit flows only: control flow carries none. The checker's advice at
  a bound sees only the labels a program declares and refuses nothing, so the check that
  holds is the run's, at each sink. Nothing checks that a declassification's reason
  holds.
- `wyrd fmt` moves a comment inside an expression or a declaration to the nearest
  line the canonical form has.
- Runs on one machine: no distribution, no fiber mode, no `weftd`.
- The roadmap's "What it is not" lists, milestone by milestone, the rest.

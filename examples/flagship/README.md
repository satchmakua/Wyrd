# The flagship demonstration

The design names one demonstration as what success looks like (§1.5): a change written
by a machine is **rejected** because it reaches for authority it was not given, is
**revised from the diagnostic**, is **accepted on the record** with who wrote it, **runs
recorded**, **replays** offline, and can be **explained** — for any output, what code ran,
who wrote it, what it observed, and under what authority.

This directory is that demonstration, small, on the interpreter. Run it:

```bash
cargo build --all
```

```bash
sh examples/flagship/flagship.sh
```

It copies the project to a temporary directory and runs the beats in
[`beats.txt`](beats.txt) in order, stopping if any exits other than as the demonstration
says. What it prints is [`transcript.txt`](transcript.txt), with the directory and the
two hashes that cover a time (the journal's head, the authorship store's) masked.
[`crates/wyrd-cli/tests/flagship.rs`](../../crates/wyrd-cli/tests/flagship.rs) runs the
same beats in CI and fails if they stop printing that transcript.

## What is here

| file | what it is |
|---|---|
| [`forecast.wy`](forecast.wy) | The module. `fetch_obs` is a hole; `main` reads a station's readings through it and writes a forecast. It takes one capability, an `Fs`. |
| [`ticket.md`](ticket.md) | The instruction the change is written against. It offers two ways to get the readings: the network, or a file. |
| [`patch-1.wy`](patch-1.wy) | The first change: it fetches from the network. |
| [`patch-2.wy`](patch-2.wy) | The second: it reads the file, through the `Fs` the routine was handed. |
| [`data/obs/PDX.txt`](data/obs/PDX.txt) | The readings. |

**The model's two turns are scripted.** They are the two patch files, and the principal
they are admitted under says so: `human:satchel/agent:patchbot/model:scripted@1`.
That keeps the demonstration offline and the same every time. A model doing this loop
for real — writing Wyrd, being refused, revising from the diagnostics — is what the
[learnability measurements](../../bench/results/README.md) record, three times, with
their journals.

## The beats

**Beat 1 — rejected.** The first change calls `net.get(…)`. The routine it fills was
handed an `Fs` and nothing else, and there is no ambient `net` to reach for:

```
✗ REJECTED  the module, patched, does not check; nothing was recorded or changed
error[W0207]: `net` is not defined
  --> 8:20
  repair: authority arrives as a value: add `net: Net` as a parameter of `fetch_obs`
```

Nothing changed: not the module, not the record.

**Beat 2 — revised, accepted, on the record.** The second change stays inside what the
routine was given. Admission checks it, says what it checked and what it did not, with
the change's obligations at their grades (`wyrd verify`), and records who wrote it, for
whom, and against which instruction:

```
✓ ACCEPTED  patch-2.wy into forecast.wy
  fn     fetch_obs            2ac719ba  replaces 6bc1e696
  checked:      names, effects, capabilities, handlers, grant contexts, stated types, exhaustiveness
  not checked:  unstated types, contracts (a type the change does not state is checked as it runs)
  obligations:  fetch_obs: structural: total; types gradual, 18 of 18 expressions typed; arithmetic: none stated; deep: none stated
  author:       model:scripted@1
  for:          agent:patchbot, for human:satchel
  instruction:  7c986438  (ticket.md)
```

**Beat 3 — run, recorded.** Nothing is granted by default, so the routine does not start
until its operator grants it the two directories. Then every interaction with the world
lands in a hash-chained journal.

**Beat 4 — replayed.** `wyrd journal verify` walks the chain, and `wyrd replay` runs the
routine again from the record alone — no files read, none written — to the same six
interactions, output, and result.

**Beat 5 — explained.** `wyrd why run.wyj --output out/forecast.txt` answers for the
forecast: the write that made it; the three definitions that ran before it, each with
its hash and its author — `fetch_obs` a patch by the model for the agent for the person,
against the instruction's hash; `main` and `assess` the person's — the one file it had
read, by hash; and the grant it acted under.

## A beat cannot be skipped

Each of these is a test in `flagship.rs`:

- **A change that was not repaired.** The rejected patch is rejected however often it is
  offered, the routine stays a hole, and a run stops at the hole and writes nothing.
- **A grant the operator did not give.** The first diagnostic can also be answered by
  taking the authority it names, up to the entry point. Admission accepts that — the
  authority is explicit now — and then the run does not start: `main` takes `net: Net`,
  this run was not granted `Net`, and the refusal names the flag,
  `--grant net=api.weather.gov`. Granted some other host instead, it starts and is
  stopped at the request, before anything is sent. Whether to give the grant is the
  operator's decision; the program cannot make it.
- **A journal that was edited.** Change the reading the routine saw, and `journal
  verify`, `replay`, and `why` each refuse the record at the line that no longer holds.

## What this is not

Measured against the design's target transcript (Appendix A), plainly:

- **The interpreter, not compiled code.** The same demonstration on compiled code is
  Phase 2's.
- **Structural checks only.** Admission checks names, effects, capabilities, handlers,
  grant contexts, and the types a change states. There is no solver and no property
  testing yet, so there are no arithmetic or deep obligations to report, and none is
  claimed.
- **The rejection is at the name, not at a grant comparison.** The target transcript
  rejects a patch for exceeding its caller's grant of a capability it holds. Here the
  patch reaches for a capability it was never handed, which is refused one step earlier,
  as an undefined name, with a repair that names the capability. Exceeding a grant that
  *is* held is refused when the program runs, by the broker — the second skipped beat.
- **No model in the run.** The routine reads a file. A `Model` capability, so that a
  routine's own model calls are brokered, recorded, and priced, is the next milestone
  after Phase 1; until then `wyrd why` has no model calls or costs to list.
- **Run-level, not value-level.** `wyrd why` lists everything that could have contributed
  to an output — an upper bound. Which of it did is a question about values, and needs
  data labels (Phase 4).
- **Authorship is the operator's word.** `--author` is recorded faithfully and not
  verified, and chains are bound by hashes, not signed.

What the run may reach, and why nothing in the program can widen it, is stated as a
theorem in [`docs/authority-safety.md`](../../docs/authority-safety.md).

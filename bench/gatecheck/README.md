# WyrdBench through gatecheck

Can models other than one write Wyrd? This folder asks that with the toolkit's own regression
gate, [gatecheck](https://github.com/satchmakua/gatecheck), recorded by
[Kinescope](https://pypi.org/project/kinescope/) so that a run replays offline. It is M31.7 of
the [roadmap](../../ROADMAP.md), and [ADR-0039](../../docs/adr/0039-wyrdbench-through-gatecheck.md)
has the reasons.

The suite is WyrdBench's twelve authoring tasks, each a module with holes (`= ???`) and a
specification. It runs twice: cold, where the model is told only that Wyrd is a language it
has not seen, and with the one-page [card](../learnability-card.md). A task converges when the
model's program checks, fills every hole, keeps every definition, and `main` returns what the
task expects, in a world that grants nothing. That is G1's rule, judged here by G1's own code.

## Results

One live run, on 2026-12-01: 96 trials (12 tasks, cold and with the card, on four models) in
36 minutes, for $1.42, plus $0.08 to calibrate first. Its recording replays offline, with no
key, to the same 96 trials in 23 seconds.

| Model | Provider | Cold: round 1 | Cold: within 3 | Cold: within 5 | Card: round 1 | Card: within 5 | Requests | Cost |
|---|---|---|---|---|---|---|---|---|
| `claude-opus-5-5` | Anthropic | 4/12 | 12/12 | 12/12 | 12/12 | 12/12 | 35 | $0.541 |
| `gemini-3.8-flash` | Google | 1/12 | 9/12 | 10/12 | 12/12 | 12/12 | 45 | $0.753 |
| `gpt-6.2-sol` | OpenAI | 3/12 | 11/12 | 11/12 | 10/12 | 12/12 | 38 | $0.128 |
| `qwen2.5:1.5b-instruct` | Ollama (local) | 0/12 | 0/12 | 0/12 | 0/12 | 0/12 | 120 | $0.000 |

- **With the card, every hosted model wrote every task.** Claude Opus 5.5 and Gemini 3.8
  Flash did all twelve in the first round; GPT-6.2 Sol did ten in the first and two in the
  second.
- **Cold, each hosted model wrote at least ten of the twelve within five rounds**, most of
  them in the second. Told only that Wyrd is a language it has not seen, a model's first
  program usually fails, and the compiler's diagnostics carry it the rest of the way.
- **Claude Opus 5.5, cold:** 4 in the first round and all 12 within three. G1's sixth run
  asked the same model the same twelve tasks through G1's own harness: 4 in the first round,
  10 within three, and 11 within five. That is one run each, and this harness hands back a
  reply's text where G1 hands back its thinking too.
- **Not written, cold:** Gemini on `freezing-sites` still called `.prepend` in its fifth
  round, which a list does not have, and on `collatz` its fifth reply held no program. GPT on
  `word-counts` wrote `var counts = [:]`, Swift's empty dictionary, all five rounds.
- **The local model, 1.5 billion parameters, wrote no program that parsed.** Its last rounds
  stopped at other languages' habits (W0104, 61 diagnostics) and at parse and lex errors
  (W0100, W0101, W0001). A model that small is below what this suite can tell apart, and a
  larger local model is a download this run did not make.
- **Gemini's cost is mostly thinking:** 173,085 output tokens cold, thinking included, which
  gatecheck's own count leaves out.

### What it found

Two diagnostics a model could not get past, for the next change to diagnostics (which goes
with a new G1 measurement, and a new recording here):

- `[:]`, an empty dictionary in Swift, gets W0101 "expected an expression", and the repair
  offered, removing the `:`, would make it an empty list. The compiler reads other languages'
  map literals as habits (W0104); this one should be read the same way, as `Map.new()`.
- `.prepend(x)` on a list gets W0208 with no repair. A list has `insert(0, x)` (on a `var`),
  and the habits table already maps `append` to `push`; it does not map `prepend` yet.

## How it holds to G1

- **The same words.** [`judge.wy`](judge.wy) holds G1's prompt and judging functions from
  [`bench/learnability.wy`](../learnability.wy), copied byte for byte, and a test fails when
  they differ. Every prompt a model sees is G1's, and so is every judgment: `wyrd.check`
  and `wyrd.run`, which grant nothing.
- **The same loop.** Up to five rounds, and at most 8000 output tokens a reply. The model's
  program is judged each round, and what is still wrong goes back as G1 says it.
- **The same budget rule.** No request starts if its worst case (its prompt at three
  characters a token, and the whole output allowance) could take the model past its budget.

What differs is how the models are reached, through gatecheck's providers. The assistant
turn handed back is the reply's text, where G1 hands back every content block, thinking
included. And no request names an effort, so each model runs at its own default; Claude Opus
5.5's is G1's `medium`.

## What a run is

- [`wyrdbench.py`](wyrdbench.py), the target. Each row of its `MODELS` is a function, so gatecheck
  names a model as `python:wyrdbench:claude_opus_5_5`. A trial's tokens and cost come from each
  response's own usage, read as it arrives, at the prices in `MODELS` (read 2026-11-30). That
  counts Gemini's thinking tokens, which gatecheck and Kinescope leave out.
- [`grade.py`](grade.py), gatecheck's `command` grader, which judges the model's last program
  again, apart from the trial.
- [`suites/`](suites), written by [`make_suites.py`](make_suites.py) from
  [`bench/learnability-tasks.json`](../learnability-tasks.json).
- [`runs/wyrdbench-1.zip`](runs/wyrdbench-1.zip), the Kinescope recording of every call, and
  [`results/`](results), gatecheck's report of the run (`wyrdbench-1.json`, `.md`, `.csv`, the
  transcripts, and the dashboard).
- [`redact_bundle.py`](redact_bundle.py), which wrote the committed recording from the one
  Kinescope made, without the response headers that name the paying accounts. Kinescope never
  keeps a key.

## Run it

From this folder, with gatecheck and Kinescope installed (`pip install "kinescope==0.0.4"
"gatecheck[record]==0.4.0"`) and `wyrd` on PATH or named by `WYRD`:

```
# Replay the recorded run: no key, no network, no cost.
gatecheck run --suites suites --config gatecheck.config.yaml --replay runs/wyrdbench-1.zip --out /tmp/replayed

# Record a new run. It spends money: set ANTHROPIC_API_KEY, GEMINI_API_KEY and OPENAI_API_KEY.
gatecheck run --suites suites --config gatecheck.config.yaml --record runs/wyrdbench-2.original.zip --out results --max-cost 4.50
python -I redact_bundle.py runs/wyrdbench-2.original.zip runs/wyrdbench-2.zip
python -I tally.py results/run-<stamp>.json
```

The target's tests, which replay the recording too: `python -m unittest discover -s tests`.

The run was recorded with gatecheck at commit 2800edab, the day before 0.4.0 was released
with the `command` grader. 0.4.0 replays the recording with no divergence, to the same
grades and output for all 96 trials.

A replay depends on the toolchain's diagnostics, as G1's journals do. A change to what the
compiler says makes it stop matching, and goes with a new recording, as it goes with a new
G1 measurement.

## What it is not

- G1. The six published measurements in [`bench/results`](../results) remain this repository's
  gate, and this suite makes no claim for it.
- More than a sample: one run of each model, at its default effort.
- A comparison of providers' best: each provider is represented by the model named here.

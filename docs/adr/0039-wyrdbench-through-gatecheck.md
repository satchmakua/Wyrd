# 39. WyrdBench through gatecheck

- **Status:** Accepted
- **Date:** 2026-12-01

## Context

G1, Wyrd's learnability gate, has been measured six times by `bench/learnability.wy`, a Wyrd
program only this repository runs, against one model. The toolkit Weft belongs to (ROADMAP,
"Weft in the toolkit") has its own regression gate, gatecheck, and its own record of a
model's calls, Kinescope. If Wyrd is to take part in that toolkit, its learnability should be
measurable the way the toolkit measures anything: as a gatecheck suite, graded by code, on any
model gatecheck reaches, and recorded so that it replays offline.

This record decides M31.7: how WyrdBench's twelve authoring tasks become that suite, how it
holds to G1, and what a run records.

## Decision

1. **A `python:` target, one row per model.** `bench/gatecheck/wyrdbench.py` holds MODELS, a
   table of rows (provider, model, prices, budget, request options), and each row is a
   function of the module, so a run names a model as `python:wyrdbench:claude_opus_5_5`.
   Adding a model is adding a row.
2. **The judge is G1's, in Wyrd.** `judge.wy` holds G1's five judging functions
   (`system_prompt`, `first_prompt`, `problems`, `code_in`, `without_tag`) copied byte for
   byte, and the two things G1's `run_trial` says inline. A test fails when either side
   changes. So every prompt a model sees here is G1's word for word, and every judgment is
   G1's: `wyrd.check` and `wyrd.run`, which grant nothing. The judge itself runs under a
   grant of one directory, to read the request it is given.
3. **The trial is G1's loop.** Up to five rounds and 8000 output tokens a reply. The model's
   program is judged each round, and what is still wrong goes back as G1 says it. No request
   starts whose worst case (its prompt at three characters a token, and the whole output
   allowance) could take the model past its budget.
4. **Each model is reached through gatecheck.** Its providers send the requests through its
   shared client, which retries and is recorded. Two things differ from G1, both
   forced by that path:
   - the assistant turn handed back is the reply's text, where G1 hands back every content
     block, thinking included;
   - no request names an effort, so each model runs at its own default (Claude Opus 5.5's
     is G1's `medium`).
   OpenAI's current models refuse `max_tokens`, the only output limit gatecheck's OpenAI
   adapter sends, so the target subclasses the adapter to send `max_completion_tokens`
   through the same HTTP layer.
5. **Costs come from each response's own usage.** A hook on gatecheck's shared client reads
   every model response as it arrives, so a trial's tokens and cost are what the provider
   reported, at prices kept in MODELS with the date they were read. That counts Gemini's
   thinking tokens, which gatecheck and Kinescope leave out, and prices models gatecheck's
   table does not list yet. A replayed response carries the same bytes, so the meter, the
   budget guard, and every trial come out the same.
6. **gatecheck's `command` grader passes a task** when the last program the model wrote
   converges by G1's rule, judged again by `grade.py` through the same judge, apart from what
   the trial concluded.
7. **The suites are written from WyrdBench's own.** `make_suites.py` writes `wyrd-cold` and
   `wyrd-card` from `bench/learnability-tasks.json`, and a test holds them to it.
8. **One live run, recorded.** `gatecheck run --record` keeps every call in a Kinescope
   bundle. A bundle as recorded names the paying accounts in its response headers (Anthropic's
   organization and workspace, OpenAI's organization and project), as G1's journals did, so
   `redact_bundle.py` writes a copy without them. That copy is committed, and the original
   stays local. The copy replays offline with no key to the same results, and the target's own
   tests replay it. CI installs gatecheck pinned to the commit the run was recorded with
   (2800edab: its `command` grader is not in a release yet) and Kinescope 0.0.4.
9. **The models:** Claude Opus 5.5 (G1's model), Gemini 3.8 Flash (Google's current Flash; the
   2.5 models are deprecated, and from 2026-12-01 Google sends their requests to other
   models), GPT-6.2 Sol (OpenAI's recommended balance of capability and cost), and Qwen 2.5
   1.5B on a local Ollama, the local model installed here.
   Each hosted model has its own prepaid key and a budget in MODELS; the run's total is
   capped with `--max-cost`.
10. **G1 stays G1.** The six published measurements remain this repository's gate. This
    suite stands beside them and makes no claim for the gate.

## Alternatives

- **Port the harness to Python with its prompts as strings.** The copy would drift from G1
  unseen. The judge in Wyrd reuses G1's own code, and a test holds it.
- **gatecheck's plain model ids**, with no target. gatecheck sends one prompt and grades one
  answer. A learnability trial is a conversation with the compiler, five rounds long.
- **gatecheck's own cost accounting.** It misses Gemini's thinking tokens and prices only the
  models its table lists, so a budget held to it would not hold.
- **Send OpenAI no output limit.** That is G1's cap given up, and spending a reply could run
  past what the budget guard assumes. Fixing gatecheck's adapter first is right too, but it
  is a change in gatecheck's repository; the subclass goes when a release sends the limit.
- **Commit the bundle as recorded.** It names the accounts. Rejected, as for G1's journals.

## Consequences

- The toolkit's gate can measure whether a model can write Wyrd, on any model gatecheck
  reaches, and its runs replay offline in CI with no key.
- The replay depends on the toolchain's diagnostics, as G1's journals do: a diagnostics change
  makes it stop matching, and goes with a new recording, as it goes with a new G1
  measurement.
- Three findings for the other tools: gatecheck's OpenAI adapter needs
  `max_completion_tokens`; gatecheck's and Kinescope's Gemini usage leaves out thinking
  tokens; and a Kinescope bundle keeps the response headers that name an account.
- One run of each model is a sample of one. The table reports it as that.
- Since 2026-12-02 CI and the README install gatecheck 0.4.0 from PyPI, the first release
  with the `command` grader, in place of the commit. It replays the recorded run with no
  divergence, and its types are the ones mypy reads.

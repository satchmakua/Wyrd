# Evidence another tool made, cited by hash

Two files from one live run of two other tools in the toolkit, kept byte for byte as they
were written:

- `gatecheck-run.json` is gatecheck's report of the `triage` suite (`suites/triage.yaml`):
  three issue-triage tasks graded by code, against `qwen2.5:1.5b-instruct` on a local Ollama.
  Two of the three passed. The third answered "Fourteen" where the grader wanted 42.
- `kinescope-run.zip` is the Kinescope bundle that recorded the same run's three model calls.
  gatecheck replays the run from it offline with no divergence and the same three answers.

They were made on 2026-11-30 with gatecheck 0.3.0 and Kinescope 0.0.4, on Python 3.11.9 and
Ollama 0.30.11, from a folder holding `suites/` and `gatecheck.config.yaml`:

```
gatecheck run --suites suites --config gatecheck.config.yaml \
    --models ollama:qwen2.5:1.5b-instruct --record runs/kinescope-run.zip --out results
```

The report here is that run's `results/run-20261130-174250.json`, renamed. The run needed no
key and no network past the machine, and cost nothing.

`cite.py` cites both from a Weft session. `wyrd journal verify --evidence` then hashes them
again:

```
python examples/evidence/cite.py
wyrd journal show out/evidence.wyj
wyrd journal verify out/evidence.wyj --evidence .
wyrd why out/evidence.wyj --output out/evidence.txt
```

`crates/wyrd-cli/tests/evidence.rs` and the Python SDK's tests cite them too.

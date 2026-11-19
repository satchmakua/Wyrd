# Learnability (G1), measured

Model `claude-opus-5-5` (answered by `claude-opus-5-5`), effort `medium`, up to 5 rounds per task, measured 2026-11-19 (UTC). A round is one program the model submits; round 1 is its first answer.

Suite `bench/learnability-tasks.json` (90 tasks), BLAKE3 `c595bc79b0fdba6423152b08af7d5025073d703c8c6f865a88c9174aff0c7aef`; card BLAKE3 `fd39c888bf1ad851fe276a63c08ef518986ec6d9db389eae17e0226a7bdeddf5`. The run's journal names the same bytes by the same hashes, and replaying it with the toolchain that recorded it reproduces this report: replay runs the harness again, and the compiler's answers are part of what it asks the model.

**G1:** met: 100.0% within five rounds, cold

| condition · tasks | attempted | within 1 | within 3 | within 5 | unfinished |
|---|---|---|---|---|---|
| cold · WyrdBench | 78 | 100.0% | 100.0% | 100.0% | 0 |
| cold · authoring | 12 | 25.0% | 91.6% | 100.0% | 0 |
| card · WyrdBench | 78 | 100.0% | 100.0% | 100.0% | 0 |
| card · authoring | 12 | 100.0% | 100.0% | 100.0% | 0 |

Tasks converged in each round, rounds 1 to 5:

- cold: 81 · 6 · 2 · 1 · 0
- card: 90 · 0 · 0 · 0 · 0

| category | cold | card |
|---|---|---|
| affinity | 2 / 2 | 2 / 2 |
| authoring | 12 / 12 | 12 / 12 |
| bindings | 5 / 5 | 5 / 5 |
| capabilities | 7 / 7 | 7 / 7 |
| control | 2 / 2 | 2 / 2 |
| effects | 5 / 5 | 5 / 5 |
| habits | 28 / 28 | 28 / 28 |
| resolution | 2 / 2 | 2 / 2 |
| runtime | 3 / 3 | 3 / 3 |
| syntax | 6 / 6 | 6 / 6 |
| types | 16 / 16 | 16 / 16 |
| values | 2 / 2 | 2 / 2 |

193 requests, 201484 input and 58903 output tokens, $1.98 of a $5.00 budget.
Answers cut off at the output limit (8000 tokens): 0.

The rules:

- A repair task converges when its program checks, keeps every definition it had, and makes none that had a body a hole; it may declare a hole for a definition it never had, or had only a signature for: the compiler's own repairs for an undefined name (W0207) and a missing body. A repair task that states what main returns is told that value, and also has main return it, in a world that grants nothing.
- An authoring task converges when its program checks, fills every hole, keeps every definition, and main returns the expected value in a world that grants nothing.
- Feedback is the compiler's diagnostics, each with its repair; a runtime error is sent as the runtime's diagnostic, with its repair where one can be named.
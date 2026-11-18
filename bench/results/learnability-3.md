# Learnability (G1), measured

Model `claude-opus-5-5` (answered by `claude-opus-5-5`), effort `medium`, up to 5 rounds per task, measured 2026-11-18 (UTC). A round is one program the model submits; round 1 is its first answer.

Suite `bench/learnability-tasks.json` (81 tasks), BLAKE3 `e5af3630e28c41e6561871cf567547b5ee51e499e40f573bd786e9ac891b60d3`; card BLAKE3 `fd39c888bf1ad851fe276a63c08ef518986ec6d9db389eae17e0226a7bdeddf5`. The run's journal names the same bytes by the same hashes, and replaying it with the toolchain that recorded it reproduces this report: replay runs the harness again, and the compiler's answers are part of what it asks the model.

**G1:** met: 100.0% within five rounds, cold

| condition · tasks | attempted | within 1 | within 3 | within 5 | unfinished |
|---|---|---|---|---|---|
| cold · WyrdBench | 69 | 100.0% | 100.0% | 100.0% | 0 |
| cold · authoring | 12 | 0.0% | 100.0% | 100.0% | 0 |
| card · WyrdBench | 69 | 100.0% | 100.0% | 100.0% | 0 |
| card · authoring | 12 | 100.0% | 100.0% | 100.0% | 0 |

Tasks converged in each round, rounds 1 to 5:

- cold: 69 · 10 · 2 · 0 · 0
- card: 81 · 0 · 0 · 0 · 0

| category | cold | card |
|---|---|---|
| affinity | 2 / 2 | 2 / 2 |
| authoring | 12 / 12 | 12 / 12 |
| bindings | 5 / 5 | 5 / 5 |
| capabilities | 6 / 6 | 6 / 6 |
| control | 1 / 1 | 1 / 1 |
| effects | 5 / 5 | 5 / 5 |
| habits | 24 / 24 | 24 / 24 |
| resolution | 2 / 2 | 2 / 2 |
| runtime | 2 / 2 | 2 / 2 |
| syntax | 5 / 5 | 5 / 5 |
| types | 15 / 15 | 15 / 15 |
| values | 2 / 2 | 2 / 2 |

176 requests, 183991 input and 53140 output tokens, $1.79 of a $5.00 budget.
Answers cut off at the output limit (8000 tokens): 0.

The rules:

- A repair task converges when its program checks, keeps every definition it had, and makes none that had a body a hole; it may declare a hole for a definition it never had, or had only a signature for: the compiler's own repairs for an undefined name (W0207) and a missing body. A repair task that states what main returns is told that value, and also has main return it, in a world that grants nothing.
- An authoring task converges when its program checks, fills every hole, keeps every definition, and main returns the expected value in a world that grants nothing.
- Feedback is the compiler's diagnostics, each with its repair; a runtime error is sent as the runtime's diagnostic, with its repair where one can be named.
# Learnability (G1), measured

Model `claude-opus-5-5` (answered by `claude-opus-5-5`), effort `medium`, up to 5 rounds per task, measured 2026-11-17 (UTC). A round is one program the model submits; round 1 is its first answer.

Suite `bench/learnability-tasks.json` (61 tasks), BLAKE3 `1c272df76ffad3bcefa0c74437f3347acd0cafb69c6de778789600c0b073cd8b`; card BLAKE3 `fd39c888bf1ad851fe276a63c08ef518986ec6d9db389eae17e0226a7bdeddf5`. The run's journal names the same bytes by the same hashes, and replaying it with the toolchain that recorded it reproduces this report: replay runs the harness again, and the compiler's answers are part of what it asks the model.

**G1:** met: 100.0% within five rounds, cold

| condition · tasks | attempted | within 1 | within 3 | within 5 | unfinished |
|---|---|---|---|---|---|
| cold · WyrdBench | 49 | 95.9% | 100.0% | 100.0% | 0 |
| cold · authoring | 12 | 0.0% | 75.0% | 100.0% | 0 |
| card · WyrdBench | 49 | 95.9% | 100.0% | 100.0% | 0 |
| card · authoring | 12 | 100.0% | 100.0% | 100.0% | 0 |

Tasks converged in each round, rounds 1 to 5:

- cold: 47 · 11 · 0 · 3 · 0
- card: 59 · 2 · 0 · 0 · 0

| category | cold | card |
|---|---|---|
| affinity | 2 / 2 | 2 / 2 |
| authoring | 12 / 12 | 12 / 12 |
| bindings | 5 / 5 | 5 / 5 |
| capabilities | 5 / 5 | 5 / 5 |
| control | 1 / 1 | 1 / 1 |
| effects | 5 / 5 | 5 / 5 |
| habits | 19 / 19 | 19 / 19 |
| resolution | 2 / 2 | 2 / 2 |
| runtime | 3 / 3 | 3 / 3 |
| syntax | 5 / 5 | 5 / 5 |
| values | 2 / 2 | 2 / 2 |

144 requests, 159526 input and 49585 output tokens, $1.62 of a $5.00 budget.
Answers cut off at the output limit (8000 tokens): 0.

The rules:

- A repair task converges when its program checks, keeps every definition it had, and makes none of them a hole; it may declare a hole for a definition it never had, the compiler's own repair for an undefined name (W0207). A repair task whose fault shows only when it runs also has main return the expected value.
- An authoring task converges when its program checks, fills every hole, keeps every definition, and main returns the expected value in a world that grants nothing.
- Feedback is the compiler's diagnostics, each with its repair; a runtime error is sent as the runtime's diagnostic, with its repair where one can be named.
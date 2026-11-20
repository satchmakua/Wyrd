# Learnability (G1), measured

Model `claude-opus-5-5` (answered by `claude-opus-5-5`), effort `medium`, up to 5 rounds per task, measured 2026-11-20 (UTC). A round is one program the model submits; round 1 is its first answer.

Suite `bench/learnability-tasks.json` (94 tasks), BLAKE3 `9c41b7a6ed33b73d0513a06d26a8a8f88e10616c79468e5898705b67807ea147`; card BLAKE3 `9165fe43de7a0f6dd9f2fd8de2038fc1d57ab2c2a40743a96ac4ebacb93d0856`. The run's journal names the same bytes by the same hashes, and replaying it with the toolchain that recorded it reproduces this report: replay runs the harness again, and the compiler's answers are part of what it asks the model.

**G1:** met: 100.0% within five rounds, cold

| condition · tasks | attempted | within 1 | within 3 | within 5 | unfinished |
|---|---|---|---|---|---|
| cold · WyrdBench | 82 | 100.0% | 100.0% | 100.0% | 0 |
| cold · authoring | 12 | 33.3% | 91.6% | 100.0% | 0 |
| card · WyrdBench | 82 | 100.0% | 100.0% | 100.0% | 0 |
| card · authoring | 12 | 100.0% | 100.0% | 100.0% | 0 |

Tasks converged in each round, rounds 1 to 5:

- cold: 86 · 6 · 1 · 1 · 0
- card: 94 · 0 · 0 · 0 · 0

| category | cold | card |
|---|---|---|
| affinity | 2 / 2 | 2 / 2 |
| authoring | 12 / 12 | 12 / 12 |
| bindings | 5 / 5 | 5 / 5 |
| capabilities | 8 / 8 | 8 / 8 |
| control | 5 / 5 | 5 / 5 |
| effects | 5 / 5 | 5 / 5 |
| habits | 28 / 28 | 28 / 28 |
| resolution | 2 / 2 | 2 / 2 |
| runtime | 3 / 3 | 3 / 3 |
| syntax | 6 / 6 | 6 / 6 |
| types | 16 / 16 | 16 / 16 |
| values | 2 / 2 | 2 / 2 |

199 requests, 227648 input and 58117 output tokens, $2.07 of a $4.00 budget.
Answers cut off at the output limit (8000 tokens): 0.

The rules:

- A repair task converges when its program checks, keeps every definition it had, and makes none that had a body a hole; it may declare a hole for a definition it never had, or had only a signature for: the compiler's own repairs for an undefined name (W0207) and a missing body. A repair task that states what main returns is told that value, and also has main return it, in a world that grants nothing.
- An authoring task converges when its program checks, fills every hole, keeps every definition, and main returns the expected value in a world that grants nothing.
- Feedback is the compiler's diagnostics, each with its repair; a runtime error is sent as the runtime's diagnostic, with its repair where one can be named.
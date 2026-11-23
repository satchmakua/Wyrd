# Learnability (G1), measured

Model `claude-opus-5-5` (answered by `claude-opus-5-5`), effort `medium`, up to 5 rounds per task, measured 2026-11-23 (UTC). A round is one program the model submits; round 1 is its first answer.

Suite `bench/learnability-tasks.json` (99 tasks), BLAKE3 `afa86d7d6ef6abf566a9dbce7735cf503a1f63b2a5f45152a61c283616c71b2b`; card BLAKE3 `8893b0353e065797b8aa7ce04618f4c42339dbdddec7a0a52bd77ba056152dd9`. The run's journal names the same bytes by the same hashes, and replaying it with the toolchain that recorded it reproduces this report: replay runs the harness again, and the compiler's answers are part of what it asks the model.

**G1:** met: 100.0% within five rounds, cold

| condition · tasks | attempted | within 1 | within 3 | within 5 | unfinished |
|---|---|---|---|---|---|
| cold · WyrdBench | 87 | 100.0% | 100.0% | 100.0% | 0 |
| cold · authoring | 12 | 33.3% | 83.3% | 91.6% | 0 |
| card · WyrdBench | 87 | 100.0% | 100.0% | 100.0% | 0 |
| card · authoring | 12 | 100.0% | 100.0% | 100.0% | 0 |

Tasks converged in each round, rounds 1 to 5:

- cold: 91 · 5 · 1 · 1 · 0
- card: 99 · 0 · 0 · 0 · 0

| category | cold | card |
|---|---|---|
| affinity | 2 / 2 | 2 / 2 |
| authoring | 11 / 12 | 12 / 12 |
| bindings | 5 / 5 | 5 / 5 |
| capabilities | 8 / 8 | 8 / 8 |
| control | 5 / 5 | 5 / 5 |
| effects | 5 / 5 | 5 / 5 |
| habits | 29 / 29 | 29 / 29 |
| matches | 3 / 3 | 3 / 3 |
| resolution | 2 / 2 | 2 / 2 |
| runtime | 3 / 3 | 3 / 3 |
| syntax | 6 / 6 | 6 / 6 |
| types | 17 / 17 | 17 / 17 |
| values | 2 / 2 | 2 / 2 |

212 requests, 259023 input and 63477 output tokens, $2.30 of a $4.00 budget.
Answers cut off at the output limit (8000 tokens): 0.

The rules:

- A repair task converges when its program checks, keeps every definition it had, and makes none that had a body a hole; it may declare a hole for a definition it never had, or had only a signature for: the compiler's own repairs for an undefined name (W0207) and a missing body; and it may leave a hole (`???`) as the arm for a case a `match` lacked: the compiler's own repair for a missing case (W0221). A repair task that states what main returns is told that value, and also has main return it, in a world that grants nothing.
- An authoring task converges when its program checks, fills every hole, keeps every definition, and main returns the expected value in a world that grants nothing.
- Feedback is the compiler's diagnostics, each with its repair; a runtime error is sent as the runtime's diagnostic, with its repair where one can be named.
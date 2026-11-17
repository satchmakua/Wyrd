# Learnability (G1), measured

Model `claude-opus-5-5` (answered by `claude-opus-5-5`), effort `medium`, up to 5 rounds per task, measured 2026-11-17 (UTC). A round is one program the model submits; round 1 is its first answer.

Suite `bench/learnability-tasks.json` (50 tasks), BLAKE3 `115a7519bb1006541924bbaa26280b72ee638aff49b8986649b2880fb747852d`; card BLAKE3 `fd39c888bf1ad851fe276a63c08ef518986ec6d9db389eae17e0226a7bdeddf5`. The run's journal names the same bytes by the same hashes, and replaying it reproduces this report.

**G1:** met: 100.0% within five rounds, cold

| condition · tasks | attempted | within 1 | within 3 | within 5 | unfinished |
|---|---|---|---|---|---|
| cold · WyrdBench | 38 | 92.1% | 100.0% | 100.0% | 0 |
| cold · authoring | 12 | 8.3% | 66.6% | 83.3% | 0 |
| card · WyrdBench | 38 | 92.1% | 100.0% | 100.0% | 0 |
| card · authoring | 12 | 100.0% | 100.0% | 100.0% | 0 |

Tasks converged in each round, rounds 1 to 5:

- cold: 36 · 6 · 4 · 1 · 1
- card: 47 · 2 · 1 · 0 · 0

| category | cold | card |
|---|---|---|
| affinity | 2 / 2 | 2 / 2 |
| authoring | 10 / 12 | 12 / 12 |
| bindings | 5 / 5 | 5 / 5 |
| capabilities | 5 / 5 | 5 / 5 |
| control | 1 / 1 | 1 / 1 |
| effects | 4 / 4 | 4 / 4 |
| habits | 14 / 14 | 14 / 14 |
| resolution | 2 / 2 | 2 / 2 |
| syntax | 5 / 5 | 5 / 5 |

133 requests, 159353 input and 48748 output tokens, $1.61 of a $19.50 budget.
Answers cut off at the output limit (8000 tokens): 0.
# Eval run -- 20261201-194735

| suite | model | tasks | passed | pass_rate | pass_rate_lo | pass_rate_hi | mean_judge | prompt_tokens | completion_tokens | cost_usd | judge_cost_usd | p50_latency_s | p95_latency_s |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| wyrd-card | python:wyrdbench:claude_opus_5_5 | 12 | 12 | 1.0 | 0.7575 | 1.0 | None | 21712 | 4456 | 0.175968 | 0 | 4.046 | 5.541 |
| wyrd-card | python:wyrdbench:gemini_3_8_flash | 12 | 12 | 1.0 | 0.7575 | 1.0 | None | 15894 | 19992 | 0.086891 | 0 | 11.213 | 25.104 |
| wyrd-card | python:wyrdbench:gpt_6_2_sol | 12 | 12 | 1.0 | 0.7575 | 1.0 | None | 18196 | 1947 | 0.055862 | 0 | 2.897 | 21.389 |
| wyrd-card | python:wyrdbench:qwen2_5_1_5b | 12 | 0 | 0.0 | 0.0 | 0.2425 | None | 189406 | 6865 | 0.0 | 0 | 4.329 | 12.543 |
| wyrd-cold | python:wyrdbench:claude_opus_5_5 | 12 | 12 | 1.0 | 0.7575 | 1.0 | None | 17333 | 14775 | 0.364832 | 0 | 10.889 | 21.574 |
| wyrd-cold | python:wyrdbench:gemini_3_8_flash | 12 | 10 | 0.8333 | 0.552 | 0.953 | None | 23156 | 173085 | 0.666437 | 0 | 86.463 | 265.539 |
| wyrd-cold | python:wyrdbench:gpt_6_2_sol | 12 | 11 | 0.9167 | 0.6461 | 0.9851 | None | 13743 | 4502 | 0.072506 | 0 | 6.652 | 18.157 |
| wyrd-cold | python:wyrdbench:qwen2_5_1_5b | 12 | 0 | 0.0 | 0.0 | 0.2425 | None | 137992 | 8155 | 0.0 | 0 | 3.503 | 8.193 |

## Failures

### wyrd-card :: sum-of-squares :: python:wyrdbench:qwen2_5_1_5b
- prompt: {"task": "sum-of-squares", "condition": "card"}
- output: {"task": "sum-of-squares", "condition": "card", "model": "ollama:qwen2.5:1.5b-instruct", "status": "exhausted", "rounds": 0, "attempts": 5, "requests": 5, "input_tokens": 10940, "output_tokens": 370, ...
- failed `command`: exit 1: The compiler's diagnostics: W0104 a Wyrd statement ends at the end of its line: there is no `;`; W0104 a Wyrd statement ends at the end of its line: there is no `;`; W0104 a Wyrd statement ends at the end of its line: there is no `;`

### wyrd-card :: word-counts :: python:wyrdbench:qwen2_5_1_5b
- prompt: {"task": "word-counts", "condition": "card"}
- output: {"task": "word-counts", "condition": "card", "model": "ollama:qwen2.5:1.5b-instruct", "status": "exhausted", "rounds": 0, "attempts": 5, "requests": 5, "input_tokens": 15115, "output_tokens": 580, "co...
- failed `command`: exit 1: The compiler's diagnostics: W0104 a Wyrd statement ends at the end of its line: there is no `;`; W0100 expected `=`; W0104 a Wyrd statement ends at the end of its line: there is no `;`

### wyrd-card :: safe-divide :: python:wyrdbench:qwen2_5_1_5b
- prompt: {"task": "safe-divide", "condition": "card"}
- output: {"task": "safe-divide", "condition": "card", "model": "ollama:qwen2.5:1.5b-instruct", "status": "exhausted", "rounds": 0, "attempts": 5, "requests": 5, "input_tokens": 17051, "output_tokens": 507, "co...
- failed `command`: exit 1: The compiler's diagnostics: W0100 expected `{`; W0101 expected an expression; W0104 a Wyrd statement ends at the end of its line: there is no `;`

### wyrd-card :: first-negative :: python:wyrdbench:qwen2_5_1_5b
- prompt: {"task": "first-negative", "condition": "card"}
- output: {"task": "first-negative", "condition": "card", "model": "ollama:qwen2.5:1.5b-instruct", "status": "exhausted", "rounds": 0, "attempts": 5, "requests": 5, "input_tokens": 11205, "output_tokens": 450, ...
- failed `command`: exit 1: The compiler's diagnostics: W0104 a Wyrd statement ends at the end of its line: there is no `;`; W0104 a Wyrd statement ends at the end of its line: there is no `;`; W0104 a Wyrd statement ends at the end of its line: there is no `;`

### wyrd-card :: countdown :: python:wyrdbench:qwen2_5_1_5b
- prompt: {"task": "countdown", "condition": "card"}
- output: {"task": "countdown", "condition": "card", "model": "ollama:qwen2.5:1.5b-instruct", "status": "exhausted", "rounds": 0, "attempts": 5, "requests": 5, "input_tokens": 13902, "output_tokens": 355, "cost...
- failed `command`: exit 1: The compiler's diagnostics: W0104 a Wyrd statement ends at the end of its line: there is no `;`; W0100 expected `)`; W0101 expected an expression

### wyrd-card :: fixed-dice :: python:wyrdbench:qwen2_5_1_5b
- prompt: {"task": "fixed-dice", "condition": "card"}
- output: {"task": "fixed-dice", "condition": "card", "model": "ollama:qwen2.5:1.5b-instruct", "status": "exhausted", "rounds": 0, "attempts": 5, "requests": 5, "input_tokens": 10248, "output_tokens": 367, "cos...
- failed `command`: exit 1: The compiler's diagnostics: W0104 a Wyrd statement ends at the end of its line: there is no `;`

### wyrd-card :: freezing-sites :: python:wyrdbench:qwen2_5_1_5b
- prompt: {"task": "freezing-sites", "condition": "card"}
- output: {"task": "freezing-sites", "condition": "card", "model": "ollama:qwen2.5:1.5b-instruct", "status": "exhausted", "rounds": 0, "attempts": 5, "requests": 5, "input_tokens": 14938, "output_tokens": 688, ...
- failed `command`: exit 1: The compiler's diagnostics: W0101 expected a top-level item (use / struct / enum / trait / fn); W0100 expected `)`; W0100 expected `->`

### wyrd-card :: inventory :: python:wyrdbench:qwen2_5_1_5b
- prompt: {"task": "inventory", "condition": "card"}
- output: {"task": "inventory", "condition": "card", "model": "ollama:qwen2.5:1.5b-instruct", "status": "exhausted", "rounds": 0, "attempts": 5, "requests": 5, "input_tokens": 9418, "output_tokens": 635, "cost_...
- failed `command`: exit 1: The compiler's diagnostics: W0100 expected `???`; W0101 expected a top-level item (use / struct / enum / trait / fn)

### wyrd-card :: farthest-point :: python:wyrdbench:qwen2_5_1_5b
- prompt: {"task": "farthest-point", "condition": "card"}
- output: {"task": "farthest-point", "condition": "card", "model": "ollama:qwen2.5:1.5b-instruct", "status": "exhausted", "rounds": 0, "attempts": 5, "requests": 5, "input_tokens": 35805, "output_tokens": 1010,...
- failed `command`: exit 1: The compiler's diagnostics: W0104 a Wyrd statement ends at the end of its line: there is no `;`; W0104 a Wyrd statement ends at the end of its line: there is no `;`; W0104 a Wyrd statement ends at the end of its line: there is no `;`

### wyrd-card :: shape-areas :: python:wyrdbench:qwen2_5_1_5b
- prompt: {"task": "shape-areas", "condition": "card"}
- output: {"task": "shape-areas", "condition": "card", "model": "ollama:qwen2.5:1.5b-instruct", "status": "exhausted", "rounds": 0, "attempts": 5, "requests": 5, "input_tokens": 14824, "output_tokens": 723, "co...
- failed `command`: exit 1: The compiler's diagnostics: W0100 expected `)`; W0100 expected a body: `{ � }`, or `= ???` for a function that is not written yet; W0101 expected a top-level item (use / struct / enum / trait / fn)

### wyrd-card :: collatz :: python:wyrdbench:qwen2_5_1_5b
- prompt: {"task": "collatz", "condition": "card"}
- output: {"task": "collatz", "condition": "card", "model": "ollama:qwen2.5:1.5b-instruct", "status": "exhausted", "rounds": 0, "attempts": 5, "requests": 5, "input_tokens": 16340, "output_tokens": 490, "cost_u...
- failed `command`: exit 1: The compiler's diagnostics: W0104 a Wyrd statement ends at the end of its line: there is no `;`; W0101 expected an expression; W0104 a Wyrd statement ends at the end of its line: there is no `;`

### wyrd-card :: fizzbuzz :: python:wyrdbench:qwen2_5_1_5b
- prompt: {"task": "fizzbuzz", "condition": "card"}
- output: {"task": "fizzbuzz", "condition": "card", "model": "ollama:qwen2.5:1.5b-instruct", "status": "exhausted", "rounds": 0, "attempts": 5, "requests": 5, "input_tokens": 19620, "output_tokens": 690, "cost_...
- failed `command`: exit 1: The compiler's diagnostics: W0104 Wyrd writes a mutable binding as `var`, not `let mut`; W0207 `String` is not defined; W0104 a Wyrd statement ends at the end of its line: there is no `;`

### wyrd-cold :: freezing-sites :: python:wyrdbench:gemini_3_8_flash
- prompt: {"task": "freezing-sites", "condition": "cold"}
- output: {"task": "freezing-sites", "condition": "cold", "model": "gemini:gemini-3.8-flash", "status": "exhausted", "rounds": 0, "attempts": 5, "requests": 5, "input_tokens": 4387, "output_tokens": 34787, "cos...
- failed `command`: exit 1: The compiler's diagnostics: W0208 `.prepend` is not a method of List

### wyrd-cold :: collatz :: python:wyrdbench:gemini_3_8_flash
- prompt: {"task": "collatz", "condition": "cold"}
- output: {"task": "collatz", "condition": "cold", "model": "gemini:gemini-3.8-flash", "status": "exhausted", "rounds": 0, "attempts": 5, "requests": 5, "input_tokens": 5142, "output_tokens": 27354, "cost_usd":...
- failed `command`: exit 1: The compiler's diagnostics: W0208 `.concat` is not a method of List[Int]; W0208 `.concat` is not a method of List[Int]

### wyrd-cold :: word-counts :: python:wyrdbench:gpt_6_2_sol
- prompt: {"task": "word-counts", "condition": "cold"}
- output: {"task": "word-counts", "condition": "cold", "model": "openai:gpt-6.2-sol", "status": "exhausted", "rounds": 0, "attempts": 5, "requests": 5, "input_tokens": 5691, "output_tokens": 1065, "cost_usd": 0...
- failed `command`: exit 1: The compiler's diagnostics: W0101 expected an expression

### wyrd-cold :: sum-of-squares :: python:wyrdbench:qwen2_5_1_5b
- prompt: {"task": "sum-of-squares", "condition": "cold"}
- output: {"task": "sum-of-squares", "condition": "cold", "model": "ollama:qwen2.5:1.5b-instruct", "status": "exhausted", "rounds": 0, "attempts": 5, "requests": 5, "input_tokens": 4434, "output_tokens": 746, "...
- failed `command`: exit 1: The compiler's diagnostics: W0101 expected an expression; W0101 expected a top-level item (use / struct / enum / trait / fn)

### wyrd-cold :: word-counts :: python:wyrdbench:qwen2_5_1_5b
- prompt: {"task": "word-counts", "condition": "cold"}
- output: {"task": "word-counts", "condition": "cold", "model": "ollama:qwen2.5:1.5b-instruct", "status": "exhausted", "rounds": 0, "attempts": 5, "requests": 5, "input_tokens": 5647, "output_tokens": 361, "cos...
- failed `command`: exit 1: The compiler's diagnostics: W0100 expected `)`; W0104 a Rust closure: Wyrd writes a function literal as `fn(x) { � }`; W0101 expected a top-level item (use / struct / enum / trait / fn)

### wyrd-cold :: safe-divide :: python:wyrdbench:qwen2_5_1_5b
- prompt: {"task": "safe-divide", "condition": "cold"}
- output: {"task": "safe-divide", "condition": "cold", "model": "ollama:qwen2.5:1.5b-instruct", "status": "exhausted", "rounds": 0, "attempts": 5, "requests": 5, "input_tokens": 11007, "output_tokens": 477, "co...
- failed `command`: exit 1: The compiler's diagnostics: W0100 expected `{`; W0101 expected an expression; W0100 expected `{`

### wyrd-cold :: first-negative :: python:wyrdbench:qwen2_5_1_5b
- prompt: {"task": "first-negative", "condition": "cold"}
- output: {"task": "first-negative", "condition": "cold", "model": "ollama:qwen2.5:1.5b-instruct", "status": "exhausted", "rounds": 0, "attempts": 5, "requests": 5, "input_tokens": 8662, "output_tokens": 688, "...
- failed `command`: exit 1: The compiler's diagnostics: W0104 `var` is already mutable; `mut` is not needed; W0104 a Wyrd statement ends at the end of its line: there is no `;`; W0218 `xs` is a `List`, which has no field `items`

### wyrd-cold :: countdown :: python:wyrdbench:qwen2_5_1_5b
- prompt: {"task": "countdown", "condition": "cold"}
- output: {"task": "countdown", "condition": "cold", "model": "ollama:qwen2.5:1.5b-instruct", "status": "exhausted", "rounds": 0, "attempts": 5, "requests": 5, "input_tokens": 5344, "output_tokens": 335, "cost_...
- failed `command`: exit 1: The compiler's diagnostics: W0101 expected a top-level item (use / struct / enum / trait / fn)

### wyrd-cold :: fixed-dice :: python:wyrdbench:qwen2_5_1_5b
- prompt: {"task": "fixed-dice", "condition": "cold"}
- output: {"task": "fixed-dice", "condition": "cold", "model": "ollama:qwen2.5:1.5b-instruct", "status": "exhausted", "rounds": 0, "attempts": 5, "requests": 5, "input_tokens": 30942, "output_tokens": 795, "cos...
- failed `command`: exit 1: The compiler's diagnostics: W0100 expected an identifier; W0104 a Wyrd statement ends at the end of its line: there is no `;`; W0100 expected an identifier

### wyrd-cold :: freezing-sites :: python:wyrdbench:qwen2_5_1_5b
- prompt: {"task": "freezing-sites", "condition": "cold"}
- output: {"task": "freezing-sites", "condition": "cold", "model": "ollama:qwen2.5:1.5b-instruct", "status": "exhausted", "rounds": 0, "attempts": 5, "requests": 5, "input_tokens": 14962, "output_tokens": 948, ...
- failed `command`: exit 1: The compiler's diagnostics: W0100 expected `]`; W0101 expected a top-level item (use / struct / enum / trait / fn); W0100 expected `{`

### wyrd-cold :: inventory :: python:wyrdbench:qwen2_5_1_5b
- prompt: {"task": "inventory", "condition": "cold"}
- output: {"task": "inventory", "condition": "cold", "model": "ollama:qwen2.5:1.5b-instruct", "status": "exhausted", "rounds": 0, "attempts": 5, "requests": 5, "input_tokens": 10727, "output_tokens": 435, "cost...
- failed `command`: exit 1: The compiler's diagnostics: W0104 a Rust closure: Wyrd writes a function literal as `fn(x) { � }`; W0100 expected `)`; W0100 expected `)`

### wyrd-cold :: farthest-point :: python:wyrdbench:qwen2_5_1_5b
- prompt: {"task": "farthest-point", "condition": "cold"}
- output: {"task": "farthest-point", "condition": "cold", "model": "ollama:qwen2.5:1.5b-instruct", "status": "exhausted", "rounds": 0, "attempts": 5, "requests": 5, "input_tokens": 10245, "output_tokens": 660, ...
- failed `command`: exit 1: The compiler's diagnostics: W0104 Wyrd writes a mutable binding as `var`, not `let mut`; W0104 Wyrd has no indexing: `get` gives `Some(item)` or `None`, and `unwrap` takes the item out; W0104 a Wyrd statement ends at the end of its line: there is no `;`

### wyrd-cold :: shape-areas :: python:wyrdbench:qwen2_5_1_5b
- prompt: {"task": "shape-areas", "condition": "cold"}
- output: {"task": "shape-areas", "condition": "cold", "model": "ollama:qwen2.5:1.5b-instruct", "status": "exhausted", "rounds": 0, "attempts": 5, "requests": 5, "input_tokens": 5740, "output_tokens": 475, "cos...
- failed `command`: exit 1: The compiler's diagnostics: W0001 unexpected character '\\'; W0100 expected `???`; W0101 expected a top-level item (use / struct / enum / trait / fn)

### wyrd-cold :: collatz :: python:wyrdbench:qwen2_5_1_5b
- prompt: {"task": "collatz", "condition": "cold"}
- output: {"task": "collatz", "condition": "cold", "model": "ollama:qwen2.5:1.5b-instruct", "status": "exhausted", "rounds": 0, "attempts": 5, "requests": 5, "input_tokens": 9100, "output_tokens": 1316, "cost_u...
- failed `command`: exit 1: The compiler's diagnostics: W0104 a Wyrd statement ends at the end of its line: there is no `;`; W0101 expected an expression; W0104 a Wyrd statement ends at the end of its line: there is no `;`

### wyrd-cold :: fizzbuzz :: python:wyrdbench:qwen2_5_1_5b
- prompt: {"task": "fizzbuzz", "condition": "cold"}
- output: {"task": "fizzbuzz", "condition": "cold", "model": "ollama:qwen2.5:1.5b-instruct", "status": "exhausted", "rounds": 0, "attempts": 5, "requests": 5, "input_tokens": 21182, "output_tokens": 919, "cost_...
- failed `command`: exit 1: The compiler's diagnostics: W0001 unexpected character '\''; W0001 unexpected character '\''; W0001 unexpected character '\''

# Learnability (G1): the first measurement

Measured on 2026-11-17 (UTC) by [`bench/learnability.wy`](../learnability.wy), with
`claude-opus-5-5` at effort `medium`. The harness's own report is
[`learnability.md`](learnability.md), with every trial in
[`learnability.json`](learnability.json) (schema `wyrd.learnability.v0`). The suite is
[`learnability-tasks.json`](../learnability-tasks.json) (BLAKE3 `115a7519…852d`) and the
card [`learnability-card.md`](../learnability-card.md) (BLAKE3 `fd39c888…ddf5`).

## The verdict

**G1 is met.** The gate (§18) asks that at least 80% of WyrdBench tasks reach a program
that checks within five rounds of the compiler's diagnostics, with nothing else to go
on. All 38 did — 35 with the first program the model wrote, 3 with the second.

| condition · tasks | first round | within 3 | within 5 |
|---|---|---|---|
| cold · WyrdBench (38) | 35 | 38 | **38** |
| cold · authoring (12) | 1 | 8 | 10 |
| card · WyrdBench (38) | 35 | 38 | 38 |
| card · authoring (12) | 12 | 12 | 12 |

*Cold* is the task and the compiler's diagnostics only; *card* adds a one-page
description of Wyrd to the system prompt. A WyrdBench task is a broken program to make
check. An authoring task is a module with holes to fill from a specification, and
converges only when `main` returns the expected value.

The run took 133 requests in 9.6 minutes: 159,353 input and 48,748 output tokens, $1.61.
Every request was answered the first time it was sent, and none reached the 8,000-token
output limit.

## What the number says, and what it does not

- **One model, one run.** Each task ran once per condition, so there is no spread to
  report; another model, another effort, or another day may differ.
- **WyrdBench is near its ceiling for this model.** Its tasks are short programs with
  one defect each, and 35 of 38 converge first time in either condition. That shows the
  diagnostics are enough to repair Wyrd; it cannot tell a good surface from a better one.
  A harder suite — several defects, longer programs — would.
- **Converging is checking, not behaving.** A repair converges when its program checks,
  keeps every definition by name, and adds no hole; nothing compares what it does with
  what the broken program meant. So every converged repair was read against its
  original. Each makes the change its defect calls for: a widened effect row, a threaded
  `Fs` or `Net`, `let` made `var`, a nested `fn` made a literal. Where there was nothing
  to keep, the model supplied the least it could: `break-outside-loop` deletes the stray
  `break`, as the compiler's repair says; `missing-close-paren` and
  `unterminated-string` call a `g` that was never defined — the checker reports it only
  once the program parses, hence their second round — and the model gave it an empty
  body; `missing-fn-body` got `{ 0 }`.
- **Writing new code is where the cost is.** Authoring tasks do check behavior. Cold,
  the first program was right once in twelve: the model reached for other languages'
  forms — `=>`, `let mut`, annotated function literals, misnamed methods. The
  diagnostics carried it most of the way (ten of twelve within five rounds), and the card
  all the way (twelve of twelve, first time). Wyrd is learnable from its compiler, and
  quickly from a page. It is not guessable.

## What failed, and what it points at

- **`word-counts`**, cold, five rounds: `counts = counts.set(word, n)`. On a `var` map,
  `set` changes it in place and returns nothing, so the assignment left `counts` as `()`
  and the next `get_or` failed at run time. A runtime error carries no repair yet — the
  repair law (§6.3) asks for one — so each round said only that.
- **`inventory`**, cold, five rounds: `items.get(k).to_str()` printed `Some(10)`. `get`
  returns an `Option`, and turning one into text is never refused, so the program ran and
  printed the wrong thing.
- **The harness cost three rounds.** A repair may not add a hole, but the compiler's
  repair for an undefined name is to declare one (`W0207`). The model took that repair,
  was refused, and next gave the definition a stub body instead (`undefined-helper` in
  both conditions, `missing-fn-body` with the card). Allowing a new hole for a definition
  the program never had would remove those rounds; it would not change the verdict.

In the order of what they cost here, the next learnability work is a repair on every
runtime error; a static catch, with its repair, for `x = x.set(…)` and for an `Option`
turned into text; and a targeted repair for an annotated function literal, whose parse
errors cascade.

## Check it

[`learnability.public.wyj`](learnability.public.wyj) is the run's journal. Replaying it
reproduces the report exactly — every request, every answer, every check — with no key,
no network, and no cost:

```bash
wyrd journal verify bench/results/learnability.public.wyj
wyrd replay bench/results/learnability.public.wyj
```

It is derived from the recording, and says so: `wyrd journal redact` left out the two
response headers in which the model service names the account that made each request
(`anthropic-organization-id`, `anthropic-workspace-id`), and linked the chain again.
Replay answers with a response and never compares one, so the copy replays exactly as
the recording does. The recording's head is
`a8e2c945705fe047379ce427319da634b684d7831d78f88e65bc1746cf818c69`; the copy's is
`c780220dae61a522deb6629c43e652ab8e07d10bc0ff7f6575ad6f2c4ea5c734`. No key is in either:
the host attached it to each request, and the program never had it (ADR-0007).

To measure again with a key of your own — about $2 and ten minutes at these prices:

```bash
wyrd run bench/learnability.wy --as service:wyrdbench --real-clock \
    --grant fs.read=bench --grant fs.write=bench/results \
    --grant net=api.anthropic.com \
    --credential x-api-key@api.anthropic.com=ANTHROPIC_API_KEY \
    --env LEARN_CONFIG=bench/learnability-config.json \
    --net-timeout 600 --max-steps 100000000 --record bench/results/learnability.wyj
```

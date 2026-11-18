# Learnability (G1): the measurements

G1 (§18) asks that at least 80% of WyrdBench tasks reach a program that checks within
five rounds of the compiler's diagnostics, with nothing else to go on. It has been
measured twice by [`bench/learnability.wy`](../learnability.wy), with `claude-opus-5-5`
at effort `medium`, cold and with a one-page [card](../learnability-card.md): first as
M13 left the toolchain, then after M13.5 repaired what the first run found. **G1 is met
in both.**

| condition · tasks | first round | within 3 | within 5 |
|---|---|---|---|
| **second (M13.5)** · cold · WyrdBench (49) | 47 | 49 | **49** |
| second · cold · authoring (12) | 0 | 9 | **12** |
| second · card · WyrdBench (49) | 47 | 49 | 49 |
| second · card · authoring (12) | 12 | 12 | 12 |
| **first (M13)** · cold · WyrdBench (38) | 35 | 38 | **38** |
| first · cold · authoring (12) | 1 | 8 | 10 |
| first · card · WyrdBench (38) | 35 | 38 | 38 |
| first · card · authoring (12) | 12 | 12 | 12 |

*Cold* is the task and the compiler's diagnostics only; *card* adds the card to the system
prompt. A WyrdBench task is a broken program to make check. An authoring task is a module
with holes to fill from a specification, and converges only when `main` returns the
expected value.

## The second measurement (M13.5)

Measured on 2026-11-17 (UTC). The harness's report is
[`learnability-2.md`](learnability-2.md), every trial in
[`learnability-2.json`](learnability-2.json). The suite is
[`learnability-tasks.json`](../learnability-tasks.json) as of M13.5, 61 tasks (BLAKE3
`1c272df7…cd8b`); the card is unchanged (`fd39c888…ddf5`). The run took 144 requests in
9.9 minutes: 159,526 input and 49,585 output tokens, $1.63 (the report rounds down to
$1.62). Every request was answered the first time, and none reached the output limit.

### Against the first, task for task

Fifty tasks ran in both measurements, byte for byte the same: WyrdBench's first 38 and
the 12 authoring tasks.

| on the 50 shared tasks | first | second |
|---|---|---|
| cold · WyrdBench (38): first round · within 5 | 35 · 38 | 36 · 38 |
| cold · authoring (12): first round · within 3 · within 5 | 1 · 8 · 10 | 0 · 9 · 12 |
| cold · authoring: requests · spent | 38 · $0.59 | 30 · $0.47 |
| card · authoring: first round | 12 | 12 |

- **Both tasks that never converged now do, in four rounds.** `word-counts`: its first
  program drew four diagnostics in one round — a body written `= { … }`, `split_whitespace`,
  `Map.empty`, a parameter written in place — then the runtime said `.fold` is not a
  method of List (Wyrd has none, and no repair was offered), then that a map's method for
  `insert` is `set` (`W3001`), and the fourth program was right. `inventory`: an
  expression body and `Str.from` (`W0104`, `W0207`), then `items.get(k).to_str()`
  (`W0211`, take the value out with `.unwrap()`), then `sort` on a value nothing holds
  (`W3002`, `sorted`), then right.
- **Fewer rounds where a habit used to cascade.** `countdown` 5 → 2, `farthest-point`,
  `fizzbuzz`, `safe-divide`, and `shape-areas` 3 → 2: a body written `= expr`, `;`, and
  `points[0]` are now one diagnostic each, with the right repair, and a program with only
  such habits is checked in the same pass. `undefined-helper` 2 → 1 in both conditions:
  declaring the missing helper as a hole, the compiler's own repair, is now allowed.
- **The first round is the model's alone.** No feedback has been given yet, so the
  difference there — one authoring task right first time, then none (`freezing-sites`
  wrote a free `filter(sites, …)` this time) — is run-to-run noise. The rounds after it
  are where the toolchain acts.
- **The 11 new tasks** — one for each new diagnostic — converged in the first round, in
  both conditions: given the diagnostic, the model makes the fix.
- **One run each.** A difference of one or two tasks is within what another run could
  show. The two tasks that went from exhausted to converged did so through exactly the
  repairs M13.5 added, which is the specific claim; a general one would need repeated
  runs.

### What changed between the two

- **The toolchain** (M13.5, [ADR-0009](../../docs/adr/0009-runtime-errors-as-diagnostics.md)):
  runtime errors are diagnostics with codes and repairs; `x = x.set(…)` (`W0210`) and an
  `Option` turned into text (`W0211`) are caught statically; a body written `= expr`,
  `;`, and `xs[i]` are read as what they mean and repaired to it; `Str.from(n)` and
  `Int.to_string(n)` are repaired to `n.to_str()`; a function literal may declare its row;
  a tree with only habits in it is checked in the same pass.
- **The harness:** a repair may declare a hole for a definition the program never had,
  but may not empty one it had; a runtime error goes to the model as the runtime's
  diagnostic, with its repair; a repair task whose fault shows only at run time runs
  `main`; and the report states these rules.
- **The suite:** 11 tasks added, one per new diagnostic; the other 50 are unchanged.
- **The card and the model's settings:** unchanged.

### Every converged repair, audited

Converging is checking, not behaving, so each converged repair task was compared with
what the compiler's own repairs make of the same broken program. In 76 of the 98, the
model's program is that program exactly, in canonical form. The other 22 were read by
hand. Each is correct, and in most the model's is at least as good as the compiler's:
it kept both definitions of `duplicate-definition` under two names, as the prompt asks;
gave `missing-fn-body` a value of its type; and wrote `write-to-captured` as the loop it
meant. Five of the compiler's own repairs check but are wrong, and WyrdBench, which judges
by checking, counts them converged:

- `W0202` makes `resume(resume(1))` into `resume(resume)`, and `W0203` makes
  `g(resume(1))` into `g(resume)` — resuming with `resume` itself; the model wrote
  `resume(1)`.
- `W0002` closes an unterminated string at the end of its line, taking `) }` into it.
- `W0207` renames an undefined `g` to the nearest name, `f` — whose arity does not match,
  which nothing checks statically yet (M13.6).
- The repair for a write to a captured variable makes a copy local to the literal: it
  checks, and `total` then returns 0.

### What is still found

- `[x, ..rest]` list patterns are repaired to `_`, which runs and answers wrongly
  (`first-negative`, cold, four rounds in both measurements).
- `Map.empty()` is repaired to `Map.from`: when no member is near, `W0209` offers the
  nearest by spelling however far it is, and `Map.new` was meant.
- `int.to_string(n)` is offered a parameter named `int`; the type-name rule knows only
  `Int`.
- A literal written `fn(x) => expr`, and a handler written `… with random { … }`, still
  cascade, and the cascade includes `W0103`'s `==` and a "nested function" for `fn main`.
- The five wrong repairs above.
- The harness counts a bare signature (`fn f() -> Int`) as a definition the program had,
  so declaring it a hole was refused (`missing-fn-body`, card, one round).
- `.fold` has no Wyrd form, and the runtime rightly offers no repair.

Each of these changes what the compiler tells a model, so each fix changes what the
harness would ask: fixed now, this run's journal could no longer replay with the
toolchain published beside it. They are scheduled with the next measurement.

**Without a model.** Applying the M13.5 toolchain's own repairs, one a round, to the 38
programs the model wrote in the first measurement's cold authoring trials, 36 reach the
expected value; the other two are `first-negative`'s list patterns.

## Check it

[`learnability-2.public.wyj`](learnability-2.public.wyj) is the second run's journal. With
the toolchain in this repository, the one that recorded it, replaying it reproduces the
report exactly — every request, every answer, every check — with no key, no network, and
no cost:

```bash
wyrd journal verify bench/results/learnability-2.public.wyj
wyrd replay bench/results/learnability-2.public.wyj
```

It is derived from the recording, as the first is: `wyrd journal redact` left out the two
response headers in which the model service names the account that made each request
(`anthropic-organization-id`, `anthropic-workspace-id`), 288 in all, and linked the chain
again. The recording's head is
`ee7c6a47704eacd980d4eeda6fb4e441d6797023b1feda878182f5490c619c94`; the copy's is
`aeb17b4eeba3e0b21b3c7f1cc1606aeabada24ee2b2b1dd45863afef3810692e`. No key is in either.

**A journal replays with the toolchain that recorded it.** Replay runs the harness again,
and what `wyrd.check` and `wyrd.run` answer is part of what the harness asks the model.
The first journal, [`learnability.public.wyj`](learnability.public.wyj), replayed exactly
when it was published; with the M13.5 toolchain, replay stops at event 127, where the
harness first sends the model a diagnostic that M13.5 changed. A journal does not yet
name the toolchain that wrote it.

To measure again with a key of your own — about $2 and ten minutes at these prices — set
`out` in [`learnability-config.json`](../learnability-config.json) to name the report,
then:

```bash
wyrd run bench/learnability.wy --as service:wyrdbench --real-clock \
    --grant fs.read=bench --grant fs.write=bench/results \
    --grant net=api.anthropic.com \
    --credential x-api-key@api.anthropic.com=ANTHROPIC_API_KEY \
    --env LEARN_CONFIG=bench/learnability-config.json \
    --net-timeout 600 --max-steps 100000000 --record bench/results/learnability-2.wyj
```

## The first measurement (M13)

Measured on 2026-11-17 (UTC). The harness's report is [`learnability.md`](learnability.md),
every trial in [`learnability.json`](learnability.json) (schema `wyrd.learnability.v0`).
The suite as M13 left it had 50 tasks (BLAKE3 `115a7519…852d`). The run took 133
requests in 9.6 minutes: 159,353 input and 48,748 output tokens, $1.61. Every request was
answered the first time it was sent, and none reached the 8,000-token output limit.

### What the number says, and what it does not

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

### What failed, and what it pointed at

- **`word-counts`**, cold, five rounds: `counts = counts.set(word, n)`. On a `var` map,
  `set` changes it in place and returns nothing, so the assignment left `counts` as `()`
  and the next `get_or` failed at run time. A runtime error carried no repair then — the
  repair law (§6.3) asks for one — so each round said only that.
- **`inventory`**, cold, five rounds: `items.get(k).to_str()` printed `Some(10)`. `get`
  returns an `Option`, and turning one into text was never refused, so the program ran
  and printed the wrong thing.
- **The harness cost three rounds.** A repair could not add a hole, but the compiler's
  repair for an undefined name is to declare one (`W0207`). The model took that repair,
  was refused, and next gave the definition a stub body instead (`undefined-helper` in
  both conditions, `missing-fn-body` with the card).

The transcripts, read after the report, showed more than it said: the costliest wrong
repair was `= ???` offered for a body written `= expr` (six trials, each with a cascade),
and `counts[word] = …` was offered `==`, `Str.from(n)` a parameter named `Str`, and
`points[0]` parsed silently as two statements. M13.5 fixed all of it, with the three
items above, and measured again.

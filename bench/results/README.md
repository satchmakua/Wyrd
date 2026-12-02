# Learnability (G1): the measurements

G1 (§18) asks that at least 80% of WyrdBench tasks reach a program that checks within
five rounds of the compiler's diagnostics, with nothing else to go on. It has been
measured six times by [`bench/learnability.wy`](../learnability.wy), with
`claude-opus-5-5` at effort `medium`, cold and with a one-page
[card](../learnability-card.md): as M13 left the toolchain, after M13.5 repaired what the
first run found, after M13.6 added static types and repaired what the second found,
after M17.5 made a body written `= expr` a body and repaired what the third found,
after M18.5 made `=>` an arrow and repaired what the fourth found, and after M26 made
every `match` cover every case, let a `let` declare its type, and repaired what the fifth
found. **G1 is met in all six.**

Other models, through the toolkit's regression gate: [`bench/gatecheck`](../gatecheck/README.md)
asks the twelve authoring tasks of Claude Opus 5.5, Gemini 3.8 Flash, GPT-6.2 Sol, and a
local model, judged by G1's own code (M31.7). It stands beside G1, and this page stays the
gate's record.

| condition · tasks | first round | within 3 | within 5 |
|---|---|---|---|
| **sixth (M26)** · cold · WyrdBench (87) | 87 | 87 | **87** |
| sixth · cold · authoring (12) | **4** | 10 | **11** |
| sixth · card · WyrdBench (87) | 87 | 87 | 87 |
| sixth · card · authoring (12) | 12 | 12 | 12 |
| **fifth (M18.5)** · cold · WyrdBench (82) | 82 | 82 | **82** |
| fifth · cold · authoring (12) | **4** | 11 | **12** |
| fifth · card · WyrdBench (82) | 82 | 82 | 82 |
| fifth · card · authoring (12) | 12 | 12 | 12 |
| **fourth (M17.5)** · cold · WyrdBench (78) | 78 | 78 | **78** |
| fourth · cold · authoring (12) | **3** | 11 | **12** |
| fourth · card · WyrdBench (78) | 78 | 78 | 78 |
| fourth · card · authoring (12) | 12 | 12 | 12 |
| **third (M13.6)** · cold · WyrdBench (69) | 69 | 69 | **69** |
| third · cold · authoring (12) | 0 | 12 | **12** |
| third · card · WyrdBench (69) | 69 | 69 | 69 |
| third · card · authoring (12) | 12 | 12 | 12 |
| **second (M13.5)** · cold · WyrdBench (49) | 47 | 49 | **49** |
| second · cold · authoring (12) | 0 | 9 | **12** |
| second · card · WyrdBench (49) | 47 | 49 | 49 |
| second · card · authoring (12) | 12 | 12 | 12 |
| **first (M13)** · cold · WyrdBench (38) | 35 | 38 | **38** |
| first · cold · authoring (12) | 1 | 8 | 10 |
| first · card · WyrdBench (38) | 35 | 38 | 38 |
| first · card · authoring (12) | 12 | 12 | 12 |

*Cold* is the task and the compiler's diagnostics only; *card* adds the card to the system
prompt. A WyrdBench task is a broken program to repair. In the first two measurements a
repair converged when it checked. In the third, 52 of the 69 also state what `main`
returns, and converge only when it does. An authoring task is a module with holes to fill
from a specification, and has always converged only when `main` returns the expected
value.

## The sixth measurement (M26)

Measured on 2026-11-23 (UTC). The harness's report is
[`learnability-6.md`](learnability-6.md), every trial in
[`learnability-6.json`](learnability-6.json). The suite is
[`learnability-tasks.json`](../learnability-tasks.json) as of M26, 99 tasks (BLAKE3
`afa86d7d…1b2b`); the card is changed (`8893b035…2dd9`, below), and the model's settings
are not. The run took 212 requests in 12.0 minutes: 259,023 input and 63,477 output
tokens, $2.30. Every request was answered the first time, and none reached the output
limit. A three-task calibration before it (`missing-case`, `typed-let-mut`,
`farthest-point`) cost $0.11 in seven requests, within the $0.40 it was given. The run's
own budget was $4.00.

### First programs right as they were written

Four of the twelve authoring tasks were right in the first round, cold, the same four as
in the fifth: `sum-of-squares`, `safe-divide`, `shape-areas`, and `collatz`. One,
`fixed-dice`, did not converge within five rounds. It is the first authoring task to
miss since the first measurement, and it is below.

| task | first | second | third | fourth | fifth | sixth |
|---|---|---|---|---|---|---|
| `sum-of-squares` | 2 | 2 | 2 | 1 | 1 | **1** |
| `word-counts` | never | 4 | 3 | 4 | 4 | 4 |
| `safe-divide` | 3 | 2 | 2 | 2 | 1 | **1** |
| `first-negative` | 4 | 4 | 2 | 2 | 2 | 2 |
| `countdown` | 5 | 2 | 2 | 2 | 2 | 2 |
| `fixed-dice` | 2 | 2 | 2 | 2 | 2 | **never** |
| `freezing-sites` | 1 | 2 | 2 | 1 | 2 | 2 |
| `inventory` | never | 4 | 3 | 3 | 3 | 3 |
| `farthest-point` | 3 | 2 | 2 | 2 | 2 | 2 |
| `shape-areas` | 3 | 2 | 2 | 2 | 1 | **1** |
| `collatz` | 2 | 2 | 2 | 1 | 1 | **1** |
| `fizzbuzz` | 3 | 2 | 2 | 3 | 2 | 2 |
| requests · spent | 38 · $0.59 | 30 · $0.47 | 26 · $0.40 | 25 · $0.40 | 23 · $0.35 | 26 · $0.45 |

- **What the free prediction said, and what happened.** Before anything was spent, the
  fifth measurement's 199 answers were checked with this toolchain. 188 checked as they
  were written. None met a parse cascade, where `farthest-point`'s first answer had met
  three. None met the new diagnostics for a `match`. The model, asked again, wrote
  `farthest-point` with `let mut best = points[0]` and no type this time. It was
  repaired in one round, with a `W0104` per habit. With the card, its first answer was
  `var best: Point = points.first().unwrap()`, the declared type this change admits.
- **`fixed-dice`, never.** Its first answer wrote the handler arm as `resume 2`,
  applying `resume` without parentheses, as OCaml and Koka apply a function. Wyrd's
  `resume` is called: `resume(2)`. The parser read `resume` as a value and the `2` as the
  start of something else. The diagnostics were two `W0100`s at the `2`, whose repairs
  insert a name and an arrow. The Koka-handler repair, which the answer's `with random {`
  also met, rewrote the arm as `resume random.2`. The model then tried `resume k ->
  k(2)` (`W0207` for `k`), then `resume k -> 2`. That checked, because a bare `resume` is a
  name the checker accepts, and stopped at run time with "`resume` is not defined" and no
  repair. Its last answer dropped `resume` and returned 2, where 12 is wanted. In the
  five runs before, the same task wrote `resume(2)`. With the card, it was right in the
  first round. G1 is decided on WyrdBench, so it is met; this is still a miss, and what
  caused it is a finding (below).
- **WyrdBench**, cold and with the card: all 87 in the first round. Five tasks are new,
  one for each diagnostic or reading this change added (`missing-case`,
  `misspelled-case`, `option-without-none`, `typed-let-mut`, `typed-let-text`). In
  `missing-case` and `option-without-none` the model wrote the arm the case needed
  (`Light.Amber -> Light.Red`, `None -> ""`) in both conditions, where the compiler's
  repair leaves a hole. Both conditions left all five controls alone.

### What changed between the fifth and the sixth

- **The language** ([ADR-0027](../../docs/adr/0027-exhaustiveness-and-typed-let.md)): a
  `match` covers every value it can be given, as the type matched or the arms' own
  patterns list its cases. A missing case is `W0221`, repaired with an arm whose body is
  a hole, and a pattern that never matches is `W0222`. `???` is an expression, and a run
  that reaches one stops with `W3011`. A `let` may declare its type.
- **The toolchain**, for what the fifth run found: `let mut best: Point = points[0];` is
  three `W0104`s, one per habit, each repaired, where it was a cascade of `W0100` and
  `W0101`.
- **The card** says a binding may state its type, that a `match` covers every case or
  ends with a catch-all, and that `???` in a body is a hole.
- **The suite:** 87 repair tasks, where there were 82. The authoring tasks and the
  model's settings are unchanged. The harness counts a hole in a body as unwritten for an
  authoring task, its rules name the hole a missing case's repair leaves, and the
  configuration names this report.

### Every converged repair, audited

Of the 174 converged repair trials, 164 are exactly the program the compiler's own
repairs make, in canonical form. The other ten, read by hand, are all correct:

- in `missing-case` and `option-without-none`, the arm the case needed, written by the
  model in both conditions (four);
- both definitions of `duplicate-definition` kept under two names, as the prompt asks
  (twice);
- `shout`'s row declared as well as `each`'s;
- `uses { io.net }` written out on `send`;
- a `struct SiteId` supplied for the type `missing-close-brace` names;
- and the fold's loop without the block around it.

### What is still found

- **`resume 2`**, an argument with no parentheses (`fixed-dice`, cold). The parser
  should read it as `resume(2)`, in one `W0104`. The Koka-handler repair should not make
  the `2` an operation of `random`. And a bare `resume`, which checks today and stops at
  run time with no repair, should be refused when the program is checked.
- **A shadowed case name**: a module enum with a case named `Ok`, `Err`, `Some`, or
  `None`, matched unqualified against a value of unknown type, is read as the prelude's
  case, and can be refused as never matching. Found by reading the check, not by the run.

Each changes what the compiler tells a model, so each waits for the next change to the
diagnostics and a measurement with it.

## The fifth measurement (M18.5)

Measured on 2026-11-20 (UTC). The harness's report is
[`learnability-5.md`](learnability-5.md), every trial in
[`learnability-5.json`](learnability-5.json). The suite is
[`learnability-tasks.json`](../learnability-tasks.json) as of M18.5, 94 tasks (BLAKE3
`9c41b7a6…a147`); the card is changed (`9165fe43…0856`, below), and the model's settings
are not. The run took 199 requests in 11.0 minutes: 227,648 input and 58,117 output
tokens, $2.07. Every request was answered the first time, and none reached the output
limit. A three-task calibration before it cost $0.05; it stopped itself after three
requests, as it should, when the next could have passed the $0.20 it was given. The
run's own budget was set to $4.00, where the four before had $5.00, so that it and the
work after it fit what was approved; it spent about half.

### First programs right as they were written

Four of the twelve authoring tasks were right in the first round, cold:
`sum-of-squares`, `safe-divide`, `shape-areas`, and `collatz`. `safe-divide` wrote its
`match` arms with `=>`, and `shape-areas` a literal `fn(shape) => match shape { … }` with
`=>` arms, both now Wyrd ([ADR-0016](../../docs/adr/0016-fat-arrow-is-an-arrow.md)):
each took two rounds in the third and fourth measurements, for nothing else.

| task | first | second | third | fourth | fifth |
|---|---|---|---|---|---|
| `sum-of-squares` | 2 | 2 | 2 | 1 | **1** |
| `word-counts` | never | 4 | 3 | 4 | 4 |
| `safe-divide` | 3 | 2 | 2 | 2 | **1** |
| `first-negative` | 4 | 4 | 2 | 2 | 2 |
| `countdown` | 5 | 2 | 2 | 2 | 2 |
| `fixed-dice` | 2 | 2 | 2 | 2 | 2 |
| `freezing-sites` | 1 | 2 | 2 | 1 | 2 |
| `inventory` | never | 4 | 3 | 3 | 3 |
| `farthest-point` | 3 | 2 | 2 | 2 | 2 |
| `shape-areas` | 3 | 2 | 2 | 2 | **1** |
| `collatz` | 2 | 2 | 2 | 1 | **1** |
| `fizzbuzz` | 3 | 2 | 2 | 3 | 2 |
| requests · spent | 38 · $0.59 | 30 · $0.47 | 26 · $0.40 | 25 · $0.40 | 23 · $0.35 |

- **What the free prediction said, and what happened.** Before anything was spent, the
  fourth measurement's twelve first programs were run through this toolchain with only
  its own repairs: five were right as written, and all twelve reach their value
  (`crates/wyrd-bench/tests/what_the_fourth_run_found.rs` holds it; the third
  measurement's, six of twelve). The model, asked again, wrote different programs: four
  were right. `freezing-sites`, right in the fourth, this time matched its list with
  `[]` and `[first, ..rest]`, which is repaired, in one round, to the tests it stands for.
- **One run each.** A task's round moving by one is within what another run could show.
  The claim the transcripts support is the first-round one for `safe-divide` and
  `shape-areas`: the programs were right because `=>` is an arrow.
- **`word-counts` took four rounds again**, and not from a cascade: each answer brought
  a new habit — `split_whitespace`, `Map.empty()`, a Rust closure, and an `insert` on a
  parameter, then a `fold`, then a map's `insert` — and each was answered with its repair.
- **WyrdBench**, cold and with the card: all 82 in the first round. Four tasks are new,
  one for each reading or repair this change added (`koka-handler`, `inclusive-range`,
  `exclusive-range`, `own-budget`), and three are controls now (`fat-arrow`,
  `arrow-literal`, `typed-arrow-literal`); both conditions left all five controls alone.

### What changed between the fourth and the fifth

- **The language** (ADR-0016): `=>` is an arrow where it stands for Wyrd's own — a `match`
  or `handle` arm's, and a `fn` literal's before its body.
- **The toolchain**, for what the fourth run found and the items filed after it: Koka's
  `handle e with random { next_int(n) -> … }` is read as the handler it means, with one
  diagnostic whose repair names `random` in each arm; Rust's `a..b` and `a..=b` are read
  as `range(a, b)` and `range(a, b + 1)`, with one diagnostic each; and a refusal by a
  budget the program set itself carries the edit that raises it to the least that
  admits what was refused (`own-budget`).
- **The card** lists every method and function a repair reaches for — `to_str`,
  `is_empty`, `ends_with`, `to_float`, `index_of`, `skip`, `take`, `reversed`, `pop`,
  `remove`, a map's `len` and `entries`, `is_none`, `is_err`, `floor`, `ceil`, `round`,
  `sqrt`, `range`, `json.parse` — where it listed fewer, and a test holds it to the repair
  tables (`the_card_names_what_the_repairs_reach_for`).
- **The suite:** 82 repair tasks, where there were 78. The authoring tasks, the harness,
  and the model's settings are unchanged; the configuration names this report and the
  lower budget.

### Every converged repair, audited

Of the 164 converged repair trials, 156 are exactly the program the compiler's own
repairs make, in canonical form. The other eight, read by hand, are all correct: both
definitions of `duplicate-definition` kept under two names, as the prompt asks (twice);
`shout`'s row declared as well as `each`'s; `uses { io.net }` written out on `send`; a
`struct SiteId` supplied for the type `missing-close-brace` names; a hole for
`summarize` declared with its types; `return 0` for the stray `break`; and the fold's
loop without the block around it. All but one of the eight were written with the card.
With the card, the four that
the fourth measurement's audit found writing around what the card did not list —
`counts().keys().len()`, `"n = " ++ n`, `is_some()` negated, a loop for `xs.skip(1)` —
now take the compiler's fix: the card names what the repair names.

### What is still found

- **A typed `let`**, `let mut best: Point = points[0];`, cascades (`farthest-point`, cold,
  round 1): Wyrd's `let` takes no type, and the parser expects `=` where the `:` is —
  three times in that program, each a `W0100` and a `W0101`. Whether a binding should
  take a declared type, which the checker could then hold it to, is a question for the
  language, as `= expr` and `=>` were; until it is decided, the repair should drop the
  annotation in one diagnostic rather than cascade.
- **List patterns and habits**, each repaired in one round: `freezing-sites` and
  `first-negative` matched lists by pattern, `fixed-dice` wrote OCaml's `with {`,
  `fizzbuzz` joined text with `+`, and `countdown` ended statements with `;`.

Each changes what the compiler tells a model, so each waits for the next change to the
diagnostics and a measurement with it.

## The fourth measurement (M17.5)

Measured on 2026-11-19 (UTC). The harness's report is
[`learnability-4.md`](learnability-4.md), every trial in
[`learnability-4.json`](learnability-4.json). The suite is
[`learnability-tasks.json`](../learnability-tasks.json) as of M17.5, 90 tasks (BLAKE3
`c595bc79…7aef`); the card and the model's settings are unchanged (`fd39c888…ddf5`). The
run took 193 requests in 11.6 minutes: 201,484 input and 58,903 output tokens, $1.98.
Every request was answered the first time, and none reached the output limit. A
three-task calibration before it cost $0.03.

### First programs right as they were written

Three of the twelve authoring tasks were right in the first round, cold —
`sum-of-squares`, `freezing-sites`, and `collatz` — where the second and third
measurements had none and the first had one. Each wrote its body as `= expr`, which is
now a body ([ADR-0014](../../docs/adr/0014-a-body-may-be-an-expression.md)): the same
tree as `{ expr }`, the same hash, formatted as the block. The task's own holes are
written `= ???`, so the form is the one the grammar shows a model.

| task | first | second | third | fourth |
|---|---|---|---|---|
| `sum-of-squares` | 2 | 2 | 2 | **1** |
| `word-counts` | never | 4 | 3 | 4 |
| `safe-divide` | 3 | 2 | 2 | 2 |
| `first-negative` | 4 | 4 | 2 | 2 |
| `countdown` | 5 | 2 | 2 | 2 |
| `fixed-dice` | 2 | 2 | 2 | 2 |
| `freezing-sites` | 1 | 2 | 2 | **1** |
| `inventory` | never | 4 | 3 | 3 |
| `farthest-point` | 3 | 2 | 2 | 2 |
| `shape-areas` | 3 | 2 | 2 | 2 |
| `collatz` | 2 | 2 | 2 | **1** |
| `fizzbuzz` | 3 | 2 | 2 | 3 |
| requests · spent | 38 · $0.59 | 30 · $0.47 | 26 · $0.40 | 25 · $0.40 |

- **What the free prediction said, and what happened.** Before spending anything, the
  third measurement's twelve first programs were run through this toolchain with only its
  own repairs: four were right as written, and all twelve reach their value
  (`crates/wyrd-bench/tests/what_the_third_run_found.rs` holds it). The model, asked
  again, wrote different programs: three were right, and `fizzbuzz` this time wrote a
  range the toolchain does not read (below).
- **One run each.** A task's round moving by one is within what another run could show:
  `word-counts` and `fizzbuzz` each took one round more than last time, for mistakes they
  did not make last time. The claim the transcripts support is the first-round one: the
  three were right because a body written `= expr` is a body.
- **WyrdBench**, cold and with the card: all 78 in the first round. Nine tasks are new,
  one for each reading this change added, and `expression-body` is now a control the
  harness has to leave alone; both conditions left both controls alone.

### What changed between the third and the fourth

- **The language** (ADR-0014): a function's body may be written `= expr`.
- **The toolchain**, for what the third run found: `fn(x: T) -> U => expr` is read as a
  literal keeping its types; `handle e with { … }` is read without the `with`; `Nil` and
  `Cons` matched against a list are read as the tests they stand for, as list patterns
  are; `m.get(k, 0)` is repaired to `get_or` — by the checker where it sees a map, and by
  the runtime where it does not; `int_to_str(i)` and `tail(xs)` are repaired to
  `i.to_str()` and `xs.skip(1)`; an operation called on a declared capability's type is
  rejected with its repair, and charged as the operation it names; an operator with
  nothing after it is reported once, with its removal as the repair, instead of taking the
  next item for its operand.
- **The suite:** 78 repair tasks, where there were 69 (nine new, one now a control). The
  authoring tasks, the harness, the card, and the model's settings are unchanged.

### Every converged repair, audited

Of the 156 converged repair trials, 145 are exactly the program the compiler's own
repairs make, in canonical form. The other eleven, read by hand, are all correct: both
definitions of `duplicate-definition` kept under two names, as the prompt asks (twice);
`shout`'s row declared as well as `each`'s; `uses { io.net }` written out on `send`; a
`struct SiteId` supplied for the type `missing-close-brace` names; and, with the card, six
that reach the same value another way — `return 0` for the stray `break`,
`counts().keys().len()`, the fold's loop without the block around it, `"n = " ++ n` for
`n.to_str()`, `is_some()` negated for `is_none()`, and a loop for `xs.skip(1)`. Those six
use what the card lists where the diagnostic named what it does not: the card's list of
methods is short of what the compiler's repairs reach for.

### What is still found

- **`handle { … } with random { next_int(n) => … }`**, Koka's form, naming the effect and
  leaving its operations unqualified, still cascades (`fixed-dice`, cold, round 1): the
  `with` this change reads is the one directly before the arms.
- **A Rust range**, `(1..=n).map(…)`, cascades (`fizzbuzz`, cold, round 1); Wyrd writes
  `range(1, n + 1)`.
- **`=>` as an arm's arrow** is now the commonest first mistake that remains: two of the
  twelve first programs (`safe-divide`, `shape-areas`) were wrong for it and for nothing
  else that a model must change. It is repaired exactly. Whether `=>` should simply be an
  arm's arrow is a question for the language, as `= expr` was.
- **The card's methods**: with the card, the model avoids methods it does not list, where
  the diagnostic named one (`skip`, `is_none`, a map's `len`, `to_str`).

Each changes what the compiler tells a model, so each waits for the next change to the
diagnostics and a measurement with it.

## The third measurement (M13.6)

Measured on 2026-11-18 (UTC). The harness's report is
[`learnability-3.md`](learnability-3.md), every trial in
[`learnability-3.json`](learnability-3.json). The suite is
[`learnability-tasks.json`](../learnability-tasks.json) as of M13.6, 81 tasks (BLAKE3
`e5af3630…60d3`); the card is unchanged (`fd39c888…ddf5`). The run took 176 requests in
10.7 minutes: 183,991 input and 53,140 output tokens, $1.80 (the report rounds down to
$1.79). Every request was answered the first time, and none reached the output limit.

### What a repair is held to now

The second measurement's audit found five of the compiler's own repairs that checked and
were wrong, and a suite that judged by checking counted them converged. So the suite
changed: 52 of the 69 repair tasks have a `main` and state what it returns once the
program is right. The harness tells the model that value, runs `main` in a world that
grants nothing, and sends back both values when they differ. The other 17 cannot run
there: they need a capability, or leave a hole, or are a declaration alone.

Every converged repair was audited again. Of the 138, 104 are held to what `main`
returns by the harness itself. Of the 34 that are judged by checking, 29 are exactly the
program the compiler's own repairs make, in canonical form, and the other 5 were read by
hand. Counting all 138, 128 are exactly the compiler's own fix. The ten that are not are
all correct: both definitions of `duplicate-definition` kept under two names, as the
prompt asks (twice); `shout`'s row declared as well as `each`'s; a `struct SiteId` supplied
for the type `missing-close-brace` names; `uses { io.net }` written out on `send`; and, with
the card, five that reach the same value another way — `return 0` for the stray `break`,
`"" ++ n` for `n.to_str()`, a `match` for `is_none()`, the fold's loop without the block
around it, and `counts().keys().len()`. The last four use what the card lists where the
diagnostic named something it does not.

### Against the first two, task for task

The 12 authoring tasks are byte for byte the same in all three measurements. Cold, the
round each converged in:

| task | first | second | third |
|---|---|---|---|
| `sum-of-squares` | 2 | 2 | 2 |
| `word-counts` | never | 4 | 3 |
| `safe-divide` | 3 | 2 | 2 |
| `first-negative` | 4 | 4 | 2 |
| `countdown` | 5 | 2 | 2 |
| `fixed-dice` | 2 | 2 | 2 |
| `freezing-sites` | 1 | 2 | 2 |
| `inventory` | never | 4 | 3 |
| `farthest-point` | 3 | 2 | 2 |
| `shape-areas` | 3 | 2 | 2 |
| `collatz` | 2 | 2 | 2 |
| `fizzbuzz` | 3 | 2 | 2 |
| requests · spent | 38 · $0.59 | 30 · $0.47 | 26 · $0.40 |

- **The three tasks that took four rounds each lost one or two.** `first-negative`: the
  model wrote `match xs { [] => None, [x, ..rest] => … }` as it did before. The second
  measurement's toolchain repaired the list patterns to `_`, which ran and answered wrongly,
  and the model went through `Nil` and `Cons` before it found `get`. This one reads the
  `match` as the tests it stands for and repairs it to them, and the second program was
  right. `inventory`: its second program had four type errors — `sort` on a value nothing
  holds, `+` on text twice, an `Option` turned into text. The second measurement met them
  one at a time, one of them only when the program ran; the type checker reported all
  four in one round, each with its repair, and the third program was right. `word-counts`:
  one habit fewer to cascade, and one still unanswered (below).
- **The first round is still the model's alone.** No authoring task was right first time,
  cold. Nine of the twelve first programs wrote a body as `= expr`, the form the task's
  own holes (`= ???`) suggest; each was told once and did not do it again. (This said
  ten when it was published; counted again from the journal's programs for the fourth
  measurement, it is nine.)
- **WyrdBench is not comparable task for task.** All but seven of its tasks were restated
  for this measurement — a `main`, what it returns, plain indentation — and 20 are new.
  All 69 converged in the first round in both conditions: given the diagnostic, the model
  makes the fix, and for 52 of them the fix is now shown to behave.
- **One run each.** A difference of a task or a round is within what another run could
  show. The specific claims are the ones the transcripts support: the list patterns, and
  the four type errors in one round.

### What changed between the second and the third

- **The toolchain** (M13.6, [ADR-0010](../../docs/adr/0010-gradual-static-types.md)):
  static types, gradually — the checker types what a program states and reports what is
  certain to fail, with its repair (`W0212`–`W0219`, and `W0208` on any typed receiver).
  The five wrong repairs are right: `W0202` keeps the value resumed with, `W0203` makes
  the `resume` call the whole arm, an unterminated string ends before the closers it
  never opened, an undefined name is offered another only if it is near and takes the
  arguments given, and a write to a captured variable in a per-item call becomes the `for`
  loop. A `match` by list patterns, `fn(x) => expr`, `Map.empty()`, `int.to_string(n)`, a
  fold over a typed list, and `fs.read_file` are each read as what they mean. A signature
  with no body is repaired to a hole, not to `{}`.
- **The harness:** a repair task that states what `main` returns is told that value and
  held to it; a repair may declare a hole for a function that had only a signature
  (`wyrd.check` now names the functions nothing has written); and the first prompt no
  longer says a program checks when it does not.
- **The suite:** 69 repair tasks, where there were 49. Twenty are new: fifteen for types,
  two for faults on values whose type the checker cannot see, and the habits above. The
  three run-time tasks of the second measurement are caught statically now, so they are
  type tasks. The authoring tasks are unchanged.
- **The card and the model's settings:** unchanged.

### Nothing that converged before is rejected

The 220 programs that converged in the first two measurements all check cleanly with the
M13.6 toolchain: its type checker reports none of them. Of the 55 programs those two runs
rejected, 7 had checked and then stopped when they ran. The checker now reports 6 of the
7 before they run: `counts = counts.set(…)`, `points[0]`, `sort` on a value nothing holds
(twice), and `.fold` and `.insert` on a list and a map whose types it can see. The seventh
is `Nil` and `Cons` matched against a list, which still checks (below).

**Without a model.** Applying the toolchain's own repairs, one a round, to every program
a measurement rejected: of the first run's, all 26 that state what `main` returns reach
it; of the second's, 13 of 18; of the third's, 10 of 14. The ones that do not are the
items below.

### What is still found

- **`m.get(k, 0)`** — Python's default — checks, and stops at run time with `W3007` and
  no repair (`word-counts`, cold, one round). Wyrd has `get_or`; a prelude method given the
  wrong number of arguments is not yet checked statically.
- **`fn(name: Str) -> Str => expr`** still cascades (`inventory`, cold, one round): a
  literal with an `=>` body is read as one only when it declares no result.
- **`handle … with { op(_) => resume(2) }`** still cascades into six diagnostics, among
  them `W0103`'s `==` and a "nested function" for `fn main` (`fixed-dice`, cold; the same
  as in the second measurement). The model dropped `with` unaided.
- **A body written `= expr` is the commonest first mistake**: nine of twelve first programs
  (first published as ten), one round each. The hole form `= ???` invites it. Whether `= expr` should simply be a
  body is a question for the language, not for a repair.
- **When an expression body's own parse cascades**, the repair that makes it a block can
  run on into the next item (`inventory`, round 1).
- From the earlier transcripts, still unanswered: `Nil` and `Cons(x, rest)` matched against
  a list check, and stop with `W3008` and no repair (patterns are not typed);
  `int_to_str(i)` and `tail(xs)` are declared as holes rather than repaired to
  `i.to_str()` and `xs.skip(1)`.

Each of these changes what the compiler tells a model, so each fix changes what the
harness would ask: fixed now, this run's journal could no longer replay with the toolchain
published beside it. They are for the next change to the diagnostics, measured again.

## Check it

[`learnability-6.public.wyj`](learnability-6.public.wyj) is the sixth run's journal.
With the toolchain in this repository, the one that recorded it, replaying it reproduces
the report exactly — every request, every answer, every check — with no key, no network,
and no cost:

```bash
wyrd journal verify bench/results/learnability-6.public.wyj
wyrd replay bench/results/learnability-6.public.wyj
```

It is derived from the recording, as the first five are: `wyrd journal redact` left out
the two response headers in which the model service names the account that made each
request (`anthropic-organization-id`, `anthropic-workspace-id`), 424 in all, and linked the
chain again. The recording's head is
`5ca1dfc272f841cad4e5ff9b7def3810e40c0b82f187612645eddb3a89175a19`; the copy's is
`13d60fe258d97c80c3ce54371a5e8db21186b4772e27f6e3478a40f33e6cb645`. No key is in either.

**A journal replays with the toolchain that recorded it.** Replay runs the harness again,
and what `wyrd.check` and `wyrd.run` answer is part of what the harness asks the model.
Each earlier journal replayed exactly when it was published:
[`learnability.public.wyj`](learnability.public.wyj),
[`learnability-2.public.wyj`](learnability-2.public.wyj),
[`learnability-3.public.wyj`](learnability-3.public.wyj),
[`learnability-4.public.wyj`](learnability-4.public.wyj), and
[`learnability-5.public.wyj`](learnability-5.public.wyj). With the M26 toolchain the
fifth stops at event 289, the request after `farthest-point`'s first cold answer, whose
diagnostics are now a repair per habit where they were a cascade. With the M18.5
toolchain the fourth stopped at event 84 and the third at event 78, each the request for
the cold `fat-arrow` task, whose diagnostics are now an empty list; the first two stop at
event 13, where the M13.6 toolchain changed the repair for an undefined `g`. To replay
any of them, use the revision of this repository that published it (the fifth's head is
`3e0cc53b17f0ddebd4206faa4caf9ec02ca1c5d50fbc634cc70d2b42e45dc350`, the fourth's
`8debc0aacb72ad47b63c8126ef810d1fe9720f15311092402f3eb6e4526278f2`, the third's
`b137575e904c90a6249e65070295f5d83a314355f6df0d3a704a493ed719265e`). A journal does not
yet name the toolchain that wrote it.

To measure again with a key of your own — about $2 and twelve minutes at these prices —
set `out` in [`learnability-config.json`](../learnability-config.json) to name the report,
then:

```bash
wyrd run bench/learnability.wy --as service:wyrdbench --real-clock \
    --grant fs.read=bench --grant fs.write=bench/results \
    --grant net=api.anthropic.com \
    --credential x-api-key@api.anthropic.com=ANTHROPIC_API_KEY \
    --env LEARN_CONFIG=bench/learnability-config.json \
    --net-timeout 600 --max-steps 100000000 --record bench/results/learnability-6.wyj
```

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
harness would ask: fixed then, that run's journal could no longer have replayed with the
toolchain published beside it. M13.6 answered each of them but the `with` handler, and
the third measurement, above, says what it found in turn.

**Without a model.** Applying the M13.5 toolchain's own repairs, one a round, to the 38
programs the model wrote in the first measurement's cold authoring trials, 36 reach the
expected value; the other two are `first-negative`'s list patterns.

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

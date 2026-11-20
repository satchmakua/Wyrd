# 16. `=>` is an arrow

- **Status:** Accepted
- **Date:** 2026-11-19

## Context

ADR-0014 made a body written `= expr` a body, and left `=>` open as a separate
question. The fourth G1 measurement put it first among the mistakes left: two of the
twelve authoring tasks' first programs, cold, were wrong for `=>` and for nothing else a
model had to change, in the third measurement and again in the fourth — `safe-divide`,
whose `match` arms were written `Ok(x) => …`, and `shape-areas`, whose arms were written
that way inside a function literal written `fn(shape) => match shape { … }`. The
compiler repaired each exactly (`W0104`), and the model took the repair, at the cost of a
round.

A model writes `=>` in three places, and in each it stands for something Wyrd already
has: the arrow of a `match` arm, the arrow of a `handle` arm, and the point between a
function literal's head and its body. The parser already read each into the Wyrd tree,
and reported it. Elsewhere `=>` belongs to other languages' constructs: JavaScript's
function literal `x => …` has no `fn`, and is a different form of literal, not a
different arrow.

## Decision

**`=>` is accepted, with no diagnostic, where it stands for Wyrd's own arrow:**

- the arrow of a `match` arm: `Some(v) => v` is `Some(v) -> v`;
- the arrow of a `handle` arm: `random.next_int(n) => resume(4)`;
- a function literal's body: `fn(x) => x * 2` is `fn(x) { x * 2 }`, and
  `fn(x: Int) -> Int => x * 2` keeps what it declares.

Each is read into the same tree as the Wyrd form, so it is the same definition with the
same hash (§6.2), and `wyrd fmt` writes the canonical form: `->`, and the block (§6.1).
A function literal without `fn` — `x => …`, `(a, b) => …`, Rust's `|x| …`, Python's
`lambda x: …` — is still reported and repaired to `fn(x) { … }`: it is another
language's construct, not another spelling of the arrow.

**The test, stated so that the next case is decided the same way.** A spelling from
another language is accepted when (1) it has one reading where it stands, and nothing in
Wyrd means anything else there; (2) it changes nothing a checker or a reader of the
canonical text sees — the same tree, the same hash, the Wyrd form written by the
formatter; and (3) the measurements show it as a common first mistake whose repair costs
a round and teaches nothing the formatter could not do. ADR-0014's `= expr` passed all
three. `;` and `::` pass the first two and not the third: in the third and fourth
measurements, no cold first program was wrong for them alone, so they stay repaired.

Scored by the Checkable Surface Law (§2.2): **decidable**, as syntax with one reading in
each place; **learnable**, since it is what models write; **purchasable**, since the
parser already read it and only the diagnostic goes. It elaborates into Stratum 0 as
`->` and a block do: no new construct, and nothing new for the checker (§8.1).

## Alternatives considered

- **Keep repairing it.** The repair is exact and the model takes it, but it costs a
  round on a sixth of the cold first programs, and the repair changes nothing the
  checker or a reader of canonical text sees. That is a rejection of style, and §6.1
  gives style to the formatter (ADR-0014).
- **Accept `=>` only as an arm's arrow.** It leaves `fn(shape) => match …` costing the
  same round: `shape-areas` wrote both in both measurements. The literal's `=>` is the
  same spelling of the same thing — what follows it is the body — and the parser has read
  it as a literal since M13.6.
- **Accept JavaScript's arrow functions too.** `x => …` is a second form of literal,
  with no `fn` and no place for what a literal declares, not a second spelling of an
  arrow. Accepting it would give Wyrd two literals.
- **Make `=>` the canonical arrow.** It would change the canonical text of every
  program written so far, and the flagship's transcript, for nothing checked.

## Consequences

- `W0104` is no longer reported for `=>` in those three places. The code stays, for the
  habits it still reads (§19.1).
- WyrdBench's `fat-arrow`, `arrow-literal`, and `typed-arrow-literal` become controls:
  programs the harness must leave alone.
- The card still teaches `->`, the canonical form.
- What the compiler tells a model changes, so G1 is measured again (M18.5). The fourth
  measurement's journal then replays only with the toolchain that recorded it.

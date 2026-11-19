# 14. A body may be written `= expr`

- **Status:** Accepted
- **Date:** 2026-11-19

## Context

Wyrd writes a function's body as a block, `{ … }`, and a function not written yet as a
hole, `= ???` (§6.6). Until now `fn double(x: Int) -> Int = x * 2` was rejected: the
parser read it as the block it means and reported it (`W0104`), with that block as the
repair (ADR-0009).

G1 has been measured three times, and in each one the commonest mistake in a model's
first program, cold, has been a body written that way. In the third measurement nine of
the twelve authoring tasks' first programs wrote at least one body as `= expr`, and for
four of the nine it was the only thing wrong. The tasks' own holes are written `= ???`,
so the grammar itself shows a model `=` followed by what the body is. The model writes
what that suggests, is told once, and does not do it again. The round it costs teaches
nothing that the formatter could not do for it.

## Decision

**A function's body may be written as `=` and one expression.**
`fn double(x: Int) -> Int = x * 2` is `fn double(x: Int) -> Int { x * 2 }`: the parser
reads it into the same tree — a block whose value is the expression — and reports
nothing. `= ???` is still a hole, and still the only thing it means.

**The canonical form does not change.** `wyrd fmt` writes every body as a block, so a
body written `= expr` is formatted as `{ expr }`. A definition is stored by the hash of
its canonical, name-erased tree (§6.2), so the two spellings are one definition, with
one hash, one entry in the store, and one rendering (§6.1). Every hash, every formatted
file, and every journal's recorded program is what it was.

Scored by the Checkable Surface Law (§2.2): **decidable**, since it is syntax with one
reading; **learnable**, since it is what models write; **purchasable**, since the parser
already read it and only the diagnostic goes. It elaborates into Stratum 0 as a block
does: no new construct, and nothing new for the checker (§8.1).

## Alternatives considered

- **Keep repairing it.** The repair is exact and the model takes it, but it costs a
  round on most first programs, and the first round is the number cold authoring has
  never done well on: one task of twelve in the first measurement, none in the second or
  third. A rejection whose repair changes nothing the checker or a reader sees is a
  rejection of style, and §6.1 gives style to the formatter.
- **Make `= expr` the canonical form of a one-expression body.** It would change the
  canonical text of most programs written so far, and the flagship's transcript, for
  nothing checked; the block is the form every body can take.
- **Write holes as `{ ??? }`, so nothing suggests `=`.** That removes the suggestion by
  changing every signature-first program (§6.6), and still works against what models
  were trained on.
- **Accept `=>` as an arm's arrow as well.** It is the next commonest first mistake: two
  of the twelve first programs were wrong only for it. It is a different construct and a
  separate decision, not made here; `=>` is still read as `->` and repaired to it.

## Consequences

- `W0104` is no longer reported for a body written `= expr`. The code stays, for the
  other habits it reads (§19.1).
- A body written `= expr` whose expression does not parse is reported as any expression
  that does not parse. The repair that made it a block could run on into the next item
  when that expression cascaded (the third measurement found it); there is no such
  repair now, and an operator with nothing after it is reported once, with its removal
  as the repair, instead of taking the next item for its operand.
- WyrdBench's `expression-body` task becomes a control: a program the harness must
  leave alone.
- What the compiler tells a model changes, so G1 is measured again (M17.5). The third
  measurement's journal then replays only with the toolchain that recorded it.

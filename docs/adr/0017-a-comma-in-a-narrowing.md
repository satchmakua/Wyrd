# 17. A comma in a narrowing's value is refused, not guessed at

- **Status:** Accepted
- **Date:** 2026-11-19

## Context

M16 gave the operator flags that narrow a capability before the program holds it
(ADR-0012). `net.methods=GET,POST` splits on commas, since a method's name never holds
one. `<Capability>.<parameter>=<value>` took its value whole, comma and all: a narrowing
compares its value exactly, a value such as a label may hold a comma, and several values
are given by repeating the flag.

Building Reeve found the trap. `--grant Labels.label=bug,question` reads as two labels
and narrowed to one, named `bug,question`, so the run was refused the first time it used
`bug`. The refusal was safe — the operator had granted less than they meant — but it
came at run time, after the flag had been accepted, and said nothing about the comma.

## Decision

**A comma in a narrowing's value is refused when the run is set up, before anything
runs, and the refusal names both things that could have been meant.** For several
values, repeat the flag: `--grant Labels.label=bug --grant Labels.label=question`. For
one value with a comma in it, write the value as a JSON string,
`--grant Labels.label="bug,question"`, which is exactly the text it holds. A value
written bare holds no comma and does not begin with `"`; a value written as a JSON
string may hold anything. `net.methods` still splits on commas.

`wyrd_eval::grants::flag_value` writes any value so that it reads back as itself — bare
where it can be, as a JSON string where it must be — and the flags a refusal offers, and
the grants in Reeve's warrants, are written with it.

## Why refuse rather than split

Splitting would change what flags already written mean, and in the wider direction:
`Labels.label=a,b` allowed one label, and would come to allow two. A grant should never
widen under an operator who did not change it. Refusing changes it loudly, with what to
write instead, and widens nothing. And a comma that belongs to a value is rare, so the
cost of quoting falls where it is rare.

## Alternatives considered

- **Split, with `\,` for a comma that belongs to a value.** It widens what old flags
  mean, and a backslash has to survive every shell an operator types it into.
- **Keep taking the value whole.** The trap stays, found at run time.
- **Percent-encode values.** Every value gains an encoding, `%` included, to spare one
  rare character.

## Consequences

- `Grants::parse` refuses a comma in a narrowing's value, with both repairs in the
  message. Nothing else about grants changes, and no diagnostic the compiler gives a
  program changes: this is the operator's command line.
- A value that begins with `"` is read as a JSON string, and one that is not a JSON
  string is refused, with what to write. Before, `Labels.label="x"` narrowed to the three
  characters `"x"`.

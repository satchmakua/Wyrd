# 9. Runtime errors as diagnostics

- **Status:** Accepted
- **Date:** 2026-11-18

## Context

The repair law (§6.3) covers every rejection, the compiler's and the runtime's: a
diagnostic that reports a violation without a suggested edit is a bug. Until M13.5 a
runtime error was an `EvalError` with a message and a span. It had no code an agent
could key on, and no repair. The first learnability measurement (M13) found where that
cost the most. Both authoring tasks that never converged ended on a runtime fault that
gave the model nothing to act on: `.insert` on a map, then `counts = counts.set(…)`
leaving the map `()`. A third ended on `items.get(k).to_str()`, which printed `Some(10)`
and failed nothing at all (`bench/results/README.md`).

What the runtime has that the checker lacks is the value: it knows the receiver is a map
when the call names `insert`, and that the operand of `+` is `Some(1)`. Without static
types (M13.6), that is the only place some repairs can be named.

## Decision

**A runtime error is a diagnostic.** `RuntimeError` carries its `EvalError`, its span, and
an optional `Repair`, the same splice the checker's diagnostics use. `diagnostic()`
renders it in the checker's shape. `wyrd run` reports it as `runtime error[CODE]` and,
under `--json`, adds `code` and `repair` (its span as bytes and as lines and columns).
`wyrd.run` gives `Err(diagnostic)` in the shape `wyrd.check` gives one. A program that
does not check reports the first diagnostic that stopped it.

**Codes, as a compatibility surface.** Each `EvalError` class has a code, through
`EvalError::code`:

| code | class | repair |
|---|---|---|
| W3000 | any runtime error of no more specific class | — |
| W3001 | a method the value does not have | that kind's method: another language's name for it on that kind (`habits::KIND_METHODS`: a map's `insert` is `set`), on any kind, or a close spelling |
| W3002 | an in-place method on a value nothing holds | the copying form (`sort` → `sorted`, `reverse` → `reversed`) |
| W3003 | an `Option` or `Result` where the value inside was meant: an operand, a receiver of its contents' method, a field's owner | `?` where the running function gives back the same kind; `.unwrap()` where there is a value; `.unwrap_or(zero)` where there is none and the kind needed is known |
| W3004 | a field the value does not have | — |
| W3005 | an operator on values it does not take | — |
| W3006 | overflow, division by zero | — |
| W3007 | the wrong number of arguments | — |
| W3008 | no `match` arm applies | — |
| W3009 | the step budget or the stack is spent | — (a hint names `--max-steps`) |
| W2108 | the entry point asks for what the run was not granted | the flag, as before |
| W2110 | the broker refused an operation while the program ran | the flag, when the operator's grant refused |
| W2111 | something a principal may not do | — |

Authority refusals join the capability family (W21xx). The rest are W30xx. A class
carved out of W3000 later gets a code of its own, and W3000 keeps its meaning: what is
not yet classified.

**A wrong repair is worse than none.** Where the runtime cannot name the edit, the
diagnostic carries none. The same rule fixed three of the checker's own repairs that
the measurement showed sending a model the wrong way:
- `x[i] = v` was offered `==`. Wyrd has no indexing, so the parser now reads `xs[i]` as
  `xs.get(i).unwrap()` and `xs[i] = v` as `xs.set(i, v)`, and repairs them so.
- `fn f() -> T = expr` was offered `= ???`. It is now read, and repaired, as a block.
- `Str.from(n)` was offered a parameter named `Str`. It is now `n.to_str()`.

## Consequences

- An agent keys on a runtime error's code as it does on a checker's, and applies its
  repair the same way: `wyrd-bench` and the G1 harness now do, and WyrdBench's run-time
  tasks converge through them.
- `RuntimeError` grew. The repair is boxed so a failure stays small as it unwinds.
- A journal that a program calling `wyrd.check` or `wyrd.run` recorded replays with the
  toolchain that recorded it. Replay runs the program again, and those functions'
  answers, now different, are part of what such a program does. The first G1 journal
  replays with the toolchain from before this change; a journal does not yet name the
  toolchain that wrote it.

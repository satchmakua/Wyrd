# 41. Declassification

- **Status:** Accepted
- **Date:** 2026-12-02

## Context

Since M31 a value can carry labels, and every operation that sends data out of a run holds
them to the operator's clearances ([ADR-0036](0036-labels-on-values.md)). Labels only ever
accumulate: computing joins them, and nothing takes one off. So a count of labeled records
is labeled, and the only way anything derived from labeled data leaves a run is for the
operator to clear the label for a place, which clears the records as well as the count.
Every practical system of this kind needs a way to lower a label on purpose, and the design
names it (§11.3): declassification, "a capability-gated, journaled act with a required
reason", written

```wyrd
let summary_public =
    declassify(summary, to: {internal}, using: governance, reason: "aggregate, k>=50")
```

The north-star program imports it (`use std.labels.{declassify}`, §9.9), and until now the
import named nothing.

This record decides M32: what `declassify` is, what authority it needs and who gives it,
what it does to a value, what the record holds, and what a refusal at a sink can now offer.

## Decision

**`declassify` is surface syntax for an operation on a `Declassify` capability, which the
operator grants by label. The result is the value with every label taken off and the labels
in `to` put on. Each one is an event in the journal and the ledger, with its reason.**

### The call, and what it stands for

- **`declassify(value, to: {…}, using: d, reason: "…")`** comes from `std.labels` and is
  in scope only where a `use` imports it. A module that does not import it gains no
  function: it is checked and run as before.
- **It elaborates** to `d.declassify(value, {…}, "…")`, the one operation of the prelude
  capability `Declassify`. That is what runs and what `wyrd elaborate` prints. Nothing
  above the kernel gained a primitive (§8.1): a capability operation is what the broker
  already decides, the effect row already counts, and the type walker already checks. A
  program may write the operation itself, with the labels as a list worked out as it runs.
- **Its form is checked where a repair can write it** (`W8002`): the value first, then
  `to:`, `using:`, and `reason:` by name, each once, and `to:` written as a set. The repair
  names an argument given by position, adds one that is missing (`to: {}`, the function's
  own `Declassify`, or `reason: ???`), renames a near miss, or takes out what does not
  belong. A reason the repair cannot know is a hole, and a run that reaches it stops
  (`W3011`).
- **`std.labels` has only what it provides.** A `use` of anything else from it is `W0209`,
  with the nearest name as the repair. Other modules a `use` names are still taken on
  trust, as there is no module system yet. A call of `declassify` with no import is the
  `W0207` it always was, and its repair is now the import.

### The set of labels

`{internal, pii}` is written as a field writes its labels after `@`. The parser reads it
only among the arguments of a call to `declassify`, by that name or as an operation
(`d.declassify`): as the argument named `to`, or as an unnamed argument after the first.
Everywhere else braces open a block, as they did, and `{a, b}` elsewhere is still not an
expression. As a value a set is the list of its names.

### What it does to a value

The result is the value with every label taken off, wherever in it one was, and then the
labels in `to` put on the whole of it. So the result carries exactly `to`:

- What is **taken off** is every label the value carried, on it or inside it, that `to`
  does not keep. The capability has to cover each one.
- What is **put on** needs no authority, since a label only ever restricts. `to: {internal}`
  on data that carried only `pii` gives data that is `internal`, as the program said, and
  not data with no label at all.
- A record declassified to `{internal}` is `internal` as a whole, so a field taken out of
  it is too, including one that had no label before. To lower one field, declassify the
  field.

### The capability

- **`Declassify` is a prelude capability**, like `Fs`, `Net`, and `Model`. A program cannot
  make one. The operator grants it by label, `--grant declassify=pii`, one label to a flag,
  and nothing is granted by default: an entry point that asks for one no grant supplies
  does not start (`W2108`), and the one in `RootCaps` covers nothing.
- **It is narrowed like any other**: `d.narrow(labels: ["pii"])` keeps fewer labels and
  can add none, `d.metered(times: n)` bounds how often it is used, and `d.revoke()` ends
  it and everything derived from it. A label it does not cover is refused by the broker
  (`W2110`). Where the operator's grant is what refused, the repair is the flag.
- **Its operation performs the effect `declassify`.** A function that declassifies says so
  in its row, the entry point's row bounds a run, and a function that performs it has to
  hold a `Declassify` (`W2107`). A policy can deny it (`deny effect declassify when
  principal.kind == "model"`), and can bound what may be granted through the new fact
  `declassify.labels`.
- **A grant of it turns labels on** for the run, since its result can carry a label. A
  run with labels on is interpreted, so `--compiled` refuses a run granted one (`W4001`).
  `--native` takes no grant at all.

### The reason

A reason is text, is not empty, and carries no label. The record holds it in the clear, in
the ledger too, because the reason is what an auditor reads. A reason built from the data
it is about would put that data there, so the run refuses it (`W8003`), and refuses one
that is empty or is not text. Whether a reason is true is a person's to judge. Nothing
checks it.

### The record

- **A new host call, `Host::declassify`**, which does nothing unless a host keeps a record.
  The recorder writes an event with the op `declassify`. Its arguments are the labels
  taken off (`removed`), the labels the result carries (`to`), the `reason`, and the
  `value`: a blob of what was declassified, as JSON with the labels it carried. Its
  provenance names the capability's lineage from the grant down and the principal acting.
- **It is not an act.** Nothing in the world changes, so a durable run writes no intent
  for it, and a preview makes it. It is written out as it is made, in a ledger too, where
  an observation otherwise waits for the next act
  ([ADR-0029](0029-the-t0-ledger.md)). So the record holds a declassification, and what
  led to it, before the program has what it released, whatever that is then sent with.
- **A replay, an execution, and a resumed run are held to it**, as to any event: other
  labels, another reason, or another value parts from the record there. An execution
  passes it on, so its own record holds the declassification beside the acts it led to.
- **The ledger holds the same event**, the value by its hash and the rest as it is.
- **`wyrd journal show` lists it** with the other events, and **`wyrd why`** lists every
  declassification made before the output it is asked about. `wyrd run` says how many
  values a run declassified and which labels came off.

### A second repair at a sink

A flow refused at a sink (`W8001`) names the operator's `--clear`, as before. Where the code
at the sink holds a `Declassify` that covers the labels refused, it now names an edit as
well: the argument that carried them, declassified there to the labels that are cleared,
with a hole for the reason. Both are in the report, the flag first. Applying the edit leaves
a program that stops at the hole until someone writes why.

## Alternatives considered

- **A function in scope everywhere**, like `range`. Every program would gain a name, and
  with it a candidate for every "did you mean" repair. The north-star program imports it,
  and an import costs a program that does not use it nothing.
- **A kernel primitive, or a form the interpreter knows by name.** §8.1 rules it out, and
  nothing needed it: a capability operation already has an effect, an authority check, and
  a place in the record.
- **Labels kept only as a list of text** (`to: ["internal"]`). It needs no syntax, but it
  is not what the design writes, and M33's static checks need the labels a call keeps to be
  readable from the program. The operation takes a list, for labels worked out at run time.
- **A set of labels read anywhere.** `{x}` is already a block, and `{a, b}` is what
  another language writes for a set or a record. Reading it everywhere would change what
  those programs are told. Read only inside `declassify(…)`, no program that does not
  declassify meets anything new.
- **Keeping only the labels a value already had** (an intersection with `to`). Data
  carrying only `pii`, declassified `to: {internal}`, would come out with no label, and
  could go anywhere, though the program said `internal`.
- **Lowering at the sink**, by a clearance that declassifies as it sends. It would hide the
  act in a flag. The design asks for a reason from the program, at the place it lowers.
- **Provenance only, with no event.** Provenance rides on the next event, so a
  declassification with nothing sent after it would be lost, and replay could not hold a
  run to it in order.
- **An act, with an intent.** An intent exists because the world may or may not have seen
  an act when a run stops. Here there is nothing to be in doubt about.
- **The value by hash alone.** A journal keeps what a run wrote, so that a replay can hold
  the run to it and a reader can see it. What was declassified is of the same kind.
- **The reason as a payload**, hashed in the ledger. The ledger would then say that a
  label came off and not why.
- **`declassify=*`.** Which labels a run may take off is the decision the grant exists to
  record. There is no way to grant them all without naming them.
- **Refusing a handler for the operation.** A handler may answer it in its place, as for
  any prelude capability's operation, after the broker has been asked. What an arm gives
  back carries whatever it was computed from, so answering it takes no label off, and
  nothing is recorded as declassified.

## Consequences

- The north-star program's import resolves, and labeled data has a way out that names who
  allowed it and why.
- New codes: `W8002` (a call not written as one) and `W8003` (a reason or a set of labels
  the run will not take). `W0209` covers `std.labels`, and `W0207`'s repair for a bare
  `declassify` is the import. Only a program that names `declassify` can meet any of them,
  so no learnability measurement is needed: the sixth G1 journal replays unchanged.
- The journal format gains the operation `declassify`. A reader from before it still
  verifies such a journal, since an event of an operation it does not know is read and its
  references are not checked ([the specification](../spec/journal.md), section 15). The
  conformance corpus holds one, in a journal, a ledger, and a preview.
- The new JSON (`declassify` beside a flow refusal's `repair`, `declassified` on a run's
  report, `declassifications` in `wyrd why`) appears only where a run declassifies, so the
  schemas keep their versions.
- `Declassify` joins `Fs`, `Net`, and `Model` as a type every module can name, unless the
  module defines its own, and `RootCaps` has a fourth field, `declassify`.

What this is not:

- **Not a judgment.** The capability says which labels may come off, the record says which
  did and the reason given. Nothing checks that the reason holds, or that an aggregate is
  as large as it says.
- **Not static.** A label the capability does not cover is refused when the run reaches
  the call. The static checks at declared boundaries are M33.
- **Not a flow rule.** A policy can deny the effect and bound the grant. It cannot yet say
  which label may go to which sink once declassified (M34).
- **Not hidden from the journal.** What was declassified is in the journal in the clear,
  and by an unkeyed hash in the ledger, as every labeled payload is until M35.
- **Not for a process or the component.** A session carries no labels and refuses the
  grant, and so does a run inside the WebAssembly component, as it refuses `--label` and
  `--clear`.
- **Not noninterference**, as before: a branch taken on labeled data still carries no
  label (§11.3).

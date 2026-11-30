# 36. Labels on values, held at the sinks

- **Status:** Accepted
- **Date:** 2026-11-29

## Context

Phase 4 is the labels layer (§11.3, §17), and the design fixes its stance before its
mechanics. Labels live in the surface language and stay out of the metatheory (§10.3).
What ships is runtime taint on values, enforcement at the sinks, advisory static checks at
declared boundaries, and declassification as a capability-gated, journaled act. What
does not ship is a noninterference claim, an implicit-flow analysis, a covert-channel
defense, or a soundness theorem: the property is explicit secrecy. G5 (§18) prices it,
near zero with labels off, bounded and published with labels on.

The language already parses labels where the north-star example writes them, on a struct
field (`name: String @ {internal}`, §9.9). The formatter keeps them and a struct's hash
covers them, but nothing at run time knows they are there. Every operation that reaches
the world is brokered (M6, M8), so the sinks the design names, "brokered capability
operations", are already the places where a run's data leaves it. Reeve (M18) is where
the need is concrete. A plan reads a private repository's issues and may write to every
destination its warrant allows, and once an issue's text is a value nothing tells it from
any other text, so M18 could only flag the combination.

This record decides M31: where labels come from, how they move as a run computes, where
they are held, and what they cost when nothing asks for them. Declassification (M32),
static checks (M33), flows in policy (M34), and the journal's half (M35, M36) build on it.

## Decision

**A value may carry a set of labels. A struct field declared with labels, or a source the
operator labels, gives them. Computing joins them and moving keeps them. Every operation
that sends data out of the run holds them to the operator's clearances, and refuses with
`W8001` before anything is sent.**

### Where labels come from

- **A declared field.** `struct Site { id: Str, name: Str @ {internal} }`: whatever is
  stored in `name`, by a struct literal or an assignment to the field, carries
  `internal` as well as its own labels.
- **A labeled source.** `--label <label>=<place>` labels what a source answers.
  - `fs:<path>`: what `Fs.read`, `Fs.list`, and `Fs.exists` answer for a file at that
    real path, or beneath it if it is a directory.
  - `net:<host>`: what a request to that host answers.
  - `model:<provider>/<id>`: what that model answers.
  - `env:<NAME>`: the value `env.get` reads for that name.

  One label to a flag, repeated for more, as with every operator flag since ADR-0017.

The two defend different people. A declared field defends a module's author against their
own later code, and a library's author against the code that calls it. A labeled source
defends the operator against code they did not write: an agent's plan cannot leave out a
label that it never had to write.

### How labels move

A label is a name, and a value's labels are a set of names. They join by union, and there
is no order among them: clearing `internal` for a place clears nothing about `pii`.

- **Computing carries them.** An operator (`+`, `==`, `++` on text, `!`, and the rest),
  and a prelude method or function that reads its inputs, gives a result carrying every
  label its inputs carried, including the labels inside a container it reads
  (`xs.join(",")`, `json.stringify(site)`, `xs.contains(x)`). That is the conservative
  join §12.2 gives a foreign function. The prelude is native code, and this is the same
  boundary.
- **Moving keeps them.** A list, a map's values, a record's fields, and a variant's
  payload each hold their values with their own labels. What is taken out, by an index, a
  key, a field, a pattern, or a `for` loop, also carries the labels of what held it, and
  of the index or key that took it. So a `Site` whose `name` is internal keeps its `id`
  as it was, which is the precision the north-star program needs: `fetch_obs` sends the
  id to the weather service.
- **The prelude, method by method.** The methods that only move values (`get`, `first`,
  `last`, `slice`, `take`, `skip`, `reversed`, `push`, `insert`, `set`, `extend`, `pop`,
  `remove`, `keys`, `values`, `entries`, `unwrap`, `unwrap_or`, `ok`, `err`) follow the
  rule for moving. The ones that read only a container's shape (`len`, `is_empty`, a map's
  `contains`, `is_some`, `is_none`, `is_ok`, `is_err`) carry the container's own labels
  and their arguments'. Every other method and function reads its inputs. The table is
  data, beside the prelude's, and a method missing from it is taken to read.
- **Higher-order methods** are run by the interpreter, so each item is taken out as
  above and `f` computes what it computes. `filter`, `any`, `all`, and `sorted_by` also
  give their result the labels of what `f` returned, since those decided the result.
- **A map key holds no labels.** Keys are plain values with a total order. A labeled key's
  labels go to the map, so they are on whatever is taken out of it.
- **What a service answers.** A `Net` request's answer and a model's answer carry every
  label of what was sent, as well as the source's: a service's answer can hold what it was
  given. An `Fs` answer carries the labels of the path it was asked for.

### Where labels are held

An operation that sends data out of the run is a sink: `Fs.write`, every request `Net`
makes (each redirect is a new request, held again), and a model call. Before the host is
asked anything, every label on what the operation is given (the path, the URL, the body
and headers, the prompt and the system text) must be cleared for where it goes:

- `--clear <label>=fs:<path>`: a write to that real path, or beneath it.
- `--clear <label>=net:<host>`: a request to that host.
- `--clear <label>=model:<provider>/<id>`: a call to that model.

Otherwise the run stops with **`W8001`**, which names the operation, the labels that are
not cleared, and the place, and whose repair is the `--clear` flag for each. That widens
what the operator allows, so it is the operator's to judge, as a `--grant` repair is.
Nothing is cleared by default (§11.4: deny by default). A handler that answers an
operation in the world's place is not a sink, because nothing leaves the run. A preview
checks each act at the same point, so a refused flow stops the preview before anything is
sent.

A capability's narrowing and its budget are authority, not data: what they are made from
is read beneath its labels, which do not change what the capability may do. A malformed
`--label` or `--clear` is refused as a malformed `--grant` is, before the run starts.

### What does not move labels

- **Control flow.** The branch an `if` takes, the arm a `match` chooses, how many times a
  loop runs: no implicit-flow analysis (§11.3).
- **The run's own output.** Its value and what it prints go to the operator who started
  it, and are not held: refusing a run for showing its operator data the operator gave it
  would hold nothing back from anyone. Its value shows its labels, `"Portland" @
  {internal}` in text and `labels` beside the value in `--json`; what it prints is the
  text alone.

### Representation and cost

A labeled value is the value wrapped once with its labels (`Value::Labeled`), and an
unlabeled value is exactly what it was. Labels are on for a run whose module declares a
labeled field or whose operator labels a source. With labels off no wrapper can exist,
and an operation pays the test of one flag. With labels on, an operation peels its
operands' wrappers, computes on the plain values, and wraps its result. One that reads a
container walks it for labels, as it walks it to compute.

Accessors stay strict. `as_str` on a labeled value answers nothing rather than seeing
through the wrapper, so an operation the interpreter forgot to peel fails where it is,
loudly, instead of dropping a label without a sound.

Compiled code builds values without labels (a record through `rt_record`, an operation
through the plain operators), so a run with labels on never calls it, and `--native` and
`--compiled` refuse a module that declares labels (`W4001`, whose repair is to leave the
flag out).

### The record

Each event carries the labels sent (`labels_in`) and given to its answer (`labels_out`),
in the journal and in the ledger, as §13.4 lists them, and neither appears when it is
empty. The journal's header holds the operator's labels and clearances as written, so
replay, execute, and resume hold a run to the rules it was recorded under, and replay
compares each event's labels as it compares its authority. `wyrd journal show` prints
both. Each `fs:` path the rules name is resolved where it really is when the run starts,
as a granted path is, so a link cannot lead a write out of a cleared directory, and the
record holds each resolution.

## Alternatives considered

- **Labels only at the top of a value**, a container taking the join of everything put
  into it. One label set to a value and no walks, but a `Site` with an internal `name`
  would make its `id` internal too, and the north-star's `fetch_obs` would be refused for
  sending the id. Precision on fields is what keeps down the false alarms §11.3 warns
  about.
- **A label field on every variant of a value.** Every match on a value in the evaluator
  would change, and every value would pay for the field, labels on or off.
- **Accessors that see through a label.** Fewer places would change, but a place that
  forgot to join would drop a label silently. A strict accessor makes that place fail
  instead.
- **A clearance per capability** (`--grant net.clear=internal`). A `Net` granted several
  hosts could not keep a label to one of them. A clearance names a place, as a grant names
  a scope.
- **Clearances only in policy.** Policy is for rules across runs (ADR-0034) and gains
  flows in M34. The broker already decides each operation, so it is where a run's flows
  are held, and the operator's flags are how a run is set up.
- **`io.print` and the run's value as sinks.** They reach only the operator, and the
  labels are shown there.
- **Implicit flows.** Out of scope by the design's own terms (§11.3).

## Consequences

- The north-star program's field label means something at run time.
- A flow refusal names the labels, the operation, and the place. Its repair is a flag
  the operator decides on.
- With labels off nothing a run records or prints changes, so no published journal stops
  replaying, and no diagnostic changes, so no G1 measurement is needed.
- The new JSON (`labels` on a value, `labels_in` and `labels_out` on an event, the rules
  in a header, the flow on a refusal) appears only where labels do, so the schemas keep
  their versions.
- Compiled code and labels do not mix yet: a run with labels is interpreted.
- A labeled payload is still recorded in the clear, and the ledger hashes it unkeyed,
  until M35.

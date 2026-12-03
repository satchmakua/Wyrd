# 42. Labels at declared boundaries

- **Status:** Accepted
- **Date:** 2026-12-02

## Context

Since M31 a value can carry labels, and a run holds them where data leaves it: a file
written, a request made, a model called ([ADR-0036](0036-labels-on-values.md)). Since M32 a
program can lower a label on purpose, with a capability and a reason
([ADR-0041](0041-declassification.md)). Both are things a run does. Until a run reaches a
sink, nothing says that a function was handed data it was not meant to see, and a reader of
a signature cannot tell which functions are meant to touch labeled data at all.

The design asks for one more piece, and is careful about its strength (§11.3): "Advisory
static checks at declared boundaries. Public signatures may bound the labels they accept
and emit; violations are diagnostics, not soundness claims." The Checkable Surface Law
scores labels low on static decidability and high on dynamic (§2.2), so the promise stays
where M31 put it, at the sinks. What a checker can add is advice, early, about the labels a
program itself declares.

This record decides M33: how a bound is written, what it means, which labels the checker
can see, what it reports and how that report differs from a rejection, and what `wyrd
audit` says of a module's labels.

## Decision

**A signature may write a bound, `@ {labels}`, after a parameter's type and after its
result's type, as a field writes its labels. A bound is the most a value may carry. The
checker follows the labels a program declares through each function, and where a value
passes a bound it gives advice (`W8004`) with a repair. Advice rejects nothing: the program
checks, is admitted, and runs as before, and a run holds labels at its sinks and nowhere
else.**

### The bound

```wyrd
fn headline(site: Site @ {internal}) -> Str @ {} {
    site.id
}
```

- **Where it is written.** After the type of a parameter, and after the type of a result,
  in the signature of a function, of a capability's operation, and of a trait's method. A
  parameter or a result with no type cannot have one. A function literal cannot have one:
  it is not a declared boundary, and `@` there is the parse error it always was.
- **What it means.** Every label the value carries, on it or anywhere inside it, is in the
  set. `@ {}` says the value carries none. No bound says nothing: the parameter takes
  anything, and the result gives what its type says.
- **It does nothing in a run.** A bound is a statement the checker reads. The interpreter
  does not look at it, no label is put on or taken off because of it, and no call fails
  for it. Nothing above the kernel gained a primitive (§8.1).
- **It is part of the definition.** `wyrd fmt` prints it, and a definition's hash covers
  it. A definition that writes none has the tree, the canonical text, and the hash it had.

A field's `@ {…}` and a signature's read the same and do different work. A field's is a
source: what is stored in the field gains the label. A signature's is a limit: it adds
nothing, and says what may arrive.

### The labels the checker sees

The checker sees a label only where the program declares one:

- **A field's.** What is read from a field declared `@ {internal}` carries `internal`,
  where the checker knows the record's type.
- **A type's.** A value of a record type carries, inside it, the labels its fields
  declare, and so does a list, a map, an option, a result, or an enum's case that holds
  one.
- **A bounded parameter's.** Inside its function, a parameter is taken to carry what its
  bound admits. A label the parameter's type already places in a field is where the type
  places it. A label the type does not place is on the whole value, and so on anything
  taken from it.
- **A bounded result's.** A call of a function, or of an operation of a capability the
  module declares, gives a value read the same way from the result's bound.
- **A declassification's.** `declassify(value, to: {internal}, …)` gives a value that
  carries exactly `internal`.

A bound below what a type declares says the value was declassified on the way: a
parameter `site: Site @ {}` holds a `Site` whose `name` carries nothing, and the fields of
a value so bounded are read with only the labels the bound admits.

What it does not see is the larger part, and the reports say so:

- A label the operator puts on a source (`--label pii=fs:data/`). It is on values the
  checker cannot follow.
- Anything a function with no bound on its result gives back, beyond what its type
  declares. A signature is all a caller knows, as with types
  ([ADR-0010](0010-gradual-static-types.md)).
- What a function called as a value gives back: a literal bound to a name and called, or a
  function passed by name. The checker does not know at such a call which function it is.
- What a handler answers, anything from another module, and a value whose type is not
  known.
- The result of a declassification whose labels are worked out as the program runs
  (`d.declassify(value, labels, reason)`, with a list). Nothing is declared of it.
- Anything past a bound that is passed. Inside a function a parameter is read by its
  bound, so a label the bound leaves out is not followed further until the bound is
  widened. Each repair, applied, shows the next place the label goes.

### How labels move

As they move in a run (ADR-0036), read from the program instead of from values:

- **Computing joins.** An operator, a prelude function, or a method that reads its
  receiver gives a value carrying every label its inputs carry, inside them too.
- **Moving keeps.** A method that takes something out of a holder (`get`, `first`,
  `unwrap`, `values`) gives what was inside, with the holder's own labels. One that asks
  only for the holder's shape (`len`, `is_empty`, `is_some`) gives only the holder's own.
  Which methods move is one table, in the prelude, that the interpreter and the checker
  both read, so the two cannot come apart.
- **Building holds.** A list or a record literal holds what its parts carry. A record's
  own fields add theirs.
- **Changing a collection in place.** After `push`, `set`, `insert`, or `extend`, the
  variable holds what was stored. A labeled key or position puts its labels on the whole
  collection, for `remove` too, since where a value went says something about the key.
  `sort` puts every item's labels on the collection, since all of them decided the order.
  What such a method gives back (`pop`, `remove`) was inside.
- **A branch gives nothing.** An `if` or a `match` on labeled data carries no label, as in
  a run (§11.3). `filter`, `any`, `all`, and `sorted_by` carry what their function decided
  by, as in a run.
- **A `var` carries what any assignment to it carries.** The checker does not follow the
  order of assignments.
- **A function literal is walked where it is written.** One handed to `map`, `filter`,
  `any`, `all`, or `sorted_by` takes the items of the list it is called on. What it gives
  is its last expression, and whatever a `return` or a `?` inside it gave back instead:
  either leaves the literal, as in a run, and not the function around it.
- **`?` takes out, or passes up.** What it takes out carries the holder's labels. What it
  passes up is the value as it was: its own labels, and for a `Result` whatever it holds,
  since the error may be what holds it. A `None` holds nothing.

These rules were held against the interpreter, one form at a time. Each of 71 forms is a
program whose result is bounded `@ {}`, so that the advice names every label the checker
sees, and which is then run, so that the value shows every label it carries. In 62 the two
agree. In 7 the checker says more than the run carries: it cannot tell the items of a
collection apart, which assignment to a `var` came last, where an `any` stopped, or which
side of a `Result` holds a label. In 2 it says nothing where the run carries a label: a
function with no bound on its result, and a function called as a value. The comparison
stays as a test, with each difference named.

### What is reported

Two places are checked, both declared boundaries:

- **An argument.** Where a call names a function of the module, or an operation of a
  capability the module declares, and the parameter has a bound, the argument's declared
  labels have to be within it.
- **A result.** Where a function has a bound on its result, each value it gives back has
  to be within it: the body's last expression, branch by branch, each `return`, and what
  a `?` passes up. What a function literal inside it gives is the literal's own result,
  by its last expression, a `return`, or a `?`, and is not held to it.

A trait's method can state a bound, and `wyrd audit` lists it. Nothing calls a trait's
method yet, so nothing is held to one.

A value that passes a bound is reported as `W8004`, at the argument or the value given
back, naming the labels and the bound. Its repair widens the bound to admit them, as
`W0201` widens a `uses` row: the labels as written, then the ones to add, in name order.
That is the one edit a tool can always make. The other ways out are a person's: stop
passing the value, or declassify it there, which takes a capability and a reason no tool
can write.

### Advice, and how it differs from a rejection

- **`W8004` is advice.** It has the severity `warning`, the first diagnostic to have it.
  `Checked` keeps advice in a list of its own, `advisories`, beside `diagnostics`.
  Everything that asks whether a program checks reads `diagnostics`, and that list has
  only rejections in it, as before. So no command, test, or caller can refuse a program
  for advice by oversight.
- **`wyrd check` prints it** after the rejections, marked `warning`. Its exit code and
  `ok` do not depend on it. With `--json` the list is under `advisories`, a key that is
  present only when there is advice, so the report of a program that writes no bound is
  the bytes it was and the schema keeps its version.
- **The language server shows it** as a warning with its repair as a quick fix.
- **`wyrd admit`, `wyrd run`, and the rest** go on as before. A program with advice is
  admitted and runs. The in-language `wyrd.check` lists rejections only.
- **`wyrd parse --json`** names a bound (`bound` on a parameter, `gives` on a signature)
  only where one is written, so the tree of any other program is the bytes it was.

A module that states no bound is not walked at all. Only a program that writes a bound can
meet `W8004`, and until now a bound did not parse. So no existing program is told anything
new, no learnability measurement is needed, and the sixth G1 journal replays unchanged.

### `wyrd audit`

`wyrd audit` gains the two flags a run takes for labels, `--label` and `--clear`, and a
section on labels. The section keeps two kinds of statement apart.

What the module declares, and what the checker sees of it:

- each field that declares labels, and each bound, signature by signature;
- each place the module declassifies, with the labels it keeps;
- each call that sends data out of the run (a file written, a request, a model call), in
  a definition the entry point reaches, with the declared labels the checker sees arrive
  there;
- the advice the checker gave in those definitions. Where there is some, the section says
  that what is seen beyond that bound leaves the label out.

What the flags say:

- the places the grants let the entry point send to, of the kinds its effect row can
  reach: a directory granted for writing, a host, a model. With no grant there is
  nowhere, and the section says so;
- for each label, declared in the module or named by a flag, how it stands at each place.
  It is cleared; or cleared in part, where a clearance covers some of what the grant
  allows (one file of a directory, one host where every host is granted); or not
  comparable as written, where a path goes up through `..`, or differs from the grant
  only in case or in being rooted; or not cleared, with the flag that would clear it;
- whether a `Declassify` was granted for the label.

A label put on a source by `--label` is on values the checker cannot follow. The audit
takes it to reach every sink, and has no list of where it is seen, which is not the same
as an empty list.

The list of operations that send data out is a table in the prelude. The interpreter
holds labels at those operations by its own code, and a test holds the table to what a run
refuses, operation by operation.

Places are compared as they are written, where a run resolves real paths: an audit reaches
nothing (§16.1), so it does not ask the filesystem. The section says what it rests on.
The audit's verdict and exit code do not depend on it, since a run's labels are settled at
its sinks.

The JSON is a `labels` object in `wyrd.audit.v0`, with `fields`, `bounds`,
`declassifications`, `sinks`, `advisories`, `flags`, `places`, `by_label`, and `rests_on`.
It is present only where the module declares a labeled field, a bound, or a
declassification, or a flag names a label, so the audit of any other module is the bytes
it was.

## Alternatives considered

- **A rejection.** The checker sees a part of what a run carries, through types that are
  themselves gradual. A rejection on that view would refuse programs that are right, and
  would read as a promise for the ones it passes. §11.3 says advisory, and the law says a
  feature low on decidability is never a static promise (§2.2).
- **Holding a bound in the run**, at each call. It would be a second place a run refuses
  data, with its own repair, record, and replay rule, and a cost on every call with labels
  on. The run already holds labels where they matter, at the sinks. Which label may go to
  which sink is the operator's to say, and M34 gives policy the words for it.
- **A bound that adds its labels**, as a field's does. Every call would relabel its
  arguments, and a signature would change what a run computes. §11.3 says a signature
  bounds what it accepts and emits.
- **Following labels through functions that state no bound**, by working out what each
  gives back from its body. Advice would then appear far from its cause, and change when
  the body of some other function does. A signature is the contract, as it is for types.
  A function that should carry a label across says so with a bound.
- **Other ways to write it.** A clause (`accepts {…}`, `gives {…}`) is longer and needs
  names for parameters twice. A label inside the type (`Str{internal}`) would make labels
  part of the type system, and so of the kernel. `@ {…}` after a type is what a field
  already writes, and since it did not parse in a signature before, no program reads
  differently.
- **Advice among the rejections**, told apart by severity. Many places in this workspace
  read a list of diagnostics that is not empty as a refusal: commands, admission, the
  in-language `wyrd.check`, and tests. So may tools outside it. A field's meaning would
  have changed under a schema version that cannot move without ending the replay of the
  published measurements.
- **Placing a bound's labels on the whole parameter, always.** `site: Site @ {internal}`
  would make `site.id` internal, and the commonest function over a labeled record would
  be told it leaks. A bound that a type already explains adds nothing to the type.
- **Reporting a bound once however many places pass it.** A person who means the bound
  wants every call that breaks it. Each place is reported, and each report's repair
  widens the bound by what that place carries.
- **Declassifying as the repair.** It needs a `Declassify` the function may not hold and a
  reason that would be a hole. M32 offers it at a sink, where a run has already stopped.
  Here nothing has stopped, and widening is the edit that is always there.
- **Bounds on function literals.** A literal is called through a value, and the checker
  does not know at a call which literal it is. A bound nothing checks would be a promise
  nothing keeps.
- **Following the order of assignments to a `var`.** It would take a second analysis, of
  control flow, to be right inside loops. Without it the checker says more than a run
  carries, which is advice that may be unneeded and never a label missed.
- **An audit that fails where a declared label is not cleared.** It would refuse runs that
  never send the label there, on a view of declared labels and written paths. The run
  decides, and the audit says what it can see.

## Consequences

- A signature can say what a function is meant to touch, and a reader, a reviewer, and
  `wyrd audit` can see it without a run.
- A new code, `W8004`, and the first advice the checker gives. `Checked` has a new list,
  and `wyrd.check.v0` a key that appears with it. `wyrd.parse.v0` names a bound where one
  is written, and `wyrd.audit.v0` has a `labels` object where there is something to say.
- Two tables are prelude data: the methods that move a value, which the interpreter and
  the checker both read, and the operations that send data out of a run, which a test
  holds to the interpreter.
- `wyrd audit` takes `--label` and `--clear`, and says what it can of where labels go
  before anything runs.
- A program that writes no bound is parsed, checked, hashed, and run as it was.

What this is not:

- **Not sound, and not a promise.** A program with no advice can still be refused at a
  sink, and one with advice can run clean. The run's check at each sink is the one that
  holds (§11.3).
- **Not held in a run.** A call that passes a bound is made. Nothing is recorded of it.
- **Not across functions that state no bound.** A helper with no bound on its result
  hides what it gives back, unless its type declares it. So does a function called as a
  value.
- **Not past a bound that is passed.** Beyond it the checker goes by what the bound says.
- **Not for the operator's labels.** A label from `--label` is never seen by the checker.
  `wyrd audit` lists it against every place a run could send to.
- **Not exact about what is inside.** A container of mixed values is read as holding every
  label any of them carries. A record built from a declassified record is read by its
  type. An enum is read as any of its cases.
- **Not about order.** A `var` that held labeled data once is read as holding it
  throughout, and an `any` is not known to stop early.
- **Not for handlers or traits.** What a handler arm resumes with is not held to an
  operation's bound, and nothing is held to the bound of a trait's method.
- **Not a resolved path.** The audit compares places as written, and says where it could
  not compare them.
- **Not noninterference**, as before: a branch taken on labeled data carries no label.

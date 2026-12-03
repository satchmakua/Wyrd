# 43. Flows in policy

- **Status:** Accepted
- **Date:** 2026-12-02

## Context

The design's policy layer quantifies over effects, capabilities, labels, and principals
(§11.4). M29 built it over three of the four ([ADR-0034](0034-policy.md)) and said of the
last: "No labels or flows: `deny flow(data @ {pii}, …)` waits for Phase 4."

Phase 4 has since built what a flow rule needs. A value can carry labels, and a run holds
them at every operation that sends data out: a label goes to a place only where a `--clear`
flag lets it ([ADR-0036](0036-labels-on-values.md)). A program can take a label off on
purpose, with a capability and a reason ([ADR-0041](0041-declassification.md)). `wyrd
audit` says how each label stands at each place the grants allow
([ADR-0042](0042-labels-at-declared-boundaries.md)).

What is missing is a rule across runs. A clearance is the operator's word for one run.
Nothing says once, for every run, "personal data goes to no model" or "what is internal is
written beneath one directory and nowhere else". An operator can keep to that by hand,
flag by flag, and a wide clearance (`--clear internal=fs:out`) breaks it without a word.
The design's example is this rule:

```wyrd
policy NoPrivateDataToRemoteModels {
    deny flow(data @ {pii}, to: cap ModelRef where .locality == Remote)
        unless declassified_by(DataGovernance)
}
```

This record decides M34: how a flow rule is written, what it denies, where a run holds it
and in what order with the clearances, what its refusal says and repairs, what goes on the
record, and what `wyrd audit` says of it.

## Decision

**A policy gains a fourth kind of rule, `deny flow`. It names the labels it denies, the
kind of sink it covers, and the places it lets data go. A run holds it at every operation
that sends data out, before the clearances, for the principal acting: data carrying a
label the rule denies is refused there (`W7006`), whatever was cleared. The rule is part
of its policy's text and hash, so it is on the record with the run's policies and a
replay is held to it. `wyrd audit` says what each flow rule bears on.**

```text
// examples/flows.wyp
policy NoPiiToModels {
    deny flow {pii} to model
}

policy InternalStaysHome {
    deny flow {internal} to fs except ["fs:out/reports"]
    deny flow {internal} to net
}

policy AgentsSendHome {
    deny flow to net except ["net:api.example.com"] when principal.kind == "agent"
}
```

### The rule

```text
deny flow [{label, …}] [to fs | net | model] [except ["<place>", …]] [when <condition>]
```

- **The labels it denies**, written as a field writes its labels. Data is denied when it
  carries any of them, on it or anywhere inside it. A rule that names none denies every
  label. Data that carries no label is no flow, and no rule bears on it.
- **The kind of sink it covers**: `fs`, a file written; `net`, a request made; `model`, a
  model called. These are the three capabilities whose operations send data out of a run
  (`prelude::SINKS`). A rule that names none covers all three.
- **The places it lets data go**, each written as a `--clear` flag writes a place:
  `fs:<path>`, a file or a directory and what is beneath it; `net:<host>`, a host exactly;
  `model:<provider>/<id>`. In a rule of one kind, each place has to be of that kind. The
  environment is a source and cannot be excepted.
- **A `when`**, as every rule may have: a condition over the run's facts
  ([ADR-0034](0034-policy.md)), judged for the principal acting.

The canonical form writes the labels in name order and the places in order, once each,
and leaves out a clause that says nothing. A policy's identity is still the hash of
`wyrd.policy.v0` and its canonical text, so a policy with no flow rule has the hash it
had.

A flow rule is checked like the others (`W7001`), and the refusal carries an edit wherever
only one reading is plain:

- a label written without its braces, and a quoted label that is a name;
- `{}` or `{*}` where every label is meant;
- a kind of sink that is nearly one (`Model`, `nets`);
- a bare place in a rule of one kind (`"out"` after `to fs`);
- one place written without its brackets (`except "fs:out"`);
- two labels, or two places, with no comma between them;
- a set of labels that the rest of the rule begins inside (`{pii to model`).

Where two readings are open, or none, the refusal says what is expected and carries no
edit, since any edit would be a guess at what was meant: `to` with no kind after it, or
with a word near no kind (`disk`); a place after `to` (a rule denies a kind of sink and
cannot deny one place alone); a bare place in a rule of no one kind, which could be a
path or a host; a place of another kind than the rule's, where either could be the
mistake; an `env:` place, to which nothing is sent; something in a set or a list that is
no label and no place; and `unless`.

### Where it is held

- **At every sink.** The operations the prelude lists as sending data out: `Fs.write`,
  every `Net` operation, `Model.complete`, and `Model.extract`. A redirect is a request to
  another host, and is held again.
- **Before the clearances.** A sink first asks the flow rules and then the clearances.
  Asked the other way round, a refusal for want of a clearance (`W8001`) would offer a
  `--clear` flag that a policy then refuses. Asked first, each refusal's repair is one
  that works.
- **For the principal acting**: the run's own, or an `as` block's. A `when` that names
  agents holds an agent the run delegates to, and not the person who started it.
- **The first rule that denies**, in the order the rules are written, is the one named.
- **By the real path.** An `fs:` place a rule excepts is resolved when the run starts, as
  a clearance's is, so `out/reports/../plan.txt` is not beneath `out/reports`. The answer
  is on the record, in the same kind of event a clearance's path is, and a replay is held
  to it. A run held to no rule that excepts a path resolves what it did before, and its
  record is the same.
- **Only where values carry labels.** A run in which nothing can carry a label asks no
  flow rule and resolves nothing for one.

An exception is not a clearance. Where a rule lets a label go, the label still needs a
`--clear` to go there, and a run without one is refused as before (`W8001`). So a flow
rule can only refuse, as every policy rule can: a run under one sends at most what the
same run without it sends.

Nothing is refused before the run starts. Whether labeled data reaches a sink is known
at the sink. A `--clear` flag that a rule makes useless is not refused either: the
clearance may be wider than the rule and still be used where the rule lets it. `wyrd
audit` shows both.

### The refusal

`W7006` names the operation, the labels the rule denies of those the data carried, the
place, the policy and its hash, the principal, and the rule. It says that no clearance
lets the data go there, and what the remedies are.

- **One repair, where there is one.** Where the code at the sink holds a `Declassify`
  that covers the labels denied, the repair is the edit that takes them off there with a
  reason left as a hole, as M32 offers beside the flag for `W8001`. Here it is the only
  repair, since no flag helps.
- **No repair otherwise.** The other remedies are a change to the code or to the policy,
  which are a person's to make. The refusal names the policy, its hash, and the rule, as
  `W7004` does.
- **No edit that a policy would refuse in its turn.** Where a policy denies the
  `declassify` effect to the principal acting, the edit is not offered, for `W7006` and
  from now on for `W8001` too.
- **It ends the run.** A denied flow is not a behavior's own failure, and an actor's
  supervisor does not retry it.

With `--json`, the report has a `denied` object: `operation`, `labels`, `place`, `policy`,
`hash`, `rule`, and `principal`. The `hash` is the policy's whole hash, the one the
report's `policies` list gives, so a reader finds the policy by it; the message shows its
first twelve characters, as every report of a policy does.

### On the record

The header of a journal and of a ledger already holds each policy in force, by name and
hash, with its canonical text. A flow rule is part of that text, so nothing in the format
changed: no field, operation, or kind of record is new. `wyrd replay`, `wyrd run
--execute`, and `wyrd durable resume` read the rules back from the record and hold the run
to them again. A refusal is how the run ended, and the end of its journal says so.

### `wyrd audit`

A policy's flow rules are listed with its others, each with how it bears on the entry
point: it refuses flows, it refuses them when its condition holds, or it does not apply
(the entry point's row reaches no sink the rule covers, or its `when` leaves out the
run's principal). Beneath a flow rule the audit says:

- each label the rule names that no field, bound, declassification, or `--label` names,
  which is most likely a misspelling;
- under the grants given, each place a sink it covers can send to, and how the rule
  stands there by its exceptions: denied; denied but for the part excepted; not
  comparable as written; or let go;
- each call, in the definitions the entry point reaches, where the checker sees a
  declared label the rule denies arrive at a sink it covers.

In the section on labels, each place says which rules deny the label there, and no
`--clear` flag is offered for a place a policy denies whole.

What the checker sees rests on the labels a program declares, with every limit M33 states.
Places are compared as written. The audit's verdict does not depend on a flow rule, since
a flow rule refuses nothing before a run.

`wyrd policy` lists a flow rule with the kind `deny-flow` and its parts as data.

## Alternatives considered

- **The design's own form.** It writes a flow as a call with a predicate over the
  capability (`to: cap ModelRef where .locality == Remote`). A model here is a provider
  and an id, and nothing calls one remote or local, so there is no `locality` to ask. The
  list of excepted places says the same thing with what exists: every model is denied but
  the ones named. The fixed clauses are also something a tool can read as data, which the
  audit does.
- **`unless declassified_by(DataGovernance)`.** A declassification takes the label off.
  What no longer carries `pii` is not denied, so the rule already lets a declassified
  value go. Who may declassify, and which labels, is a policy's to bound with what M32
  gave it: `require declassify.labels within […]` and `deny effect declassify when …`.
  What a rule cannot ask is who declassified a value, because a value does not carry
  that. A label is a name.
- **Facts about the flow, in a condition**: `deny flow when flow.labels contains "pii" &&
  flow.to == "model"`. It is more general. But a rule that forgets its condition denies
  everything, the table of facts would hold some that exist only at a sink, and the audit
  could not say what a rule bears on without solving its condition. Three fixed clauses
  are decidable by construction and are learned from one example.
- **A `require` over the clearances** (`require clear.pii within […]`). It would hold the
  flags and not the flows. A run whose clearance is wider than the rule would be refused
  though it never sends the label there, and one that sends it nowhere would need the
  flags written to pass.
- **Naming the places denied** instead of the kind and its exceptions. A list of places
  to deny is never complete. Denying a kind and excepting what is allowed fails closed,
  as grants do.
- **Denying only data that carries every label of the set.** "No `pii` and no `internal`
  to a model" is the common rule, and one rule says it. A rule for data carrying both at
  once is rare, and is not built.
- **Holding the rules after the clearances.** See above: the flag `W8001` offers would
  lead to a second refusal.
- **Refusing a run for a `--clear` a rule overrides.** It would refuse runs that never
  send the label there, and every run whose clearance is deliberately wider than the
  rule's exceptions.
- **Advice from `wyrd check --policy`** where the checker sees a denied label reach a
  sink. It would be advice on declared labels only, and a new diagnostic. `wyrd audit` is
  where a reader asks what a policy bears on, and it says this there.
- **An exception that also clears.** A policy would then grant something. A policy can
  only refuse (ADR-0034).
- **Turning labels on for every run held to a flow rule.** Where nothing declares or
  places a label, no value could carry one, and the run would pay the cost of labels for
  nothing.
- **A record of each sink a rule let go.** The chain already binds every event to the
  header that holds the policies, and a run cannot change them.

## Consequences

- An operator says once where labeled data may not go, and every run named with the file
  is held to it at each sink, whatever its clearances.
- A new code, `W7006`, which only a run held to a policy with a flow rule can meet. No
  existing diagnostic changed, and the published measurements replay.
- New keys, each present only where there is a flow rule, so every other report is the
  bytes it was: in `wyrd.policy.v0`, the rule kind `deny-flow` and a rule's `flow`; in
  `wyrd.run.v0`, `denied`; in `wyrd.audit.v0`, the bearings `refuses-flows` and
  `refuses-flows-when`, a rule's `flow`, and a place's `denied_by`.
- The edit that declassifies at a sink is no longer offered where a policy denies the
  declassifying to the principal acting.
- A place is read by one piece of code, in the checker, for a `--label`, a `--clear`, and
  a rule's exception.

What this is not:

- **Not noninterference.** Explicit flows only, as before: a branch taken on labeled data
  carries no label (§11.3).
- **Not held where values carry no labels**: compiled code, sessions and the Python SDK,
  and the component, as ADR-0036 and ADR-0034 say.
- **Not the run's own output.** What the entry point returns and what it prints are not
  sinks (ADR-0036), and no flow rule bears on them.
- **Not static.** Nothing is refused before a run, and `wyrd check --policy` says nothing
  of flows.
- **Not about who declassified.** A rule sees the labels data carries at the sink, and
  nothing of how it came to carry them.
- **Not about one place alone.** A rule denies a kind of sink and excepts places. It
  cannot deny one host and allow the rest.
- **Not about the data or the place in its `when`.** A condition asks about the run and
  the principal.
- **Not an order on labels.** A label is a name, and a rule names each one it means.
- **Not exact in the audit.** It compares places as written and sees only declared labels
  (ADR-0042). The run decides.
- **Unsigned**, as a policy and a journal are (§13.6).

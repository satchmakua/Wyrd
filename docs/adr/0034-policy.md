# 34. Policy: rules a run is held to

- **Status:** Accepted
- **Date:** 2026-11-29

## Context

The design's policy layer (§11.4) is declarative, versioned, content-addressed rules,
evaluated by the compiler and the broker, over effects, capabilities, labels, and
principals, with the active policies' hashes on every journal entry. Each part it
quantifies over exists now except labels (Phase 4): effect rows are inferred and held
(M3, M7.5), grants are the operator's flags (M8, M15, M16), principals carry their
delegation lineage (M10), and an admission records its obligations and property tests
(M25, M27). M27 left one decision to this one: a contract that fails its property tests
is recorded by `wyrd admit`, not refused, because refusing is a policy.

What a grant cannot say is a rule across runs: "no run that acts as a model may spend
more than $5 on models", "nothing here reaches a host but GitHub's API", "no definition
whose contract failed its tests is admitted". An operator can keep to these by hand, flag
by flag. A policy says them once and holds every run to them.

## Decision

**A policy file holds named policies of three kinds of rule: `deny effect`, `require`,
and `deny admit`. `wyrd check`, `wyrd run`, and `wyrd admit` take `--policy <file>` and
hold the module, the run, or the admission to every policy in it. A run's journal and
ledger name each policy in force, by its hash, with its text.**

```text
// examples/policies.wyp
policy ModelSpend {
    require model.usd <= 5 when principal.kind == "model"
}

policy GitHubOnly {
    require net.hosts within ["api.github.com"]
}

policy AgentsReadOnly {
    deny effect io.fs.write when principal.kind == "agent"
}

policy TestedContracts {
    deny admit when contracts.failed > 0
}
```

- **Files, and identity.** A policy file (`.wyp`) is read with Wyrd's own lexer, so its
  strings, numbers, comments, and operators are the language's (`policy`, `effect`, and
  `grant` were reserved words already). A policy's identity is its content: the BLAKE3
  hash of `wyrd.policy.v0` and its canonical text, so a comment or a line break changes
  nothing, and a changed rule is a different policy. `wyrd policy <file>` prints each
  policy's canonical text and hash (`wyrd.policy.v0`).
- **Three rules.**
  - `deny effect <effect> [when <condition>]`: the run may not perform the effect, while
    the condition holds.
  - `require <condition> [when <condition>]`: the run's grants and principal must meet
    the condition, when the second holds.
  - `deny admit when <condition>`: an admission is refused when the condition holds.
- **Conditions** compare a fact with a literal (`==`, `!=`, `<`, `<=`, `>`, `>=`), test
  a set (`within [ … ]`, `contains "…"`), and combine with `&&`, `||`, `!`, and
  parentheses. Literals are strings and numbers, a number exact to the billionth.
- **Facts are a table, data in the checker.** Of a run: `principal.kind`,
  `principal.depth`, `principal.chain`; `net.hosts`, `net.methods`, `net.requests`;
  `fs.read`, `fs.write`; `model.ids`, `model.calls`, `model.tokens`, `model.usd`. Of an
  admission: `contracts.failed`, `contracts.held`, `contracts.untested`, `holes`,
  `author.kind`, `author.chain`. A budget the operator did not set is unbounded, so
  `model.usd <= 5` fails for a model granted without a dollar budget; one with nothing
  granted is 0, so it holds for a run with no model. A set the operator did not narrow,
  `net=*` or every method, is every member, so `within` fails and `contains` holds.
  `fs.read within ["data"]` holds when each granted path is beneath one listed.
- **Checked like code.** An unknown fact or effect, a fact compared the wrong way, a run
  fact in a `deny admit`, or two policies of one name: `W7001`, with the nearest name as
  its repair where there is one.
- **Where each rule is held.**
  - `wyrd check --policy`: a function whose row holds an effect that a `deny effect`
    without `when` names is `W7002`. A rule with a `when` depends on the run, and waits
    for it.
  - `wyrd run --policy`, before anything runs (`W7003`): each `require` whose `when`
    holds and whose condition fails, and each `deny effect` whose effect is in the entry
    point's row and whose `when` holds, for the run's own principal.
  - During the run (`W7004`): every effect performed, ambient or through a capability,
    is checked against the `deny effect` rules for the principal acting then, so an `as`
    block's principal is held to them too.
  - `wyrd admit --policy` (`W7005`): the `deny admit` rules, after the property tests,
    and nothing is written to the store.
- **Repairs, where a flag can satisfy the rule.** A `require` that bounds a budget with
  `<=` is repaired by the grant that sets it (`--grant model.usd=5`), and one that bounds
  a set with `within` by dropping the grants outside it (or, for methods, narrowing to
  the list). A denied effect, a principal, and an admission have no machine-applicable
  repair: the remedy is a change to the code or to the policy, which is a person's call,
  and the refusal names the policy, its hash, and the rule.
- **On the record.** A run held to policies has a journal, and a ledger, whose header
  names each policy, by name and hash, with its canonical text (`policies`, absent when
  there are none, so every other journal's bytes stay as they were). Every entry chains
  to that header, and a run cannot change its policies, so each entry answers what rules
  were in force when it was made. `wyrd replay`, `wyrd run --execute`, and
  `wyrd durable resume` hold the run to the recorded policies, refusing a journal whose
  policy text does not hash to its recorded hash. `wyrd why` and `wyrd journal show` say
  which policies were in force.
- **A policy can only refuse.** No rule grants, widens, or answers anything; a run under
  a policy may do at most what the same run without one may do.

## Alternatives considered

- **Policies in a Wyrd module.** `policy` is a reserved word, and the design writes
  policies in the language's syntax. But a program's policies would be the program's to
  change. A policy belongs to whoever deploys the code, beside the grants, and a file of
  its own keeps it there. Its syntax is the language's, in a file the program does not
  hold.
- **A general predicate language** (any expression, any value). It would be harder to
  decide and harder to learn. A fixed table of facts, typed, is decidable by
  construction, and a model can learn it from the diagnostics the way it learned the
  language.
- **JSON or TOML.** Easier to parse, but conditions written as data trees are hard to
  read, and policies are read by people deciding what to allow.
- **Every event carrying the policy hashes.** The chain already binds every event to its
  header, and the policies cannot change during a run; repeating them would add bytes to
  every event and say nothing more.
- **`NoUpwardDelegation` as a rule.** The design's third example holds by construction:
  a derived capability can only be narrowed (M6, §9.4), and the authority-safety theorem
  states it. A rule for it would be a promise the code already keeps.

## Consequences

- An operator states rules once, and every run and admission named with the file is held
  to them before it starts, while it runs, and on the record afterwards.
- M27's open decision is taken: `deny admit when contracts.failed > 0` refuses what fails
  its property tests, where the operator wants that.
- New diagnostic codes, `W7001` to `W7005`, which no program without `--policy` can
  meet: no existing diagnostic changes, and the published G1 journals still replay.
- **What it is not.**
  - No labels or flows: `deny flow(data @ {pii}, …)` waits for Phase 4.
  - Only the operator's `--policy`: no policy attached to a package or a principal.
  - No facts about a capability a module declares (`Labels.uses`).
  - Not for sessions or the Python SDK, `--native`, or `--component`.
  - A `require` is held once, before the run, for the run's own principal; an `as`
    block's principal is held to the `deny effect` rules only.
  - Unsigned: a policy is bound by its hash, as the journal is (§13.6).
